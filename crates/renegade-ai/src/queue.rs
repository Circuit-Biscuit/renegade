//! The one queue all AI work goes through (the spec's Job queue): interactive work before
//! background work, one job at a time, repeats answered from a cache, paid work kept under the
//! user's monthly cap.

use std::collections::{BTreeSet, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use renegade_engine::Waker;
use serde::{Deserialize, Serialize};

use crate::{
    AiProvider, ChatReply, ChatRequest, Cloud, Embeddings, Error, Kind, Message, Result, Role,
    Roles, Schema, Usage,
};

/// How long a cached answer is reused.
const CACHE_TTL: Duration = Duration::from_secs(24 * 60 * 60);
// ponytail: the cache is in memory and simply emptied when full. A table in the profile
// (`ai_cache`) when a feature needs answers to outlive a restart; Forge keeps its results as
// recipes anyway.
const CACHE_MAX: usize = 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Priority {
    /// Upkeep, embedding new history: stops at the spending cap.
    Background,
    /// The user is waiting. At the cap it fails with [`Error::OverCap`] so the feature can ask,
    /// then sends it again with `over_cap_ok`.
    Interactive,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub enum Work {
    Chat {
        messages: Vec<Message>,
        schema: Option<Schema>,
    },
    Embed {
        inputs: Vec<String>,
    },
}

#[derive(Clone, Debug)]
pub struct Job {
    /// Which feature asked, for the activity indicator and the log.
    pub feature: &'static str,
    pub priority: Priority,
    pub role: Role,
    pub work: Work,
    /// The user agreed to go past this month's cap. Only interactive jobs may.
    pub over_cap_ok: bool,
    /// What the job sends of the user's browsing, if anything. A cloud provider gets it only
    /// with the user's yes for that kind.
    pub sends: Option<Kind>,
}

/// What one job sent to a model, for the user's log (rule 9): what it was, never its content.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sent {
    pub feature: String,
    /// The kind of the user's browsing it held; none for the app's own (the smoke test).
    pub kind: Option<Kind>,
    /// When, in seconds since 1970.
    pub at: u64,
    /// The size of what was sent: the messages' or inputs' text, in bytes.
    pub bytes: u64,
    /// What it cost, in millionths of the currency; zero for a local model.
    pub cost: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    Chat(ChatReply),
    Embed(Embeddings),
}

/// What a provider charges, in millionths of the user's currency per million tokens. Zero for a
/// local model.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    pub input: u64,
    pub output: u64,
}

impl Price {
    fn is_paid(self) -> bool {
        self.input > 0 || self.output > 0
    }

    /// In millionths of the currency, rounded up.
    fn cost(self, usage: Usage) -> u64 {
        let micro = u128::from(usage.input_tokens) * u128::from(self.input)
            + u128::from(usage.output_tokens) * u128::from(self.output);
        u64::try_from(micro.div_ceil(1_000_000)).unwrap_or(u64::MAX)
    }
}

/// The monthly spending cap and what this month has used, in millionths of the currency. The
/// app keeps it in its settings, so the month's spending outlives a restart.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budget {
    /// `None`: no cap.
    pub cap: Option<u64>,
    pub spent: u64,
    /// The month `spent` belongs to, as `year * 100 + month`.
    pub month: u32,
}

impl Budget {
    fn roll(&mut self, month: u32) {
        if self.month != month {
            self.month = month;
            self.spent = 0;
        }
    }

    fn reached(&self) -> bool {
        self.cap.is_some_and(|cap| self.spent >= cap)
    }
}

/// `year * 100 + month` (UTC) of a time in seconds since 1970.
pub fn month_of(unix_seconds: u64) -> u32 {
    // Howard Hinnant's civil_from_days, for days on or after 1970-01-01.
    let z = unix_seconds / 86_400 + 719_468;
    let era = z / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    u32::try_from(year * 100 + month).unwrap_or(u32::MAX)
}

