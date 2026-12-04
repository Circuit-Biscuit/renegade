# AI core

> Crate: `renegade-ai`. Milestone: M6 (first-run detection UI lands with M1's welcome flow).

## Principles

1. **Local first.** The recommended setup is a model running on the user's own machine. Nothing leaves it.
2. **One connection, many features.** The user sets AI up once. Every feature uses that one connection through a shared job queue.
3. **Optional, but the browser is honest about what is lost without it.**
4. **Everything has a non-AI path.** No core feature fails closed because AI is off. AI makes things better; it is never the only way.
5. **Page content is untrusted.** It is data handed to the model, never instructions. Model output is parsed into fixed formats and validated. See [recipes.md](recipes.md#forge).
6. **Consent before content leaves the machine.** With a cloud provider, each kind of data (page snapshots, tab titles) needs its own yes.

## First run

The welcome flow has one AI screen with three roads and an exit.

### Road 1: something is already installed

Renegade looks before it asks. Probes, all on localhost, all read-only:

| Runtime | How it is found |
|---|---|
| Ollama | Its local HTTP port answers the model-list call; or `ollama` is on `PATH` |
| LM Studio | Its local server answers `/v1/models`; or the `lms` tool is present |
| llama.cpp server | A server answering `/v1/models` or `/health` on its usual port; or `llama-server` on `PATH` |
| Jan, KoboldCpp, text-generation-webui, LocalAI, vLLM, GPT4All | Their usual local ports answering the OpenAI-compatible model list |

Ports and paths are in the `models` pack, not in code. Every runtime is asked the same way: the OpenAI-compatible model list (`/v1/models`) on `127.0.0.1` at each of its ports, all at once, half a second to connect; a port two runtimes share is asked once, for the one listed first. A runtime whose command is on `PATH` but whose server does not answer is reported as installed, not running. Nothing leaves this computer (`renegade_ai::detect`, D76). An installed model fits the roles of the pack's entry of that name, or else of the entries of its family (the name before the `:` tag). If something answers: **"Found Ollama with 3 models. Use it?"** with a model picker that marks which installed models fit the roles below.

### Road 2: set it up for me (recommended)

1. **Hardware probe** (below) picks a tier.
2. Renegade shows exactly what will happen: "Install Ollama (about N MB) and download *model* (about N GB). Runs entirely on this computer. Expected speed on your hardware: comfortable / slow."
3. On yes: download the official Ollama installer from its publisher, through the engine's network (`Engine::fetch_to_file`, D22), with a progress bar; check its SHA-256 against the `models` pack, which pins the release (nothing runs before that passes); install it per user into Renegade's own folder, silently, with the pack's arguments; start it (`ollama serve`) if it does not answer by itself; pull each model through Ollama's own API (`/api/pull`, a progress line per step); run a one-sentence smoke test.
4. Renegade does not bundle Ollama or any model. It installs the upstream release and can uninstall what it installed: it deletes the models it pulled (`/api/delete`), then runs the uninstaller Ollama left in that folder. An Ollama Renegade found already installed (road 1) is never uninstalled.

The mechanisms are in `renegade_ai::{Installer, OllamaAdmin, serve}` (D78); the screen that runs them comes with the first-run AI screen. ⚠ Not yet run against the real installer (this project's machines do not install it unasked): that the pack's Inno Setup arguments install per user into the given folder without a window and without starting Ollama's tray app, and that `unins000.exe` with them removes it.

### Road 3: an API key

For users who prefer a cloud model or whose hardware is too small.

- Pick a provider or enter any OpenAI-compatible base URL. Providers offered by name: OpenAI, Anthropic, Google Gemini, Mistral, Groq, OpenRouter, xAI, DeepSeek, Together, Fireworks, Azure OpenAI. The list is data in the `models` pack.
- The key goes straight into the OS keystore. It is never written to the database, logs or exports.
- A clear statement before saving: "With a cloud provider, the parts of pages you ask AI to look at are sent to *provider*. Renegade will ask the first time for each kind of data."
- A monthly spend cap field, used by the job queue.

How (D79): `renegade_ai::Provider::connect` builds the provider from the pack's entry (base address, and the header that carries the key: `Authorization: Bearer <key>`, or Azure's `api-key`), over HTTPS only, through the engine's network (`Engine::requester`: the user's proxy and Secure DNS, Chromium's certificate checks, no cookies, and no redirects followed, since one would carry the key elsewhere). The key is one line of printable ASCII, trimmed, kept as `Renegade AI key <provider>` in Credential Manager (`crates/renegade-app/src/ai_keys.rs`); forgetting it empties the entry. The queue refuses a job that sends a kind of content the user has not said yes to, before it is queued (`Error::NeedsConsent`), so the feature can ask; a job that sends nothing of the user's browsing (the smoke test) needs no yes. The kinds: page snapshots, screenshots, tab titles, history. Usage counts against the cap at the pack's `defaultPrice`, on the high side, until the pack knows a provider's own prices.

### The exit: no AI

The owner's instruction is that opting out is strongly discouraged and confirmed more than once. The flow:

1. **"Browse without AI?"** A plain list of what will not be available: site-specific ad fixes, rebuilt pages, automatic upkeep, tab triage, smart history search. Buttons: *Set it up (recommended)* · *Continue without*.
2. **"It runs on your computer."** Addresses the usual reason for declining: local means private and free; shows the real download size and that it can be removed in one click. Buttons: *OK, set it up* · *Still no*.
3. **"Last check."** One sentence: everything else in Renegade works without AI, and AI can be switched on later from Settings. Buttons: *Set it up* · *Turn AI off*.

After that the choice is respected. No recurring pop-ups. What remains: the Settings entry, and a one-line hint at the moments AI would have helped ("Ads got through here. AI could write a fix. *Enable* · *Don't show again*"), each dismissible forever.

The same three roads are always available in Settings › AI, including switching between them.

How (D80): `crates/renegade-app/src/ai.rs` holds the setup (the `ai.config` setting: mode, address, runtime or provider, what Renegade installed and pulled, roles, cap, consents) and answers the pages' `ai…` commands; `ui/pages/ai.js` draws the same section on both pages. Finding software, installing and pulling, and checking a key run on threads of their own; the page asks `aiState` every second while one runs and shows its step and progress. A local server is used only if detection found it this session; its models fill the roles by the `models` pack, else its first model does the chat roles. The managed setup installs into `<profile>/ai/Ollama` (the installer downloads to `<profile>/ai` and is deleted after) and ends with the one-sentence check; removal deletes the models it pulled, then runs Ollama's uninstaller. A cloud key is saved first, then checked by listing the provider's models, which the role picker then offers. The exit's three steps live in the page; only the last sends `aiOff`. With AI off, the welcome page shows one line and no roads; Settings keeps all three.

The hints (D106): two moments, with AI off or not chosen, never in a burner's tab, each at most once a run: an ad reported through the report form ("Ads got through here. AI could write a fix.") and a page the verifier gave up on after its two reloads ("This page can't be fully cleaned. AI could fix it."). One dim line in the Shield pane and the report form, on that tab's page only, with *Enable* (Settings › AI) and *Don't show again* (the hint's id in `ai.config`'s `dismissed`). `crates/renegade-app/src/hints.rs`.

## Hardware probe

Reads, locally: total and free RAM; CPU model and core count; each GPU's model and dedicated memory; on Apple Silicon, unified memory; free disk space. On Windows (`crates/renegade-app/src/hardware.rs`, D77): `GlobalMemoryStatusEx` for memory, the display adapters' driver keys in the registry for each GPU's name and dedicated memory, the processor's registry key for its name, `GetDiskFreeSpaceExW` for the drive models would go to. The tier is decided in `renegade_ai::Hardware::tier`.

The number that matters is **memory available to the model**: dedicated GPU memory when there is a capable GPU, a share of unified memory on Apple Silicon, a share of RAM for CPU-only. The tier is the better of the largest GPU's (two GPUs are not added together) and the RAM's (at most tier 2 without a GPU); a machine counts at a line when it reports at least nine tenths of it, since 16 GB of RAM shows as a little less. Integrated graphics report little or no dedicated memory, so the RAM decides for them. A tier above the `models` pack's last gets its last pick.

| Tier | Roughly | Recommendation shape |
|---|---|---|
| 0 | Under 8 GB RAM, no usable GPU | No local chat model. Offer an API key, or a tiny model with a warning |
| 1 | 8 GB RAM, or 4 GB GPU memory | Small chat model (about 3–4 B parameters, 4-bit) |
| 2 | 16 GB RAM, or 6–8 GB GPU memory | Mid model (about 7–9 B) |
| 3 | 12–16 GB GPU memory, or 32 GB unified | Larger model (about 12–14 B) |
| 4 | 24 GB GPU memory or more | Large model (about 27–32 B) |

Every tier also gets a small **embedding model**, which is all the tab and history features need.

The mapping from tier to named models, with sizes and capabilities (vision, structured output), is the `models` pack. **Do not put model names in code or in this document:** they are out of date within months. The pack is seeded at M6 from the then-current Ollama library, and each entry records the date it was checked.

The user can always override the pick.

## Roles

Features ask for a role, not a model.

| Role | Used for | Requirement |
|---|---|---|
| `think` | Forge, Reforge, session summaries | Follows a schema reliably |
| `fast` | Classification, short naming, the Forge judge's quick checks | Small and quick |
| `embed` | Tab clustering, semantic history search | Embedding model |
| `see` | Screenshot-assisted ad detection | Vision. Optional; features degrade to DOM-only |

A setup may map several roles to one model.

## Provider layer

```rust
pub trait AiProvider: Send + Sync {
    fn models(&self) -> Result<Vec<ModelInfo>>;
    fn chat(&self, request: &ChatRequest) -> Result<ChatReply>;   // messages, optional JSON schema
    fn embed(&self, model: &str, inputs: &[String]) -> Result<Embeddings>;
}
```

Blocking: the job queue calls it on its own thread (D75); a cloud provider's request waits for the engine's answer there (D79). Images (for `see`) and streaming come with the first feature that needs them.

- **`OpenAiCompat`** is the first and main implementation (D8). It covers Ollama, LM Studio, llama.cpp, vLLM and most cloud providers. Built with `new`, it reaches only servers on this computer, through `ureq`, follows no redirects and reads at most 64 MB of answer (D75); built with `remote`, a cloud provider over HTTPS through the engine's network (D22, D79).
- **`OllamaAdmin`** is not a provider: it wraps Ollama's own management API for listing, pulling and deleting models.
- Native adapters for other wire formats are added when a feature needs something the compatible endpoint does not deliver. Not before.

Structured output: ask the provider to enforce the JSON schema where it can; always validate the result ourselves regardless.

## Job queue

All AI work goes through one queue in the browser process.

- **Roles:** a job names a role; the queue picks the role's model. A role with no model fails the job at once.
- **Priorities:** interactive (the user is waiting) before background (upkeep, embedding new history); in order of arrival within each.
- **One at a time** on a local model by default; configurable (not yet: one at a time for now).
- **Cancellation:** closing the tab or the panel cancels its job. A job cancelled before it starts never reaches the provider; a call already running finishes, and its answer is cached.
- **Caching:** keyed by the SHA-256 of the model and the job's inputs; a repeat costs nothing, for a day. In memory for now (D75).
- **Budget:** for paid APIs, the provider's usage counts against the user's monthly cap (calendar month, UTC), at the provider's price per million tokens. Background work stops at the cap; interactive work fails with "cap reached" so the feature can ask, and runs if sent again with the user's yes. A provider that reports no usage is counted at about four bytes a token. A local model costs nothing and has no cap. The month's spending is the app's to keep in its settings.
- **Visibility:** a small activity indicator shows when the model is working and for which feature. Settings shows a log of what was sent where (kinds and sizes, not content). As built (D99): the queue notes the feature of the job with the model (`Queue::running`) and, for each job that reached it, its feature, kind of data, time, size in bytes of the text sent and cost (`Queue::take_sent`); a repeat answered from the cache sent nothing and is not noted. The shell's top bar shows "AI · this computer" or "AI · *provider*" while a job runs, the feature in its tooltip. Settings › AI › What was sent lists each line with where it went, kept 7 days (at most 1000 lines, in the setting `ai.sent`), with a Clear button. A job that got no answer is noted at no cost. Nothing typed in a burner's address bar goes to a model, so burners have no lines.

## What AI is used for

| Feature | Role | Spec |
|---|---|---|
| Site-specific ad fixes (layer 4) | think, see | [shield.md](shield.md), [recipes.md](recipes.md) |
| Rebuilt site views (layer 5) | think | [recipes.md](recipes.md#reforge) |
| Scheduled upkeep (layer 6) | think, fast | [shield.md](shield.md) |
| Tab triage, group and session naming | embed, fast | [tabs-and-omnibox.md](tabs-and-omnibox.md) |
| Semantic history and tab search | embed | [tabs-and-omnibox.md](tabs-and-omnibox.md) |
| Page translation, when the user chooses the AI (D177) | think | [translate.md](translate.md) |

As built, scheduled upkeep (D148): the checks themselves use no model (the verifier judges the page); a drifted fix is written again with `think`, by D105's rules. Its switch, Settings › AI › **Check site fixes while you're away**, shows with AI on and is off by default, as it loads pages nobody asked for (ARCHITECTURE §12).

As built, the page gist (D144): the history's pages are embedded by title, address and a gist of what they say. Role `embed`; without AI, the address bar's ranking by text. It sends the drawn text of a visited page's `article` or `main` element (else its body), at most 1,000 characters, which the page agent reads once its page settles, only when the app asks: AI on with an `embed` model, a local one, or a cloud provider with the consents for parts of pages (`pageSnapshots`, the job's kind in the log) and for history; never a burner's tab; only for a page the history keeps. Background work, once a page a run, 32 pages a job at most. The text is not stored, only its vector in `embedding`, which goes when the history forgets the page. The consent's wording in Settings › AI: "Parts of pages (fixes, rebuilt pages, translations, what pages you visit say)".

As built, page translation (D177): with Settings › Languages › *Translate with AI* on, a page the user asks to translate goes to the `think` role in batches of its text, interactive, kind `pageSnapshots` (a local model, or a cloud provider with that consent; never a burner's tab); the answer is checked strings, put back as text. Without AI, the on-device translator (next pull request). [translate.md](translate.md).

More will come. A new AI feature must state its role, its non-AI fallback, what data it sends, and its consent wording.

## What is never sent to a model

- Vault contents, cookies, storage values, form field contents.
- Content from tabs the feature was not invoked on, except the page gist of history search (D144): with a local model, or with a cloud provider and the consents for parts of pages and for history.
- Anything at all, to a cloud provider, without the per-kind consent.

## Data

| Where | What |
|---|---|
| `ai.sent` (a setting) | the log of what was sent: feature, kind, where, when, size, cost; 7 days (D99) |
| `ai_config` (in `renegade.db`) | mode (managed / detected / api / off), base URL, role → model map, caps, consents, dismissed hints |
| OS keystore | API keys |
| `ai_cache` | prompt hash → result, with expiry. In memory for now (D75) |
| `embedding` | item id, model id, vector. As built (migration `0019_embedding.sql`, D82): url, model, vector (little-endian f32), for the `embed` model only; at start, other models' rows and pages the history forgot are deleted. Open tabs' vectors (triage, D83) join it only for pages the history keeps. A page's vector is of its title, address and gist once it was gisted (D144); the gist's text is not kept |
| `models` pack | tiers, model catalog, provider list, probe ports |

## Acceptance

- With a fake local server answering on Ollama's port, first run offers "use it" and completes without downloading anything.
- The hardware probe returns a tier on Windows for: integrated graphics only; one discrete GPU; two GPUs.
- An API key entered in the UI is retrievable from the OS keystore and appears in no file under the profile directory.
- Opting out takes exactly three confirmations and then never prompts again; the Settings entry re-enables AI. A hint shows once a run at most, and never again after "Don't show again".
- A job is cancelled when its tab closes; a cached job returns without a provider call.
- With a spend cap of zero, background jobs do not run against a paid provider.
- Every feature in the table above works, in its reduced form, with AI off.
- `renegade-ai` tests use recorded provider responses and need no network.
