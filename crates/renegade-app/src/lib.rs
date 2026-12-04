//! `renegade`: the browser. Usage: `renegade [--profile=DIR] [--safe-mode] [URL…]`.
//!
//! The tabs open last time come back, then the URLs given. Other `--switches` pass through to
//! Chromium.
//!
//! The same code runs as the plain executable (`cargo run`, no sandbox) and as the DLL that
//! CEF's bootstrap executable loads (`RunWinMain`, with the sandbox; D21).

mod address;
mod ai;
mod ai_keys;
mod bergamot;
mod bounce;
mod browser;
mod downloads;
mod extensions;
mod forge;
mod gestures;
mod hardware;
mod hints;
mod identity;
mod import;
mod keys;
mod keystore;
mod logfile;
mod logins;
mod nudges;
mod omnibox;
mod packs;
mod pages;
mod recipes;
mod report;
mod scrub;
mod shield;
mod storage;
mod translate;
mod triage;
mod updates;

use anyhow::{Context, Result, bail};
use std::{
    ffi::c_void,
    path::PathBuf,
    sync::{Arc, LazyLock, OnceLock},
};

/// Runs Renegade in this process, whichever process it is. `sandbox_info` comes from CEF's
/// bootstrap executable, or is null in the plain executable.
pub fn main(sandbox_info: *mut c_void) -> Result<()> {
    // Chromium starts this program again for each of its processes; those end here.
    if let Some(code) = renegade_engine_cef::run_subprocess(sandbox_info, page_script) {
        std::process::exit(code);
    }
    let Args {
        profile,
        urls,
        packs_source,
        safe_mode,
    } = parse_args(std::env::args().skip(1))?;
    let cwd = std::env::current_dir().unwrap_or_default();
    let urls = (urls.iter())
        .filter_map(|arg| outside_url(arg, &cwd))
        .collect();
    let logs = profile.join("logs");
    let level = logfile::level_from(std::env::var("RENEGADE_LOG").ok().as_deref());
    logfile::init(&logs, level);
    log::info!(
        "Renegade {} starting, log level {level}",
        env!("CARGO_PKG_VERSION")
    );
    std::fs::create_dir_all(&profile)
        .with_context(|| format!("cannot create {}", profile.display()))?;
    // A copy of the database as it was, before this start's migrations and saves: the last 3 are
    // kept in <profile>/backups (D163). A failed copy is logged; Renegade starts anyway.
    let db = profile.join("renegade.db");
    let stamp = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH))
        .map_or(0, |d| d.as_secs());
    if let Err(e) = renegade_store::back_up(&db, &profile.join("backups"), stamp, 3) {
        log::error!("the database was not backed up: {e}");
    }
    let mut store = renegade_store::Store::open(&db)?;
    // Every pack from the version installed, or the seed copy built in (docs/specs/updater.md).
    let mut packs = packs::Packs::open(
        profile.join("packs"),
        packs_source.or(packs::SOURCE.map(str::to_owned)),
        store.get(packs::UPDATES)?.unwrap_or(true),
    )?;
    let engines = packs.load("search", |f| {
        address::SearchEngines::from_pack(packs::file(f, "engines.json")?)
    })?;
    let core = packs.load("shield-core", packs::ShieldCore::parse)?;
    let models = packs.load("models", |f| {
        Ok(renegade_ai::Catalog::from_pack(packs::file(
            f,
            "models.json",
        )?)?)
    })?;
    let mut ai = ai::Ai::new(
        &store.get(ai::AI_CONFIG)?.unwrap_or_default(),
        models,
        ai::folder(&profile),
        Box::new(keystore::CredentialManager),
    );
    ai.load_log(&store.get(ai::AI_SENT)?.unwrap_or_default());
    if let Some(model) = ai.embed_model() {
        ai.load_index(store.embeddings(&model)?);
    }
    // D15: the extensions' folders go on the engine's command line, so changes need a restart.
    let extensions = extensions::Extensions::open(
        profile.join("extensions"),
        &store.get(extensions::EXTENSIONS)?.unwrap_or_default(),
        store.get(extensions::DEVELOPER_MODE)?.unwrap_or(false),
        store.get(extensions::UPDATES)?.unwrap_or(true),
    );
    renegade_engine_cef::set_extensions(&extensions.folders());
    let updates = updates::Updates::new(
        store.get(updates::MODE)?.unwrap_or_default(),
        store.get(updates::SOURCE)?.unwrap_or_default(),
        store.get(updates::KEY)?.unwrap_or_default(),
        updates::install_dir(),
    );
    // A restart starts the launcher, when there is one: it starts the version an update built.
    let restart = updates.launcher();
    let index = packs.load("lists", |f| {
        Ok(renegade_shield::index(packs::file(f, "lists.json")?)?)
    })?;
    let lists = shield::ShieldLists::open(
        profile.join("lists"),
        index,
        store.get(shield::LISTS)?,
        store.paused_sites()?,
        &core.wall_loaders,
    );
    core.apply(&lists.shield);
    // Cookie Monster: autoconsent and its rules, which the page agent loads where it needs them.
    let (consent_library, consent_tables) = packs.load("consent", |f| {
        let rules = packs::file(f, "rules.json")?;
        let library = renegade_shield::consent::library(packs::file(f, "autoconsent.js")?, rules)?;
        let tables = renegade_shield::consent::tables(rules, packs::file(f, "consent.json")?)?;
        Ok((library, tables))
    })?;
    lists.shield.set_consent(consent_tables);
    // Site recipes: those stored, checked against the shield-core pack's limits.
    let mut recipes = recipes::Recipes::open(store.recipes()?, core.limits.clone());
    let drifted = store.get(recipes::UPKEEP_DRIFTED)?.unwrap_or_default();
    recipes.drifted = drifted.lines().map(str::to_owned).collect();
    let checked = store.get(recipes::UPKEEP_CHECKED)?.unwrap_or_default();
    recipes.checked = serde_json::from_str(&checked).unwrap_or_default();
    let patterns = packs.load("destinations", |f| {
        Ok(renegade_nav::Patterns::from_pack(packs::file(
            f,
            "destinations.json",
        )?)?)
    })?;
    let mut history = renegade_nav::History::open(store.history()?, patterns);
    let nudges = nudges::Nudges::new(
        packs.load("nudges", |f| {
            nudges::from_pack(packs::file(f, "nudges.json")?)
        })?,
        store.get(nudges::ON)?.unwrap_or(true),
        &store.get(nudges::SILENCED)?.unwrap_or_default(),
    );
    let (languages, catalog) = packs.load("translate", |f| {
        let languages = translate::from_pack(packs::file(f, "translate.json")?)?;
        let models = packs::file(f, "models.json")?;
        let glue = packs::file(f, "bergamot-translator.js")?;
        Ok((languages, bergamot::from_pack(models, glue)?))
    })?;
    let mut translate = translate::Translate::new(
        languages,
        store.get(translate::CONFIG)?.as_deref(),
        &hardware::locale(),
    );
    let models = bergamot::Store::new(profile.join("translate"));
    translate.device = Some((catalog, models));
    let never = store.get(browser::NEVER_SUGGEST)?.unwrap_or_default();
    for site in never.lines().filter(|site| !site.is_empty()) {
        history.never_suggest(site, true);
    }
    let session = store.session_to_restore()?;
    // Personas: those kept, checked again. On the first start, and the first since personas came,
    // one is made: the first, whose jar is the one every tab shared before (`engine/tabs/`).
    let mut personas = Vec::new();
    for stored in store.personas()? {
        match renegade_personas::Persona::from_stored(stored) {
            Ok(persona) => personas.push(persona),
            Err(e) => log::error!("{e}"),
        }
    }
    // ponytail: the identity pack's seed copy, built in like the others until the packs channel
    // delivers packs at run time.
    let identity = renegade_personas::IdentityPack::from_json(include_str!(
        "../../../packs/identity/characters.json"
    ))?;
    let account_hints = renegade_personas::AccountHints::from_json(include_str!(
        "../../../packs/identity/accounts.json"
    ))?;
    let persona_sites = store.persona_sites()?;
    let persona_truths = store.persona_truths()?;
    let bounces = store.bounces()?;
    let shelf = store.shelf()?;
    let closed_windows = store.closed_windows()?;
    // The downloads list, pruned to its 90 days (D172); the files stay.
    let since_ms = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
        - downloads::KEEP_DAYS * 24 * 60 * 60 * 1000;
    let downloads = store.downloads(since_ms)?;
    let sessions = store.named_sessions()?;
    let spaces = store.spaces()?;
    let bookmarks = store.bookmarks()?;
    let favicons = store.favicons()?;
    let scrub_rules =
        scrub::Rules::from_json(&store.get(browser::SCRUB_RULES)?.unwrap_or_default());
    // The vault (M5), opened with the key Windows keeps for this user (D60). If it will not
    // open, the browser runs without it: nothing is offered for saving.
    let vault =
        renegade_vault::Vault::open(&profile.join("vault.db"), &keystore::CredentialManager)
            .inspect_err(|e| log::error!("the vault did not open: {e}"))
            .ok();
    let mut logins = logins::Logins::new(vault, store.never_save_sites()?);
    logins.recipe = renegade_vault::generator::Recipe::from_text(
        &store.get(browser::VAULT_GENERATOR)?.unwrap_or_default(),
    );
    logins.breach_on = store.get(browser::VAULT_BREACH_CHECK)?.unwrap_or(false);
    let first = match personas.is_empty() {
        true => {
            let first = renegade_personas::Persona::new(&identity, None, false, &[])?;
            personas.push(first.clone());
            first.stored()
        }
        false => None,
    };
    let search_engine = store.get(browser::SEARCH_ENGINE)?;
    let show_welcome = !store.get(browser::WELCOME_SHOWN)?.unwrap_or(false);
    let secure_dns = store.get(browser::SECURE_DNS)?.unwrap_or(true);
    let suggestions = store.get(browser::SEARCH_SUGGESTIONS)?.unwrap_or(false);
    let strip = store.get(browser::TABS_STRIP)?.unwrap_or(false);
    let sidebar_hidden = store.get(browser::SIDEBAR_HIDDEN)?.unwrap_or(false);
    let shield_blocked = store.get(browser::SHIELD_BLOCKED)?.unwrap_or_default();
    let theme = (store.get(browser::THEME)?)
        .and_then(|name| pages::Theme::named(&name))
        .unwrap_or_default();
    let shortcuts = keys::Bindings::from_text(&store.get(browser::SHORTCUTS)?.unwrap_or_default());
    let gestures = store.get(browser::GESTURES)?.unwrap_or_default();
    let stale_days =
        (store.get(browser::TABS_STALE_DAYS)?).and_then(|text| browser::stale_days(&text));
    let shelve_days = (store.get(browser::TABS_SHELVE_DAYS)?)
        .and_then(|text| browser::shelve_days(&text))
        .unwrap_or(Some(browser::SHELVE_DAYS));
    let history_off = !store.get(browser::HISTORY_ON)?.unwrap_or(true);
    let history_days = store
        .get(browser::HISTORY_DAYS)?
        .and_then(|text| browser::history_days(&text))
        .unwrap_or(Some(browser::HISTORY_DEFAULT_DAYS));
    // SponsorBlock: its pack came with shield-core (`core.apply`); the user's choice, skip by
    // default.
    let sponsor_mode = store.get(browser::SPONSORBLOCK)?;
    let sponsor_mode = sponsor_mode
        .as_deref()
        .and_then(renegade_shield::sponsorblock::Mode::named);

    let keep_running = store.get(browser::KEEP_RUNNING)?.unwrap_or_default();
    let keep_running = keep_running.split_whitespace().map(str::to_owned).collect();
    let writer = store.into_writer();
    if let Some(first) = first {
        writer.save_persona(first);
    }
    // Certificate revocation data (D150): the `crlset` pack's CRLSet, put in the engine's folder
    // (`<profile>/engine`, as `renegade_engine_cef::run` names it) before Chromium starts, which
    // reads it there. A failure costs revocation data, not the start.
    let crl = packs
        .load("crlset", packs::crl_set)
        .and_then(|crl| packs::install_crl_set(&profile.join("engine"), &crl));
    if let Err(e) = crl {
        log::warn!("no certificate revocation data: {e:#}");
    }
    let sites = packs.load("sites", |f| packs::sites(f, &core.limits))?;
    for site in &sites {
        if let Err(e) = recipes.install(&writer, site) {
            log::warn!("a recipe of the sites pack was refused: {e}");
        }
    }
    // Layer 3's refusals of a site's own scripts, learned before `owners.json` named them.
    recipes.forget_own_refusals(&writer, &lists.shield.owners());
    recipes.apply(&lists.shield);
    let mut agent_libraries = vec![
        (
            renegade_shield::consent::LIBRARY.to_owned(),
            consent_library,
        ),
        // The page translator's side in the page (D177).
        (
            "translate".to_owned(),
            include_str!("translate.js").to_owned(),
        ),
    ];
    // The script stand-ins, for the verifier to run in a page that missed one.
    agent_libraries.extend(renegade_shield::verifier::script_stand_ins(
        &core.stand_ins_json,
    )?);
    let start = browser::Start {
        session,
        urls,
        search_engine,
        show_welcome,
        secure_dns,
        keep_running,
        suggestions,
        strip,
        sidebar_hidden,
        shield_blocked,
        theme,
        shortcuts,
        gestures,
        stale_days,
        shelve_days,
        history_off,
        history_days,
        reports: profile.join("reports"),
        user_css: profile.join("user.css"),
        safe_mode,
        recipes,
        sponsor_mode: sponsor_mode.unwrap_or_default(),
        packs: Some(packs),
        nudges,
        translate,
        history,
        personas,
        identity: Some(identity),
        account_hints,
        persona_sites,
        persona_truths,
        bounces,
        shelf,
        closed_windows,
        downloads,
        sessions,
        spaces,
        bookmarks,
        favicons,
        scrub_rules,
        logins,
        ai,
        extensions,
        updates,
    };
    renegade_engine_cef::set_overrides(overrides);
    let browser = Arc::new(browser::Browser::new(
        renegade_engine_cef::CefEngine,
        engines,
        writer,
        start,
        lists,
    ));
    // Chromium's own log holds page console output and URLs: only at debug (ARCHITECTURE §10).
    let engine_log = (level >= log::LevelFilter::Debug).then(|| logs.join("engine.log"));
    let ran = renegade_engine_cef::run(
        &profile,
        pages::PUBLIC_HOSTS,
        &AGENT,
        agent_libraries,
        browser.clone(),
        engine_log.as_deref(),
        sandbox_info,
    );
    // Not a failure (the launcher counts failures, D72), and this start's empty state is not
    // saved over the running one's.
    if let Err(e @ renegade_engine_cef::Error::HandedOver) = ran {
        log::info!("{e}");
        return Ok(());
    }
    ran?;
    browser.flush();
    log::info!("Renegade closed");
    // "Restart to finish" (Settings › Extensions): the engine is down and its profile lock gone,
    // so the new start does not hand over to this one. The same switches, no URLs: the saved
    // tabs come back.
    if extensions::RESTART.load(std::sync::atomic::Ordering::Relaxed) {
        let switches = std::env::args().skip(1).filter(|a| a.starts_with("--"));
        std::process::Command::new(restart.map_or_else(std::env::current_exe, Ok)?)
            .args(switches)
            .spawn()
            .context("cannot start Renegade again")?;
    }
    Ok(())
}