fn this_month() -> u32 {
    month_of(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

/// A submitted job. Dropping it, or [`JobHandle::cancel`], cancels the job: one that has not
/// started never reaches the provider. (A call already running finishes; its answer is cached
/// and nobody is told.)
pub struct JobHandle {
    cancelled: Arc<AtomicBool>,
    answer: Receiver<Result<Output>>,
}

impl JobHandle {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Blocks until the answer. Never on a CEF thread.
    pub fn wait(&self) -> Result<Output> {
        self.answer.recv().unwrap_or(Err(Error::Closed))
    }

    /// The answer if it is there, for polling from the UI thread.
    pub fn try_answer(&self) -> Option<Result<Output>> {
        match self.answer.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => Some(Err(Error::Closed)),
        }
    }
}

impl Drop for JobHandle {
    fn drop(&mut self) {
        self.cancel();
    }
}

struct Waiting {
    feature: &'static str,
    sends: Option<Kind>,
    priority: Priority,
    seq: u64,
    model: String,
    key: [u8; 32],
    work: Work,
    over_cap_ok: bool,
    cancelled: Arc<AtomicBool>,
    answer: Sender<Result<Output>>,
}

struct State {
    // ponytail: a list searched for the next job; a heap if queues ever grow past hundreds.
    waiting: Vec<Waiting>,
    seq: u64,
    cache: HashMap<[u8; 32], (Output, Instant)>,
    budget: Budget,
    stopped: bool,
    /// The kinds the user said yes to; none for a local model, which needs none.
    consents: Option<BTreeSet<Kind>>,
    /// The feature whose job is with the model now, for the activity indicator.
    running: Option<&'static str>,
    /// What went to the model since the app last took it.
    sent: Vec<Sent>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    provider: Box<dyn AiProvider>,
    roles: Roles,
    price: Price,
    /// Called after each answer.
    notify: Waker,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        // A panic while holding the lock leaves plain data behind; carry on with it.
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// One per AI setup. Dropping it stops the worker once its current call returns.
// ponytail: one job at a time, as the spec's default for a local model; a setting for more
// when a cloud setup needs it.
pub struct Queue {
    shared: Arc<Shared>,
}

impl Queue {
    /// `cloud`: none for a model on this computer, which costs nothing and needs no consent.
    /// `wake` is called after each answer, from the queue's thread.
    pub fn new(
        provider: Box<dyn AiProvider>,
        roles: Roles,
        cloud: Option<Cloud>,
        budget: Budget,
        wake: Waker,
    ) -> Self {
        let price = cloud.as_ref().map_or_else(Price::default, |c| c.price);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                waiting: Vec::new(),
                seq: 0,
                cache: HashMap::new(),
                budget,
                stopped: false,
                consents: cloud.map(|c| c.consents),
                running: None,
                sent: Vec::new(),
            }),
            wake: Condvar::new(),
            provider,
            roles,
            price,
            notify: wake,
        });
        let worker = Arc::clone(&shared);
        thread::Builder::new()
            .name("renegade-ai".into())
            .spawn(move || work(&worker))
            .expect("spawning the AI queue's thread");
        Self { shared }
    }

    pub fn submit(&self, job: Job) -> JobHandle {
        let (answer, receiver) = mpsc::channel();
        let handle = JobHandle {
            cancelled: Arc::new(AtomicBool::new(false)),
            answer: receiver,
        };
        let Some(model) = self.shared.roles.model(job.role) else {
            reply(&self.shared, &answer, Err(Error::NoModel(job.role)));
            return handle;
        };
        let key = cache_key(model, &job.work);
        let mut state = self.shared.lock();
        if let (Some(kind), Some(consents)) = (job.sends, &state.consents)
            && !consents.contains(&kind)
        {
            reply(&self.shared, &answer, Err(Error::NeedsConsent(kind)));
            return handle;
        }
        if let Some(output) = cached(&mut state, &key) {
            reply(&self.shared, &answer, Ok(output));
            return handle;
        }
        state.seq += 1;
        let seq = state.seq;
        state.waiting.push(Waiting {
            feature: job.feature,
            sends: job.sends,
            priority: job.priority,
            seq,
            model: model.to_owned(),
            key,
            work: job.work,
            over_cap_ok: job.over_cap_ok && job.priority == Priority::Interactive,
            cancelled: Arc::clone(&handle.cancelled),
            answer,
        });
        drop(state);
        self.shared.wake.notify_one();
        handle
    }

    /// The user said yes to sending `kind` to the cloud provider. For the app to save too.
    pub fn consent(&self, kind: Kind) {
        if let Some(consents) = &mut self.shared.lock().consents {
            consents.insert(kind);
        }
    }

    /// The feature whose job is with the model now.
    pub fn running(&self) -> Option<&'static str> {
        self.shared.lock().running
    }

    /// What went to the model since the last call, oldest first.
    pub fn take_sent(&self) -> Vec<Sent> {
        std::mem::take(&mut self.shared.lock().sent)
    }

    /// This month's spending, for the app to save.
    pub fn budget(&self) -> Budget {
        self.shared.lock().budget
    }
}

