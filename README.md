# Zurfer

A minimalist, open-source desktop web browser for plain web browsing.

When Zurfer closes, everything is gone: no history, no cookies, no cache, no trace.

> **Zurfer 1.0.** Download it from
> [Releases](https://github.com/danielmonge25/Zurfer/releases). Built on
> WebView2 via `wry` ([why](docs/phase0-engine-evaluation.md)).

| | |
|---|---|
| ![New tab](docs/screenshots/new-tab.png) | ![Browsing](docs/screenshots/browsing.png) |

## What Zurfer is

- A small, fast browser that blocks ads and trackers by default.
- Private by design: browsing data lives in memory only and is wiped on exit.
- Keyboard-first, with a single toolbar and compact tabs.

## What Zurfer is not

No accounts, sync, password manager, bookmarks, extensions, saved history,
session restore, auto-update, telemetry, built-in AI, wallets, VPN or bundled
services. These are deliberate non-goals.

## Using Zurfer

From [Releases](https://github.com/danielmonge25/Zurfer/releases), take
either the installer (`zurfer-vX.Y.Z-windows-x64-setup.exe`: per-user, no
admin rights, Start menu shortcut, clean uninstall) or the portable zip
(unzip anywhere, run `zurfer.exe`). Zurfer needs the WebView2 Runtime, which
Windows 10 and 11 already include. Verify downloads against
`SHA256SUMS.txt` (`Get-FileHash <file>` or `sha256sum -c SHA256SUMS.txt`).
The files are not code-signed yet, so Windows SmartScreen may warn the first
time.

`zurfer.exe [address ...]` opens one window with a tab per address. A new
tab shows only the Zurfer mark, the time and the date. Type an
address or a search (DuckDuckGo) in the address pill and press Enter.

The look is neo-minimal and dark (it follows the Windows light/dark
setting): the tab row doubles as the title bar (tabs, then minimize /
maximize / close), over one graphite toolbar, thin icons from Windows'
own icon font, a rounded address pill, a teal loading line, and a shield
with the number of requests blocked on the page (click it for the per-site
switches). It is all native Win32 drawing: no
images, no extra process, no CPU use when idle.

| Key | Action |
|---|---|
| Ctrl+T / Ctrl+W | New tab / close tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab (also Ctrl+PgDn / PgUp) |
| Ctrl+1 … Ctrl+8, Ctrl+9 | Go to tab 1–8, last tab |
| Ctrl+Shift+T | Reopen a closed tab (this session only) |
| Ctrl+Shift+N | New isolated tab |
| Ctrl+Shift+C | Copy the address without trackers |
| Ctrl+Shift+Del | Burn: forget everything now |
| Ctrl+L, Alt+D, F6 | Go to the address bar |
| Alt+Left / Alt+Right | Back / forward |
| F5, Ctrl+R | Reload |
| F9 | Reader mode (again to leave) |
| Ctrl+F | Find in page |
| Ctrl + / Ctrl − / Ctrl 0 | Zoom |
| Ctrl+Shift+PgUp / PgDn | Move the current tab left / right (or drag it) |
| Middle click a tab | Close it |

The address pill completes what you type from the sites you visited this
session (kept in memory only): type `wi`, see `wikipedia.org`, press Enter.

### What makes Zurfer different

Zurfer is the browser that forgets. Beyond wiping everything on exit:

- **Burn** (Ctrl+Shift+Del, ⋯ menu or `> burn`): close every tab and forget
  the whole session (cookies, logins, history, cache) without restarting.
- **Isolated tabs** (Ctrl+Shift+N): a tab with its own engine profile that
  shares nothing with your other tabs, not even session cookies, and is
  wiped the moment it closes. Marked with a lock; links opened from it stay
  isolated.
- **Command bar**: type `>` in the address pill for actions (`> reader`,
  `> burn`, `> isolated`, `> copy`, `> mute`, `> lite`, `> js`, `> block`,
  `> dark`; `> help` lists them) and short prefixes for site searches:
  `w` Wikipedia, `yt` YouTube, `gh` GitHub, `m` Maps, `r` Reddit
  (e.g. `w rust`).
- **Per-site switches** (click the shield): ads and trackers, JavaScript,
  and images/video ("lite" mode for slow connections), session only.
- **Cookie banners rejected**, not just hidden (uBlock Origin's cookie-notice
  list).
- **Copy clean link** (Ctrl+Shift+C): the address minus tracking parameters.
- **Tab sound indicator** with click-to-mute; sleeping tabs are dimmed.

**Reader mode** (the book button or F9) turns an article into plain text in
a calm reading column, with nothing else on the page.

Links that open a new window open in a new tab; sign-in and payment
pop-ups (Google, PayPal, ...) open as real pop-up windows so the site gets
its answer back. Tabs you have not looked at
for 2 minutes are suspended, and after 10 minutes unloaded (they reload when
you click them); tabs playing sound are left alone.

## Settings

The **⋯** button opens a small native menu: blocking on/off, search engine
(DuckDuckGo, Brave Search, Startpage), theme (system / light / dark, applied
immediately, including the colour scheme websites see), encrypted DNS, and
"Open settings file". Settings live in one human-readable file,
`%APPDATA%\Zurfer\config.toml`, written only when you change something:

```toml
search = "duckduckgo"   # duckduckgo | brave | startpage | an https:// URL with %s
blocking = true
list_updates = true     # weekly filter-list updates
freeze_minutes = 2      # suspend hidden tabs (0 = never)
unload_minutes = 10     # unload hidden tabs (0 = never)
max_renderers = 4       # renderer process cap (restart to apply)
theme = "system"        # system | light | dark
download_folder = ""    # empty = Windows Downloads
```

**Encrypted DNS (DNS-over-HTTPS):** the WebView2 engine resolves names
through Windows and offers no way for an app to set its own DoH server
(tested: Chromium's DoH switches have no effect in WebView2). Windows 11 has
built-in DoH for all apps; the menu item opens that page. Choose your
connection's DNS settings, set the server to `9.9.9.9` (Quad9) and
"Encrypted only (DNS over HTTPS)".

## Privacy guarantees

| Guarantee | How it is checked |
|---|---|
| Cookies, site storage and cache live in memory only | WebView2 InPrivate mode. The Phase 0 self-test found no cookie, localStorage, IndexedDB or cache data on disk; the same test with InPrivate off found all of them. |
| Nothing remains after exit | The temporary profile (`%TEMP%\zurfer-profile-<pid>`) is deleted on exit, and any left by a crash is deleted on the next start. Checked after every test run. |
| A site's data is deleted when its last tab closes | Cookies, storage and cache for the site are cleared from memory (DevTools protocol). Tested: a cookie set on a site is gone after its tab closes. |
| History is session-only | Back/forward and reopen-closed-tab lists live in RAM. |
| Ads and trackers are blocked | adblock-rust with EasyList, EasyPrivacy, EasyList Cookie and uBlock Origin lists: network blocking, element hiding, uBlock Origin scriptlets, ad pop-ups dropped. Unit-tested; 97/100 on adblock-tester.com. Lists are compiled into the binary ([lists/](lists/README.md)). |
| Tracking parameters are removed | `utm_*`, `fbclid`, `gclid`, `msclkid` and others are stripped from every address (unit-tested). |
| HTTPS only | `http://` addresses are upgraded; if a site has no HTTPS, Zurfer asks before continuing. |
| No password saving, no autofill | Both switched off in the engine; Edge tracking prevention runs at "balanced" (third-party cookies stay blocked by InPrivate). |

## Network requests Zurfer itself makes

Only the weekly filter-list update, and you can turn it off (⋯ menu or
`list_updates = false`). At most once a week, in the background, Zurfer
downloads these files over HTTPS with Windows' own HTTP stack, sending
nothing but a plain `Zurfer` user agent:

- `https://easylist.to/easylist/easylist.txt`
- `https://easylist.to/easylist/easyprivacy.txt`
- `https://secure.fanboy.co.nz/fanboy-cookiemonster.txt`
- `https://ublockorigin.github.io/uAssets/filters/{filters,badware,privacy,quick-fixes,unbreak,annoyances-cookies}.txt`

They are compiled into `%APPDATA%\Zurfer\listsilters.dat` and used from
the next start; if anything fails, the previous lists stay. No telemetry,
crash reporting, update check or start page content. The pages you open make
their own requests (minus blocked ones).

The WebView2 Runtime is Microsoft's engine and could make requests of its
own (governed by your Windows privacy settings; Zurfer turns off SmartScreen
lookups). Measured: **no connections** from Zurfer or the engine while idle
on a blank tab (see Benchmarks).

## Known limitations

- **Not code-signed yet**: Windows SmartScreen may warn on first run
  ("More info" → "Run anyway"). Verify downloads with `SHA256SUMS.txt`.
- **Tested on Windows 11.** Windows 10 is supported by the engine but has
  not been tested by hand.
- **Screen readers** can read web pages but not Zurfer's own tab row and
  toolbar (they are custom-drawn); everything is reachable by keyboard.
- Encrypted DNS is the Windows setting (see Settings); WebView2 offers no
  per-app DNS-over-HTTPS.

## Building

Requirements (Windows 10/11 x64): Rust stable (MSVC toolchain), Visual Studio
Build Tools with the C++ workload, and the Windows 11 SDK.

```sh
cargo build --release
```

Refresh the bundled filter lists with `sh scripts/update-lists.sh` (needs
`curl` and Python), then rebuild.

## Benchmarks

`powershell -ExecutionPolicy Bypass -File scripts/bench.ps1` (release build,
Windows 11 Pro, Ryzen 5 5600X, WebView2 Runtime 158, Zurfer 1.0.0, 2026-12-03):

| Measure | Result |
|---|---|
| `zurfer.exe` size | 6.0 MB (installer 6.2 MB, zip 4.6 MB) |
| Startup to usable window (median of 5) | 62 ms |
| Idle RAM, blank tab: Zurfer process | 11.2 MB |
| Idle RAM, blank tab: WebView2 engine (6 processes) | 70.1 MB |
| Idle CPU, all processes | 3.1 ms per second (Zurfer itself: 0) |
| Network connections while idle | 0 |
| RAM, 10 sites in tabs: Zurfer process | 14.7 MB |
| RAM, 10 sites in tabs: engine (17 processes) | 1,166 MB |

The 10-site figure is the worst case, measured 30 s after opening, before
background tabs are suspended (2 min) and unloaded (10 min). With three
tabs, unloading took the total from 320 MB to 137 MB. RAM is private
working set (Task Manager's "Memory").

## License

[MPL-2.0](LICENSE).
