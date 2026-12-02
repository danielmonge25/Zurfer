# Changelog

All notable changes to Zurfer are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2026-12-02

First release.

### Added

- Tabs: compact tab row, new / close / switch / reopen-closed (session only),
  Ctrl+T, Ctrl+W, Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+1..9, Ctrl+Shift+T, middle
  click to close; links that open a new window open in a new tab.
- Background tabs are suspended after 2 minutes and unloaded after 10
  (reloaded on click); tabs playing sound are left alone.
- A site's cookies, storage and cache are cleared when its last tab closes.
- Shield button: click to turn blocking off for the current site (session
  only).
- App icon and version information.
- Release workflow: portable zip with SHA-256 checksums and a generated
  third-party licence list, built by GitHub Actions on version tags.
- Neo-minimal toolbar: back / forward / reload (stop while loading), rounded
  address pill showing a clean address, teal loading line, shield with the
  blocked count, title bar coloured to match (Windows 11).
- Ad and tracker blocking (adblock-rust): EasyList, EasyPrivacy, EasyList
  Cookie and uBlock Origin lists compiled in at build time; network
  blocking, element hiding, uBlock Origin scriptlets, ad pop-ups dropped.
- Address bar with DuckDuckGo search.
- Private by default: InPrivate engine mode, temporary profile wiped on exit
  and after crashes, no password saving or autofill, strict tracking
  prevention.
- HTTPS-only with a "continue over HTTP" page; tracking parameters removed
  from addresses.
- Phase 0: engine evaluation of WebView2 (wry) and Servo
  (`docs/phase0-engine-evaluation.md`).
