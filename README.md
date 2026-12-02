# Zurfer

A minimalist, open-source desktop web browser for plain web browsing.

When Zurfer closes, everything is gone: no history, no cookies, no cache, no trace.

> **Status: early Phase 1.** A working single-window browser with an address
> bar. Built on WebView2 via `wry`
> ([why](docs/phase0-engine-evaluation.md)). Not released yet.

## What Zurfer is

- A small, fast browser that blocks ads and trackers by default.
- Private by design: browsing data lives in memory only and is wiped on exit.
- Keyboard-first, with a single toolbar and compact tabs.

## What Zurfer is not

No accounts, sync, password manager, bookmarks, extensions, saved history,
session restore, auto-update, telemetry, built-in AI, wallets, VPN or bundled
services. These are deliberate non-goals.

## Using Zurfer

`zurfer.exe [address]` opens one window. Type an address or a search
(DuckDuckGo) in the bar and press Enter.

| Key | Action |
|---|---|
| Ctrl+L, Alt+D, F6 | Go to the address bar |
| Enter / Esc (in the bar) | Go / cancel |
| Alt+Left, Alt+Right | Back, forward |
| F5, Ctrl+R | Reload |
| Ctrl+F | Find in page |
| Ctrl + / Ctrl − / Ctrl 0 | Zoom |

Already in place: InPrivate engine mode (cookies and site data in memory
only), temporary profile deleted on exit (and after a crash, on next start),
HTTPS-only with a one-click "continue over HTTP", tracking parameters
(`utm_*`, `fbclid`, `gclid`, ...) removed from every address, Edge tracking
prevention at "strict", no password saving or autofill.

## Privacy guarantees

_Filled in from Phase 1 onwards, each one backed by an automated test._

## Network requests Zurfer itself makes

_Filled in from Phase 1 onwards. The goal: filter-list updates only, and they
can be switched off._

## Building

Requirements (Windows 10/11 x64): Rust stable (MSVC toolchain), Visual Studio
Build Tools with the C++ workload, and the Windows 11 SDK.

```sh
cargo build --release
```

## Benchmarks

_Published from Phase 3 (startup time, idle RAM, RAM with 10 sites, binary
size)._

## License

[MPL-2.0](LICENSE).
