// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Settings in `%APPDATA%\Zurfer\config.toml`: the only file Zurfer writes
//! besides downloads and filter lists. A tiny hand-written reader for the
//! `key = value` subset we use, so no TOML library is needed.

use std::path::PathBuf;

/// Search engine choices. `Custom` holds a URL with `%s` for the query.
#[derive(Clone, Debug, PartialEq)]
pub enum Search {
    DuckDuckGo,
    Brave,
    Startpage,
    Custom(String),
}

impl Search {
    /// The search URL with `%s` where the encoded query goes.
    pub fn template(&self) -> &str {
        match self {
            Search::DuckDuckGo => "https://duckduckgo.com/?q=%s",
            Search::Brave => "https://search.brave.com/search?q=%s",
            Search::Startpage => "https://www.startpage.com/do/search?q=%s",
            Search::Custom(url) => url,
        }
    }

    fn key(&self) -> &str {
        match self {
            Search::DuckDuckGo => "duckduckgo",
            Search::Brave => "brave",
            Search::Startpage => "startpage",
            Search::Custom(url) => url,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub search: Search,
    pub blocking: bool,
    pub list_updates: bool,
    pub freeze_minutes: u32,
    pub unload_minutes: u32,
    pub max_renderers: u32,
    pub theme: Theme,
    pub download_folder: String,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            search: Search::DuckDuckGo,
            blocking: true,
            list_updates: true,
            freeze_minutes: 2,
            unload_minutes: 10,
            max_renderers: 4,
            theme: Theme::System,
            download_folder: String::new(),
        }
    }
}

impl Config {
    /// `%APPDATA%\Zurfer\config.toml`.
    pub fn path() -> Option<PathBuf> {
        std::env::var_os("APPDATA").map(|d| PathBuf::from(d).join("Zurfer").join("config.toml"))
    }

    /// Reads the settings file; missing file or unknown keys mean defaults.
    pub fn load() -> Config {
        Config::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .map(|text| Config::parse(&text))
            .unwrap_or_default()
    }

    /// Writes the settings file (creating the folder if needed).
    pub fn save(&self) -> std::io::Result<()> {
        let path = Config::path().ok_or(std::io::ErrorKind::NotFound)?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        std::fs::write(path, self.to_text())
    }

    pub fn parse(text: &str) -> Config {
        let mut c = Config::default();
        for line in text.lines() {
            let Some((key, rest)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim();
            if key.starts_with('#') {
                continue;
            }
            let value = value_of(rest);
            let flag = || value == "true";
            let minutes = |d: u32| value.parse().unwrap_or(d).min(24 * 60);
            match key {
                "search" => {
                    c.search = match value.as_str() {
                        "duckduckgo" => Search::DuckDuckGo,
                        "brave" => Search::Brave,
                        "startpage" => Search::Startpage,
                        url if url.starts_with("https://") && url.contains("%s") => {
                            Search::Custom(url.to_string())
                        }
                        _ => Search::DuckDuckGo,
                    }
                }
                "blocking" => c.blocking = flag(),
                "list_updates" => c.list_updates = flag(),
                "freeze_minutes" => c.freeze_minutes = minutes(2),
                "unload_minutes" => c.unload_minutes = minutes(10),
                "max_renderers" => c.max_renderers = value.parse().unwrap_or(4).clamp(1, 32),
                "theme" => {
                    c.theme = match value.as_str() {
                        "light" => Theme::Light,
                        "dark" => Theme::Dark,
                        _ => Theme::System,
                    }
                }
                "download_folder" => c.download_folder = value,
                _ => {}
            }
        }
        c
    }

    pub fn to_text(&self) -> String {
        let theme = match self.theme {
            Theme::System => "system",
            Theme::Light => "light",
            Theme::Dark => "dark",
        };
        format!(
            "# Zurfer settings. Edit, then restart Zurfer (or use the ... menu).\n\
             \n\
             # duckduckgo | brave | startpage | an https:// URL containing %s\n\
             search = \"{}\"\n\
             # Ad and tracker blocking.\n\
             blocking = {}\n\
             # Weekly filter-list updates: the only requests Zurfer itself makes.\n\
             list_updates = {}\n\
             # Suspend / unload tabs hidden this long, in minutes (0 = never).\n\
             freeze_minutes = {}\n\
             unload_minutes = {}\n\
             # Most page renderer processes (fewer = less RAM, less isolation).\n\
             max_renderers = {}\n\
             # system | light | dark\n\
             theme = \"{theme}\"\n\
             # Empty = the Windows Downloads folder.\n\
             download_folder = \"{}\"\n",
            self.search.key(),
            self.blocking,
            self.list_updates,
            self.freeze_minutes,
            self.unload_minutes,
            self.max_renderers,
            self.download_folder.replace('"', ""),
        )
    }
}

/// The value after `=`: a quoted string, or a bare word; comments dropped.
fn value_of(rest: &str) -> String {
    let rest = rest.trim();
    if let Some(quoted) = rest.strip_prefix('"') {
        return quoted.split('"').next().unwrap_or("").to_string();
    }
    rest.split('#').next().unwrap_or("").trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips() {
        let c = Config {
            search: Search::Custom("https://example.org/?q=%s".into()),
            blocking: false,
            theme: Theme::Dark,
            freeze_minutes: 0,
            download_folder: r"D:\Downloads".into(),
            ..Config::default()
        };
        assert_eq!(Config::parse(&c.to_text()), c);
        assert_eq!(
            Config::parse(&Config::default().to_text()),
            Config::default()
        );
    }

    #[test]
    fn fuzz_never_panics() {
        for s in crate::url::tests::random_inputs(5_000) {
            let c = Config::parse(&s);
            let _ = Config::parse(&format!("search = {s}\ntheme = {s}\nmax_renderers = {s}"));
            assert_eq!(Config::parse(&c.to_text()), c);
        }
    }

    #[test]
    fn tolerates_junk() {
        let c = Config::parse(
            "search = \"brave\" # comment\nblocking=false\nmax_renderers = 999\n\
             theme = purple\nnonsense\n# blocking = true\nsearch_x = 1\n",
        );
        assert_eq!(c.search, Search::Brave);
        assert!(!c.blocking);
        assert_eq!(c.max_renderers, 32);
        assert_eq!(c.theme, Theme::System);
        // Custom search must be HTTPS and contain %s.
        assert_eq!(
            Config::parse("search = \"http://x/?q=%s\"").search,
            Search::DuckDuckGo
        );
    }
}
