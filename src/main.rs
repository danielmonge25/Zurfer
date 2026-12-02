// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Zurfer: a minimalist, private web browser.
//!
//! `zurfer [address]` opens one window with an address bar. Browsing data
//! lives in memory (WebView2 InPrivate) and the temporary profile folder is
//! deleted on exit, or on the next start after a crash.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(not(windows))]
compile_error!("Zurfer currently supports Windows only.");

mod url;
mod win;

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, Instant};

use tao::dpi::{LogicalSize, PhysicalPosition, PhysicalSize};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::platform::windows::WindowExtWindows;
use tao::window::{Theme, Window, WindowBuilder};
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder};

use win::{Bar, BarEvent, EngineEvent};

/// Address bar height in logical pixels.
const BAR_HEIGHT: f64 = 40.0;
const PROFILE_PREFIX: &str = "zurfer-profile-";

enum UserEvent {
    Go(String),
    Cancel,
    FocusBar,
    Url(String),
    Title(String),
    Failed(String),
    AllowHttp,
}

/// Session-only state, gone when Zurfer exits.
#[derive(Default)]
struct Session {
    /// Hosts the user chose to open over plain HTTP.
    http_allowed: HashSet<String>,
    /// HTTPS URLs we upgraded from HTTP, to spot failed upgrades.
    upgraded: HashSet<String>,
    /// The HTTP URL offered on the "not secure" page.
    pending_http: Option<String>,
}

fn main() {
    wipe_stale_profiles();
    let profile = std::env::temp_dir().join(format!("{PROFILE_PREFIX}{}", std::process::id()));
    let start = std::env::args()
        .nth(1)
        .map(|a| url::from_input(&a))
        .unwrap_or_else(|| "about:blank".into());

    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Zurfer")
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .build(&event_loop)
        .expect("create window");
    let dark = window.theme() == Theme::Dark;

    let p = proxy.clone();
    let mut bar = Bar::new(window.hwnd(), dark, move |e| {
        let _ = p.send_event(match e {
            BarEvent::Go(text) => UserEvent::Go(text),
            BarEvent::Cancel => UserEvent::Cancel,
        });
    });

    let session = Rc::new(RefCell::new(Session::default()));
    let mut ctx = WebContext::new(Some(profile.clone()));
    let webview = build_webview(&window, &mut ctx, &start, dark, &proxy, &session);
    let p = proxy.clone();
    win::install_hooks(&webview, move |e| {
        let _ = p.send_event(match e {
            EngineEvent::Url(u) => UserEvent::Url(u),
            EngineEvent::FocusBar => UserEvent::FocusBar,
            EngineEvent::Failed(u) => UserEvent::Failed(u),
        });
    });
    layout(&window, &mut bar, &webview);
    if start == "about:blank" {
        bar.focus_all();
    }

    let mut webview = Some(webview);
    event_loop.run_return(|event, _, cf| {
        *cf = ControlFlow::Wait;
        let Some(wv) = webview.as_ref() else { return };
        match event {
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    layout(&window, &mut bar, wv)
                }
                WindowEvent::CloseRequested => {
                    webview = None;
                    *cf = ControlFlow::Exit;
                }
                _ => {}
            },
            Event::UserEvent(e) => handle(e, wv, &window, &bar, &session),
            _ => {}
        }
    });
    drop(window);
    drop(ctx);
    wipe_profile(&profile);
}

fn build_webview(
    window: &Window,
    ctx: &mut WebContext,
    start: &str,
    dark: bool,
    proxy: &tao::event_loop::EventLoopProxy<UserEvent>,
    session: &Rc<RefCell<Session>>,
) -> WebView {
    let (p1, p2, p3, p4) = (proxy.clone(), proxy.clone(), proxy.clone(), proxy.clone());
    let s = session.clone();
    WebViewBuilder::new_with_web_context(ctx)
        .with_url(start)
        .with_incognito(true)
        .with_background_color(if dark {
            (32, 33, 36, 255)
        } else {
            (255, 255, 255, 255)
        })
        // Every top-level navigation: drop tracking parameters, force HTTPS.
        .with_navigation_handler(move |u| {
            if let Some(clean) = url::clean(&u) {
                let _ = p1.send_event(UserEvent::Go(clean));
                return false;
            }
            let mut s = s.borrow_mut();
            if !s.http_allowed.contains(url::host(&u))
                && let Some(https) = url::upgrade(&u)
            {
                s.upgraded.insert(https.clone());
                let _ = p1.send_event(UserEvent::Go(https));
                return false;
            }
            true
        })
        // No tabs yet: links that want a new window open here.
        .with_new_window_req_handler(move |u, _| {
            let _ = p2.send_event(UserEvent::Go(u));
            NewWindowResponse::Deny
        })
        .with_document_title_changed_handler(move |t| {
            let _ = p3.send_event(UserEvent::Title(t));
        })
        // Only message: the "continue over HTTP" button on our own page.
        .with_ipc_handler(move |req| {
            if req.body() == "allow-http" {
                let _ = p4.send_event(UserEvent::AllowHttp);
            }
        })
        .build_as_child(window)
        .expect("create webview")
}