/// The page agent: the vault's part, the store's (D93), then Shield's, whose answer function is
/// the agent's.
static AGENT: LazyLock<String> = LazyLock::new(|| {
    format!(
        "(function (send, data, load, ran) {{ ({})(send); ({})(send); return ({})(send, data, load, ran); }})",
        renegade_vault::agent::SCRIPT.trim_end(),
        extensions::STORE_AGENT.trim_end(),
        renegade_shield::agent::SCRIPT.trim_end(),
    )
});

/// The page script, worked out in a frame's renderer process before anything of the page's
/// runs: the identity script (layer 2, D46) with the values of the tab's top-level site, then
/// Shield's scriptlets (see `renegade_shield::scriptlets`), which run only in `http` frames.
/// `page` is the top-level page (its origin, in a cross-site frame's own process).
fn page_script(
    rules: &str,
    state: &str,
    identity: &str,
    page: &str,
    frame: &str,
) -> Option<(String, String)> {
    // ponytail: the shield-core pack's seed copy, built in like the others until the packs
    // channel delivers packs at run time; then the resources travel with the rules.
    let resources = include_str!("../../../packs/shield-core/scriptlets.json");
    let scriptlets = renegade_shield::scriptlets::injection(resources, rules, state, page, frame);
    // Truth mode: the sites in it are in the page state every renderer has.
    let identity = told(identity, page)
        .filter(|told| !identity::state_truth(state, told))
        .map(|told| told.script(devices(), real_cores()));
    match (identity, scriptlets) {
        (Some(identity), Some((code, ran))) => Some((identity + &code, ran)),
        (Some(identity), None) => Some((identity, String::new())),
        (None, scriptlets) => scriptlets,
    }
}

