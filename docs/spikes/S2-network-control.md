# S2: Network control

> Milestone M0 spike. Code: [`spikes/src/s2.rs`](../../spikes/src/s2.rs), page [`spikes/src/pages/s2.html`](../../spikes/src/pages/s2.html). Run: `cargo run -- --spike=s2` from `spikes/`.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31`, November 2026. A local HTTP server inside the spike plays "the web"; the page runs each case and prints the result.

## Result

**Works, with one refuted assumption.** Blocking, local stand-ins, redirects, request-header edits, cookie filtering, body rewriting (buffered and streaming, also on compressed responses) and asynchronous verdicts all work and are cheap. **Response headers that came from the network cannot be edited.** There are working substitutes for the two things the pipeline wanted that for (dropping cookies, adding a content security policy), and one general but heavier way.

## What works

| Case | How | Observed |
|---|---|---|
| Block by URL | `ResourceRequestHandler::on_before_resource_load` returns `ReturnValue::CANCEL` | Script, `fetch`, image and iframe loads all fail; the request never reaches the server. The page sees `TypeError: Failed to fetch`; `on_resource_load_complete` reports `UrlrequestStatus::FAILED`, error `-3` (`ERR_ABORTED`) |
| Local stand-in | `ResourceRequestHandler::resource_handler` returns a `ResourceHandler` (`open`, `response_headers`, `read`) | Served without touching the network, also for an HTTPS URL on a host that does not exist. A cross-origin `fetch` works when the stand-in sets `Access-Control-Allow-Origin` |
| Redirect | `Request::set_url` inside `on_before_resource_load` | The page sees a normal redirect (`response.redirected`, new `response.url`) |
| Cancel a navigation | `RequestHandler::on_before_browse` returns `1` (UI thread) | Works for the main frame and for iframes |
| Add or overwrite a request header | `Request::set_header_by_name(name, value, 1)` | `Sec-GPC: 1` added, `User-Agent` replaced; the server saw both |
| Remove a request header | `Request::header_map` → rebuild a `CefStringMultimap` without it → `Request::set_header_map` | Removed |
| Trim the referrer | `Request::set_referrer(None, ReferrerPolicy::default())` | No `Referer` sent |
| Withhold a cookie from a request | `CookieAccessFilter::can_send_cookie` returns `0` | Server got `sendme=1` but not `nosend=1` |
| Refuse to store a cookie | `CookieAccessFilter::can_save_cookie` returns `0` | Of two `Set-Cookie` headers the refused one was not stored |
| Rewrite a JSON body | `ResourceRequestHandler::resource_response_filter` → `ResponseFilter::filter` | 302 KB of JSON arrived in 5 to 6 calls; ad keys pruned with `serde_json`; the page parsed the shorter document |
| Rewrite a compressed body | same | The filter is given **decoded** bytes: a gzip response was pruned correctly |
| Stream a body through a filter | same, copying each piece as it comes | First piece reached the page after 6 ms of a 1.2 s response; 8 pieces in, 8 out |
| Asynchronous verdict | return `ReturnValue::CONTINUE_ASYNC`, keep a clone of the `Callback`, later call `cont()` or `cancel()` | Called 200 ms later **from a plain `std::thread`**: allow and block both work |
| Resolve a host before deciding | `RequestContext::resolve_host(origin, ResolveCallback)` during an asynchronous verdict | 4 addresses returned; callback arrives on the UI thread; under 1 ms when cached, about 14 ms on a first lookup |

Threads: `resource_request_handler`, `on_before_resource_load`, `resource_handler`, `on_resource_response`, `resource_response_filter`, the filter itself and the cookie filter all run on the browser process **IO thread**. `on_before_browse` and `on_resolve_completed` run on the **UI thread**.

Request headers visible in `on_before_resource_load`: `Accept`, `Accept-Language`, `Cookie`, `User-Agent`, `sec-ch-ua*`, plus whatever the page set. `Host`, `Connection`, `Accept-Encoding` and `Sec-Fetch-*` are added later by the network stack and cannot be seen or changed here.

### How the body filter behaves

- `filter(data_in, data_in_read, data_out, data_out_written)`; the output buffer was 64 KB in every call.
- **Buffering the whole body is allowed.** Consume the input, write nothing, return `ResponseFilterStatus::NEED_MORE_DATA`. When the response is complete CEF calls once more with empty input; write the result then, across several calls if it does not fit, and finish with `DONE`.
- **Streaming is allowed.** Write what you have and return `DONE` each time; you are called again for the next piece.
- The body may get shorter or longer. The page still sees the original `Content-Length` header (and `Content-Encoding: gzip`); nothing breaks, because the body is delivered as a stream, but scripts that compare the header with the length would notice.
- The Rust binding copies both buffers into `Vec<u8>` and back on every call. Fine for rule-named URLs; another reason not to filter everything.

So JSON pruning and HTML filtering are both possible. The spike prunes by parsing the buffered document; a truly incremental pruner is possible but not needed for API-sized bodies.

## What does not work: editing response headers

The plan's station 4 says "drop third-party `Set-Cookie`, add CSP from rules". Four ways were tried:

| Way | Result |
|---|---|
| `ResourceRequestHandler::on_resource_response`, calling `Response::set_header_by_name` | **No effect.** `Response::is_read_only()` is `1`. CEF's header says so: "The response object cannot be modified in this callback" |
| DevTools `Fetch.enable` at the response stage, then `Fetch.continueResponse` with new `responseHeaders` | **No effect.** The call succeeds (`{}`), the page still gets the original headers, with or without a resource handler on the request. CEF's own loader sits between DevTools and the page and restores the headers it saw |
| A `ResourceHandler` that loads the real resource itself with `urlrequest_create`, then replays status, edited headers and body | **Works.** Header removed, header added, and an added `Content-Security-Policy: script-src 'none'` was enforced |
| For CSP only: a body filter that puts `<meta http-equiv="Content-Security-Policy" …>` at the start of the document | **Works.** The inline script was blocked |

What follows:

- **Dropping cookies needs no header editing**: `CookieAccessFilter::can_save_cookie` is the mechanism.
- **Adding a policy** to a document a rule names: the `<meta>` route is the cheap one. It cannot express every directive (`frame-ancestors`, `sandbox`, reporting), which is fine for blocking scripts and frames.
- **Arbitrary response-header edits** need the replay handler. Its costs: the body is fetched by a request that is not attached to the tab (no browser or frame, so first-party context, cookie rules and cache partitioning differ), cookies are handled twice, the spike version buffers the whole body, and it is a second code path for loading. Use only for URLs a rule names. Open question O12 in [DECISIONS.md](../DECISIONS.md).

## Cost per request

Release build. The page fetches a 2-byte resource from the local server 2,000 times per mode, sequentially, modes interleaved; three runs. Mean time per request:

| Mode | ms per request | Compared with no handler |
|---|---|---|
| No `RequestHandler` at all (baseline) | 1.07 to 1.15 | |
| Handler asked, declines (`resource_request_handler` returns `None`) | 1.05 to 1.08 | nothing measurable |
| Handler attached, `on_before_resource_load` returns `CONTINUE` | 1.26 to 1.29 | **+0.2 ms** |
| … and two request headers edited | 1.32 to 1.36 | +0.25 ms |
| … verdict given asynchronously from another thread | 1.30 to 1.32 | +0.2 ms (the thread hop adds about 0.03) |
| … plus a pass-through body filter | 1.34 to 1.36 | +0.25 ms |
| Answered by a local stand-in | 0.72 to 0.73 | 0.4 ms **faster** than the network |
| Any of the above with the DevTools `Fetch` domain enabled | | a further **+0.35 to 0.4 ms on every request** that goes to the network |

Time spent inside Rust per call: `resource_request_handler` 1.6 µs, `on_before_resource_load` 13 µs (mostly converting the URL and headers from UTF-16).

Reading: calling into Rust costs microseconds. Attaching a `ResourceRequestHandler` costs about 0.2 ms of latency per request inside CEF itself (extra thread hops and cookie loading), whatever the handler then does. Declining costs nothing. An asynchronous verdict is as cheap as a synchronous one.

**Design consequence:** decide in `resource_request_handler` (it has the URL, runs on the IO thread, costs 1.6 µs) and return a handler only for requests that need blocking, redirecting, header edits or a filter. Do not attach a handler to every request just to add a header to all of them; use engine settings for global headers where they exist. And do not leave the DevTools `Fetch` domain enabled.

## Surprises

1. **`Accept-Language` cannot be set per request.** Setting it in `on_before_resource_load` is ignored; the server still got the engine's value. It comes from `Settings.accept_language_list` / `RequestContextSettings.accept_language_list`, or from the DevTools user-agent override (S4).
2. **`urlrequest_create` called directly inside `ResourceHandler::open` aborts the process** (exit code 3, nothing logged). Posted as a task to the IO or UI thread it works.
3. **Handling a DevTools message inside the observer callback is forbidden.** Sending another DevTools message from inside `DevToolsMessageObserver::on_dev_tools_message` trips a Chromium check (`base/observer_list.h`) and the run derails. Queue the message and handle it from a posted task.
4. **`CefStringList::clone()` on a list lent to a callback gives an empty list** (it copies the opaque handle). `resolved_ips` has to be read with `sys::cef_string_list_size` / `cef_string_list_value`.
5. **`ResourceHandler::read` and `UrlrequestClient::on_download_data` use raw pointers.** They need `unsafe`, which belongs in `renegade-engine-cef` anyway.
6. **Stand-in responses are not affected by DevTools interception**, and are faster than the network: CEF answers before the request leaves its own loader.

## Found in M2: tracking protection

Checked with `cef` `156.7.0+156.0.31`, a debug build, on a page of our own (`127.0.0.1` with frames and requests to `localhost`, a server logging every request's headers) and on two real sites.

- **CEF reports a request's full referrer and the page's policy.** `Request::referrer_url()` is the page's whole address whatever the policy; `referrer_policy()` says what Chromium will make of it as the request leaves: `REDUCE_REFERRER_GRANULARITY_ON_TRANSITION_CROSS_ORIGIN` (Chromium's default, origin only to other origins) for most pages, `NEVER_CLEAR_REFERRER` for `unsafe-url`, which sent `…/page?secret=1` to the other site. `set_referrer(origin, policy)` in `on_before_resource_load` sent the origin.
- **A request with a handler gets its cookies from CEF.** With Chromium's "block third-party cookies" preference set, DevTools said the third-party cookies were blocked (`UserPreferences`), and the server received them all the same, on exactly the requests Shield had attached a handler to; one without a handler arrived with none. CEF loads the cookies of a request it intercepts itself, through `CookieAccessFilter` (default: allow). Every handler that lets a request out must therefore decide its cookies.
- **No third-party cookie exception for a site.** `RequestContext::set_content_setting(None, top_level, COOKIES, ALLOW)` changed nothing: CEF builds the patterns from the two URLs and drops an empty requesting URL.
- **Preferences that work** on the tabs' context, set in `on_request_context_initialized`: `profile.cookie_controls_mode` 1 (third-party cookies blocked, for requests without a handler and for scripts: `document.cookie` empty and `hasStorageAccess()` false in the frame), `enable_do_not_track` (`DNT: 1`, `navigator.doNotTrack` "1"), `enable_a_ping` off (no ping sent). **Ignored**: `privacy_sandbox.m1.fledge_enabled` and `ad_measurement_enabled` (`joinAdInterestGroup` still joined); `--disable-features=InterestGroupStorage,Fledge,AdInterestGroupAPI,…,AttributionReporting,…` removed the APIs. `document.browsingTopics()` is gone from Chromium 156 ("deprecated and has been removed").
- **WebRTC's IP handling policy.** Chromium's default offered two host candidates under mDNS names (`….local`). `default_public_interface_only` offered none at all without a STUN server, so peers in one page could not connect. `default_public_and_private_interfaces` dropped the mDNS names and showed the machine's private and public addresses. Kept: the default (D26).
- **`set_url` in `on_before_resource_load` redirects a page** (a link to `https://www.google.com/url?q=…` arrived straight at the destination, and the address bar showed it) without the original request leaving.
- `adblock`'s `$removeparam` takes parameters off a page's address too, by exact name only; a rule with no type option never matches a page itself (`document`) for blocking, so the integrity allowlist is asked about a page as a frame.