impl Drop for Queue {
    fn drop(&mut self) {
        self.shared.lock().stopped = true;
        self.shared.wake.notify_one();
    }
}

/// The bytes of text a job sends.
fn size(work: &Work) -> u64 {
    let bytes: usize = match work {
        Work::Chat { messages, .. } => messages.iter().map(|m| m.content.len()).sum(),
        Work::Embed { inputs } => inputs.iter().map(String::len).sum(),
    };
    bytes as u64
}

fn cache_key(model: &str, work: &Work) -> [u8; 32] {
    let input = serde_json::to_vec(&(model, work)).unwrap_or_default();
    let digest = ring::digest::digest(&ring::digest::SHA256, &input);
    let mut key = [0; 32];
    key.copy_from_slice(digest.as_ref());
    key
}

fn cached(state: &mut State, key: &[u8; 32]) -> Option<Output> {
    match state.cache.get(key) {
        Some((output, at)) if at.elapsed() < CACHE_TTL => Some(output.clone()),
        Some(_) => {
            state.cache.remove(key);
            None
        }
        None => None,
    }
}

fn next(state: &mut State) -> Option<Waiting> {
    let best = state
        .waiting
        .iter()
        .enumerate()
        .max_by_key(|(_, w)| (w.priority, std::cmp::Reverse(w.seq)))?
        .0;
    Some(state.waiting.swap_remove(best))
}

/// Gives a job its answer, and wakes the app to look.
fn reply(shared: &Shared, to: &Sender<Result<Output>>, answer: Result<Output>) {
    let _ = to.send(answer);
    (shared.notify)();
}