/// The identity pack's device answers.
fn devices() -> &'static renegade_personas::Devices {
    static DEVICES: OnceLock<renegade_personas::Devices> = OnceLock::new();
    // ponytail: the identity pack's seed copy, built in like its characters until the packs
    // channel delivers the identity pack too.
    DEVICES.get_or_init(|| {
        renegade_personas::Devices::from_json(include_str!("../../../packs/identity/devices.json"))
            .unwrap_or_default()
    })
}

fn real_cores() -> u32 {
    std::thread::available_parallelism().map_or(1, |n| n.get() as u32)
}

/// What the persona a tab carries `identity` for tells the site of `page` (docs/specs/personas.md,
/// "What sites are told"; D13, D41): nothing for a page that is not a web site.
fn told(identity: &str, page: &str) -> Option<renegade_personas::SiteIdentity> {
    renegade_personas::SiteIdentity::new(identity, &renegade_shield::site(page)?)
}

/// Identity in the engine, as a top-level navigation starts and as each of a page's frames and
/// workers starts: layer 1's overrides, layer 2's script for workers, and the location the
/// geolocation API answers, once the user lets the page have one (the persona's home's
/// stand-in, unless the site is told the real one: truth mode, D47).
fn overrides(identity: &str, page: &str) -> renegade_engine::Overrides {
    let Some(told) = told(identity, page) else {
        return renegade_engine::Overrides::default();
    };
    let location = (!identity::told_location(&told)).then(|| told.location());
    match identity::told_truth(&told) {
        true => renegade_engine::Overrides {
            location,
            ..Default::default()
        },
        false => renegade_engine::Overrides {
            cores: Some(told.cores(devices(), real_cores())),
            location,
            script: told.script(devices(), real_cores()),
        },
    }
}

