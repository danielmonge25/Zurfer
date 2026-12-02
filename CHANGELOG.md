# Changelog

All notable changes to Zurfer are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- Ad and tracker blocking (adblock-rust): EasyList, EasyPrivacy, EasyList
  Cookie and uBlock Origin lists compiled in at build time; network blocking,
  element hiding, uBlock Origin scriptlets, ad pop-ups dropped; blocked count
  in the window title.
- Browser window with a native address bar (search with DuckDuckGo),
  Ctrl+L / Alt+D / F6 to focus it.
- Private by default: InPrivate engine mode, temporary profile wiped on exit
  and after crashes, no password saving or autofill, strict tracking
  prevention.
- HTTPS-only with a "continue over HTTP" page; tracking parameters removed
  from addresses.
- Phase 0: engine evaluation of WebView2 (wry) and Servo, with
  proofs-of-concept, a shared privacy self-test and a benchmark script.
  See `docs/phase0-engine-evaluation.md`.
- Repository setup: MPL-2.0 licence, CI (build, lint, test, size report),
  `cargo deny` licence and advisory checks, community files.
