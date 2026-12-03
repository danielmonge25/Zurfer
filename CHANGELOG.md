# Changelog

All notable changes to Zurfer are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.0.0] - 2026-12-03

First stable release.

### Fixed

- Sign-in and payment pop-ups work: sized pop-ups open as real pop-up
  windows that keep `window.opener` (tested with an opener/postMessage
  round trip); plain new-window links still open as tabs.
- After a download, the address bar shows the page you are on, not the
  download link.
- Address completion is safe with any text (no byte-slicing across
  characters).

### Added

- Clear message when the WebView2 Runtime is missing (opens its download
  page) and a message box instead of a silent exit on unexpected errors.
- Works on older WebView2 runtimes (request filter fallback); missing
  optional engine features degrade instead of crashing.
- Fuzz-style tests: 20,000 random inputs through address handling, 5,000
  through the settings parser, 3,000 through completion; never panics.
- README screenshots and a known-limitations section.

## [0.4.4] - 2026-12-03

### Added

- Reorder tabs: drag a tab to a new place, or move the current tab with
  Ctrl+Shift+PgUp / Ctrl+Shift+PgDn.

## [0.4.3] - 2026-12-03

### Changed

- Removed the teal accent line on the active tab: simpler look. The active
  tab still merges into the toolbar; inactive tabs keep thin dividers.

## [0.4.2] - 2026-12-03

### Changed

- Menus (the ... menu and the shield menu) are drawn in Zurfer's own
  style: graphite background, rounded highlight, teal checkmarks, dimmed
  shortcuts, roomier rows. Still native menus (keyboard, submenus).
- The active tab has a teal accent fading along its top edge; inactive tabs
  are separated by thin dividers.

## [0.4.1] - 2026-12-03

### Added

- New-tab page: the Zurfer mark, a large clock and the date, centered.
  Built in (about 1 KB), no network, follows the theme, updates once a
  minute (no idle CPU).

### Fixed

- Built-in pages no longer blank the address pill while loading.

## [0.4.0] - 2026-12-02

### Added

- Burn (Ctrl+Shift+Del, menu, `> burn`): close all tabs and forget the
  whole session without restarting; old profiles are wiped in the
  background.
- Isolated tabs (Ctrl+Shift+N): own engine profile, shares nothing, wiped
  on close; marked with a lock.
- Command bar in the address pill (`> reader`, `> burn`, `> lite`, ...) and
  site-search prefixes (`w`, `yt`, `gh`, `m`, `r`).
- Shield menu: per-site switches for blocking, JavaScript and images/video
  (lite mode), session only.
- Cookie banners are rejected via uBlock Origin's cookie-notice list.
- Copy clean link (Ctrl+Shift+C).
- Tab sound indicator with click-to-mute; sleeping tabs drawn dimmer.

### Changed

- User agent without the "Edg/" token (looks like plain Chromium).
- Edge's built-in tracker blocking runs at "balanced" (the ad blocker
  covers trackers; "strict" broke some sign-ins). Third-party cookies stay
  blocked (verified).
- Removed the Phase 0 proofs-of-concept from the repository (in history).

## [0.3.1] - 2026-12-02

### Changed

- The tab row is the title bar: one line with only the tabs and the
  minimize / maximize / close buttons (no window title text). The window
  keeps its real frame, so dragging the empty tab row, double-click to
  maximize, Aero Snap and resizing from every edge still work.

## [0.3.0] - 2026-12-02

### Added

- Weekly filter-list updates in the background (Windows' WinHTTP, no HTTP
  library), compiled and cached in `%APPDATA%\Zurfer\lists`, used from the
  next start; falls back to the built-in lists on any problem. Menu: toggle
  and "Update filter lists now".
- Reader mode (book button or F9): the article as plain text in a reading
  column; built with DOM calls only, so it works under strict page CSPs.
- Benchmark script (`scripts/bench.ps1`) and results in the README:
  71 ms to a usable window, 11 MB idle for Zurfer's process, no idle
  network connections.
- Per-user installer (Inno Setup) next to the portable zip, built by the
  release workflow; manual dry-run builds of the release workflow.

### Fixed

- `SHA256SUMS.txt` uses LF line endings, so `sha256sum -c` works everywhere.

## [0.2.0] - 2026-12-02

### Added

- Settings in `%APPDATA%\Zurfer\config.toml` (search engine, blocking,
  list updates, tab freeze/unload timers, renderer process cap, theme,
  download folder), read by a small built-in parser.
- The ⋯ menu (native): new tab, reopen closed tab, blocking on/off, search
  engine, theme, encrypted DNS (opens the Windows setting), settings file,
  about.
- Light / dark / system theme, switched live, including the colour scheme
  websites see (`prefers-color-scheme`).
- Inline address completion from this session's visits (memory only).
- Search with Brave Search, Startpage or a custom HTTPS URL.

### Notes

- DNS-over-HTTPS cannot be set per app in WebView2 (Chromium's switches are
  ignored); Windows 11's built-in DoH covers Zurfer.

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