/// A shared worker's script with the identity script in front (layer 2, D41: no other route
/// reaches it), for the persona and the page the request carries; `None` where none applies.
pub(crate) fn shared_worker(request: &renegade_engine::Request, body: &[u8]) -> Option<Vec<u8>> {
    let script = overrides(&request.identity, &request.page).script;
    (!script.is_empty()).then(|| renegade_personas::prepend(&script, body))
}

/// What the command line asks for.
struct Args {
    profile: PathBuf,
    urls: Vec<String>,
    /// `--packs-source=<URL>`, see [`packs::SOURCE`].
    packs_source: Option<String>,
    /// `--safe-mode`: this start ignores the user stylesheet (D118).
    safe_mode: bool,
}

fn parse_args(args: impl Iterator<Item = String>) -> Result<Args> {
    let mut profile = None;
    let mut urls = Vec::new();
    let mut packs_source = None;
    let mut safe_mode = false;
    let mut switches = true;
    for arg in args {
        // After `--` every argument is a URL or a path, whatever it starts with: what Windows
        // passes for a link or a file (D166) never reads as a switch.
        if !switches {
            urls.push(arg);
        } else if arg == "--" {
            switches = false;
        } else if let Some(dir) = arg.strip_prefix("--profile=") {
            profile = Some(std::path::absolute(dir).context("--profile")?);
        } else if let Some(url) = arg.strip_prefix("--packs-source=") {
            packs_source = Some(url.to_owned());
        } else if arg == "--safe-mode" {
            safe_mode = true;
        } else if !arg.starts_with('-') {
            urls.push(arg);
        }
    }
    let profile = match profile {
        Some(profile) => profile,
        // ARCHITECTURE §10. ponytail: Windows only until M11.
        None => match std::env::var_os("LOCALAPPDATA") {
            Some(dir) => PathBuf::from(dir).join("Renegade").join("profile"),
            None => bail!("LOCALAPPDATA is not set; pass --profile=DIR"),
        },
    };
    Ok(Args {
        profile,
        urls,
        packs_source,
        safe_mode,
    })
}

