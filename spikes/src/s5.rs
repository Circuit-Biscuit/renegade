//! S5: Chrome extensions under Renegade's own UI. Loads the fixture extension
//! `fixtures/ext-probe` (Manifest V3: service worker, content script, popup, options page,
//! storage, tabs, scripting, declarativeNetRequest) and watches what works in four windows:
//!
//!   alpha    persona alpha, Chrome style, no Chrome toolbar (Renegade's case)
//!   beta     persona beta, Chrome style, Chrome's own toolbar (to compare)
//!   alloy    persona alpha, Alloy style
//!   burner   in-memory context, Chrome style
//!
//! The extension reports to the local server (`[s5 report]` lines), the page prints
//! `SPIKE:s5` lines. Then: DevTools probes (targets, reading the badge, installing a second
//! extension while running), the popup opened in a view of our own, window screenshots, and
//! `chrome://extensions-internals` to list what is installed.
//!
//! `--crx=FILE` verifies a CRX3 file (signatures and id), unpacks it and loads it too.
//! `--except` adds `--disable-extensions-except` with the same folders (O14).
//! `--shots` saves a picture of each window to `target/shots/`.
//! `--adopt` closes the windows Chrome opens by itself and reopens their URL in our own.

use crate::{
    Pane, Spike, after, arg, cdp, cs, open_window, profile_dir,
    server::{self, Req, Resp},
    us, winshot,
};
use cef::*;
use serde_json::{Value, json};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

const PORT: u16 = 47815;
static EXTENSION_ID: Mutex<Option<String>> = Mutex::new(None);

thread_local! {
    static BROWSERS: RefCell<HashMap<String, Browser>> = RefCell::default();
    static READY: RefCell<Vec<(String, RequestContext)>> = const { RefCell::new(Vec::new()) };
}

fn fixture(name: &str) -> PathBuf {
    std::env::current_dir().unwrap().join("fixtures").join(name)
}

// ---------------------------------------------------------------------------------------------
// Start-up: which extensions to load.

