// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Engine-agnostic Phase 0 self-test, shared by both proof-of-concepts.
//!
//! A tiny std-only HTTP server on 127.0.0.1 serves a page that:
//! - receives a *persistent* cookie (1 year) carrying a marker string,
//! - writes marker strings to localStorage and IndexedDB,
//! - loads `/ads/tracker.js`, which the engine must block,
//! - contains `.ad-banner`, which the injected CSS must hide,
//! - then reports what it saw to `/report?...`.
//!
//! After the engine shuts down, [`scan_for_markers`] searches the profile
//! folder (and recently modified files in the user's app-data / temp
//! folders) for the marker strings, proving whether anything hit disk.

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

pub const MARKERS: [&str; 3] = [
    "ZURFERMARKCOOKIE7f3a",
    "ZURFERMARKLOCALSTORAGE7f3a",
    "ZURFERMARKINDEXEDDB7f3a",
];

/// CSS the PoCs inject for cosmetic filtering.
pub const COSMETIC_CSS: &str = ".ad-banner { display: none !important; }";

/// Rule used by both PoCs: block any request whose URL matches.
pub fn should_block(url: &str) -> bool {
    const HOSTS: [&str; 8] = [
        "doubleclick.net",
        "googlesyndication.com",
        "google-analytics.com",
        "googletagmanager.com",
        "adservice.google.com",
        "scorecardresearch.com",
        "facebook.net",
        "amazon-adsystem.com",
    ];
    url.contains("/ads/") || HOSTS.iter().any(|h| url.contains(h))
}

#[derive(Default, Debug)]
pub struct Results {
    pub tracker_requested: bool,
    pub report: Option<HashMap<String, String>>,
}

const PAGE: &str = r#"<!doctype html><meta charset="utf-8"><title>zurfer selftest</title>
<div class="ad-banner" id="ad">AD</div>
<script src="/ads/tracker.js"></script>
<script>
localStorage.setItem('zmark', 'ZURFERMARKLOCALSTORAGE7f3a');
let sent = false;
// Report anyway if IndexedDB never answers (unsupported engines).
setTimeout(() => report(typeof indexedDB === 'undefined' ? 'unsupported' : 'timeout'), 3000);
const req = indexedDB.open('zdb', 1);
req.onupgradeneeded = () => req.result.createObjectStore('s');
function report(idb) {
  if (sent) return;
  sent = true;
  const q = new URLSearchParams({
    tracker_ran: String(window.__trackerLoaded === true),
    css_hidden: String(getComputedStyle(document.getElementById('ad')).display === 'none'),
    cookie_visible: String(document.cookie.includes('ZURFERMARKCOOKIE7f3a')),
    localstorage_ok: String(localStorage.getItem('zmark') === 'ZURFERMARKLOCALSTORAGE7f3a'),
    indexeddb_ok: String(idb),
  });
  // Give storage a moment to flush to disk, if the engine were going to.
  setTimeout(() => location.href = '/report?' + q, 1500);
}
req.onsuccess = () => {
  const tx = req.result.transaction('s', 'readwrite');
  tx.objectStore('s').put('ZURFERMARKINDEXEDDB7f3a', 'k');
  tx.oncomplete = () => report(true);
  tx.onerror = () => report(false);
};
req.onerror = () => report(false);
</script>"#;

/// Starts the server; returns its base URL and the shared results.
pub fn start_server() -> (String, Arc<Mutex<Results>>) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind selftest server");
    let base = format!(
        "http://127.0.0.1:{}/",
        listener.local_addr().unwrap().port()
    );
    let results = Arc::new(Mutex::new(Results::default()));
    let shared = results.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let mut reader = BufReader::new(stream);
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() {
                continue;
            }
            // Drain headers.
            let mut h = String::new();
            while reader.read_line(&mut h).map(|n| n > 2).unwrap_or(false) {
                h.clear();
            }
            let path = line.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (ctype, extra, body) = if path == "/" {
                (
                    "text/html",
                    "Set-Cookie: zmark=ZURFERMARKCOOKIE7f3a; Max-Age=31536000; Path=/\r\n",
                    PAGE.to_string(),
                )
            } else if path.starts_with("/ads/") {
                shared.lock().unwrap().tracker_requested = true;
                (
                    "text/javascript",
                    "",
                    "window.__trackerLoaded = true;".into(),
                )
            } else if let Some(q) = path.strip_prefix("/report?") {
                let map = q
                    .split('&')
                    .filter_map(|kv| kv.split_once('='))
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect();
                shared.lock().unwrap().report = Some(map);
                (
                    "text/html",
                    "",
                    "<!doctype html><title>done</title>done".into(),
                )
            } else {
                ("text/plain", "", String::new())
            };
            let mut s = reader.into_inner();
            let _ = write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Type: {ctype}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
        }
    });
    (base, results)
}

