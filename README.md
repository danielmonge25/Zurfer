# Zurfer

A minimalist, open-source desktop web browser for plain web browsing.

When Zurfer closes, everything is gone: no history, no cookies, no cache, no trace.

> **Status: v0.2.0.** A working tabbed browser on WebView2 via `wry`
> ([why](docs/phase0-engine-evaluation.md)). Download it from
> [Releases](https://github.com/danielmonge25/Zurfer/releases).

## What Zurfer is

- A small, fast browser that blocks ads and trackers by default.
- Private by design: browsing data lives in memory only and is wiped on exit.
- Keyboard-first, with a single toolbar and compact tabs.

## What Zurfer is not

No accounts, sync, password manager, bookmarks, extensions, saved history,
session restore, auto-update, telemetry, built-in AI, wallets, VPN or bundled
services. These are deliberate non-goals.

## Using Zurfer

Download `zurfer-vX.Y.Z-windows-x64.zip` from
[Releases](https://github.com/danielmonge25/Zurfer/releases), unzip it
anywhere and run `zurfer.exe`. It needs the WebView2 Runtime, which Windows
10 and 11 already include. Verify the download against `SHA256SUMS.txt`:
`Get-FileHash zurfer-*.zip`.

`zurfer.exe [address ...]` opens one window with a tab per address. Type an
address or a search (DuckDuckGo) in the address pill and press Enter.

The look is neo-minimal and dark (it follows the Windows light/dark
setting): compact tabs over one graphite toolbar, thin icons from Windows'
own icon font, a rounded address pill, a teal loading line, and a shield
with the number of requests blocked on the page (click it to turn blocking
off for that site, for this session). It is all native Win32 drawing: no
images, no extra process, no CPU use when idle.

| Key | Action |
|---|---|
| Ctrl+T / Ctrl+W | New tab / close tab |
| Ctrl+Tab / Ctrl+Shift+Tab | Next / previous tab (also Ctrl+PgDn / PgUp) |
| Ctrl+1 … Ctrl+8, Ctrl+9 | Go to tab 1–8, last tab |
| Ctrl+Shift+T | Reopen a closed tab (this session only) |
| Ctrl+L, Alt+D, F6 | Go to the address bar |
| Alt+Left / Alt+Right | Back / forward |
| F5, Ctrl+R | Reload |
| Ctrl+F | Find in page |
| Ctrl + / Ctrl − / Ctrl 0 | Zoom |
| Middle click a tab | Close it |

The address pill completes what you type from the sites you visited this
session (kept in memory only): type `wi`, see `wikipedia.org`, press Enter.

Links that open a new window open in a new tab. Tabs you have not looked at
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
| No password saving, no autofill | Both switched off in the engine; Edge tracking prevention runs at "strict". |

## Network requests Zurfer itself makes

None. Zurfer has no telemetry, crash reporting, update check or start page
content. The pages you open make their own requests (minus blocked ones).

The WebView2 Runtime is Microsoft's engine and may make its own requests,
governed by your Windows privacy settings; Zurfer turns off SmartScreen
lookups. A measured list of the engine's own connections is planned.

Size and memory (release build, Windows 11): `zurfer.exe` about 5.8 MB, of
which 3.4 MB is the compressed filter lists; idle RAM about 11 MB for
Zurfer's process plus about 62 MB for the WebView2 engine.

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
