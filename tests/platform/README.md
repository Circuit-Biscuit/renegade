# Platform checks

Run by hand before a release, on the sandboxed release build, the form that ships: `powershell -ExecutionPolicy Bypass -File scripts\build-sandboxed.ps1 -Release`, then run `target\sandboxed\release\renegade.exe`, or pass it as `-Exe` where a script takes one. Each item says what to do and what you should see.

## Idle network: Renegade sends nothing by itself

[ARCHITECTURE §12](../../docs/ARCHITECTURE.md#12-what-renegade-itself-sends-over-the-network) lists every connection Renegade makes on its own. An idle browser must make none beyond that list.

1. Build, then run, from the repository root (no administrator rights needed):

   ```powershell
   powershell -ExecutionPolicy Bypass -File tests\platform\idle-capture.ps1 -Minutes 10
   ```

   It starts Renegade with a fresh profile and leaves it idle on the new-tab page for 10 minutes, closes it, starts it again with the same profile, and waits another 10 minutes. Leave the window alone meanwhile. The whole run takes about 21 minutes.
2. It prints, for each run:
   - what Windows saw: TCP connections from Renegade's processes to other machines, and their UDP sockets, polled every second;
   - what Chromium's own net log recorded: every request, name lookup and socket of the engine.
3. **Pass** when "Windows saw" says *nothing* for the restart (on the first start: only the HTTPS connections of the list downloads below, until they close), and the net log shows only the lines the script lists under "What to expect":
   - On the first start only: Shield's default filter lists, `https://easylist.to/…`, `https://ublockorigin.github.io/…`, `https://pgl.yoyo.org/…` and `https://raw.githubusercontent.com/…` (StevenBlack's hosts), downloaded once for the new profile. A §12 row; off in Settings › Shield. The restart must not download them again.
   - `wpad:80` lookups: Windows' proxy auto-detection, while Windows' "Automatically detect settings" is on (its default). A §12 row.
   - `http://127.0.0.1:9/…`: the component updater, sent to a closed port on this machine (D20).
   - UDP connects to an address on port 443: Chromium's IPv6 check on the way to the wpad lookup. A UDP connect picks a route and sends no packet.
4. **Fail** on anything else: a host name, a URL, or a TCP or UDP address that is not this machine. Report it with the lines the script printed. The raw net log (`netlog-*.json` in the folder it names) is JSON: search it for the address to find the request and what made it.

The raw files name this machine's addresses and paths: never commit them.

What this cannot see: a connection made and closed between two polls by a process outside the engine's network stack. A packet capture (`pktmon`, `netsh trace`) sees those too, but needs administrator rights. Before the public beta, run the idle check once more while a packet capture runs as administrator (`pktmon start --capture`, then `pktmon stop` and `pktmon etl2pcap PktMon.etl`), and hold the capture to the same list (the owner's choice, 2026-11-24).

## Our engine reports what it should

