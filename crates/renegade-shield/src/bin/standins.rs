//! Assembles the `shield-core` pack's stand-ins (`packs/shield-core/stand-ins.json`) from a
//! checkout of uBlock Origin, with the `adblock` crate's own assembler:
//!
//! ```text
//! cargo run -p renegade-shield --bin standins -- <uBlock Origin checkout> <its version>
//! ```
//!
//! The stand-ins are uBlock Origin's `src/web_accessible_resources/`, named as its
//! `src/js/redirect-resources.js` names them, which is how the filter lists' `$redirect` rules
//! name them too.

use adblock::resources::resource_assembler::assemble_web_accessible_resources;
use serde_json::Value;
use std::{fs, path::Path, process::ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [checkout, version] = args.as_slice() else {
        eprintln!("usage: standins <uBlock Origin checkout> <its version>");
        return ExitCode::from(2);
    };
    let checkout = Path::new(checkout);
    let resources = assemble_web_accessible_resources(
        &checkout.join("src/web_accessible_resources"),
        &checkout.join("src/js/redirect-resources.js"),
    );
    let lines: Vec<String> = resources
        .iter()
        .filter(|resource| resource.kind.supports_redirect())
        .filter_map(|resource| serde_json::to_string(resource).ok())
        .map(|line| format!("    {line}"))
        .collect();
    let about = format!(
        "Seed copy of the shield-core pack's stand-ins: harmless local answers (an empty \
         script, a 1x1 image, stubs of common analytics and ad libraries) for the requests a \
         filter list's $redirect rule names. From uBlock Origin {version} \
         (src/web_accessible_resources), licensed GPL-3.0; assembled by \
         `cargo run -p renegade-shield --bin standins`. `content` is base64."
    );
    let json = format!(
        "{{\n  \"about\": {},\n  \"resources\": [\n{}\n  ]\n}}\n",
        Value::from(about),
        lines.join(",\n")
    );
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../packs/shield-core/stand-ins.json");
    let written = out
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(&out, json));
    match written {
        Ok(()) => {
            println!(
                "wrote packs/shield-core/stand-ins.json: {} stand-ins",
                lines.len()
            );
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("standins: {e}");
            ExitCode::FAILURE
        }
    }
}
