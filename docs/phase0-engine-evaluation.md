# Phase 0: engine evaluation

> The proofs-of-concept, self-test and benchmark referenced below (`poc/`)
> were removed after Phase 0 to keep the repository small. They remain in
> git history, e.g. at tag `v0.3.1`.

**Recommendation: WebView2 via `wry`.** It passes all four hard
requirements, renders all 10 test sites, keeps Chromium's sandbox, and
Zurfer's own process uses 2.7 MB at idle. Servo also passes the four
requirements, but on Windows it runs web content without any sandbox, breaks
3 of 10 popular sites, and its binary is ~120× larger.

Measured on 2026-12-01: Windows 11 Pro 26200, Ryzen 5 5600X, RTX 4060 Ti,
2560×1440. WebView2 Runtime 158.0.4370.45, wry 0.58.2, Servo 0.8.0 (crates.io).
Release builds: `opt-level = "z"`, LTO, `codegen-units = 1`, `panic = "abort"`,
stripped.

## Results

| | WebView2 (wry) | Servo |
|---|---|---|
| **1. Block network requests** | ✅ `WebResourceRequested`, all sources (frames, workers) | ✅ `WebViewDelegate::load_web_resource` |
| **2. Cookies + storage in memory only** | ✅ InPrivate mode (see below) | ✅ no `config_dir` = no persistence; IndexedDB off by default (`dom_indexeddb_enabled = false`) |
| **3. CSS injection** | ✅ document-created script inserts a `<style>` | ✅ `UserContentManager::add_stylesheet` |
| **4. Temp profile deleted on exit** | ✅ released ~instantly, deleted | ✅ (writes no profile at all) |
| Binary size | **0.49 MB** (engine ships with Windows) | **60.8 MB** (engine built in) |
| Startup (spawn → first page loaded, median of 5) | **397 ms** | 605 ms |
| Idle RAM, blank page: Zurfer process | **2.7 MB** | 73.1 MB (engine runs inside it) |
| Idle RAM, blank page: engine processes | 61.7 MB (6 processes) | 0 (single process) |
| Idle RAM total | **64.4 MB** | 73.1 MB |
| Idle CPU | 0 ms / 5 s | 0 ms / 5 s |
| Sites working (of 10) | **10** | 7 |
| RAM, 7 sites both render (sum of single-site runs) | **1,944 MB** | 2,208 MB |
| Sandbox on Windows | ✅ Chromium sandbox | ❌ none |
| Follows Windows dark mode | ✅ | ❌ |