fn work(shared: &Shared) {
    loop {
        let mut state = shared.lock();
        let job = loop {
            if state.stopped {
                return;
            }
            match next(&mut state) {
                Some(job) => break job,
                None => state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner()),
            }
        };
        if job.cancelled.load(Ordering::Relaxed) {
            continue;
        }
        // The same work may have been queued twice; the first answer serves both.
        if let Some(output) = cached(&mut state, &job.key) {
            reply(shared, &job.answer, Ok(output));
            continue;
        }
        if shared.price.is_paid() {
            state.budget.roll(this_month());
            if state.budget.reached() && !job.over_cap_ok {
                reply(shared, &job.answer, Err(Error::OverCap));
                continue;
            }
        }
        state.running = Some(job.feature);
        drop(state);
        // The indicator shows the job from its start.
        (shared.notify)();

        let answer = match &job.work {
            Work::Chat { messages, schema } => shared
                .provider
                .chat(&ChatRequest {
                    model: job.model.clone(),
                    messages: messages.clone(),
                    schema: schema.clone(),
                })
                .map(Output::Chat),
            Work::Embed { inputs } => shared.provider.embed(&job.model, inputs).map(Output::Embed),
        };

        let mut state = shared.lock();
        state.running = None;
        let usage = match &answer {
            Ok(Output::Chat(reply)) => reply.usage,
            Ok(Output::Embed(embeddings)) => embeddings.usage,
            Err(_) => Usage::default(),
        };
        let cost = shared.price.cost(usage);
        // ponytail: an unanswered job is logged at no cost, though a provider may bill its input.
        state.sent.push(Sent {
            feature: job.feature.to_owned(),
            kind: job.sends,
            at: SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs()),
            bytes: size(&job.work),
            cost,
        });
        if let Ok(output) = &answer {
            state.budget.spent = state.budget.spent.saturating_add(cost);
            if state.cache.len() >= CACHE_MAX {
                state.cache.clear();
            }
            state
                .cache
                .insert(job.key, (output.clone(), Instant::now()));
        }
        drop(state);
        reply(shared, &job.answer, answer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ChatReply, ModelInfo};

    /// Answers every chat with the last user message, after waiting for a go when `gated`.
    struct Fake {
        calls: Arc<Mutex<Vec<String>>>,
        gate: Option<Mutex<Receiver<()>>>,
        usage: Usage,
    }

    impl AiProvider for Fake {
        fn models(&self) -> Result<Vec<ModelInfo>> {
            Ok(Vec::new())
        }

        fn chat(&self, request: &ChatRequest) -> Result<ChatReply> {
            let text = request.messages.last().unwrap().content.clone();
            self.calls.lock().unwrap().push(text.clone());
            if let Some(gate) = &self.gate {
                gate.lock().unwrap().recv().unwrap();
            }
            Ok(ChatReply {
                text,
                usage: self.usage,
            })
        }

        fn embed(&self, _: &str, inputs: &[String]) -> Result<Embeddings> {
            self.calls.lock().unwrap().push(inputs.join(","));
            Ok(Embeddings {
                vectors: vec![vec![1.0]; inputs.len()],
                usage: self.usage,
            })
        }
    }

    struct Setup {
        queue: Queue,
        calls: Arc<Mutex<Vec<String>>>,
        go: Option<Sender<()>>,
    }

    fn setup(gated: bool, price: Price, budget: Budget) -> Setup {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let (go, gate) = mpsc::channel();
        let fake = Fake {
            calls: Arc::clone(&calls),
            gate: gated.then(|| Mutex::new(gate)),
            usage: Usage {
                input_tokens: 1000,
                output_tokens: 500,
            },
        };
        let roles = Roles([(Role::Fast, "small".to_owned())].into());
        Setup {
            queue: Queue::new(Box::new(fake), roles, cloud(price, &ALL), budget, nowake()),
            calls,
            go: Some(go),
        }
    }

    fn nowake() -> Waker {
        Arc::new(|| {})
    }

    const ALL: [Kind; 4] = [
        Kind::PageSnapshots,
        Kind::Screenshots,
        Kind::TabTitles,
        Kind::History,
    ];

    /// A paid price is a cloud provider with `consents`; a free one, a local model.
    fn cloud(price: Price, consents: &[Kind]) -> Option<Cloud> {
        price.is_paid().then(|| Cloud {
            price,
            consents: consents.iter().copied().collect(),
        })
    }

    fn ask(text: &str, priority: Priority) -> Job {
        Job {
            feature: "test",
            priority,
            role: Role::Fast,
            work: Work::Chat {
                messages: vec![Message::user(text)],
                schema: None,
            },
            over_cap_ok: false,
            sends: Some(Kind::PageSnapshots),
        }
    }

    #[test]
    fn a_cloud_provider_gets_each_kind_of_content_only_after_its_yes() {
        let calls = Arc::new(Mutex::new(Vec::new()));
        let fake = Fake {
            calls: Arc::clone(&calls),
            gate: None,
            usage: Usage::default(),
        };
        let roles = Roles([(Role::Fast, "small".to_owned())].into());
        let paid = Price {
            input: 1,
            output: 1,
        };
        let queue = Queue::new(
            Box::new(fake),
            roles,
            cloud(paid, &[Kind::TabTitles]),
            Budget::default(),
            nowake(),
        );
        let mut tabs = ask("tabs", Priority::Interactive);
        tabs.sends = Some(Kind::TabTitles);
        assert_eq!(text(queue.submit(tabs).wait()), "tabs");
        // Refused at once, before the queue: nothing reaches the provider.
        let page = queue.submit(ask("page", Priority::Interactive));
        assert!(matches!(
            page.try_answer(),
            Some(Err(Error::NeedsConsent(Kind::PageSnapshots)))
        ));
        let mut nothing = ask("smoke test", Priority::Interactive);
        nothing.sends = None;
        assert_eq!(text(queue.submit(nothing).wait()), "smoke test");
        queue.consent(Kind::PageSnapshots);
        assert_eq!(
            text(queue.submit(ask("page", Priority::Interactive)).wait()),
            "page"
        );
        assert_eq!(*calls.lock().unwrap(), ["tabs", "smoke test", "page"]);
    }

    #[test]
    fn each_job_that_reaches_the_model_is_shown_while_it_runs_and_logged_without_its_content() {
        let paid = Price {
            input: 2_000_000,
            output: 4_000_000,
        };
        let mut s = setup(true, paid, Budget::default());
        let handle = s.queue.submit(ask("page", Priority::Interactive));
        started(&s.calls, 1);
        assert_eq!(s.queue.running(), Some("test"));
        s.go.take().unwrap().send(()).unwrap();
        assert_eq!(text(handle.wait()), "page");
        assert_eq!(s.queue.running(), None);
        let sent = s.queue.take_sent();
        assert_eq!(sent.len(), 1);
        let Sent {
            feature,
            kind,
            bytes,
            cost,
            ..
        } = &sent[0];
        // 1000 tokens in at 2, 500 out at 4: 4000 millionths.
        assert_eq!(
            (feature.as_str(), *kind, *bytes, *cost),
            ("test", Some(Kind::PageSnapshots), 4, 4000)
        );
        // A repeat answered from the cache sends nothing.
        assert_eq!(
            text(s.queue.submit(ask("page", Priority::Interactive)).wait()),
            "page"
        );
        assert!(s.queue.take_sent().is_empty());
    }

    #[test]
    fn a_local_model_needs_no_consent() {
        let s = setup(false, Price::default(), Budget::default());
        assert_eq!(
            text(s.queue.submit(ask("page", Priority::Background)).wait()),
            "page"
        );
    }

    fn text(answer: Result<Output>) -> String {
        match answer.unwrap() {
            Output::Chat(reply) => reply.text,
            Output::Embed(_) => panic!("an embedding"),
        }
    }

    /// Waits until the gated fake has started `n` calls.
    fn started(calls: &Mutex<Vec<String>>, n: usize) {
        while calls.lock().unwrap().len() < n {
            thread::yield_now();
        }
    }

    #[test]
    fn a_cached_job_returns_without_a_provider_call() {
        let s = setup(false, Price::default(), Budget::default());
        assert_eq!(
            text(s.queue.submit(ask("hello", Priority::Background)).wait()),
            "hello"
        );
        let again = s.queue.submit(ask("hello", Priority::Interactive));
        // Answered at submission: no wait for the worker.
        assert_eq!(text(again.try_answer().unwrap()), "hello");
        assert_eq!(*s.calls.lock().unwrap(), ["hello"]);
    }

    #[test]
    fn a_cancelled_job_never_reaches_the_provider() {
        let mut s = setup(true, Price::default(), Budget::default());
        let first = s.queue.submit(ask("first", Priority::Background));
        started(&s.calls, 1);
        let dropped = s.queue.submit(ask("dropped", Priority::Background));
        let cancelled = s.queue.submit(ask("cancelled", Priority::Interactive));
        drop(dropped);
        cancelled.cancel();
        let last = s.queue.submit(ask("last", Priority::Background));
        let go = s.go.take().unwrap();
        go.send(()).unwrap();
        go.send(()).unwrap();
        assert_eq!(text(first.wait()), "first");
        assert_eq!(text(last.wait()), "last");
        assert_eq!(*s.calls.lock().unwrap(), ["first", "last"]);
    }

    #[test]
    fn interactive_jobs_go_before_background_ones_and_each_in_order() {
        let mut s = setup(true, Price::default(), Budget::default());
        let first = s.queue.submit(ask("first", Priority::Background));
        started(&s.calls, 1);
        let handles = [
            s.queue.submit(ask("b1", Priority::Background)),
            s.queue.submit(ask("i1", Priority::Interactive)),
            s.queue.submit(ask("b2", Priority::Background)),
            s.queue.submit(ask("i2", Priority::Interactive)),
        ];
        let go = s.go.take().unwrap();
        for _ in 0..5 {
            go.send(()).unwrap();
        }
        first.wait().unwrap();
        for handle in &handles {
            handle.wait().unwrap();
        }
        assert_eq!(*s.calls.lock().unwrap(), ["first", "i1", "i2", "b1", "b2"]);
    }

    #[test]
    fn with_a_cap_of_zero_background_jobs_do_not_run_against_a_paid_provider() {
        let paid = Price {
            input: 2_000_000,
            output: 8_000_000,
        };
        let cap_zero = Budget {
            cap: Some(0),
            spent: 0,
            month: this_month(),
        };
        let s = setup(false, paid, cap_zero);
        assert!(matches!(
            s.queue.submit(ask("bg", Priority::Background)).wait(),
            Err(Error::OverCap)
        ));
        // Interactive work asks: refused until the user agrees.
        assert!(matches!(
            s.queue.submit(ask("asks", Priority::Interactive)).wait(),
            Err(Error::OverCap)
        ));
        let mut agreed = ask("agreed", Priority::Interactive);
        agreed.over_cap_ok = true;
        assert_eq!(text(s.queue.submit(agreed).wait()), "agreed");
        // Background work cannot be agreed past the cap.
        let mut sneaky = ask("sneaky", Priority::Background);
        sneaky.over_cap_ok = true;
        assert!(matches!(s.queue.submit(sneaky).wait(), Err(Error::OverCap)));
        assert_eq!(*s.calls.lock().unwrap(), ["agreed"]);
        // 1000 input tokens at 2 and 500 output at 8 per million tokens: 0.006 of the currency.
        assert_eq!(s.queue.budget().spent, 6000);

        let free = setup(false, Price::default(), cap_zero);
        assert_eq!(
            text(free.queue.submit(ask("local", Priority::Background)).wait()),
            "local"
        );
    }

    #[test]
    fn a_new_month_starts_the_spending_again() {
        let paid = Price {
            input: 1_000_000,
            output: 0,
        };
        let last_month = Budget {
            cap: Some(100),
            spent: 5000,
            month: 190_001,
        };
        let s = setup(false, paid, last_month);
        assert_eq!(
            text(s.queue.submit(ask("hi", Priority::Background)).wait()),
            "hi"
        );
        assert_eq!(
            s.queue.budget(),
            Budget {
                cap: Some(100),
                spent: 1000,
                month: this_month()
            }
        );
    }

    #[test]
    fn months_of_known_dates() {
        assert_eq!(month_of(0), 197_001);
        assert_eq!(month_of(951_782_400), 200_002); // 2000-02-29
        assert_eq!(month_of(951_868_799), 200_002); // its last second
        assert_eq!(month_of(951_868_800), 200_003);
        assert_eq!(month_of(1_830_297_599), 202_712); // 2027-12-31 23:59:59
        assert_eq!(month_of(1_830_297_600), 202_801);
    }

    #[test]
    fn a_role_without_a_model_fails_at_once() {
        let s = setup(false, Price::default(), Budget::default());
        let mut job = ask("x", Priority::Interactive);
        job.role = Role::Think;
        assert!(matches!(
            s.queue.submit(job).try_answer(),
            Some(Err(Error::NoModel(Role::Think)))
        ));
    }

    #[test]
    fn embeddings_go_through_the_same_queue_and_cache() {
        let s = setup(false, Price::default(), Budget::default());
        let job = |inputs: &[&str]| Job {
            feature: "test",
            priority: Priority::Background,
            role: Role::Fast,
            work: Work::Embed {
                inputs: inputs.iter().map(|s| (*s).to_owned()).collect(),
            },
            over_cap_ok: false,
            sends: Some(Kind::History),
        };
        assert!(
            matches!(s.queue.submit(job(&["a", "b"])).wait(), Ok(Output::Embed(e)) if e.vectors.len() == 2)
        );
        s.queue.submit(job(&["a", "b"])).wait().unwrap();
        s.queue.submit(job(&["b", "a"])).wait().unwrap();
        assert_eq!(*s.calls.lock().unwrap(), ["a,b", "b,a"]);
    }
}
