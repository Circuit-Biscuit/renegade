//! The page translator in the browser (docs/specs/translate.md, D177): the offer under the top
//! bar when a tab's page is in a language that is not the user's, its answers, the page's text
//! sent to the translator batch by batch and the translations sent back to the page's agent.
//! Which language, whether to offer and what a translation may be is `crate::translate`; the
//! page's side is `translate.js`.

use super::State;
use crate::translate::{self as tr, CONFIG};
use renegade_ai::{Error, JobHandle, Output};
use renegade_engine::{Engine, ViewId};
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicU64, Ordering};

/// Where a tab's ledger keeps the translation (rule 7).
const LEDGER: &str = "translate";

/// What a tab's agent said for the translator.
pub(super) enum Heard {
    /// The page's `lang` attribute and a sample of its text.
    Lang { attribute: String, text: String },
    /// A batch of the page's text to translate (checked: `tr::batch`).
    Text(Value),
}

/// A message of the translator's, if it is one.
pub(super) fn hear(message: &str) -> Option<Heard> {
    let message: Value = serde_json::from_str(message).ok()?;
    match message["t"].as_str()? {
        "lang" => Some(Heard::Lang {
            attribute: message["lang"].as_str()?.chars().take(40).collect(),
            text: message["text"].as_str()?.chars().take(2000).collect(),
        }),
        "tr" => Some(Heard::Text(message)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Step {
    /// "Translate this page?"
    Offered,
    /// Translated, or being translated: the page's text goes to the translator as it comes.
    Translated,
    /// Back to the original after a translation.
    Original,
}

/// A tab's page that was offered, or translated.
pub(super) struct Page {
    /// The page's address: what the agent says is checked against it.
    url: String,
    site: String,
    from: String,
    to: String,
    step: Step,
    /// The offer's pane shows.
    open: bool,
    /// The batches with the translator: number, text and the job.
    jobs: Vec<(u32, Vec<String>, JobHandle)>,
    /// The batches with the on-device translator: the number the shell's worker answers to
    /// (0 while its files download), the batch's number and its text.
    device: Vec<(u64, u32, Vec<String>)>,
    /// Batches translated and sent.
    done: u32,
    sent: u32,
    error: Option<String>,
}

/// Who translates a tab's page.
#[derive(Clone, Copy, PartialEq, Eq)]
enum By {
    Ai,
    Device,
}

/// The numbers the shell's worker answers to, one a batch.
static NEXT: AtomicU64 = AtomicU64::new(1);

impl<E: Engine> State<E> {
    /// Who translates in tab `view`, if anyone can: the AI, when the user chose it and it may
    /// read pages, never in a burner's tab, nothing of which reaches a model; else this
    /// computer's translator, when it is on.
    fn by(&self, view: ViewId) -> Option<By> {
        let config = &self.translate.config;
        if config.ai && self.ai.may_translate() && !self.in_burner(view) {
            return Some(By::Ai);
        }
        (config.device && self.translate.device.is_some()).then_some(By::Device)
    }

    /// Who translates in tab `view`, for the user (rule 9).
    fn translator(&self, view: ViewId) -> Option<String> {
        Some(match self.by(view)? {
            By::Ai => self.ai.destination(),
            By::Device => "Renegade, on this computer".into(),
        })
    }

    /// Whether tab `view`'s translator knows `from` and `to`: the AI knows every language, this
    /// computer's those the pack has models for.
    fn can_translate(&self, view: ViewId, from: &str, to: &str) -> bool {
        match self.by(view) {
            Some(By::Ai) => true,
            Some(By::Device) => (self.translate.device.as_ref())
                .is_some_and(|(catalog, _)| catalog.route(from, to).is_some()),
            None => false,
        }
    }

    /// The agent's answer to a tab's page starting asks for the page's language when an offer
    /// could follow.
    pub(super) fn ask_lang(&self, view: ViewId, answer: String) -> String {
        let wanted = self.translate.config.offer || self.translating.contains_key(&view);
        if !wanted || self.translator(view).is_none() || self.is_check(view) {
            return answer;
        }
        match serde_json::from_str::<Value>(&answer) {
            Ok(mut start) => {
                start["lang"] = Value::Bool(true);
                start.to_string()
            }
            Err(_) => answer,
        }
    }

    /// What the agent of tab `view`'s top frame said, on page `page`.
    pub(super) fn translate_heard(&mut self, view: ViewId, page: &str, heard: Heard) {
        match heard {
            Heard::Lang { attribute, text } => self.lang_heard(view, page, &attribute, &text),
            Heard::Text(message) => self.text_heard(view, page, &message),
        }
    }

    /// The page's language: the offer, or the translation at once where this tab translated
    /// that language on its page before.
    fn lang_heard(&mut self, view: ViewId, page: &str, attribute: &str, text: &str) {
        let tab_url = self.tab_ref(view).map(|t| t.url.clone());
        let (Some(from), Some(site)) = (
            self.translate.detect(attribute, text),
            renegade_shield::site(page),
        ) else {
            return;
        };
        let to = self.translate.target();
        if tab_url.as_deref() != Some(page) || !self.can_translate(view, &from, &to) {
            return;
        }
        let again = self.translating.get(&view) == Some(&from) && from != to;
        if !again && !self.translate.wanted(&from, &site) {
            return;
        }
        self.translations.insert(
            view,
            Page {
                url: page.to_owned(),
                site,
                from,
                to,
                step: Step::Offered,
                open: !again,
                jobs: Vec::new(),
                device: Vec::new(),
                done: 0,
                sent: 0,
                error: None,
            },
        );
        if again {
            self.start_translating(view);
        }
        self.changed();
    }

    /// Translates tab `view`'s page: its agent starts sending the text, and the ledger says so.
    fn start_translating(&mut self, view: ViewId) {
        let Some(by) = self.translator(view) else {
            return;
        };
        // The first time a language is translated here its files download: the pane stays and
        // shows how far.
        let downloading = self.by(view) == Some(By::Device) && !self.device_ready(view);
        let names = self.translations.get_mut(&view).map(|page| {
            page.step = Step::Translated;
            page.open = downloading;
            page.error = None;
            (page.from.clone(), page.to.clone())
        });
        let Some((from, to)) = names else {
            return;
        };
        self.translating.insert(view, from.clone());
        let (from, to) = (self.translate.name(&from), self.translate.name(&to));
        self.note(
            view,
            LEDGER,
            format!("Translate: from {from} to {to}, by {by}"),
        );
        self.engine
            .tell_agent(view, &json!({ "tr": { "go": true } }).to_string());
    }

    /// A batch of the page's text: to the translator, while the page is translated.
    fn text_heard(&mut self, view: ViewId, url: &str, message: &Value) {
        let Some((n, texts)) = tr::batch(message) else {
            log::warn!("the translator's batch from a page broke its limits; ignored");
            return;
        };
        let names = (self.translations.get(&view))
            .filter(|p| p.url == url && p.step == Step::Translated && p.sent < tr::PAGE_BATCHES)
            .map(|p| (self.translate.name(&p.from), self.translate.name(&p.to)));
        let Some((from, to)) = names else {
            return;
        };
        let Some(by) = self.by(view) else {
            return;
        };
        if by == By::Device {
            if let Some(page) = self.translations.get_mut(&view) {
                page.sent += 1;
                page.device.push((0, n, texts));
            }
            self.device_send();
            self.changed();
            return;
        }
        let handle = self.ai.submit(tr::job(&from, &to, &texts), &self.engine);
        let Some(page) = self.translations.get_mut(&view) else {
            return;
        };
        page.sent += 1;
        match handle {
            Some(handle) => page.jobs.push((n, texts, handle)),
            None => page.error = Some("The AI is not set up.".into()),
        }
        self.changed();
    }

    /// The batches waiting for this computer's translator: their files downloaded where they
    /// are not here yet, else each sent to the worker of its tab's window's shell
    /// (`renegade.translator`, `ui/translate-worker.js`). ponytail: a worker a window, each with
    /// the models it was asked for; one shared worker if memory with many windows says so.
    fn device_send(&mut self) {
        let waiting: Vec<ViewId> = (self.translations.iter())
            .filter(|(_, p)| p.step == Step::Translated && p.device.iter().any(|b| b.0 == 0))
            .map(|(view, _)| *view)
            .collect();
        for view in waiting {
            let shell = self.window_of(view);
            let (Some((catalog, store)), Some(page)) = (
                self.translate.device.as_mut(),
                self.translations.get_mut(&view),
            ) else {
                continue;
            };
            let Some(route) = catalog.route(&page.from, &page.to) else {
                continue;
            };
            let files = catalog.files(&route);
            let missing: Vec<_> = files.iter().filter(|f| !store.ready(f)).collect();
            if !missing.is_empty() {
                for file in missing {
                    store.fetch(file, &self.engine);
                }
                continue;
            }
            let Some(shell) = shell else {
                continue;
            };
            let at = |f: &crate::bergamot::File| format!("translate/{}", f.stored());
            let models: serde_json::Map<String, Value> = (route.iter())
                .map(|pair| {
                    let files = pair
                        .files
                        .iter()
                        .map(|(kind, f)| (kind.clone(), json!(at(f))));
                    (
                        format!("{}-{}", pair.from, pair.to),
                        Value::Object(files.collect()),
                    )
                })
                .collect();
            let pairs: Vec<String> = route
                .iter()
                .map(|p| format!("{}-{}", p.from, p.to))
                .collect();
            for batch in page.device.iter_mut().filter(|b| b.0 == 0) {
                batch.0 = NEXT.fetch_add(1, Ordering::Relaxed);
                let message = json!({
                    "id": batch.0,
                    "glue": "translate/bergamot-translator.js",
                    "wasm": at(&catalog.wasm),
                    "models": models,
                    "pairs": pairs,
                    "texts": batch.2,
                });
                self.engine
                    .run_script(shell, &format!("renegade.translator({message})"));
            }
        }
    }

    /// The shell's worker answered (`translated`): batch `id`'s strings, checked, to its page's
    /// agent, or its error.
    pub(super) fn translated_rpc(&mut self, body: &Value) {
        let id = body["id"].as_u64().unwrap_or(0);
        let found = (self.translations.iter())
            .find_map(|(view, page)| Some((*view, page.device.iter().position(|b| b.0 == id)?)));
        let Some((view, i)) = found.filter(|_| id != 0) else {
            return;
        };
        let Some(page) = self.translations.get_mut(&view) else {
            return;
        };
        let (_, n, texts) = page.device.remove(i);
        let translated = body["texts"].as_array();
        match translated.and_then(|t| tr::checked(&texts, t)) {
            Some(translated) => {
                page.done += 1;
                let message = json!({ "tr": { "n": n, "texts": translated } });
                self.engine.tell_agent(view, &message.to_string());
            }
            None => {
                if let Some(error) = body["error"].as_str() {
                    log::warn!("the translator on this computer: {error}");
                }
                page.error = Some("Part of this page could not be translated.".into());
            }
        }
        self.changed();
    }

    /// Download progress of this computer's translator's files, if it is theirs.
    pub(super) fn translate_progress(&mut self, id: u64, received: u64) -> bool {
        let Some((_, store)) = self.translate.device.as_mut() else {
            return false;
        };
        let ours = store.progress(id, received);
        if ours {
            self.push_state();
        }
        ours
    }

    /// A download of this computer's translator's files ended, if it is theirs.
    pub(super) fn translate_fetched(&mut self, id: u64, result: &Result<u64, String>) -> bool {
        let waker = self.engine.waker();
        (self.translate.device.as_mut())
            .is_some_and(|(_, store)| store.fetched(id, result.clone(), waker))
    }

    /// The translator's answers: each batch's checked translations to its page's agent.
    pub(super) fn translate_woken(&mut self) {
        // This computer's translator's files, unpacked: the batches that waited for them go.
        let unpacked = (self.translate.device.as_mut()).map(|(_, store)| store.woken());
        if let Some(unpacked) = unpacked.filter(|u| !u.is_empty()) {
            if unpacked.iter().any(|(_, done)| done.is_err()) {
                for page in self.translations.values_mut() {
                    if page.device.iter().any(|b| b.0 == 0) {
                        page.device.retain(|b| b.0 != 0);
                        page.error = Some("The translator's files could not be downloaded.".into());
                    }
                }
            }
            self.device_send();
            self.changed();
        }
        let mut tell = Vec::new();
        let mut any = false;
        for (view, page) in &mut self.translations {
            let mut i = 0;
            while i < page.jobs.len() {
                let Some(answer) = page.jobs[i].2.try_answer() else {
                    i += 1;
                    continue;
                };
                let (n, texts, _) = page.jobs.remove(i);
                any = true;
                match answer {
                    Ok(Output::Chat(reply)) => match tr::check(&texts, &reply.text) {
                        Some(translated) => {
                            page.done += 1;
                            let message = json!({ "tr": { "n": n, "texts": translated } });
                            tell.push((*view, message.to_string()));
                        }
                        None => {
                            page.error = Some("Part of this page could not be translated.".into());
                        }
                    },
                    Err(Error::OverCap) => {
                        page.error = Some("This month's AI spending cap is reached.".into());
                    }
                    Ok(_) | Err(_) => {
                        page.error = Some("The AI could not translate part of this page.".into());
                    }
                }
            }
        }
        for (view, message) in tell {
            self.engine.tell_agent(view, &message);
        }
        if any {
            self.changed();
        }
    }

    /// The showing tab's offer or translation, for the shell.
    pub(super) fn translate_shell(&self) -> Option<Value> {
        let view = self.active_view()?;
        let page = self.translations.get(&view)?;
        Some(json!({
            "step": page.step,
            "open": page.open,
            "from": self.translate.name(&page.from),
            "to": self.translate.name(&page.to),
            "by": self.translator(view),
            "busy": !page.jobs.is_empty() || !page.device.is_empty(),
            "download": self.translate_download(page),
            "done": page.done,
            "sent": page.sent,
            "error": page.error,
        }))
    }

    /// Whether every file tab `view`'s page needs for this computer's translator is here.
    fn device_ready(&self, view: ViewId) -> bool {
        let (Some((catalog, store)), Some(page)) =
            (self.translate.device.as_ref(), self.translations.get(&view))
        else {
            return false;
        };
        let route = catalog.route(&page.from, &page.to).unwrap_or_default();
        catalog.files(&route).iter().all(|f| store.ready(f))
    }

    /// The files of `page`'s on-device translation still downloading, as `[received, total]`
    /// bytes, while a batch waits for them.
    fn translate_download(&self, page: &Page) -> Option<[u64; 2]> {
        let (catalog, store) = self.translate.device.as_ref()?;
        if !page.device.iter().any(|b| b.0 == 0) {
            return None;
        }
        let route = catalog.route(&page.from, &page.to)?;
        let files = catalog.files(&route);
        let missing = files.iter().filter(|f| !store.ready(f));
        let (got, total) = missing.fold((0, 0), |(got, total), f| {
            let received = store.received.get(&f.stored()).copied().unwrap_or(0);
            (got + received.min(f.size), total + f.size)
        });
        (total > 0).then_some([got, total])
    }

    /// The offer's answers and the top bar's button, for the showing tab: `translate`,
    /// `original`, `dismiss` (Not now), `open` (the button: the pane, or not), `neverLanguage`
    /// and `neverSite`. An error, if the choice cannot be made.
    pub(super) fn translate_rpc(&mut self, body: &Value) -> Option<&'static str> {
        let view = self.active_view()?;
        let Some(page) = self.translations.get_mut(&view) else {
            return Some("nothing to translate here");
        };
        match body["choice"].as_str() {
            Some("translate") => self.start_translating(view),
            Some("original") => {
                page.step = Step::Original;
                page.open = false;
                page.jobs.clear();
                page.device.clear();
                page.error = None;
                self.translating.remove(&view);
                if let Some(tab) = self.tab_mut(view) {
                    tab.hidden.remove(LEDGER);
                }
                self.engine
                    .tell_agent(view, &json!({ "tr": { "undo": true } }).to_string());
            }
            Some("dismiss") => page.open = false,
            Some("open") => page.open = !page.open,
            Some(never @ ("neverLanguage" | "neverSite")) => {
                let config = &mut self.translate.config;
                if never == "neverLanguage" {
                    config.never_languages.insert(page.from.clone());
                } else {
                    config.never_sites.insert(page.site.clone());
                }
                if page.step == Step::Offered {
                    self.translations.remove(&view);
                } else {
                    page.open = false;
                }
                self.store.set(CONFIG, &self.translate.stored());
            }
            _ => return Some("no such choice"),
        }
        self.changed();
        None
    }

    /// Settings › Languages: what it shows.
    pub(super) fn translate_settings(&self) -> Value {
        let mut settings = self.translate.json();
        settings["ai"] = json!({
            "may": self.ai.may_translate(),
            "to": self.ai.destination(),
        });
        settings["downloaded"] = json!(self.translate.device.as_ref().map(|(_, s)| s.size()));
        settings
    }

    /// Settings › Languages changed (`setTranslate`).
    pub(super) fn translate_settings_rpc(&mut self, command: &str, body: &Value) -> Option<Value> {
        if command == "deleteTranslateModels" {
            if let Some((_, store)) = &self.translate.device {
                store.delete();
            }
            return Some(json!({ "ok": true, "translate": self.translate_settings() }));
        }
        if command != "setTranslate" {
            return None;
        }
        Some(match self.translate.set(body) {
            Ok(()) => {
                self.store.set(CONFIG, &self.translate.stored());
                json!({ "ok": true, "translate": self.translate_settings() })
            }
            Err(error) => json!({ "error": error }),
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::browser::Browser;
    use crate::browser::tests::{rpc_json as rpc, started};
    use renegade_engine::{
        Call, EngineDelegate, EngineEvent, FakeEngine, Frame, PageRequest, ViewId,
    };
    use serde_json::{Value, json};
    use std::path::PathBuf;

    const PAGE: &str = "https://zeitung.example/artikel";
    const GERMAN: &str = "Die Bundesregierung hat am Mittwoch beschlossen, die Förderung für \
                          Wärmepumpen im kommenden Jahr deutlich zu erhöhen.";

    /// A browser whose AI is a local model that puts "EN " before each string (and answers
    /// "Böse" with markup), set to translate with it; its showing tab on a German page.
    fn translating() -> (FakeEngine, Browser<FakeEngine>, ViewId) {
        let base = crate::ai::tests::serve(|asked| {
            let user = asked["messages"][1]["content"].as_str().unwrap();
            let list = &user[user.find('[').unwrap()..=user.rfind(']').unwrap()];
            let texts: Vec<String> = serde_json::from_str(list).unwrap();
            let out: Vec<String> = (texts.iter())
                .map(|t| match t.as_str() {
                    "Böse" => "<img src=x onerror=alert(1)>".to_owned(),
                    t => format!("EN {}", t.trim()),
                })
                .collect();
            let content = json!({ "t": out }).to_string();
            json!({ "choices": [{ "message": { "content": content } }] })
        });
        let config = json!({ "mode": "local", "base": base, "roles": { "think": "m" } });
        let keystore = Box::new(renegade_vault::MemoryKeystore::default());
        let ai = crate::ai::Ai::new(
            &config.to_string(),
            Default::default(),
            PathBuf::new(),
            keystore,
        );
        let (fake, browser) = started();
        let view = {
            let mut state = browser.lock();
            state.ai = ai;
            state.translate.config.ai = true;
            state.active_view().unwrap()
        };
        browser.event(EngineEvent::AddressChanged {
            view,
            url: PAGE.into(),
        });
        (fake, browser, view)
    }

    fn main() -> Frame {
        Frame {
            id: "main".into(),
            url: PAGE.into(),
            main: true,
            page: PAGE.into(),
        }
    }

    fn say(browser: &Browser<FakeEngine>, view: ViewId, message: Value) -> Option<String> {
        browser.on_agent_message(view, &main(), &message.to_string())
    }

    fn told(fake: &FakeEngine) -> Vec<Value> {
        (fake.take_calls().into_iter())
            .filter_map(|c| match c {
                Call::TellAgent(_, m) => Some(serde_json::from_str(&m).unwrap()),
                _ => None,
            })
            .collect()
    }

    fn shown(browser: &Browser<FakeEngine>) -> Value {
        rpc(browser, "ready", json!({}))["translate"].clone()
    }

    fn ledger(browser: &Browser<FakeEngine>) -> String {
        let panel = crate::browser::tests::rpc(browser, "shieldPanel", json!({}));
        serde_json::from_slice::<Value>(&panel.body).unwrap()["hidden"].to_string()
    }

    /// Wakes the browser until the AI's answers are told, or a few seconds pass.
    fn answers(fake: &FakeEngine, browser: &Browser<FakeEngine>, count: usize) -> Vec<Value> {
        let mut got = Vec::new();
        for _ in 0..500 {
            browser.event(EngineEvent::Woken);
            got.extend(told(fake));
            if got.len() >= count {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        got
    }

    #[test]
    fn a_page_in_another_language_is_offered_translated_and_shown_original_again() {
        let (fake, browser, view) = translating();
        // The agent is asked for the page's language.
        let start = say(&browser, view, json!({ "t": "start" })).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&start).unwrap()["lang"], true);
        // German text under an English `lang`: the text wins.
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "en", "text": GERMAN }),
        );
        let offer = shown(&browser);
        assert_eq!(offer["step"], "offered");
        assert_eq!(offer["open"], true);
        assert_eq!(offer["from"], "German");
        assert_eq!(offer["to"], "English");
        assert_eq!(offer["by"], "the AI on this computer");
        // Translate: the agent starts, the ledger says so.
        fake.take_calls();
        rpc(&browser, "translate", json!({ "choice": "translate" }));
        assert_eq!(told(&fake), [json!({ "tr": { "go": true } })]);
        assert!(ledger(&browser).contains("Translate: from German to English"));
        // A batch: its checked translation back to the agent, as text; markup refused.
        say(
            &browser,
            view,
            json!({ "t": "tr", "n": 0, "texts": [" Hallo ", "Böse"] }),
        );
        let got = answers(&fake, &browser, 1);
        assert_eq!(
            got,
            [json!({ "tr": { "n": 0, "texts": [" EN Hallo ", null] } })]
        );
        let state = shown(&browser);
        assert_eq!(state["step"], "translated");
        assert_eq!(state["done"], 1);
        // A batch past the limits goes nowhere.
        let many = vec!["a"; crate::translate::BATCH_STRINGS + 1];
        say(&browser, view, json!({ "t": "tr", "n": 1, "texts": many }));
        assert_eq!(shown(&browser)["sent"], 1);
        // Show original: the agent undoes, the ledger forgets.
        rpc(&browser, "translate", json!({ "choice": "original" }));
        assert_eq!(told(&fake), [json!({ "tr": { "undo": true } })]);
        assert!(!ledger(&browser).contains("Translate"));
        // Text sent after that is not translated.
        say(
            &browser,
            view,
            json!({ "t": "tr", "n": 2, "texts": ["Hallo"] }),
        );
        assert_eq!(shown(&browser)["sent"], 1);
    }

    #[test]
    fn the_next_page_in_the_language_translated_is_translated_at_once() {
        let (fake, browser, view) = translating();
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "de", "text": "" }),
        );
        rpc(&browser, "translate", json!({ "choice": "translate" }));
        // A new page in the tab: no offer left over; German again goes straight in.
        browser.event(EngineEvent::PageStarted { view });
        assert_eq!(shown(&browser), Value::Null);
        fake.take_calls();
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "de", "text": "" }),
        );
        assert_eq!(told(&fake), [json!({ "tr": { "go": true } })]);
        assert_eq!(shown(&browser)["open"], false);
    }

    #[test]
    fn never_for_a_language_or_a_site_is_kept_and_no_translator_no_offer() {
        let (_fake, browser, view) = translating();
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "de", "text": "" }),
        );
        rpc(&browser, "translate", json!({ "choice": "neverLanguage" }));
        assert_eq!(shown(&browser), Value::Null);
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "de", "text": "" }),
        );
        assert_eq!(shown(&browser), Value::Null);
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "fr", "text": "" }),
        );
        rpc(&browser, "translate", json!({ "choice": "neverSite" }));
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "fr", "text": "" }),
        );
        assert_eq!(shown(&browser), Value::Null);
        let settings =
            browser.lock().settings_rpc("get", &json!({}))["translate"]["config"].clone();
        assert_eq!(settings["neverLanguages"], json!(["de"]));
        assert_eq!(settings["neverSites"], json!(["zeitung.example"]));
        // With the AI not chosen there is no translator: not asked, not offered.
        browser.lock().translate.config.ai = false;
        let start = say(&browser, view, json!({ "t": "start" })).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&start).unwrap()["lang"],
            Value::Null
        );
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "es", "text": "" }),
        );
        assert_eq!(shown(&browser), Value::Null);
    }

    #[test]
    fn settings_change_the_users_languages() {
        let (_fake, browser, view) = translating();
        let set = |config: Value| {
            let body = json!({ "config": config });
            browser.lock().settings_rpc("setTranslate", &body)
        };
        assert!(set(json!({ "languages": ["zz"] }))["error"].is_string());
        let reply = set(json!({ "languages": ["de", "en"], "ai": true }));
        assert_eq!(reply["translate"]["own"], json!(["de", "en"]));
        // German is the user's now: not offered.
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "de", "text": "" }),
        );
        assert_eq!(shown(&browser), Value::Null);
    }

    /// A pack's catalog of tiny files (the engine, and German to English's model and
    /// vocabulary), and each file's zstd bytes by its address.
    fn tiny_catalog() -> (crate::bergamot::Catalog, Vec<(String, Vec<u8>)>) {
        let mut packed = Vec::new();
        let mut file = |name: &str| {
            let bytes = format!("{name} bytes\n").into_bytes();
            let zst = ruzstd::encoding::compress_to_vec(
                &bytes[..],
                ruzstd::encoding::CompressionLevel::Fastest,
            );
            let url = format!("https://models.example/{name}.zst");
            let entry = json!({
                "name": name, "url": url, "size": zst.len(),
                "hash": renegade_updater::hash(&zst),
                "unpackedSize": bytes.len(), "unpackedHash": renegade_updater::hash(&bytes),
            });
            packed.push((url, zst));
            entry
        };
        let models = json!({
            "about": "", "checked": "",
            "engine": { "version": "4.0", "release": "v0", "firefox": "144",
                "wasm": file("bergamot-translator.wasm") },
            "pairs": [{ "from": "de", "to": "en", "version": "3.0",
                "files": { "model": file("model.deen.bin"), "vocab": file("vocab.deen.spm") } }],
        });
        let catalog =
            crate::bergamot::from_pack(&models.to_string(), "function loadBergamot() {}").unwrap();
        (catalog, packed)
    }

    fn serve(browser: &Browser<FakeEngine>, path: &str, from_shell: bool) -> (u16, Vec<u8>) {
        let answer = browser.on_page_request(PageRequest {
            url: format!("renegade://shell{path}"),
            method: "GET".into(),
            from_shell,
            ..PageRequest::default()
        });
        (answer.status, answer.body)
    }

    #[test]
    fn this_computers_translator_downloads_its_files_once_and_its_answers_are_checked() {
        let (catalog, packed) = tiny_catalog();
        let folder = std::env::temp_dir().join(format!("renegade-tr-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let (fake, browser) = started();
        let view = {
            let mut state = browser.lock();
            state.translate.config.ai = false;
            state.translate.device = Some((catalog, crate::bergamot::Store::new(folder.clone())));
            state.active_view().unwrap()
        };
        browser.event(EngineEvent::AddressChanged {
            view,
            url: PAGE.into(),
        });
        say(
            &browser,
            view,
            json!({ "t": "lang", "lang": "de", "text": "" }),
        );
        assert_eq!(shown(&browser)["by"], "Renegade, on this computer");
        // Translate: the files are not here yet, so the pane stays and shows the download.
        rpc(&browser, "translate", json!({ "choice": "translate" }));
        assert_eq!(shown(&browser)["open"], true);
        fake.take_calls();
        say(
            &browser,
            view,
            json!({ "t": "tr", "n": 0, "texts": [" Hallo ", "Böse"] }),
        );
        let fetches: Vec<(u64, String, PathBuf)> = (fake.take_calls().into_iter())
            .filter_map(|c| match c {
                Call::FetchToFile { id, url, path } => Some((id, url, path)),
                _ => None,
            })
            .collect();
        assert_eq!(fetches.len(), 3);
        let total: u64 = packed.iter().map(|(_, z)| z.len() as u64).sum();
        assert_eq!(shown(&browser)["download"], json!([0, total]));
        // Not served before it is here.
        let wasm = "/translate/bergamot-translator.wasm";
        assert_eq!(serve(&browser, wasm, true).0, 404);
        // The downloads end: checked, unpacked, and the batch goes to the shell's worker.
        for (id, url, path) in &fetches {
            let zst = &packed.iter().find(|(u, _)| u == url).unwrap().1;
            std::fs::write(path, zst).unwrap();
            browser.event(EngineEvent::FetchedToFile {
                id: *id,
                result: Ok(zst.len() as u64),
            });
        }
        let mut batch = None;
        for _ in 0..500 {
            browser.event(EngineEvent::Woken);
            batch = (fake.take_calls().into_iter()).find_map(|c| match c {
                Call::RunScript(_, js) => js
                    .strip_prefix("renegade.translator(")
                    .and_then(|js| js.strip_suffix(')'))
                    .map(|js| serde_json::from_str::<Value>(js).unwrap()),
                _ => None,
            });
            if batch.is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let batch = batch.expect("the batch went to the worker");
        assert_eq!(batch["pairs"], json!(["de-en"]));
        assert_eq!(batch["texts"], json!([" Hallo ", "Böse"]));
        assert_eq!(batch["glue"], "translate/bergamot-translator.js");
        // The worker reads the files the pack names, once here; nothing else, and only the shell.
        let wasm_at = format!("/{}", batch["wasm"].as_str().unwrap());
        assert_eq!(
            serve(&browser, &wasm_at, true),
            (200, b"bergamot-translator.wasm bytes\n".to_vec())
        );
        assert_eq!(serve(&browser, &wasm_at, false).0, 403);
        assert_eq!(serve(&browser, "/translate/..%2Frenegade.db", true).0, 404);
        let glue = serve(&browser, "/translate/bergamot-translator.js", true);
        assert_eq!(glue.1, b"function loadBergamot() {}");
        assert!(
            serve(&browser, "/translate-worker.js", true)
                .1
                .starts_with(b"// The on-device")
        );
        // Its answer is checked like the AI's: text, spaces kept, markup refused.
        let id = batch["id"].clone();
        rpc(
            &browser,
            "translated",
            json!({ "id": id, "texts": ["Hello", "<img src=x onerror=alert(1)>"] }),
        );
        assert_eq!(
            told(&fake),
            [json!({ "tr": { "n": 0, "texts": [" Hello ", null] } })]
        );
        assert_eq!(shown(&browser)["done"], 1);
        // An answer twice, or to no batch, goes nowhere.
        rpc(
            &browser,
            "translated",
            json!({ "id": id, "texts": ["Hello", "x"] }),
        );
        assert!(told(&fake).is_empty());
        // The next batch needs no download.
        say(
            &browser,
            view,
            json!({ "t": "tr", "n": 1, "texts": ["Welt"] }),
        );
        let calls = fake.take_calls();
        assert!(!calls.iter().any(|c| matches!(c, Call::FetchToFile { .. })));
        assert!(
            calls
                .iter()
                .any(|c| matches!(c, Call::RunScript(_, js) if js.contains("Welt")))
        );
        // Settings: the files' size, and Delete.
        let settings = browser.lock().settings_rpc("get", &json!({}))["translate"].clone();
        assert!(settings["downloaded"].as_u64().unwrap() > 0);
        let deleted = browser
            .lock()
            .settings_rpc("deleteTranslateModels", &json!({}));
        assert_eq!(deleted["translate"]["downloaded"], 0);
        assert_eq!(serve(&browser, &wasm_at, true).0, 404);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
