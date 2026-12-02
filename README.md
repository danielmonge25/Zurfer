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
(DuckDuckGo) in the address pill and press Enter.

The look is neo-minimal and dark (it follows the Windows light/dark setting):
one graphite surface from title bar to toolbar, back / forward / reload as
thin icons from Windows' own icon font, a rounded address pill, a teal
loading line, and a shield showing how many requests were blocked on the
page. It is all native Win32 drawing: the whole toolbar adds about 9 KB and
uses no CPU when idle.

| Key | Action |
|---|---|
| Ctrl+L, Alt+D, F6 | Go to the address bar |
| Enter / Esc (in the bar) | Go / cancel |
| Alt+Left, Alt+Right | Back, forward |
| F5, Ctrl+R | Reload |
| Ctrl+F | Find in page |
| Ctrl + / Ctrl − / Ctrl 0 | Zoom |

Already in place:

- **Ad and tracker blocking** with [adblock-rust](https://github.com/brave/adblock-rust)
  and EasyList, EasyPrivacy, EasyList Cookie and uBlock Origin's lists:
  network blocking, element hiding, and uBlock Origin's scriptlets against
  anti-adblock tricks. Pop-up windows to ad networks are dropped. The shield
  in the toolbar shows how many requests were blocked. Lists are compiled into the
  binary at build time ([lists/](lists/README.md)); scores 97/100 on
  adblock-tester.com.
- **Private:** InPrivate engine mode (cookies and site data in memory only),
  temporary profile deleted on exit (and after a crash, on next start), no
  password saving or autofill, Edge tracking prevention at "strict".
- **HTTPS-only** with a one-click "continue over HTTP".
- **Tracking parameters** (`utm_*`, `fbclid`, `gclid`, ...) removed from every
  address.

Size and memory (release build, Windows 11): `zurfer.exe` 5.8 MB, of which
3.4 MB is the compressed filter lists; idle RAM 11 MB for Zurfer's process
plus ~62 MB for the WebView2 engine.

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

Refresh the bundled filter lists with `sh scripts/update-lists.sh` (needs
`curl` and Python), then rebuild.

## Benchmarks

_Published from Phase 3 (startup time, idle RAM, RAM with 10 sites, binary
size)._

## License

[MPL-2.0](LICENSE).
