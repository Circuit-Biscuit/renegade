//! Turns a page report into a layer 1 fixture (tests/fixtures/README.md):
//!
//! ```text
//! cargo run -p renegade-shield --bin fixture -- <profile>/reports/<report> <name>
//! ```
//!
//! Reads the report's `report.json` (saved by the Report button) and the filter lists in the
//! profile's `lists/` folder, and writes `tests/fixtures/shield/<name>/`: every request the page
//! made with the verdict it gets, and the rules of those lists that decided them. The page's
//! HTML stays in the report: it is someone else's page, and may be about the user.

use adblock::lists::{FilterFormat, FilterSet, ParseOptions};
use renegade_engine::Request;
use renegade_shield::{
    Shield,
    fixture::{Entry, Fixture, without_needless_queries, without_query},
    index, kind_named, stand_ins, type_name, verdict_name,
};
use serde_json::Value;
use std::{collections::HashSet, error::Error, fs, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [report, name] = args.as_slice() else {
        eprintln!("usage: fixture <profile>/reports/<report> <name>");
        return ExitCode::from(2);
    };
    match run(Path::new(report), name) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("fixture: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(report: &Path, name: &str) -> Result<(), Box<dyn Error>> {
    let safe = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if name.is_empty() || name.len() > 64 || !name.chars().all(safe) {
        return Err("the name is a folder name: a-z, 0-9 and -".into());
    }
    let out = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/shield")
        .join(name);
    if out.exists() {
        return Err(format!("tests/fixtures/shield/{name} exists already").into());
    }
    let report_json = report.join("report.json");
    let read =
        fs::read_to_string(&report_json).map_err(|e| format!("{}: {e}", report_json.display()))?;
    let report_data: Value = serde_json::from_str(&read)?;
    let text = |name: &str| report_data[name].as_str().unwrap_or_default();

    // The lists the page was seen with, as they are on disk now.
    let lists_dir = report
        .parent()
        .and_then(Path::parent)
        .ok_or("the report is not in <profile>/reports/")?
        .join("lists");
    let ids: Vec<&str> = report_data["lists"]
        .as_array()
        .ok_or("report.json: no lists")?
        .iter()
        .filter_map(Value::as_str)
        .collect();
    // Which of them are hosts files, as the pack in this checkout says.
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let pack = index(&fs::read_to_string(repo.join("packs/lists/lists.json"))?)?;
    let mut set = FilterSet::new(true);
    let mut credits = Vec::new();
    // Each list's lines with a `redirect` option: where a stand-in's line is looked for.
    let mut redirects: Vec<(String, Option<usize>)> = Vec::new();
    for (n, id) in ids.iter().enumerate() {
        let path = lists_dir.join(format!("{id}.txt"));
        let list = fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        credits.push(credit(id, &list));
        redirects.extend(
            list.lines()
                .filter(|line| !line.starts_with('!') && line.contains("redirect"))
                .map(|line| (line.to_owned(), Some(n))),
        );
        let hosts = pack.iter().any(|info| info.id == *id && info.hosts);
        let format = if hosts {
            FilterFormat::Hosts
        } else {
            FilterFormat::Standard
        };
        set.add_filter_list(
            list,
            ParseOptions {
                format,
                ..Default::default()
            },
        );
    }
    // The stand-ins as the pack in this checkout has them, for the `$redirect` rules.
    let stand_ins = stand_ins(&fs::read_to_string(
        repo.join("packs/shield-core/stand-ins.json"),
    )?)?;
    let shield = Shield::new(adblock::Engine::default(), []);
    shield.set_stand_ins(stand_ins.clone());
    shield.set_engine(adblock::Engine::new_with_filter_set_no_optimize(set));

    let page = without_query(text("url"));
    let mut seen = HashSet::new();
    let mut requests = Vec::new();
    let mut rules: Vec<(String, Option<usize>)> = Vec::new();
    for logged in report_data["requests"]
        .as_array()
        .ok_or("report.json: no requests")?
    {
        let field = |name: &str| logged[name].as_str().unwrap_or_default();
        let kind = kind_named(field("type")).ok_or("report.json: a request of no known type")?;
        let request = Request {
            view: None,
            url: field("url").to_owned(),
            method: field("method").to_owned(),
            source: field("source").to_owned(),
            page: page.to_owned(),
            kind,
            identity: String::new(),
            referrer: String::new(),
        };
        let verdict = verdict_name(&shield.check(&request));
        let matched = shield.rules_matched(&request);
        if field("verdict") != verdict {
            println!(
                "note: {} was {} on the page, {verdict} with the lists now",
                request.url,
                field("verdict"),
            );
        }
        let (url, source) = without_needless_queries(&shield, &request);
        for rule in matched {
            if !rules.contains(&rule) {
                rules.push(rule);
            }
        }
        // The page, or its origin (what the engine reports for most requests), goes unsaid.
        let said = !source.is_empty() && source != page && source != origin(page);
        let source = said.then_some(source);
        // A page asking for the same thing again adds nothing to the test.
        if seen.insert((url.clone(), source.clone(), type_name(kind))) {
            requests.push(Entry {
                url,
                source,
                kind,
                expect: verdict,
                todo: None,
            });
        }
    }

    let mut fixture = Fixture {
        about: format!(
            "Report \"{}\" from {} ({}): {}. Rules: the lines of {} that decide these requests.",
            text("kind"),
            page,
            text("time"),
            match text("note") {
                "" => "no note",
                note => note,
            },
            ids.join(", ")
        ),
        page: page.to_owned(),
        requests,
        rules: rules_txt(&rules, &credits),
    };
    // `adblock` names the rule that blocked, never a `redirect-rule` that chose the stand-in:
    // those lines are looked for among the lists' own.
    let candidates: Vec<String> = redirects.iter().map(|(line, _)| line.clone()).collect();
    for entry in fixture
        .requests
        .iter()
        .filter(|entry| entry.expect == "redirect")
    {
        for line in fixture.stand_in_lines(entry, &stand_ins, &candidates) {
            if let Some(found) = redirects.iter().find(|(l, _)| *l == line)
                && !rules.contains(found)
            {
                rules.push(found.clone());
            }
        }
        fixture.rules = rules_txt(&rules, &credits);
    }
    fixture.write(&out)?;
    let checked = fixture.check(&stand_ins);
    if !checked.failures.is_empty() {
        return Err(format!(
            "written, but these rules alone do not decide every request as the lists do. Add \
             the missing lines to rules.txt:\n{}",
            checked.failures.join("\n")
        )
        .into());
    }
    let blocked = fixture
        .requests
        .iter()
        .filter(|entry| entry.expect != "allow")
        .count();
    println!(
        "wrote tests/fixtures/shield/{name}: {} requests, {blocked} blocked, {} rules.",
        fixture.requests.len(),
        rules.len()
    );
    println!(
        "Next: find the request the report is about, set its \"expect\" to what Shield should \
         do, and give it a \"todo\" saying why it does not yet. Read the diff for anything \
         personal before committing."
    );
    Ok(())
}

/// `rules.txt`: the rules by the list they come from, each list credited with its own header's
/// title, homepage and licence lines.
fn rules_txt(rules: &[(String, Option<usize>)], credits: &[String]) -> String {
    let mut text = "[Adblock Plus 2.0]\n\
                    ! The lines of the filter lists that decide the requests in requests.json.\n"
        .to_owned();
    let lists = (0..credits.len()).map(Some).chain([None]);
    for list in lists {
        let from: Vec<&str> = rules
            .iter()
            .filter(|(_, l)| *l == list)
            .map(|(rule, _)| rule.as_str())
            .collect();
        if !from.is_empty() {
            let credit = list.map_or("! From a list not named", |l| &credits[l]);
            text += &format!("\n{credit}\n{}\n", from.join("\n"));
        }
    }
    text
}

/// A list's id and the lines of its header that say what it is and under which licence.
fn credit(id: &str, list: &str) -> String {
    let wanted = ["title:", "homepage:", "licence:", "license:"];
    let header = list
        .lines()
        .take(50)
        .filter(|line| line.starts_with('!'))
        .filter(|line| {
            let line = line.trim_start_matches(['!', ' ']).to_ascii_lowercase();
            wanted.iter().any(|w| line.starts_with(w))
        });
    std::iter::once(format!("! From {id}"))
        .chain(header.map(str::to_owned))
        .collect::<Vec<_>>()
        .join("\n")
}

/// `https://host:port` of an `http(s)` URL.
fn origin(url: &str) -> &str {
    let host = url.find("://").map_or(0, |at| at + 3);
    url[host..].find('/').map_or(url, |end| &url[..host + end])
}
