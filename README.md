# Zurfer

A minimalist, open-source desktop web browser for plain web browsing.

When Zurfer closes, everything is gone: no history, no cookies, no cache, no trace.

> **Status: Phase 0 (engine evaluation).** No usable browser yet. The
> recommended engine is WebView2 via `wry`; see
> [docs/phase0-engine-evaluation.md](docs/phase0-engine-evaluation.md).

## What Zurfer is

- A small, fast browser that blocks ads and trackers by default.
- Private by design: browsing data lives in memory only and is wiped on exit.
- Keyboard-first, with a single toolbar and compact tabs.

## What Zurfer is not

No accounts, sync, password manager, bookmarks, extensions, saved history,
session restore, auto-update, telemetry, built-in AI, wallets, VPN or bundled
services. These are deliberate non-goals.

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