## Found in M2: the body filter

Layer 3 built it into the browser (`crates/renegade-engine-cef/src/network.rs`, `BodyFilter`), checked with a local server under real names (`--host-resolver-rules`).

- **A main document's filter can finish before the page starts.** The app hears what the filter took out of a page's own document before or after `on_load_start`, so the ledger keeps a document's entry across that page's own start.
- **A plain reload takes subresources from the cache without asking.** After a pause and a resume, a script Shield refuses again came from the cache with no request handler asked; `Browser::reload_ignore_cache` asks about every request again, so Shield's pause and resume reload that way.
- **`adblock` matches no `||host:port/…` rule** against an address with that port; `||host^*/path^` does (the `^` takes the colon).

## Found in M2: addresses and aliases

Checked with `cef` `156.7.0+156.0.31` for M2 slice 14 (shield.md, layer 1's IP lists and CNAME uncloaking): the binding's API, and a debug build over DevTools on a site whose name is an alias (a CNAME) for another.

- **The resolver gives addresses, nothing else.** `RequestContext::resolve_host` answers through `ResolveCallback::on_resolve_completed(result, resolved_ips)`: a list of addresses. No alias chain, no canonical name, no time to live. Nothing else in the API resolves a name.
- **A request and its response carry no address.** `Request` and `Response` have no field for the server's address, and no network handler reports one.
- **DevTools gives the address after the fact.** `Network.responseReceived` has `remoteIPAddress` and `remotePort` once the response has arrived, and no field about aliases, also for a name that is one. Too late to decide about that request; it could only fill a cache for the next.
- **The aliases stay inside Chromium.** Its network service records a response's DNS aliases for its own subresource filter (`URLResponseHead.dns_aliases`, read in Chromium's source, not checked here ⚠); neither CEF nor DevTools passes them on. Getting them needs a CEF patch (M12's own build) or a resolver of our own.
- **So:** an address check works through Chromium's own resolver, in an asynchronous verdict (above: about 14 ms on a first lookup, under 1 ms cached). Whether the page's own lookup then reuses ours, or Chromium's host cache keeps them apart by site, was not checked ⚠. Uncloaking needs the alias chain, so a resolver of our own or a patch: decided in D33 (the patch, with M12).
- **What the lists do already.** EasyPrivacy carries some 35,600 first-party names known to be aliases for trackers, from AdGuard's cname-trackers data (20 tracking systems, among them Adobe, AT Internet, Criteo, Eulerian, Oracle and Webtrekk), and AdGuard's Tracking Protection list the same data: they block those names as written, with no lookup. The name lists hold some 470 `||a.b.c.d^` rules, which block an ad server reached by its address (tested). uBlock Origin's lists hold 42 `$ipaddress=` rules, which match the address a name resolves to (exactly, by prefix, by regular expression, or `lan`); `adblock` drops them whole (tested: none applies without its address), and uBlock Origin itself, in Chromium, applies them to addresses written in the URL only. Of the 42, 34 are `$doc` rules against scam pages (Shield does not block a page itself until it has a blocked page with a way through, rule 7), 4 use options `adblock` lacks (`strict3p`, `replace=`), and 4 would apply: scripts and XHR from malware and ad hosts at given addresses. Two of those 4 name any third-party script or any third-party XHR to some top-level domains, so every such request would wait for its name to resolve.

## Not covered here

- Requests from shared workers and service workers do not reach a `Client`'s handler at all. That was found in [S4](S4-injection-and-overrides.md): the handler must hang on the `RequestContextHandler`.
- WebSocket frames, and uploads (`PostData`).
- HTTP cache interaction with rewritten bodies (S8).