fn handle(e: UserEvent, wv: &WebView, window: &Window, bar: &Bar, session: &Rc<RefCell<Session>>) {
    match e {
        UserEvent::Go(text) if !text.trim().is_empty() => {
            session.borrow_mut().pending_http = None;
            let _ = wv.load_url(&url::from_input(&text));
            let _ = wv.focus();
        }
        UserEvent::Go(_) => {}
        UserEvent::Cancel => {
            let _ = wv.focus();
            bar.set_text(&wv.url().unwrap_or_default());
        }
        UserEvent::FocusBar => bar.focus_all(),
        UserEvent::Url(u) => {
            if !u.starts_with("about:") && !u.starts_with("data:") {
                bar.set_text(&u);
            }
        }
        UserEvent::Title(t) => {
            window.set_title(&if t.is_empty() {
                "Zurfer".into()
            } else {
                format!("{t} - Zurfer")
            });
        }
        UserEvent::Failed(u) => {
            let mut s = session.borrow_mut();
            if s.upgraded.remove(&u) {
                let http = u.replacen("https://", "http://", 1);
                let page = not_secure_page(url::host(&http));
                bar.set_text(&http);
                s.pending_http = Some(http);
                drop(s);
                let _ = wv.load_html(&page);
            }
        }
        UserEvent::AllowHttp => {
            // Validate: only from our own page, and only while it is shown.
            let on_our_page = wv
                .url()
                .is_ok_and(|u| u.starts_with("about:") || u.starts_with("data:"));
            let mut s = session.borrow_mut();
            if let (true, Some(http)) = (on_our_page, s.pending_http.take()) {
                s.http_allowed.insert(url::host(&http).to_string());
                drop(s);
                let _ = wv.load_url(&http);
            }
        }
    }
}

/// Address bar on top, page below, in physical pixels.
fn layout(window: &Window, bar: &mut Bar, wv: &WebView) {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let bar_px = (BAR_HEIGHT * scale).round() as u32;
    bar.layout(size.width, bar_px, scale);
    let _ = wv.set_bounds(Rect {
        position: PhysicalPosition::new(0, bar_px as i32).into(),
        size: PhysicalSize::new(size.width, size.height.saturating_sub(bar_px)).into(),
    });
}

/// Shown when the HTTPS version of an HTTP address fails to load.
fn not_secure_page(host: &str) -> String {
    let host: String = host
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || ".-:[]".contains(*c))
        .collect();
    format!(
        "<!doctype html><meta charset=utf-8><meta name=color-scheme content='light dark'>\
         <title>Not secure</title><style>body{{font:15px 'Segoe UI',sans-serif;max-width:34em;\
         margin:15vh auto;padding:0 1em}}button{{font:inherit;padding:.5em 1em}}</style>\
         <h2>{host} has no secure connection</h2>\
         <p>Zurfer opens sites over HTTPS only. Over plain HTTP, anyone on your network \
         can see and change this page.</p>\
         <button onclick=\"window.ipc.postMessage('allow-http')\">Continue over HTTP (not secure)</button>"
    )
}

/// Deletes profile folders left behind by earlier runs (e.g. a crash).
/// A folder still used by a running Zurfer cannot be renamed, so it is skipped.
fn wipe_stale_profiles() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for e in entries.flatten() {
        if e.file_name().to_string_lossy().starts_with(PROFILE_PREFIX) {
            try_wipe(&e.path());
        }
    }
}

/// Deletes this run's profile once the engine has released it.
fn wipe_profile(profile: &Path) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while profile.exists() && !try_wipe(profile) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// Renames then deletes `dir`. The rename fails while any file inside is
/// open, which tells us the engine still uses it.
fn try_wipe(dir: &Path) -> bool {
    let doomed: PathBuf = dir.with_extension("wipe");
    if dir != doomed && std::fs::rename(dir, &doomed).is_err() {
        return false;
    }
    std::fs::remove_dir_all(&doomed).is_ok()
}
