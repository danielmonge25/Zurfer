# Bundled filter lists

Zurfer compiles these lists into its binary at build time (`build.rs`), so
blocking works offline from the first start. They are data, not Zurfer code,
and keep their own licences. Refresh them with `scripts/update-lists.sh`.

| File | Source | Licence |
|---|---|---|
| `easylist.txt` | https://easylist.to/easylist/easylist.txt | GPL-3.0 or CC BY-SA 3.0 (dual) |
| `easyprivacy.txt` | https://easylist.to/easylist/easyprivacy.txt | GPL-3.0 or CC BY-SA 3.0 (dual) |
| `easylist-cookie.txt` | https://secure.fanboy.co.nz/fanboy-cookiemonster.txt | CC BY 3.0 |
| `ubo-filters.txt` | https://ublockorigin.github.io/uAssets/filters/filters.txt | GPL-3.0 |
| `ubo-badware.txt` | https://ublockorigin.github.io/uAssets/filters/badware.txt | GPL-3.0 |
| `ubo-privacy.txt` | https://ublockorigin.github.io/uAssets/filters/privacy.txt | GPL-3.0 |
| `ubo-quick-fixes.txt` | https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt | GPL-3.0 |
| `ubo-cookie-notices.txt` | https://ublockorigin.github.io/uAssets/filters/annoyances-cookies.txt (rejects cookie banners) | GPL-3.0 |
| `ubo-unbreak.txt` | https://ublockorigin.github.io/uAssets/filters/unbreak.txt | GPL-3.0 |
| `ubo-scriptlets.json` | uBlock Origin `src/js/resources` (https://github.com/gorhill/uBlock), converted by `scripts/build_scriptlets.py` | GPL-3.0 |

EasyList is used under its CC BY-SA 3.0 option; credit: The EasyList authors
(https://easylist.to). EasyList Cookie: credit: Fanboy and the EasyList
authors. uBlock Origin filters and scriptlets: credit: Raymond Hill and the
uBlock Origin contributors. The GPL-3.0 lists are distributed unmodified
alongside Zurfer (aggregation); their full source is the files in this
folder, and the GPL-3.0 text is at https://www.gnu.org/licenses/gpl-3.0.txt.

`ubo-*` lists are treated as trusted: they may use uBlock Origin's
"trusted" scriptlets. Other lists may not.
