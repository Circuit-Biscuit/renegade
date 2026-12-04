//! Assembles the `shield-core` pack's scriptlets (`packs/shield-core/scriptlets.json`) from a
//! checkout of uBlock Origin:
//!
//! ```text
//! cargo run -p renegade-shield --bin scriptlets -- <uBlock Origin checkout> <its version>
//! ```
//!
//! uBlock Origin's scriptlets (`src/js/resources/*.js`) are an ES module: each function is
//! registered with its name, aliases and the functions it depends on (`registerScriptlet(fn,
//! { name, … })`, or `builtinScriptlets.push({ name, fn, … })`). `adblock` takes them as
//! resources (`application/javascript` for a scriptlet, `fn/javascript` for a helper) but reads
//! only the old template format, and suggests running uBlock Origin's module to convert the new
//! one. This reads the files as text instead, so nothing of the checkout runs here: each
//! registration names a function, whose source is cut out of the files by a scanner that knows
//! JavaScript's strings, template literals, comments and regular expressions.
//!
//! `requiresTrust` becomes permission bit 0 (Shield gives it to uBlock Origin's own lists and
//! to pack recipes); `world` is dropped: every scriptlet runs in the page's world, where the
//! page agent runs.

use base64::{Engine as _, prelude::BASE64_STANDARD};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [checkout, version] = args.as_slice() else {
        eprintln!("usage: scriptlets <uBlock Origin checkout> <its version>");
        return ExitCode::from(2);
    };
    let dir = Path::new(checkout).join("src/js/resources");
    let mut files = Vec::new();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(e) => {
            eprintln!("scriptlets: {}: {e}", dir.display());
            return ExitCode::FAILURE;
        }
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e == "js")
            && let Ok(text) = fs::read_to_string(&path)
        {
            files.push(text);
        }
    }
    // The modules they import from beside the folder (`from '../urlskip.js'`).
    let mut outside: Vec<String> = files
        .iter()
        .flat_map(|text| text.split("from '../").skip(1))
        .filter_map(|rest| rest.split_once('\'').map(|(name, _)| name.to_owned()))
        .filter(|name| name.ends_with(".js") && !name.contains(['/', '\\']))
        .collect();
    outside.sort();
    outside.dedup();
    for name in outside {
        if let Ok(text) = fs::read_to_string(dir.join("..").join(&name)) {
            files.push(text);
        }
    }
    // A checkout made on Windows may have CRLF line ends: the pack is the same from any.
    let files: Vec<String> = files
        .iter()
        .map(|text| text.replace("\r\n", "\n"))
        .collect();
    let resources = match assemble(&files) {
        Ok(resources) => resources,
        Err(e) => {
            eprintln!("scriptlets: {e}");
            return ExitCode::FAILURE;
        }
    };
    let lines: Vec<String> = resources.iter().map(|r| format!("    {r}")).collect();
    let about = format!(
        "Seed copy of the shield-core pack's scriptlets: the small scripts a filter rule \
         `##+js(name, args…)` runs in a page before its own scripts, to defuse what an ad or \
         anti-adblock script relies on. From uBlock Origin {version} (src/js/resources), \
         licensed GPL-3.0; assembled by `cargo run -p renegade-shield --bin scriptlets`, which \
         reads the files as text. In adblock's resource format: `content` is base64, \
         `permission` 1 marks a scriptlet uBlock Origin keeps for trusted lists."
    );
    let json = format!(
        "{{\n  \"about\": {},\n  \"resources\": [\n{}\n  ]\n}}\n",
        Value::from(about),
        lines.join(",\n")
    );
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/shield-core/scriptlets.json");
    match fs::write(&out, json) {
        Ok(()) => {
            println!(
                "wrote packs/shield-core/scriptlets.json: {} resources",
                lines.len()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("scriptlets: {e}");
            ExitCode::FAILURE
        }
    }
}

/// A registration: the function's name in the source, and the scriptlet's details.
struct Registered {
    function: String,
    name: String,
    aliases: Vec<String>,
    /// Function names or scriptlet names, as the source gives them.
    dependencies: Vec<String>,
    trusted: bool,
}

