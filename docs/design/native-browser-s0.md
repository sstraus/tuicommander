# Native Browser tab — Step 0 spike results

Story 3241-2905. Plan: `plans/native-browser-tab.md` (Step 0). Throwaway harness (not committed): Node raw CDP over `--remote-debugging-pipe`, run once on 2026-11-29.

## Environment

| Item | Value |
|---|---|
| Browser | Microsoft Edge 158.0.4370.45 (`Edg/158`, headless UA `HeadlessChrome/158`), installed at `/Applications/Microsoft Edge.app` |
| Chrome / Chromium / Brave | not in `/Applications` (checked each path) |
| Host | macOS 27.2.1, Apple M4 Max |
| Flags | `--headless=new --remote-debugging-pipe --user-data-dir=<worktree>/.tmp/... --site-per-process --disable-renderer-backgrounding --disable-background-timer-throttling --disable-backgrounding-occluded-windows` |
| Page | 1440x900, DPR 2 (`Emulation.setDeviceMetricsOverride`), JPEG q70, `everyNthFrame` 1, one ack per frame |
| Platforms | macOS only. Windows and Linux are **unmeasured** (no machine) |

## Results

| # | Item | Result | Numbers / evidence |
|---|---|---|---|
| 1 | chromey 2.58 with `--remote-debugging-pipe` | **FAIL (by design), use port 0** | chromey 2.58.2 transport is WebSocket only (`conn.rs`: `tokio_tungstenite::WebSocketStream`); `BrowserConfig::launch` appends `--remote-debugging-port=<port>` and reads the ws URL from stderr or `DevToolsActivePort`. No pipe transport exists. Raw pipe works with Edge 158 (all rows below used it). Not re-run: the existing port 0 + `DevToolsActivePort` path on Edge. Trade-off: the port is a loopback socket without a token; the pipe is private to the parent |
| 2 | Input to frame latency | **PASS** | click p50 7.2 ms, **p95 11.2 ms** (n=35, 0 misses); keypress p50 7.3 ms, **p95 26.2 ms** (n=35, 0 misses). Measured send to first changed frame at the harness; excludes relay to the WebView and decode |
| 3a | Browser CPU, idle, screencast on | **PASS** | 0 to 1 frames in 8 s on a static page: no frames when nothing changes. Whole process tree 5 to 14 % of one core, but the same 13.7 % without screencast on a blank page (8.2 % with): dominated by Edge background work (EdgeUpdater child processes, startup tasks), not by the screencast |
| 3b | Browser CPU, scrolling a real page | **PASS** | website landing page (7814 px tall), wheel events every 35 ms for 6 s: **40.9 % of one core**, 215 frames (about 36 fps) |
| 3c | WebView decode with `createImageBitmap` | **PARTIAL** | Measured in headless Edge (not WKWebView): 1440x900 JPEG decode p50 1.9 ms, **p95 3.7 ms**; `drawImage` p50 0.4 ms. `drawImage` plus `getImageData` readback p95 47.8 ms (forced GPU sync, not a real draw path). **WKWebView decode is unmeasured**: needs the Tauri webview |
| 3d | Frame size at DPR 2 | **FINDING** | Frames arrive 1440x900 (`deviceWidth` 1440) although `maxWidth` 2880 and DPR 2 were set: output is CSS pixels, so a Retina canvas would be upscaled. Not investigated further. Needs a tune step (for example DPR 1 viewport of 2x size, or periodic `Page.captureScreenshot`) |
| 4 | Native `<select>` popup in screencast | **FAIL** | After a click the select shows focus but the dropdown list is absent from every frame (`select-open.jpg` inspected). Needs a custom picker (read options through DOM, draw overlay, set value by script) |
| 5 | IME | **PASS** | `Input.imeSetComposition` "に" then "日本" updated the field preedit; `Input.insertText` committed "日本". Value read back as "日本" |
| 6 | Cross-origin iframe | **PASS** | Iframe on another origin became its own `iframe` target (`--site-per-process`); its content is in the parent frame; a CDP click inside it reached the child with `isTrusted` true |
| 7 | Frames from a non-focused target | **FAIL by default, fixed by emulation** | A second `Target.createTarget` (also with `background:true`) leaves the first target `visibilityState` hidden, `hasFocus` false: **0 frames in 5 s** while its DOM changed. `Emulation.setFocusEmulationEnabled{enabled:true}` per target: visible, focused, frames flow again (2 to 3 frames per change), including on a background-created target. Each tab session must enable it |
| 8 | macOS editing shortcuts | **PASS with `commands`** | Cmd+A without `commands`: selection stayed [0,0]. With `commands:["selectAll"]`: [0,33]. `copy` and `paste` need `commands` too (bare Cmd+V pasted nothing) |
| 9 | Headless clipboard vs OS clipboard | **SEPARATE** | `commands:["copy"]` then `["paste"]` round-trips inside the browser (true), but `pbpaste` was unchanged: headless Edge does not touch the OS clipboard. The tab must bridge it (read selection on copy, `Input.insertText` on paste) |

