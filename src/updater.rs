// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Weekly filter-list updates: the only network requests Zurfer itself
//! makes (documented in the README, switchable off). Downloads use Windows'
//! own HTTP stack (WinHTTP), so no HTTP library is bundled. The lists are
//! compiled in a background thread and cached; they take effect on the
//! next start. Only filter lists are fetched, never user data.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use adblock::Engine;
use adblock::lists::{FilterSet, ParseOptions};
use adblock::resources::PermissionMask;
use windows::Win32::Networking::WinHttp::*;
use windows::core::{PCWSTR, w};

/// The lists, in the same order and with the same names as `lists/`.
pub const LISTS: [(&str, &str); 9] = [
    (
        "easylist-cookie",
        "https://secure.fanboy.co.nz/fanboy-cookiemonster.txt",
    ),
    ("easylist", "https://easylist.to/easylist/easylist.txt"),
    (
        "easyprivacy",
        "https://easylist.to/easylist/easyprivacy.txt",
    ),
    (
        "ubo-badware",
        "https://ublockorigin.github.io/uAssets/filters/badware.txt",
    ),
    (
        "ubo-cookie-notices",
        "https://ublockorigin.github.io/uAssets/filters/annoyances-cookies.txt",
    ),
    (
        "ubo-filters",
        "https://ublockorigin.github.io/uAssets/filters/filters.txt",
    ),
    (
        "ubo-privacy",
        "https://ublockorigin.github.io/uAssets/filters/privacy.txt",
    ),
    (
        "ubo-quick-fixes",
        "https://ublockorigin.github.io/uAssets/filters/quick-fixes.txt",
    ),
    (
        "ubo-unbreak",
        "https://ublockorigin.github.io/uAssets/filters/unbreak.txt",
    ),
];

const WEEK: Duration = Duration::from_secs(7 * 24 * 60 * 60);
const MAX_LIST: usize = 16 * 1024 * 1024;

/// `%APPDATA%\Zurfer\lists\filters.dat`: the compiled update, if any.
pub fn cache_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|d| {
        PathBuf::from(d)
            .join("Zurfer")
            .join("lists")
            .join("filters.dat")
    })
}

/// Starts a background update if the last one is a week old (or `force`).
pub fn spawn_if_due(force: bool) {
    let Some(path) = cache_path() else { return };
    let age = std::fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok());
    if force || age.is_none_or(|a| a >= WEEK) {
        std::thread::spawn(move || {
            let _ = update(&path);
        });
    }
}

/// Downloads every list, compiles them, and atomically replaces the cache.
/// Any failure leaves the previous lists in place.
fn update(path: &std::path::Path) -> Result<(), String> {
    let mut set = FilterSet::new(false);
    for (name, url) in LISTS {
        let text = download(url)?;
        // Every list starts with a header; refuse anything else (captive
        // portals, error pages).
        if !(text.starts_with("[Adblock") || text.starts_with('!')) || text.len() < 1024 {
            return Err(format!("{name}: not a filter list"));
        }
        let opts = ParseOptions {
            permissions: PermissionMask::from_bits(name.starts_with("ubo-") as u8),
            ..Default::default()
        };
        set.add_filter_list(text, opts);
    }
    let data = Engine::new_with_filter_set(set).serialize();
    let dir = path.parent().ok_or("no folder")?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

/// HTTPS GET with WinHTTP (system proxy settings respected).
fn download(url: &str) -> Result<String, String> {
    let rest = url.strip_prefix("https://").ok_or("HTTPS only")?;
    let (host, path) = rest
        .split_once('/')
        .map_or((rest, "/".to_string()), |(h, p)| (h, format!("/{p}")));
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (host, path) = (wide(host), wide(&path));
    // SAFETY: WinHTTP handles are opened and closed here; buffers outlive
    // every call that uses them.
    unsafe {
        let session = WinHttpOpen(
            w!("Zurfer"),
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            PCWSTR::null(),
            PCWSTR::null(),
            0,
        );
        if session.is_null() {
            return Err("WinHttpOpen failed".into());
        }
        let result = (|| {
            let conn = WinHttpConnect(session, PCWSTR(host.as_ptr()), 443, 0);
            if conn.is_null() {
                return Err("connect failed".to_string());
            }
            let req = WinHttpOpenRequest(
                conn,
                w!("GET"),
                PCWSTR(path.as_ptr()),
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            );
            let out = (|| {
                if req.is_null() {
                    return Err("request failed".to_string());
                }
                WinHttpSendRequest(req, None, None, 0, 0, 0).map_err(|e| e.to_string())?;
                WinHttpReceiveResponse(req, std::ptr::null_mut()).map_err(|e| e.to_string())?;
                let mut status = 0u32;
                let mut size = 4u32;
                WinHttpQueryHeaders(
                    req,
                    WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                    PCWSTR::null(),
                    Some(&mut status as *mut u32 as *mut _),
                    &mut size,
                    std::ptr::null_mut(),
                )
                .map_err(|e| e.to_string())?;
                if status != 200 {
                    return Err(format!("HTTP {status}"));
                }
                let mut body = Vec::new();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let mut read = 0u32;
                    WinHttpReadData(req, buf.as_mut_ptr() as *mut _, buf.len() as u32, &mut read)
                        .map_err(|e| e.to_string())?;
                    if read == 0 {
                        break;
                    }
                    body.extend_from_slice(&buf[..read as usize]);
                    if body.len() > MAX_LIST {
                        return Err("too large".into());
                    }
                }
                String::from_utf8(body).map_err(|_| "not UTF-8".to_string())
            })();
            if !req.is_null() {
                let _ = WinHttpCloseHandle(req);
            }
            let _ = WinHttpCloseHandle(conn);
            out
        })();
        let _ = WinHttpCloseHandle(session);
        result
    }
}