/// The resources the registrations in `files` come to, as adblock's JSON, one line each.
fn assemble(files: &[String]) -> Result<Vec<String>, String> {
    let mut registered = Vec::new();
    for text in files {
        registered.extend(registrations(text)?);
    }
    let names: HashMap<&str, &str> = registered
        .iter()
        .map(|r| (r.function.as_str(), r.name.as_str()))
        .collect();
    let mut out = Vec::new();
    for r in &registered {
        let source = files
            .iter()
            .find_map(|text| function_source(text, &r.function))
            .ok_or_else(|| format!("{}: no source for function {}", r.name, r.function))?;
        let dependencies: Vec<&str> = r
            .dependencies
            .iter()
            .map(|d| names.get(d.as_str()).copied().unwrap_or(d.as_str()))
            .collect();
        let mime = match r.name.ends_with(".fn") {
            true => "fn/javascript",
            false => "application/javascript",
        };
        let resource = json!({
            "name": r.name,
            "aliases": r.aliases,
            "kind": { "mime": mime },
            "content": BASE64_STANDARD.encode(source),
            "dependencies": dependencies,
            "permission": u8::from(r.trusted),
        });
        out.push(resource.to_string());
    }
    if out.is_empty() {
        return Err("no scriptlets found".into());
    }
    Ok(out)
}

/// The registrations in a file: `registerScriptlet(fn, { … })` and
/// `builtinScriptlets.push({ fn, … })`.
fn registrations(text: &str) -> Result<Vec<Registered>, String> {
    let mut found = Vec::new();
    for (marker, with_function) in [
        ("registerScriptlet(", true),
        ("builtinScriptlets.push(", false),
    ] {
        let mut from = 0;
        while let Some(at) = text[from..].find(marker) {
            let start = from + at + marker.len();
            from = start;
            // `export const registerScriptlet = (fn, details) => {` is the definition.
            let rest = text[start..].trim_start();
            let (function, rest) = match with_function {
                true => {
                    let end = rest.find(|c: char| !is_ident(c)).unwrap_or(rest.len());
                    let (function, rest) = rest.split_at(end);
                    match rest.trim_start().strip_prefix(',') {
                        Some(rest) if !function.is_empty() => (Some(function.to_owned()), rest),
                        _ => continue,
                    }
                }
                false => (None, rest),
            };
            let rest = rest.trim_start();
            if !rest.starts_with('{') {
                continue;
            }
            let open = text.len() - rest.len();
            let close = balanced(text, open).ok_or("an object without its end")?;
            let details = &text[open + 1..close];
            let field = |key: &str| field(details, key);
            let name = field("name")
                .and_then(quoted)
                .ok_or("a registration without a name")?;
            let function = match function {
                Some(function) => function,
                None => field("fn")
                    .map(|f| f.trim().to_owned())
                    .ok_or(format!("{name}: no fn"))?,
            };
            found.push(Registered {
                function,
                aliases: field("aliases").map(list).unwrap_or_default(),
                dependencies: field("dependencies").map(list).unwrap_or_default(),
                trusted: field("requiresTrust").is_some_and(|v| v.trim() == "true"),
                name,
            });
        }
    }
    Ok(found)
}

fn is_ident(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '$'
}