On a build made with our own CEF (`CEF_PATH` at `scripts\build-engine.ps1`'s output, [engine-build.md](../../docs/specs/engine-build.md)):

```powershell
powershell -ExecutionPolicy Bypass -File tests\platform\engine-check.ps1 -Exe target\sandboxed\release\renegade.exe
```

It opens https://example.org/ in a fresh profile and asks the engine, through DevTools, what it supports. **Pass** when every line says `pass` (exit code 0): today H.264, AAC and HEVC playable, VP9, AV1 and Opus still there; each engine patch adds its own rows. On the stock engine, `-Stock` must pass instead.

## The page takes the mouse after the window was hidden

[S6, "The shell's input window"](../../docs/spikes/S6-shell-ui.md#the-shells-input-window-m1-follow-up): after the window was minimized or covered, the page must still take clicks and the wheel.

```powershell
powershell -ExecutionPolicy Bypass -File tests\platform\tab-input.ps1 -Exe target\sandboxed\release\renegade.exe
```

It starts Renegade with a fresh profile, minimizes and restores it, covers it with another window and uncovers it, and asks Windows each time which window gets the mouse in the page. It sends no input, and takes about 20 seconds. **Pass** when it prints "All 3 checks passed". Run it with the display on and the screen unlocked: Chromium treats every window as hidden otherwise, the shell then lays out no page, and the first check fails for that alone. With the display off it does not run, and exits with 2.

## Web platform: everything Chrome runs, at full speed

[ARCHITECTURE §3](../../docs/ARCHITECTURE.md#3-web-platform-guarantee): no Renegade feature may take a web capability away or slow it down. Start the sandboxed build with a fresh profile (`target\sandboxed\release\renegade.exe --profile=profile\platform`) and open each page in its own tab. These pages are on the live web, so this list is for a person before a release, never for CI. Until M2, sites show their cookie banners: answer them.

| # | Open | Pass when |
|---|---|---|
| 1 | `chrome://gpu` | Canvas, Compositing, Rasterization, Video Decode, WebGL and WebGPU say **Hardware accelerated**; under Driver Information, **Sandboxed** is true |
| 2 | `chrome://sandbox` | Every Renderer row is **Lockdown** with integrity **S-1-16-0 Untrusted**; the GPU row is sandboxed (**Limited**, **Low**). The Network Service is not sandboxed: Chromium's default on Windows |
| 3 | `https://webglreport.com/?v=2` | "This browser supports WebGL 2", and the real GPU is named under Unmasked Renderer (the truth until personas, M3) |
| 4 | `https://webgpu.github.io/webgpu-samples/?sample=rotatingCube` | A cube turns smoothly; no error box |
| 5 | `https://threejs.org/examples/#webgl_animation_keyframes` | The scene animates smoothly; its FPS counter (top left) is near the screen's refresh rate |
| 6 | `https://playground.babylonjs.com/` | The default scene renders; the FPS counter (bottom right) is near the screen's refresh rate |
| 7 | `https://www.shadertoy.com/` | The shader on the front page plays |
| 8 | `https://play.unity.com/` → **Play** on any game | It loads past the Unity logo and plays (a Unity WebGL build) |
| 9 | `https://webrtc.github.io/samples/src/content/datachannel/basic/` | **Start**, type something, **Send**: the text shows under Receive (WebRTC, no camera needed). With a camera, `…/peerconnection/pc1/`: Start, Call, and both videos show |
| 10 | `https://googlechromelabs.github.io/web-audio-samples/` → any demo | Sound plays after you click it (WebAudio; pages may not start sound before a click) |
| 11 | `https://w3c.github.io/webcodecs/samples/image-decoder/animated-gif-renderer.html` | The GIF animates and the text lists its frames (WebCodecs) |
| 12 | `https://squoosh.app/` → open a large picture and compress it | It compresses (WebAssembly with threads). In DevTools (F12), the console answers `crossOriginIsolated` with `true` |
| 13 | `https://www.youtube.com/` → any video | It plays (AV1 or VP9). Vimeo and Twitch do not play yet: no H.264 in the stock engine (O3, M12) |

Write down what failed, with the URL and what the page showed, in the release pull request.

## Identity protection costs drawing nothing

[docs/specs/personas.md](../../docs/specs/personas.md) (Acceptance; rule 8): identity layer 2 may add work to read-backs and info queries, never to drawing. `identity-perf.html` times the same WebGL and WebGPU work (20,000 WebGL draw calls, 10,000 `getParameter` calls, 20 read-backs of 512 × 512, 2,000 WebGPU render passes; the best of five runs each) and puts the results in its title as JSON. From the repository's root, serve it (`python -m http.server 8792 --bind 127.0.0.1`), start Renegade with `"--host-resolver-rules=MAP *.test 127.0.0.1:8792"`, `--unsafely-treat-insecure-origin-as-secure=http://perf.test` (WebGPU wants a secure context) and `--disable-features=CalculateNativeWinOcclusion`, open `http://perf.test/tests/platform/identity-perf.html`, note the table, then **Tell this site the truth** (hardware) on its identity card, which reloads it with identity off, and note the table again. Twice each.

Pass when draw calls and render passes differ by no more than the runs differ among themselves, the page shows a made-up card name with identity on and the real one with it off, and WebGPU's `maxBufferSize` is the same both ways. Read-backs cost more with identity on (a pass over the pixels read); `getParameter` may cost a little more.

Run in M3 (debug build, a 16-core machine with a discrete graphics card), milliseconds, on / off: draw calls 4.4, 3.0 / 3.3, 3.9; render passes 27.7, 35.2 / 29.4, 27.9; `getParameter` 919, 1166 / 790, 971 (the native renderer-name query alone costs about 80 to 100 µs a call); read-backs 59, 66 / 27, 56; `maxBufferSize` the same; the made-up card, then the real one.
