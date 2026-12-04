# S7: Media

> Milestone M0 spike. Code: [`spikes/src/s7.rs`](../../spikes/src/s7.rs), page [`spikes/src/pages/s7.html`](../../spikes/src/pages/s7.html), clips in [`spikes/fixtures/media/`](../../spikes/fixtures/media/) (two seconds each, made with ffmpeg). Run: `cargo run -- --spike=s7 [--widevine] [--sites]` from `spikes/`.
> Checked on Windows 11 x64 with `cef` `156.7.0+156.0.31` (Chromium 156), stock CEF "minimal" distribution, November 2026.

## Result

**Confirms the known gap ([ARCHITECTURE §3](../ARCHITECTURE.md#3-web-platform-guarantee)) and sizes it.** The stock build plays the open codecs (VP8, VP9, AV1, Opus, Vorbis, MP3, FLAC, WAV), with hardware decoding for VP9 and AV1. It plays **no H.264, no HEVC, no AAC**, and so no video from sites that only serve those. Widevine is not in the build; Chromium's component updater can fetch it from Google, and then DRM works only with the open codecs.

## Codecs

Each clip was played for real (muted, `play()`, then checking that time and decoded frames advance), and the browser was asked three ways.

| Clip | `canPlayType` | Media Source | Media capabilities (1080p) | Plays |
|---|---|---|---|---|
| H.264 baseline + AAC (`.mp4`) | "" | no | no | **no** (`DEMUXER_ERROR_NO_SUPPORTED_STREAMS`) |
| H.264 high (`.mp4`) | "" | no | no | **no** |
| HEVC (`.mp4`, `hvc1`) | "" | no | no | **no** |
| VP8 + Vorbis (`.webm`) | probably | yes | no | yes |
| VP9 + Opus (`.webm`) | probably | yes | no (in WebM at 1080p) | yes |
| VP9 (`.mp4`) | probably | yes | yes, **hardware** | yes |
| AV1 (`.webm`) | probably | yes | yes, **hardware** | yes |
| AV1 (`.mp4`) | probably | yes | yes, **hardware** | yes |
| Theora (`.ogv`) | "" | no | no | no (Chromium removed it) |
| MPEG-4 Part 2 (`.mp4`) | "" | no | no | no |
| AAC (`.m4a`) | "" | no | no | **no** |
| MP3 | probably | yes | yes | yes |
| Opus (`.ogg`, `.webm`) | probably | WebM only | WebM only | yes |
| Vorbis (`.ogg`) | probably | no | no | yes |
| FLAC | probably | no | no | yes |
| WAV (PCM) | maybe | no | no | yes |
| AC-3, E-AC-3 (`.mp4`) | "" | no | no | no |
| ALAC (`.m4a`) | "" | no | no | no |

WebCodecs (`VideoDecoder`/`VideoEncoder.isConfigSupported`, asking for hardware): H.264 and HEVC neither decode nor encode; VP9 and AV1 both; VP8 encodes but has no hardware decoder.

The H.264, HEVC and AAC refusals are a build choice (`proprietary_codecs` off), not the hardware: the same machine reports hardware VP9 and AV1. Windows' own decoders are not used for them either.

## DRM

| Key system | Before | After asking the component updater |
|---|---|---|
| Widevine, H.264 in MP4 | refused | refused (no H.264 at all) |
| Widevine, VP9 in WebM | refused | **granted**, media keys created |
| Clear Key, VP9 | granted | granted |
| PlayReady | refused | refused |

- The stock build has no Widevine CDM. `root_cache_path` contains an empty `WidevineCdm/` folder.
- `chrome://components` (Chrome style) lists 22 components, all at version 0.0.0.0 on a fresh profile, Widevine among them. Pressing its "Check for update" (done by the spike through DevTools) downloaded **Widevine CDM 4.10.3112.0, 22 MB**, into `WidevineCdm/` within a minute, and EME granted Widevine in the same session without a restart. Left alone, no component had been fetched within the spike's runs of up to two and a half minutes.
- That download is a request to Google's component update service, which [ARCHITECTURE §12](../ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network) wants switched off. Getting Widevine therefore means either keeping the component updater for that one component (a listed connection with an off switch) or shipping the CDM ourselves, which needs Google's agreement.
- Not tested: services that require a Verified Media Path signature (Netflix, Disney+ and others refuse or cap the resolution for unsigned browsers). A CEF build is not VMP-signed.

## Video sites

`--sites`: each page loaded, fifteen seconds of waiting with autoplay allowed (`--autoplay-policy=no-user-gesture-required`), then every `<video>` element read.

| Site | Result | Why |
|---|---|---|
| YouTube (a public Blender film) | **Plays**: 13 s in, 407 frames, 640×360 | YouTube chose AV1 + Opus (its "stats for nerds" said `av01.0.08M.08 / opus`) |
| Vimeo (the same film) | **"Player error"**, video element never got data | Serves H.264 only |
| Twitch (front page stream) | **"This video is either unavailable or not supported in this browser"** | Live streams are H.264 only |
| TED (a talk page) | Did not start | Inconclusive: a consent banner and a Google pre-roll ad were in the way; TED serves H.264 |

YouTube needed one thing: in the EU it first shows a consent wall. The spike stored the "reject all" consent cookie before loading, which is what Cookie Monster's pre-answer plans to do ([shield.md](../specs/shield.md)). Without it the video does not start.

Not tested: sites that need an account (Netflix, X, Facebook), all of which also lean on H.264 and, for paid video, Widevine.

Checked later (Chromium 156, a debug build, signed out, Shield on and paused): an Instagram reel's `<video>` gets a progressive `.mp4` from Instagram's CDN whose sample entries are `avc1` and `mp4a` (H.264 and AAC; the address names a `dash_baseline` encode). The element stays at `readyState` 0 with no `error`, so the picture stays black and no sound plays. `MediaSource.isTypeSupported` and `canPlayType` refuse `avc1.4d401f` and `mp4a.40.2` and accept `vp09`, `av01` and Opus. Not Renegade's doing: it needs our own engine build with the proprietary codecs (M12, D36), and the codec licensing is the owner's decision.

## What this means for M12

The gap is wider than "many other video sites need H.264": live streaming (Twitch) and a large part of embedded and social video need H.264 and AAC, and HEVC is growing. For a general-purpose browser that is a daily-use problem, not an edge case, so M12 (our own CEF build with `proprietary_codecs` and `ffmpeg_branding=Chrome`) should move earlier than "after everything else" and the licensing question needs an answer before a public beta (D36: Windows' own decoders; the licence check stays M12's). Until then the README must say plainly which sites will not play.

## API names used

DevTools `Runtime.evaluate` and `Page.captureScreenshot`; `CookieManager::set_cookie`; switch `autoplay-policy`. In the page: `HTMLMediaElement.canPlayType`, `MediaSource.isTypeSupported`, `navigator.mediaCapabilities.decodingInfo`, `VideoDecoder`/`VideoEncoder.isConfigSupported`, `navigator.requestMediaKeySystemAccess`.