/// The text of `key`'s value in an object literal's body (up to the next comma at depth 0).
fn field<'a>(body: &'a str, key: &str) -> Option<&'a str> {
    let mut depth = 0i32;
    let bytes = body.as_bytes();
    let mut i = 0;
    let mut start = 0;
    while i <= bytes.len() {
        let c = bytes.get(i).copied().unwrap_or(b',');
        match c {
            b'[' | b'{' | b'(' => depth += 1,
            b']' | b'}' | b')' => depth -= 1,
            b'\'' | b'"' => {
                i = string_end(body, i)?;
            }
            b',' if depth == 0 => {
                let entry = body[start..i.min(body.len())].trim();
                if let Some((k, v)) = entry.split_once(':')
                    && k.trim() == key
                {
                    return Some(v.trim());
                }
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// `'text'` or `"text"`, without its quotes.
fn quoted(value: &str) -> Option<String> {
    let value = value.trim();
    let quote = value.chars().next().filter(|q| *q == '\'' || *q == '"')?;
    value
        .strip_prefix(quote)?
        .strip_suffix(quote)
        .map(str::to_owned)
}

/// `[ a, 'b', … ]`: names, quoted or not.
fn list(value: &str) -> Vec<String> {
    let inner = value.trim().trim_start_matches('[').trim_end_matches(']');
    let items = inner.split(',').map(str::trim).filter(|s| !s.is_empty());
    items
        .map(|s| quoted(s).unwrap_or_else(|| s.to_owned()))
        .collect()
}

/// The source of the top-level `function name(…) { … }` in `text`, from `function` (or the
/// `async` before it) to its closing brace. Top level: at the start of a line, after nothing
/// but `export` or `async`; a function of the same name nested in another (`setConstantFn`
/// has its own `setConstant`) is not it.
fn function_source(text: &str, name: &str) -> Option<String> {
    let needle = format!("function {name}(");
    let mut from = 0;
    while let Some(at) = text[from..].find(&needle) {
        let start = from + at;
        from = start + needle.len();
        let line = text[..start].rfind('\n').map_or(0, |n| n + 1);
        let prefix = &text[line..start];
        if !matches!(prefix, "" | "export " | "async " | "export async ") {
            continue;
        }
        let params = start + needle.len() - 1;
        let after = balanced(text, params)?;
        let open = after + text[after..].find('{')?;
        let close = balanced(text, open)?;
        // `await` needs the `async` before it.
        let start = match prefix.ends_with("async ") {
            true => start - "async ".len(),
            false => start,
        };
        return Some(text[start..=close].to_owned());
    }
    // A helper may be a class (`RangeParser`): a dependency, never called by name.
    let start = ["\nclass ", "\nexport class "].iter().find_map(|prefix| {
        let at = text.find(&format!("{prefix}{name} "))?;
        Some(at + prefix.len() - "class ".len())
    })?;
    let open = start + text[start..].find('{')?;
    let close = balanced(text, open)?;
    Some(text[start..=close].to_owned())
}

/// The index of the bracket that closes the one at `open` (`(`, `[` or `{`), skipping strings,
/// template literals, comments and regular expressions.
fn balanced(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut stack = vec![*bytes.get(open)?];
    let mut i = open + 1;
    // The last character that was not a space or part of a comment: whether a `/` starts a
    // regular expression or divides.
    let mut last = b'(';
    let mut word_end = false;
    while i < bytes.len() {
        let c = bytes[i];
        match c {
            b'(' | b'[' | b'{' => stack.push(c),
            b')' | b']' | b'}' => {
                let open = stack.pop()?;
                if !matches!(
                    (open, c),
                    (b'(', b')') | (b'[', b']') | (b'{', b'}') | (b'`', b'}')
                ) {
                    return None;
                }
                if stack.is_empty() {
                    return Some(i);
                }
                if open == b'`' {
                    // The end of `${…}`: back in the template.
                    i = template_end(text, i + 1, &mut stack)?;
                    last = b'`';
                    i += 1;
                    continue;
                }
            }
            b'\'' | b'"' => i = string_end(text, i)?,
            b'`' => i = template_end(text, i + 1, &mut stack)?,
            b'/' if bytes.get(i + 1) == Some(&b'/') => {
                i = text[i..].find('\n').map_or(bytes.len(), |n| i + n);
                continue;
            }
            b'/' if bytes.get(i + 1) == Some(&b'*') => {
                i = i + 2 + text[i + 2..].find("*/")? + 2;
                continue;
            }
            b'/' if regex_may_start(last, word_end, &text[..i]) => i = regex_end(text, i)?,
            c if c.is_ascii_whitespace() => {
                i += 1;
                continue;
            }
            _ => {}
        }
        word_end = is_ident(c as char);
        last = c;
        i += 1;
    }
    None
}

/// Whether a `/` after `last` starts a regular expression: after an operator or an opening
/// bracket, or a keyword such as `return`, not after a value.
fn regex_may_start(last: u8, word_end: bool, before: &str) -> bool {
    if word_end {
        let word: String = before
            .trim_end()
            .chars()
            .rev()
            .take_while(|c| is_ident(*c))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        return matches!(
            word.as_str(),
            "return" | "typeof" | "case" | "in" | "of" | "void" | "else"
        );
    }
    !matches!(last, b')' | b']' | b'}' | b'"' | b'\'' | b'`')
}

/// The index of the quote that ends the string starting at `open`.
fn string_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let quote = bytes[open];
    let mut i = open + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            c if c == quote => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// From inside a template literal at `from`: the index of its closing backtick, or of the `{`
/// of a `${` (pushed on `stack`, to be closed by `balanced`'s `}`).
fn template_end(text: &str, from: usize, stack: &mut Vec<u8>) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = from;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'`' => return Some(i),
            b'$' if bytes.get(i + 1) == Some(&b'{') => {
                stack.push(b'`');
                return Some(i + 1);
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// The index of the `/` that ends the regular expression starting at `open`.
fn regex_end(text: &str, open: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = open + 1;
    let mut class = false;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'[' => class = true,
            b']' => class = false,
            b'/' if !class => return Some(i),
            b'\n' => return None,
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    const SOURCE: &str = r#"
import { registerScriptlet } from './base.js';
export const registerScriptlet = (fn, details) => { registeredScriptlets.push(details); };

export function helperFn(a = {}, b = ')') {
    const re = /[}{]\/"/g;            // a } in a comment
    const t = `x ${ a ? `${b}}` : '{' } }`;
    /* { */ return a / 2 / b + re.source + t;
}
registerScriptlet(helperFn, {
    name: 'helper.fn',
    dependencies: [ otherFn, 'safe-self.fn' ],
});

export function setThingFn(x) {
    function setThing(inner) { return inner; }
    return setThing(x);
}
function setThing(...args) { if (true) { helperFn(...args); } }
registerScriptlet(setThing , {
    name: 'set-thing.js',
    aliases: [ 'st.js', "thing.js" ],
    dependencies: [
        helperFn,
    ],
    requiresTrust: true,
    world: 'ISOLATED',
});

builtinScriptlets.push({
    name: 'other.fn',
    fn: otherFn,
});
function otherFn() { return '}'; }
"#;

    #[test]
    fn registrations_become_resources_with_their_whole_functions() {
        let resources = assemble(&[SOURCE.to_owned()]).unwrap();
        let resources: Vec<Value> = resources
            .iter()
            .map(|r| serde_json::from_str(r).unwrap())
            .collect();
        let by = |name: &str| {
            resources
                .iter()
                .find(|r| r["name"] == name)
                .unwrap()
                .clone()
        };
        let content = |r: &Value| {
            String::from_utf8(
                BASE64_STANDARD
                    .decode(r["content"].as_str().unwrap())
                    .unwrap(),
            )
            .unwrap()
        };
        let helper = by("helper.fn");
        assert_eq!(helper["kind"]["mime"], "fn/javascript");
        assert!(content(&helper).starts_with("function helperFn(a = {}, b = ')') {"));
        assert!(content(&helper).ends_with("return a / 2 / b + re.source + t;\n}"));
        assert_eq!(helper["dependencies"], json!(["other.fn", "safe-self.fn"]));
        let thing = by("set-thing.js");
        assert_eq!(thing["kind"]["mime"], "application/javascript");
        assert_eq!(thing["aliases"], json!(["st.js", "thing.js"]));
        assert_eq!(thing["dependencies"], json!(["helper.fn"]));
        assert_eq!(thing["permission"], 1);
        assert_eq!(
            content(&thing),
            "function setThing(...args) { if (true) { helperFn(...args); } }"
        );
        assert_eq!(
            content(&by("other.fn")),
            "function otherFn() { return '}'; }"
        );
        assert_eq!(resources.len(), 3);
    }

    #[test]
    fn a_missing_function_is_an_error() {
        let text = "registerScriptlet(nowhere, { name: 'x.js' });".to_owned();
        assert!(assemble(&[text]).is_err());
    }
}
