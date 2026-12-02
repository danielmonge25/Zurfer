# Architecture

One binary crate, a few files. Splitting into crates would add boilerplate
without benefit at this size; `shield` and `url` have no platform code and
could move out unchanged if that changes.

## Shape

```
src/
  main.rs     window, tabs, event loop, background-tab freezing, profile wipe
  toolbar.rs  the chrome: tab row + toolbar, custom-drawn Win32/GDI
  win.rs      WebView2 glue: events, shortcuts, request blocking, scripts
  shield.rs   ad/tracker blocking with adblock-rust (no platform code)
  url.rs      address input, tracking-parameter removal, HTTPS upgrade
  config.rs   config.toml reader/writer (no platform code)
  updater.rs  weekly filter-list download (WinHTTP) and compile, in a thread
  reader.js   reader mode, injected into the page on demand
build.rs      compiles + deflates lists/, draws and embeds the icon
lists/        bundled filter lists (see lists/README.md)
scripts/      list updates, scriptlet extraction, licence list, benchmark
installer/    Inno Setup script for the per-user installer
poc/          Phase 0 proofs-of-concept (kept for reference)
```

Each tab is a WebView2 controller in one shared environment, so all tabs
share the engine's browser and GPU processes; renderer processes follow
Chromium's site isolation. Engine callbacks touch only a small per-tab
`Page` record, borrowed briefly, because WebView2 can call back while the
app is busy (for example while it creates a tab).

## Data that may touch disk

Only three things, by design:

1. `config.toml` (settings, human-readable), only when the user changes one
2. Downloads, in the folder the user picks
3. Filter lists: bundled in the binary; the weekly update writes one
   compiled file, `%APPDATA%\Zurfer\listsilters.dat`

Everything else lives in memory. The engine runs in **InPrivate** mode with a
temporary profile folder under `%TEMP%`; it is deleted on exit and any
leftover from a crash is deleted on the next start. Session history,
closed-tab stack and the downloads list are Rust structures in RAM.

## Request path

Every request the engine makes goes through WebView2's `WebResourceRequested`
event (all sources: frames, workers) into `shield`, which answers *block* or
*allow* in well under 0.5 ms (unit-tested in release builds). Navigations also pass through `shield`'s URL
cleaner (tracking parameters) and the HTTPS-only check before they start.

## Processes

Zurfer's own process is small (2.7 MB idle in Phase 0); the WebView2 runtime
runs its browser, GPU and sandboxed renderer processes. Renderer processes
are capped (default 4) to trade isolation against RAM; background tabs are
suspended after 2 minutes and unloaded after 10.
