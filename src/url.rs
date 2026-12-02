// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Address-bar input and URL privacy rules. Pure functions, no I/O.

/// Query parameters that only exist to track people across sites.
/// Anything starting with `utm_` is removed as well.
const TRACKING_PARAMS: [&str; 20] = [
    "fbclid",
    "gclid",
    "dclid",
    "gbraid",
    "wbraid",
    "msclkid",
    "mc_eid",
    "mc_cid",
    "igshid",
    "yclid",
    "twclid",
    "ttclid",
    "li_fat_id",
    "_hsenc",
    "_hsmi",
    "mkt_tok",
    "oly_anon_id",
    "oly_enc_id",
    "vero_id",
    "s_cid",
];

/// Turns address-bar text into a URL: a full URL is kept, something that
/// looks like a host gets `https://`, anything else becomes a search with
/// `search` (a URL template with `%s` for the query).
pub fn from_input(input: &str, search: &str) -> String {
    let s = input.trim();
    if s.contains("://") || s.starts_with("about:") {
        return s.to_string();
    }
    let host = s.split(['/', '?', '#']).next().unwrap_or("");
    let is_host = !s.contains(char::is_whitespace)
        && (host.contains('.') || host == "localhost" || host.starts_with("localhost:"));
    if is_host {
        format!("https://{s}")
    } else {
        search.replacen("%s", &encode(s), 1)
    }
}

/// Removes tracking parameters. Returns `None` when there was nothing to remove.
pub fn clean(url: &str) -> Option<String> {
    let (base, fragment) = match url.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (url, None),
    };
    let (path, query) = base.split_once('?')?;
    let is_tracker = |pair: &&str| {
        let key = pair.split('=').next().unwrap_or("").to_ascii_lowercase();
        key.starts_with("utm_") || TRACKING_PARAMS.contains(&key.as_str())
    };
    let pairs: Vec<&str> = query.split('&').collect();
    let kept: Vec<&str> = pairs.iter().copied().filter(|p| !is_tracker(p)).collect();
    if kept.len() == pairs.len() {
        return None;
    }
    let mut out = path.to_string();
    if !kept.is_empty() {
        out.push('?');
        out.push_str(&kept.join("&"));
    }
    if let Some(f) = fragment {
        out.push('#');
        out.push_str(f);
    }
    Some(out)
}

/// The `https://` version of an `http://` URL, or `None` if the URL is not
/// plain HTTP or points at this machine (local servers rarely have TLS).
pub fn upgrade(url: &str) -> Option<String> {
    let rest = url.strip_prefix("http://")?;
    let h = host(url);
    if h == "localhost" || h == "127.0.0.1" || h == "[::1]" {
        return None;
    }
    Some(format!("https://{rest}"))
}

/// The host part of a URL, without port (lowercase as given).
pub fn host(url: &str) -> &str {
    let after = url.split_once("://").map_or(url, |(_, r)| r);
    let authority = after.split(['/', '?', '#']).next().unwrap_or("");
    let authority = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if authority.starts_with('[') {
        return authority.split_inclusive(']').next().unwrap_or(authority);
    }
    authority.split(':').next().unwrap_or(authority)
}

/// The address as shown when the bar is not focused: no `https://`, no
/// `www.`, no lone trailing `/`. Plain `http://` stays visible as a warning.
pub fn display(url: &str) -> &str {
    if url.starts_with("about:") || url.starts_with("data:") {
        return "";
    }
    let s = url.strip_prefix("https://").unwrap_or(url);
    let s = s.strip_prefix("www.").unwrap_or(s);
    s.strip_suffix('/')
        .filter(|r| !r.contains('/'))
        .unwrap_or(s)
}

/// Percent-encodes a search query (`application/x-www-form-urlencoded`).
fn encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 3);
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const DDG: &str = "https://duckduckgo.com/?q=%s";

    #[test]
    fn input_becomes_url_or_search() {
        assert_eq!(from_input("example.com", DDG), "https://example.com");
        assert_eq!(from_input(" https://a.b/c ", DDG), "https://a.b/c");
        assert_eq!(
            from_input("localhost:8080/x", DDG),
            "https://localhost:8080/x"
        );
        assert_eq!(
            from_input("rust lang", DDG),
            "https://duckduckgo.com/?q=rust+lang"
        );
        assert_eq!(from_input("c++", DDG), "https://duckduckgo.com/?q=c%2B%2B");
        assert_eq!(from_input("about:blank", DDG), "about:blank");
        // Never run script typed into the address bar.
        assert!(from_input("javascript:alert(1)", DDG).starts_with("https://duckduckgo.com/"));
    }

    #[test]
    fn tracking_params_are_removed() {
        assert_eq!(
            clean("https://a.com/p?utm_source=x&id=7&fbclid=y#top").as_deref(),
            Some("https://a.com/p?id=7#top")
        );
        assert_eq!(
            clean("https://a.com/?UTM_Medium=1").as_deref(),
            Some("https://a.com/")
        );
        assert_eq!(
            clean("https://a.com/?gclid=1&msclkid=2").as_deref(),
            Some("https://a.com/")
        );
        assert_eq!(clean("https://a.com/?q=utm_source"), None);
        assert_eq!(clean("https://a.com/p"), None);
    }

    #[test]
    fn http_is_upgraded_except_local() {
        assert_eq!(
            upgrade("http://a.com/x").as_deref(),
            Some("https://a.com/x")
        );
        assert_eq!(upgrade("https://a.com"), None);
        assert_eq!(upgrade("http://localhost:3000/"), None);
        assert_eq!(upgrade("http://127.0.0.1/"), None);
    }

    #[test]
    fn display_is_clean() {
        assert_eq!(display("https://www.youtube.com/"), "youtube.com");
        assert_eq!(display("https://github.com/a/b/"), "github.com/a/b/");
        assert_eq!(display("http://neverssl.com/"), "http://neverssl.com/");
        assert_eq!(display("about:blank"), "");
    }

    #[test]
    fn host_is_extracted() {
        assert_eq!(host("https://user@a.com:8443/p?q"), "a.com");
        assert_eq!(host("http://[::1]:80/"), "[::1]");
        assert_eq!(host("https://b.org"), "b.org");
    }
}