/// A command-line argument as the URL of a tab to open, or `None` to ignore it. It comes from
/// outside (another program's link, a file opened from Explorer, D166): only `http`, `https` and
/// `file` URLs, and paths of files, absolute or relative to `cwd`, which become `file` URLs.
/// Never `javascript:`, `data:` or Renegade's own pages.
pub(crate) fn outside_url(arg: &str, cwd: &std::path::Path) -> Option<String> {
    let arg = arg.trim();
    // A path first: `C:\a.html` would parse as a URL with the scheme `c`.
    let path = cwd.join(arg);
    if path.is_absolute() && path.is_file() {
        return url::Url::from_file_path(path).ok().map(String::from);
    }
    let url = url::Url::parse(arg).ok()?;
    matches!(url.scheme(), "http" | "https" | "file").then(|| url.into())
}

/// The entry point CEF's bootstrap executable (`renegade.exe` in the sandboxed form) calls in
/// every process, with the sandbox's state. Only the sandboxed DLL is built with it.
#[cfg(feature = "sandbox")]
#[unsafe(no_mangle)]
pub extern "C" fn RunWinMain(
    _instance: *mut c_void,
    _command_line: *mut u16,
    _show: i32,
    sandbox_info: *mut c_void,
    _version_info: *mut c_void,
) -> i32 {
    match main(sandbox_info) {
        Ok(()) => 0,
        Err(e) => {
            log::error!("{e:#}");
            1
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> impl Iterator<Item = String> {
        list.iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>()
            .into_iter()
    }

    /// What a tab carries for a persona whose identity key is all sevens.
    fn carried() -> String {
        format!(
            r#"{{"key":"{}","place":"Mordor","latitude":-39.2,"longitude":175.6}}"#,
            "07".repeat(32)
        )
    }

    #[test]
    fn every_frame_of_a_web_page_gets_the_identity_script_of_its_top_level_site() {
        let key = carried();
        let script = |page: &str, frame: &str| page_script("", "", &key, page, frame);
        let (code, ran) = script("https://www.a.example/", "https://ads.example/f").unwrap();
        assert!(code.starts_with("(// Identity layer 2") && code.contains("Mordor"));
        assert_eq!(ran, "");
        // The same values in every frame of the page, `about:blank` and `data:` ones too, and in
        // a cross-site frame's own process, which knows only the top page's origin.
        for frame in [
            "about:blank",
            "about:srcdoc",
            "data:text/html,x",
            "https://a.example/",
        ] {
            assert_eq!(script("https://www.a.example/", frame).unwrap().0, code);
        }
        assert_eq!(
            script("https://a.example", "https://ads.example/f")
                .unwrap()
                .0,
            code
        );
        assert_ne!(
            script("https://b.example/", "https://ads.example/f")
                .unwrap()
                .0,
            code
        );
        assert_eq!(script("renegade://newtab/", "renegade://newtab/"), None);
        // Truth mode on the site, for this persona: no identity script in any of its frames.
        let told = told(&key, "https://a.example/").unwrap();
        let state = identity::page_state("", &[told.truth_tag()]);
        let truthful = |frame: &str| page_script("", &state, &key, "https://www.a.example/", frame);
        assert_eq!(truthful("https://ads.example/f"), None);
        assert_eq!(truthful("about:blank"), None);
        assert!(page_script("", &state, &key, "https://b.example/", "about:blank").is_some());
        assert_eq!(
            page_script("", "", "", "https://a.example/", "https://a.example/"),
            None
        );
    }

    #[test]
    fn a_shared_worker_gets_the_identity_script_with_its_pages_values() {
        let request = |identity: &str, page: &str| renegade_engine::Request {
            kind: renegade_engine::ResourceKind::SharedWorker,
            url: "https://a.example/shared.js".into(),
            page: page.into(),
            identity: identity.into(),
            ..Default::default()
        };
        let body = b"'use strict'; onconnect = () => {};";
        let out = shared_worker(&request(&carried(), "https://a.example/"), body).unwrap();
        let out = String::from_utf8(out).unwrap();
        assert!(
            out.starts_with("'use strict';\n(// Identity layer 2"),
            "{}",
            &out[..60]
        );
        assert!(out.ends_with("onconnect = () => {};"));
        assert_eq!(
            shared_worker(&request("", "https://a.example/"), body),
            None
        );
        assert_eq!(shared_worker(&request(&carried(), ""), body), None);
    }

    #[test]
    fn a_persona_tells_each_site_one_core_count_and_nothing_to_other_pages() {
        let key = carried();
        let told = overrides(&key, "https://news.a.example/today");
        assert_eq!(
            told,
            overrides(&key, "https://www.a.example/"),
            "one site, one answer"
        );
        let real = std::thread::available_parallelism().map_or(1, |n| n.get() as u32);
        assert!(told.cores.is_some_and(|cores| cores >= real));
        assert!(told.script.contains("Mordor"), "the workers' script");
        assert_eq!(
            told.location,
            Some((-39.2, 175.6)),
            "the place's stand-in, for every site"
        );
        assert_eq!(overrides(&key, "renegade://newtab/"), Default::default());
        assert_eq!(overrides("", "https://a.example/"), Default::default());
        // Many sites: both answers the machine allows come up.
        let seen: std::collections::HashSet<_> = (0..40)
            .map(|i| overrides(&key, &format!("https://site{i}.example/")).cores)
            .collect();
        assert!(seen.len() >= 2 || real > 32, "{seen:?}");
    }

    #[test]
    fn urls_profile_and_passed_through_switches() {
        let parsed = parse_args(args(&[
            "--profile=p",
            "--enable-logging",
            "--packs-source=http://127.0.0.1:8000/",
            "--safe-mode",
            "https://a.test/",
        ]))
        .unwrap();
        assert!(parsed.profile.is_absolute() && parsed.profile.ends_with("p"));
        assert_eq!(parsed.urls, ["https://a.test/"]);
        assert_eq!(
            parsed.packs_source.as_deref(),
            Some("http://127.0.0.1:8000/")
        );
        assert!(parsed.safe_mode);
        let parsed = parse_args(args(&["--profile=p"])).unwrap();
        assert!(parsed.urls.is_empty() && parsed.packs_source.is_none() && !parsed.safe_mode);
    }

    #[test]
    fn after_a_double_dash_nothing_is_a_switch() {
        let parsed = parse_args(args(&["--profile=p", "--", "--profile=q", "--", "a"])).unwrap();
        assert!(parsed.profile.ends_with("p"));
        assert_eq!(parsed.urls, ["--profile=q", "--", "a"]);
    }

    #[test]
    fn outside_urls_are_web_and_file_only() {
        let dir = std::env::temp_dir().join(format!("renegade-outside-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a page.html");
        std::fs::write(&file, "<p>").unwrap();
        let url = |arg: &str| outside_url(arg, &dir);
        assert_eq!(url("https://a.test/x").as_deref(), Some("https://a.test/x"));
        assert_eq!(url(" http://a.test ").as_deref(), Some("http://a.test/"));
        assert_eq!(
            url("file:///C:/a.html").as_deref(),
            Some("file:///C:/a.html")
        );
        for refused in [
            "javascript:alert(1)",
            "JavaScript:alert(1)",
            "data:text/html,<p>",
            "renegade://settings/",
            "chrome://settings/",
            "devtools://devtools/",
            "a.test",
            "missing.html",
            "",
            "--profile=x",
        ] {
            assert_eq!(url(refused), None, "{refused}");
        }
        // A path, absolute or relative to the folder it was opened from, is a file URL.
        let absolute = url(file.to_str().unwrap()).unwrap();
        assert!(absolute.starts_with("file:///") && absolute.ends_with("/a%20page.html"));
        assert_eq!(url("a page.html"), Some(absolute));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