pub fn command_line(command_line: &mut CommandLine) {
    let mut folders = vec![fixture("ext-probe")];
    if let Some(crx) = arg("crx") {
        match unpack_crx(Path::new(&crx)) {
            Ok(folder) => folders.push(folder),
            Err(error) => println!("[s5] CRX rejected: {error}"),
        }
    }
    let list = folders
        .iter()
        .map(|f| f.to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join(",");
    command_line.append_switch_with_value(Some(&cs("load-extension")), Some(&cs(&list)));
    if arg("except").is_some() {
        command_line
            .append_switch_with_value(Some(&cs("disable-extensions-except")), Some(&cs(&list)));
    }
    // Needed for the DevTools Extensions domain (installing while running).
    command_line.append_switch(Some(&cs("enable-unsafe-extension-debugging")));
    println!(
        "[s5] --load-extension with {} folder(s), except={}",
        folders.len(),
        arg("except").is_some()
    );
}

// ---------------------------------------------------------------------------------------------
// Windows.

wrap_request_context_handler! {
    struct ContextReady {
        tag: String,
        expected: usize,
    }

    impl RequestContextHandler {
        fn on_request_context_initialized(&self, context: Option<&mut RequestContext>) {
            let Some(context) = context else { return };
            let all = READY.with(|ready| {
                let mut ready = ready.borrow_mut();
                ready.push((self.tag.clone(), context.clone()));
                (ready.len() == self.expected).then(|| std::mem::take(&mut *ready))
            });
            if let Some(all) = all {
                open_windows(all.into_iter().collect());
            }
        }
    }
}

pub fn start() {
    server::serve(PORT, serve);
    let root = profile_dir("s5");
    let personas = [
        ("alpha", Some(root.join("alpha"))),
        ("beta", Some(root.join("beta"))),
        ("burner", None),
    ];
    for (tag, dir) in personas {
        let settings = RequestContextSettings {
            cache_path: dir.map(|d| cs(&d.to_string_lossy())).unwrap_or_default(),
            ..Default::default()
        };
        let mut handler = ContextReady::new(tag.to_owned(), 3);
        request_context_create_context(Some(&settings), Some(&mut handler));
    }
}

fn open_windows(contexts: HashMap<String, RequestContext>) {
    let adtest = if arg("crx").is_some() { "&adtest" } else { "" };
    let url = |tag: &str| format!("http://127.0.0.1:{PORT}/s5.html?as={tag}{adtest}");
    let pane =
        |tag: &str, persona: &str, style: RuntimeStyle, toolbar: ChromeToolbarType, extra: &str| {
            let mut pane = Pane::new(tag, &(url(tag) + extra));
            pane.context = contexts.get(persona).cloned();
            pane.style = style;
            pane.toolbar = toolbar;
            pane
        };
    let none = ChromeToolbarType::NONE;
    for pane in [
        pane("alpha", "alpha", RuntimeStyle::CHROME, none, "&actions"),
        pane(
            "beta",
            "beta",
            RuntimeStyle::CHROME,
            ChromeToolbarType::NORMAL,
            "",
        ),
        pane(
            "alloy",
            "alpha",
            RuntimeStyle::ALLOY,
            ChromeToolbarType::default(),
            "",
        ),
        pane("burner", "burner", RuntimeStyle::CHROME, none, ""),
    ] {
        let title = format!("S5 {}", pane.tag);
        open_window(&title, Spike::S5, vec![pane]);
    }
}

pub fn on_created(browser: &Browser, tag: &str) {
    BROWSERS.with(|b| b.borrow_mut().insert(tag.to_owned(), browser.clone()));
    if tag == "alpha" {
        cdp::attach(browser);
    }
    if tag == "chrome-ui" && arg("adopt").is_some() {
        // Take over a browser Chrome opened in a window of its own: note its URL and
        // persona, close it, and open the same URL in a view of ours.
        let browser = browser.clone();
        after(1500, move || {
            let url = browser
                .main_frame()
                .map(|f| us(&f.url()))
                .unwrap_or_default();
            let Some(host) = browser.host() else { return };
            let mut pane = Pane::new("adopted", &url);
            pane.context = host.request_context();
            host.close_browser(1);
            println!("[s5] adopted {url} from a Chrome window into a view of ours");
            open_window("S5 adopted", Spike::S5, vec![pane]);
        });
    }
}

pub fn on_load_end(browser: &Browser, tag: &str, url: &str) {
    if tag == "alpha" && url.contains("/s5.html") {
        after(4000, devtools_probes);
        after(9000, open_popup);
        after(13000, screenshots);
        let browser = browser.clone();
        after(16000, move || {
            if let Some(frame) = browser.main_frame() {
                frame.load_url(Some(&cs("chrome://extensions-internals")));
            }
        });
    }
    if url.starts_with("chrome://extensions-internals") {
        let browser = browser.clone();
        after(1500, move || {
            cdp::eval(&browser, "document.body.innerText", print_internals)
        });
    }
}

fn browser(tag: &str) -> Option<Browser> {
    BROWSERS.with(|b| b.borrow().get(tag).cloned())
}

// ---------------------------------------------------------------------------------------------
// What the extension machinery looks like from the outside.

fn devtools_probes() {
    let Some(alpha) = browser("alpha") else {
        return;
    };
    let id = EXTENSION_ID.lock().unwrap().clone().unwrap_or_default();

    // 0. Open the extension's real popup, anchored to Chrome's toolbar in the beta window,
    //    by calling chrome.action.openPopup inside each extension service worker.
    let open_popup_js = "(async () => { const w = await chrome.windows.getAll({ populate: true }); \
        const t = w.flatMap(x => x.tabs).find(t => t.url.includes('as=beta')); \
        if (!t) return 'not this profile'; \
        try { await chrome.windows.update(t.windowId, { focused: true }); \
              await chrome.action.openPopup({ windowId: t.windowId }); return 'openPopup resolved for window ' + t.windowId; } \
        catch (e) { return 'openPopup: ' + e.message; } })()";

    // 1. Which targets can a page's DevTools session see?
    let target_browser = alpha.clone();
    cdp::send(&alpha, None, "Target.getTargets", json!({}), move |reply| {
        let targets = reply["result"]["targetInfos"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        println!(
            "[s5] Target.getTargets from the page session: {} targets {}",
            targets.len(),
            reply
                .get("error")
                .map(|e| e.to_string())
                .unwrap_or_default()
        );
        for t in &targets {
            println!(
                "[s5]   {} {:.90}",
                t["type"].as_str().unwrap_or("?"),
                t["url"].as_str().unwrap_or("")
            );
        }
        for worker in targets.iter().filter(|t| {
            t["type"] == "service_worker" && t["url"].as_str().is_some_and(|u| u.contains(&id))
        }) {
            let browser = target_browser.clone();
            let params = json!({ "targetId": worker["targetId"], "flatten": true });
            cdp::send(
                &target_browser,
                None,
                "Target.attachToTarget",
                params,
                move |reply| {
                    let Some(session) = reply["result"]["sessionId"].as_str().map(str::to_owned)
                    else {
                        return;
                    };
                    let params = json!({ "expression": open_popup_js, "awaitPromise": true, "returnByValue": true, "userGesture": true });
                    cdp::send(
                        &browser,
                        Some(&session),
                        "Runtime.evaluate",
                        params,
                        |reply| {
                            println!(
                                "[s5] chrome.action.openPopup from a service worker: {}",
                                reply["result"]["result"]["value"]
                            );
                        },
                    );
                },
            );
        }
        // 2. Read the toolbar badge from inside the extension's service worker.
        let worker = targets.iter().find(|t| {
            t["type"] == "service_worker" && t["url"].as_str().is_some_and(|u| u.contains(&id))
        });
        if let Some(worker) = worker {
            let browser = target_browser.clone();
            let params = json!({ "targetId": worker["targetId"], "flatten": true });
            cdp::send(
                &target_browser,
                None,
                "Target.attachToTarget",
                params,
                move |reply| {
                    let Some(session) = reply["result"]["sessionId"].as_str().map(str::to_owned)
                    else {
                        println!("[s5] attach to the extension service worker: {reply}");
                        return;
                    };
                    let expression = "Promise.all([chrome.action.getBadgeText({}), chrome.action.getPopup({}), chrome.action.getTitle({})])";
                    let params = json!({ "expression": expression, "awaitPromise": true, "returnByValue": true });
                    cdp::send(
                        &browser,
                        Some(&session),
                        "Runtime.evaluate",
                        params,
                        |reply| {
                            println!(
                                "[s5] badge, popup, title read inside the service worker: {}",
                                reply["result"]["result"]["value"]
                            );
                        },
                    );
                },
            );
        } else {
            println!("[s5] the extension's service worker is not among the page session's targets");
        }
    });

    // 3. Install a second extension while running: on the page session, then on the browser target.
    let second = fixture("ext-second").to_string_lossy().into_owned();
    let path = json!({ "path": second });
    cdp::send(
        &alpha,
        None,
        "Extensions.loadUnpacked",
        path.clone(),
        |reply| {
            println!(
                "[s5] Extensions.loadUnpacked on the page session: {}",
                reply.get("error").unwrap_or(&reply["result"])
            );
        },
    );
    let target_browser = alpha.clone();
    cdp::send(
        &alpha,
        None,
        "Target.attachToBrowserTarget",
        json!({}),
        move |reply| {
            let Some(session) = reply["result"]["sessionId"].as_str().map(str::to_owned) else {
                println!(
                    "[s5] Target.attachToBrowserTarget: {}",
                    reply.get("error").unwrap_or(&reply)
                );
                return;
            };
            println!("[s5] Target.attachToBrowserTarget: got a browser session");
            cdp::send(
                &target_browser,
                Some(&session),
                "Extensions.loadUnpacked",
                path,
                |reply| {
                    println!(
                        "[s5] Extensions.loadUnpacked on the browser session: {}",
                        reply.get("error").unwrap_or(&reply["result"])
                    );
                },
            );
        },
    );
}

/// Open the extension's popup page in a view of our own (as Renegade's overlay would).
fn open_popup() {
    let Some(id) = EXTENSION_ID.lock().unwrap().clone() else {
        println!("[s5] no extension id reported: cannot open the popup");
        return;
    };
    let context = browser("alpha")
        .and_then(|b| b.host())
        .and_then(|h| h.request_context());
    for style in [RuntimeStyle::ALLOY, RuntimeStyle::CHROME] {
        let tag = if style == RuntimeStyle::ALLOY {
            "popup-alloy"
        } else {
            "popup-chrome"
        };
        let mut pane = Pane::new(tag, &format!("chrome-extension://{id}/popup.html"));
        pane.context = context.clone();
        pane.style = style;
        open_window(&format!("S5 {tag}"), Spike::S5, vec![pane]);
    }
}

/// Picture of every window the spike has (see `winshot`), taken on a thread of its own.
fn screenshots() {
    if arg("shots").is_none() {
        return;
    }
    let mut targets: Vec<(String, winshot::Hwnd)> = crate::windows()
        .iter()
        .map(|w| (us(&w.title()), winshot::hwnd_of_window(w)))
        .collect();
    for (i, browser) in crate::chrome_ui_browsers().iter().enumerate() {
        if let Some(hwnd) = winshot::hwnd_of_browser(browser) {
            targets.push((format!("S5 chrome-ui {i}"), hwnd));
        }
    }
    std::thread::spawn(move || {
        for (title, hwnd) in targets {
            let name = title.replace([' ', ':'], "-");
            let path = std::env::current_dir()
                .unwrap()
                .join(format!("target/shots/{name}.png"));
            println!(
                "[s5] window picture {name}.png {:?}",
                winshot::save(hwnd, &path)
            );
        }
    });
}

fn print_internals(text: Value) {
    let Some(list) = text
        .as_str()
        .and_then(|t| serde_json::from_str::<Value>(t).ok())
    else {
        println!(
            "[s5] chrome://extensions-internals: not JSON: {:.200}",
            text
        );
        return;
    };
    let items = list.as_array().cloned().unwrap_or_default();
    println!(
        "[s5] chrome://extensions-internals (persona alpha): {} extensions",
        items.len()
    );
    for e in items {
        println!(
            "[s5]   {} {:<32} location={} state={} disable_reasons={} manifest_v={}",
            e["id"].as_str().unwrap_or("?"),
            e["name"].as_str().unwrap_or("?"),
            e["location"].as_str().unwrap_or("?"),
            e["state"].as_str().unwrap_or("?"),
            e["disable_reasons"],
            e["manifest_version"],
        );
    }
}

/// After shutdown: which extensions were written into each persona's directory?
pub fn report_after_shutdown() {
    let root = profile_dir("s5");
    for persona in ["alpha", "beta", "Default"] {
        let dir = root.join(persona).join("Extensions");
        let ids: Vec<String> = std::fs::read_dir(&dir)
            .map(|d| {
                d.flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        println!("[s5] {persona}/Extensions on disk: {ids:?}");
    }
}

// ---------------------------------------------------------------------------------------------
// The fake web and the report endpoint.

fn serve(req: &Req) -> Resp {
    match req.path.as_str() {
        "/s5.html" => Resp::html(include_str!("pages/s5.html")).header("Cache-Control", "no-store"),
        "/report" => {
            let body: Value = serde_json::from_slice(&req.body).unwrap_or(Value::Null);
            let from = body["from"].as_str().unwrap_or("?");
            if from == "sw" {
                if let Some(id) = body["extensionId"].as_str() {
                    EXTENSION_ID
                        .lock()
                        .unwrap()
                        .get_or_insert_with(|| id.to_owned());
                }
            }
            let what = body["what"].as_str().unwrap_or("");
            println!(
                "[s5 report] {from} {what} {:.1500}",
                body["data"].to_string()
            );
            Resp::new("text/plain", "ok")
        }
        "/created-by-extension.html" => {
            Resp::html("<title>tab created by the extension</title><p>chrome.tabs.create worked")
        }
        "/allowed" | "/blocked-by-dnr" | "/blocked-by-dynamic-rule" => {
            Resp::new("text/plain", "reached the server")
        }
        _ => {
            let mut resp = Resp::new("text/plain", "not found");
            resp.status = 404;
            resp
        }
    }
}

// ---------------------------------------------------------------------------------------------
// CRX3: verify, unpack, keep the store id. Format: "Cr24", version 3, header length, a
// CrxFileHeader protobuf, then the zip archive.

fn unpack_crx(path: &Path) -> Result<PathBuf, String> {
    let data = std::fs::read(path).map_err(|e| e.to_string())?;
    if data.len() < 12
        || &data[..4] != b"Cr24"
        || u32::from_le_bytes(data[4..8].try_into().unwrap()) != 3
    {
        return Err("not a CRX3 file".into());
    }
    let header_len = u32::from_le_bytes(data[8..12].try_into().unwrap()) as usize;
    let header = data.get(12..12 + header_len).ok_or("truncated header")?;
    let archive = &data[12 + header_len..];

    let mut rsa_proofs = Vec::new();
    let mut ecdsa_proofs = Vec::new();
    let mut signed_data = &[][..];
    for (field, value) in protobuf_fields(header)? {
        match field {
            2 => rsa_proofs.push(proof(value)?),
            3 => ecdsa_proofs.push(proof(value)?),
            10000 => signed_data = value,
            _ => {}
        }
    }
    let crx_id = protobuf_fields(signed_data)?
        .into_iter()
        .find(|(f, _)| *f == 1)
        .map(|(_, v)| v)
        .ok_or("no crx_id")?;
    let id: String = crx_id
        .iter()
        .flat_map(|b| [b >> 4, b & 15])
        .map(|n| (b'a' + n) as char)
        .collect();

    // What every proof signs.
    let mut message = b"CRX3 SignedData\x00".to_vec();
    message.extend((signed_data.len() as u32).to_le_bytes());
    message.extend(signed_data);
    message.extend(archive);

    let mut developer_key = None;
    for (algorithm, proofs) in [("rsa", &rsa_proofs), ("ecdsa", &ecdsa_proofs)] {
        for (key, signature) in proofs.iter() {
            let raw_key = spki_key_bits(key)?;
            let ok = if algorithm == "rsa" {
                ring::signature::UnparsedPublicKey::new(
                    &ring::signature::RSA_PKCS1_2048_8192_SHA256,
                    raw_key,
                )
                .verify(&message, signature)
            } else {
                ring::signature::UnparsedPublicKey::new(
                    &ring::signature::ECDSA_P256_SHA256_ASN1,
                    raw_key,
                )
                .verify(&message, signature)
            }
            .is_ok();
            let key_hash = ring::digest::digest(&ring::digest::SHA256, key);
            let is_developer = key_hash.as_ref()[..16] == *crx_id;
            println!(
                "[s5] CRX proof {algorithm}: signature valid={ok}, developer key={is_developer}, key sha256 prefix={:02x?}",
                &key_hash.as_ref()[..4]
            );
            if !ok {
                return Err(format!("bad {algorithm} signature"));
            }
            if is_developer {
                developer_key = Some(key.clone());
            }
        }
    }
    let developer_key = developer_key.ok_or("no proof from the key that matches the id")?;
    println!(
        "[s5] CRX id {id}: archive {} bytes, {} RSA and {} ECDSA proofs, all valid",
        archive.len(),
        rsa_proofs.len(),
        ecdsa_proofs.len()
    );

    // Unpack with the system's tar (bsdtar on Windows reads zip), then pin the id with "key".
    let folder = profile_dir("s5-crx").join(&id);
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).map_err(|e| e.to_string())?;
    let zip = folder.with_extension("zip");
    std::fs::write(&zip, archive).map_err(|e| e.to_string())?;
    let status = std::process::Command::new("tar")
        .arg("-xf")
        .arg(&zip)
        .arg("-C")
        .arg(&folder)
        .status()
        .map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&zip);
    if !status.success() {
        return Err("unzip failed".into());
    }
    let manifest_path = folder.join("manifest.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).map_err(|e| e.to_string())?)
            .map_err(|e| e.to_string())?;
    manifest["key"] = json!(base64(&developer_key));
    std::fs::write(&manifest_path, manifest.to_string()).map_err(|e| e.to_string())?;
    println!(
        "[s5] CRX unpacked: {} {} (manifest v{})",
        manifest["name"], manifest["version"], manifest["manifest_version"]
    );
    Ok(folder)
}

fn proof(bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>), String> {
    let fields = protobuf_fields(bytes)?;
    let get = |n| {
        fields
            .iter()
            .find(|(f, _)| *f == n)
            .map(|(_, v)| v.to_vec())
            .ok_or("incomplete proof")
    };
    Ok((get(1)?, get(2)?))
}

/// Length-delimited fields of a protobuf message (the only kind CRX3 headers use).
fn protobuf_fields(mut buf: &[u8]) -> Result<Vec<(u64, &[u8])>, String> {
    fn varint(buf: &mut &[u8]) -> Result<u64, String> {
        let mut value = 0u64;
        for shift in (0..64).step_by(7) {
            let (&byte, rest) = buf.split_first().ok_or("truncated varint")?;
            *buf = rest;
            value |= ((byte & 0x7f) as u64) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
        }
        Err("varint too long".into())
    }
    let mut out = Vec::new();
    while !buf.is_empty() {
        let key = varint(&mut buf)?;
        if key & 7 != 2 {
            return Err(format!("unexpected wire type {}", key & 7));
        }
        let len = varint(&mut buf)? as usize;
        let value = buf.get(..len).ok_or("truncated field")?;
        out.push((key >> 3, value));
        buf = &buf[len..];
    }
    Ok(out)
}

/// The key bits inside a SubjectPublicKeyInfo: SEQUENCE { SEQUENCE alg, BIT STRING key }.
fn spki_key_bits(spki: &[u8]) -> Result<&[u8], String> {
    fn next(buf: &[u8]) -> Result<(u8, &[u8], &[u8]), String> {
        let (&tag, rest) = buf.split_first().ok_or("empty DER")?;
        let (&first, rest) = rest.split_first().ok_or("short DER")?;
        let (len, rest) = if first < 0x80 {
            (first as usize, rest)
        } else {
            let n = (first & 0x7f) as usize;
            let bytes = rest.get(..n).ok_or("short DER length")?;
            (
                bytes.iter().fold(0usize, |acc, &b| (acc << 8) | b as usize),
                &rest[n..],
            )
        };
        let content = rest.get(..len).ok_or("short DER content")?;
        Ok((tag, content, &rest[len..]))
    }
    let (_, spki, _) = next(spki)?;
    let (_, _algorithm, rest) = next(spki)?;
    let (tag, bits, _) = next(rest)?;
    if tag != 0x03 || bits.first() != Some(&0) {
        return Err("no key bit string".into());
    }
    Ok(&bits[1..])
}

fn base64(data: &[u8]) -> String {
    const TABLE: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in data.chunks(3) {
        let n = chunk
            .iter()
            .enumerate()
            .fold(0u32, |acc, (i, &b)| acc | (b as u32) << (16 - 8 * i));
        for i in 0..4 {
            out.push(if i <= chunk.len() {
                TABLE[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}