## Decision: PROCEED, with tuning items

Latency, CPU and input work. The blockers are known and have fixes, none needs a different architecture:

1. Use port 0 + `DevToolsActivePort` with chromey (no pipe in chromey), or a small own pipe transport if the loopback port is unacceptable.
2. Enable focus emulation on every attached target.
3. Draw `<select>` ourselves.
4. Bridge the OS clipboard.
5. Resolve DPR 2 sharpness (frames are 1x), then measure WKWebView decode in the real tab.
6. Re-run on Windows and Linux (unmeasured).

## Retina sharpness (story 3245-c1c4, measured 2026-11-29, Edge on macOS)

Canvas 800x500 CSS px at DPR 2, JPEG q70, 30 frames each (`browser/screencast_probe_tests.rs`, `retina_probe`):

| Approach | Page sees | Frame | Avg JPEG | Verdict |
|---|---|---|---|---|
| Per-page override DSF 2, `maxWidth` 1600 or 4000 | 800x500 @2 | **800x500** | 3.4 KB | blurry on Retina (CSS-pixel frames) |
| Override 1600x1000 DSF 1 | 1600x1000 @1 | 1600x1000 | 10.4 KB | sharp but the page lays out at 2x width: wrong |
| Browser-wide `--force-device-scale-factor=2`, override 800x500 with DSF 0 | 800x500 @2 | **1600x1000** | 11.4 KB | **chosen**: correct layout, physical pixels |

~30 fps in all cases. `max_width/max_height` = CSS size x min(dpr, 2) shrinks frames for a 1x display. Frames cost ~3.4x the bytes of the 1x frame. 

## WKWebView decode p95 in the real Browser tab (story 3245-c1c4, measured 2026-11-30)

Method: `make agent-test` build of branch `chore/3245-decode-p95`, Browser tab on a local page with a continuously animated canvas (60 moving rectangles, rAF). `perfDebug` on; `frameCanvas.ts` records `createImageBitmap` (decode) and `drawImage` durations per drawn frame (`frameDecodeStats.ts`, read with `window.__TUIC__.browserFrameStats()`).

| Item | Value |
|---|---|
| Hardware | Apple M4 Max, macOS 27.2.1, built-in Retina display, WKWebView (Tauri) |
| Canvas | 2180x1450 px = 1090x725 CSS px at DPR 2 |
| Frames | n = 1202 (about 20 s of continuous motion) |
| Decode p50 / **p95** | 5 ms / **6 ms** (`createImageBitmap`, JPEG) |
| Draw p50 / p95 | 0 ms / 0 ms (below timer resolution) |

`performance.now()` in WKWebView has 1 ms resolution, so values are whole milliseconds. The p95 is well inside the 33 ms budget of a 30 fps stream. The agent-test window is hidden with background throttling disabled, so paint compositing is not part of this number.