RAM is private working set (Task Manager's "Memory" column). The 300 ms
startup target is measured to *first page loaded*, so the window itself
appears earlier; we will measure "usable window" precisely in Phase 1.

### Site compatibility

Each site was loaded fresh, given 12 s, then captured.

| Site | WebView2 | Servo |
|---|---|---|
| wikipedia.org | ✅ | ✅ |
| youtube.com | ✅ | ❌ network error (`client error (SendRequest)`) |
| github.com | ✅ | ❌ blank page, never finishes loading |
| reddit.com | ⚠️ renders, but showed a reCAPTCHA challenge | ✅ |
| amazon.com | ✅ | ✅ |
| nytimes.com | ✅ | ❌ blocked as a bot |
| duckduckgo.com | ✅ | ✅ |
| bbc.com/news | ✅ | ✅ |
| stackoverflow.com | ✅ | ✅ |
| maps.google.com | ✅ | ✅ |

Screenshots: [WebView2](phase0/sites-wry.jpg), [Servo](phase0/sites-servo.jpg).
Reddit's challenge is likely its response to a brand-new profile with no
cookies; it is worth re-checking once the real user-agent and filter lists
are in place.

## How the requirements were tested

Both PoCs run the same self-test (`poc/common/selftest.rs`). A local HTTP
server serves a page that receives a **1-year persistent cookie**, writes
localStorage and IndexedDB, loads `/ads/tracker.js` (must be blocked), and
contains `.ad-banner` (must be hidden). The page reports back over HTTP.
After the engine shuts down, the test scans the profile folder, plus every
file modified during the run under `%LOCALAPPDATA%`, `%APPDATA%` and
`%TEMP%`, for the marker strings, then deletes the profile.

| Check | WebView2 | WebView2, private OFF (control) | Servo |
|---|---|---|---|
| Tracker reached the server | no | no | no |
| Ad element hidden | yes | yes | yes |
| Cookie / localStorage / IndexedDB worked | yes / yes / yes | yes / yes / yes | yes / yes / **unsupported** |
| Marker files in profile | **none** | localStorage, IndexedDB, HTTP cache | **none** |
| Marker files elsewhere on disk | none | none | none |
| Profile deleted | yes | yes | yes |

The control run proves the scan detects real leaks. Chromium encrypts cookie
values on disk, so cookies were also checked directly in SQLite: with
InPrivate, `Cookies` and `History` exist as **empty** databases (0 rows);
without it they contain the cookie and both visited URLs. The empty files
live in the temp profile and are deleted on exit.

Reproduce: `zurfer-poc-wry --selftest [--no-private]`,
`zurfer-poc-servo --selftest`, and `powershell -File poc/bench.ps1 -Exe <exe> -Name <name>`.

## Why WebView2

1. **Safety (priority 2).** Servo's content processes run unsandboxed on
   Windows: `servo-constellation`'s `sandboxing.rs` only uses the `gaol`
   sandbox on Linux/macOS. Its default is single-process, so a renderer bug
   runs with Zurfer's full privileges. WebView2 gives us Chromium's
   battle-tested sandbox and site isolation for free, patched by Microsoft.
2. **RAM (priority 1).** Zurfer's own process is 2.7 MB versus 73 MB. Engine
   totals are similar at idle, and WebView2 used *less* on real sites,
   despite running a sandboxed multi-process model.
3. **Compatibility.** 10/10 versus 7/10. A browser that breaks GitHub and
   YouTube is not usable for "plain web browsing".
4. **Size and speed.** 0.49 MB versus 60.8 MB; 397 ms versus 605 ms to first
   page. `opt-level = "z"` beats `"s"` (504 KB vs 549 KB) with no measurable
   speed cost, since the heavy work is in the engine; we keep `"z"`.
5. **Simplicity.** Servo needs 5-minute rebuilds and a large, fast-moving
   embedding API; wry is small and stable.

## Trade-offs and risks of WebView2 (for Phase 1)

- **Not fully Rust, not ours.** The engine is Microsoft's Chromium build. We
  depend on its update cadence (good: security fixes arrive via Windows).
- **Windows-only engine.** wry maps to WebKitGTK on Linux and WKWebView on
  macOS; the `engine` trait keeps that door open, but per-platform privacy
  features differ.
- **Microsoft diagnostic data.** The WebView2 runtime itself may send
  diagnostic data governed by the user's Windows privacy settings, which an
  app cannot fully switch off. wry already disables SmartScreen
  (`msSmartScreenProtection`). **Phase 1 will do a network capture of an
  idle and a browsing session and document every request in the README.**
- **Third-party cookies.** WebView2 has no direct switch. Plan: (a) test
  Chromium command-line flags and `PreferredTrackingPreventionLevel = Strict`;
  (b) guaranteed fallback: strip `Cookie` headers from cross-site requests in
  the interception handler we already have, and clear cookies by domain via
  `ICoreWebView2CookieManager`.
- **Per-site wipe when the last tab closes.** All tabs share one in-memory
  InPrivate profile. Plan: clear that site's cookies via the cookie manager
  and its storage via the DevTools Protocol `Storage.clearDataForOrigin`.
- **DNS-over-HTTPS.** Not exposed by the WebView2 API; it needs Chromium
  flags, to be verified in Phase 2. Fallback: document the system DoH setting
  in Windows 11.
- **Cache.** In InPrivate the HTTP cache stays in memory: the
  `Cache/Cache_Data` folder is created but stays **empty** (with InPrivate
  off it holds the page). Anything else is in the temp profile, deleted on
  exit and wiped on next start after a crash.
- **Renderer process cap** via `--renderer-process-limit`; **tab freezing**
  via `TrySuspend`; **unloading** by destroying the controller.

## What Servo would need to be viable

A Windows sandbox for content processes, GitHub/YouTube compatibility,
IndexedDB on by default, and a much smaller binary. Worth re-evaluating
yearly; the `engine` trait keeps a future switch possible.