/// A fresh temporary profile folder for this run. Also deletes folders left
/// behind by earlier runs that crashed (same prefix).
pub fn fresh_profile_dir(engine: &str) -> PathBuf {
    let tmp = std::env::temp_dir();
    let prefix = format!("zurfer-poc-{engine}-");
    if let Ok(entries) = std::fs::read_dir(&tmp) {
        for e in entries.flatten() {
            if e.file_name().to_string_lossy().starts_with(&prefix) {
                let _ = std::fs::remove_dir_all(e.path());
            }
        }
    }
    let dir = tmp.join(format!("{prefix}{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create profile dir");
    dir
}

/// Waits until no process holds files open in `dir` (rename succeeds),
/// returning the new path. Engines lock their profile while running.
pub fn wait_until_released(dir: &Path, timeout: Duration) -> Option<PathBuf> {
    let closed = dir.with_extension("closed");
    let start = Instant::now();
    while start.elapsed() < timeout {
        if !dir.exists() {
            return None;
        }
        if std::fs::rename(dir, &closed).is_ok() {
            return Some(closed);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    None
}

/// Files under `root` (recursive) containing any marker, optionally only
/// files modified after `since`. Unreadable files are skipped.
pub fn scan_for_markers(root: &Path, since: Option<SystemTime>) -> Vec<String> {
    let mut hits = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    let needles: Vec<&[u8]> = MARKERS.iter().map(|m| m.as_bytes()).collect();
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() {
                stack.push(e.path());
                continue;
            }
            if let (Some(since), Ok(m)) = (since, meta.modified())
                && m < since
            {
                continue;
            }
            if meta.len() > 64 * 1024 * 1024 {
                continue;
            }
            let mut buf = Vec::new();
            let Ok(mut f) = std::fs::File::open(e.path()) else {
                continue;
            };
            if f.read_to_end(&mut buf).is_err() {
                continue;
            }
            // Chromium stores some strings as UTF-16; check both encodings.
            for n in &needles {
                let wide: Vec<u8> = n.iter().flat_map(|&b| [b, 0]).collect();
                if contains(&buf, n) || contains(&buf, &wide) {
                    hits.push(e.path().display().to_string());
                    break;
                }
            }
        }
    }
    hits
}

fn contains(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// Scans the profile and the user's app-data/temp folders (files modified
/// since `start`), deletes the profile, and prints one JSON line.
pub fn finish(engine: &str, profile: &Path, start: SystemTime, results: &Results, blocked: usize) {
    let released = wait_until_released(profile, Duration::from_secs(20));
    let scan_root = released.clone().unwrap_or_else(|| profile.to_path_buf());
    let in_profile = scan_for_markers(&scan_root, None);
    let mut elsewhere = Vec::new();
    for var in ["LOCALAPPDATA", "APPDATA", "TEMP"] {
        if let Ok(p) = std::env::var(var) {
            elsewhere.extend(
                scan_for_markers(Path::new(&p), Some(start))
                    .into_iter()
                    .filter(|f| !f.contains("zurfer-poc-")),
            );
        }
    }
    // ZURFER_KEEP_PROFILE=1 keeps the folder for manual inspection.
    if std::env::var_os("ZURFER_KEEP_PROFILE").is_none() {
        let _ = std::fs::remove_dir_all(&scan_root);
    }
    let report = results.report.clone().unwrap_or_default();
    let get = |k: &str| report.get(k).map(String::as_str).unwrap_or("missing");
    println!(
        "SELFTEST {{\"engine\":\"{engine}\",\"report_received\":{},\"tracker_requested_on_network\":{},\
         \"tracker_ran\":\"{}\",\"css_hidden\":\"{}\",\"cookie_visible\":\"{}\",\"localstorage_ok\":\"{}\",\
         \"indexeddb_ok\":\"{}\",\"blocked_count\":{blocked},\"profile_released\":{},\
         \"marker_files_in_profile\":{:?},\"marker_files_elsewhere\":{:?},\"profile_deleted\":{}}}",
        results.report.is_some(),
        results.tracker_requested,
        get("tracker_ran"),
        get("css_hidden"),
        get("cookie_visible"),
        get("localstorage_ok"),
        get("indexeddb_ok"),
        released.is_some(),
        in_profile,
        elsewhere,
        !scan_root.exists() && !profile.exists(),
    );
}
