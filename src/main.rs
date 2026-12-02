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

mod shield;
mod toolbar;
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

use shield::Shield;
use toolbar::{BarEvent, Toolbar};
use win::{EngineEvent, Nav};

const PROFILE_PREFIX: &str = "zurfer-profile-";

enum UserEvent {
    Go(String),
    Cancel,
    Back,
    Forward,
    Reload,
    Stop,
    Loaded,
    History(bool, bool),
    FocusBar,
    Url(String),
    Title(String),
    Failed(String),
    AllowHttp,
    /// A top-level navigation to this URL is starting.
    Navigating(String),
    /// A request was blocked.
    Blocked,
    /// Class/id names reported by the page, for generic hiding rules.
    Generic(String),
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
    /// The page being shown: the "source" of every request it makes.
    page_url: String,
    page_title: String,
    blocked: usize,
    /// Generic-hiding exceptions and opt-out for the current page.
    exceptions: HashSet<String>,
    generichide: bool,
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
    // Loaded after the window exists, so it appears without waiting.
    let shield = Rc::new(Shield::new());
    let script_id = Rc::new(RefCell::new(String::new()));

    let p = proxy.clone();
    let bar = Toolbar::new(window.hwnd(), dark, move |e| {
        let _ = p.send_event(match e {
            BarEvent::Go(text) => UserEvent::Go(text),
            BarEvent::Cancel => UserEvent::Cancel,
            BarEvent::Back => UserEvent::Back,
            BarEvent::Forward => UserEvent::Forward,
            BarEvent::Reload => UserEvent::Reload,
            BarEvent::Stop => UserEvent::Stop,
        });
    });

    let session = Rc::new(RefCell::new(Session::default()));
    let mut ctx = WebContext::new(Some(profile.clone()));
    let webview = build_webview(&window, &mut ctx, &start, dark, &proxy, &session, &shield);
    let p = proxy.clone();
    win::install_hooks(&webview, move |e| {
        let _ = p.send_event(match e {
            EngineEvent::Url(u) => UserEvent::Url(u),
            EngineEvent::FocusBar => UserEvent::FocusBar,
            EngineEvent::Failed(u) => UserEvent::Failed(u),
            EngineEvent::Loaded => UserEvent::Loaded,
            EngineEvent::History(b, f) => UserEvent::History(b, f),
        });
    });
    let (s, sh, p) = (session.clone(), shield.clone(), proxy.clone());
    win::install_blocker(&webview, move |url, kind, method| {
        let Ok(mut s) = s.try_borrow_mut() else {
            return false;
        };
        let kind = if kind == "subdocument" && url == s.page_url {
            "document"
        } else {
            kind
        };
        let block = sh.blocks(url, &s.page_url, kind, method);
        if block {
            s.blocked += 1;
            let _ = p.send_event(UserEvent::Blocked);
        }
        block
    });
    layout(&window, &bar, &webview);
    if start == "about:blank" {
        bar.focus_address();
    }

    let mut webview = Some(webview);
    event_loop.run_return(|event, _, cf| {
        *cf = ControlFlow::Wait;
        let Some(wv) = webview.as_ref() else { return };
        match event {
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => {
                    layout(&window, &bar, wv)
                }
                WindowEvent::CloseRequested => {
                    webview = None;
                    *cf = ControlFlow::Exit;
                }
                _ => {}
            },
            Event::UserEvent(e) => handle(
                e,
                &Ctx {
                    wv,
                    window: &window,
                    bar: &bar,
                    session: &session,
                    shield: &shield,
                    script_id: &script_id,
                    dark,
                },
            ),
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
    shield: &Rc<Shield>,
) -> WebView {
    let (p1, p2, p3, p4) = (proxy.clone(), proxy.clone(), proxy.clone(), proxy.clone());
    let (s, s2, sh) = (session.clone(), session.clone(), shield.clone());
    WebViewBuilder::new_with_web_context(ctx)
        .with_url(start)
        .with_incognito(true)
        .with_initialization_script(shield::PAGE_SCRIPT)
        .with_background_color(toolbar::page_background(dark))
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
            s.page_url = u.clone();
            s.blocked = 0;
            let _ = p1.send_event(UserEvent::Navigating(u));
            true
        })
        // No tabs yet: links that want a new window open here, unless the
        // address is an ad network (pop-ups / pop-unders), which is dropped.
        .with_new_window_req_handler(move |u, _| {
            let Ok(mut s) = s2.try_borrow_mut() else {
                return NewWindowResponse::Deny;
            };
            let ad = ["subdocument", "document"]
                .iter()
                .any(|kind| sh.blocks(&u, &s.page_url, kind, "GET"));
            if ad {
                s.blocked += 1;
                let _ = p2.send_event(UserEvent::Blocked);
            } else {
                let _ = p2.send_event(UserEvent::Go(u));
            }
            NewWindowResponse::Deny
        })
        .with_document_title_changed_handler(move |t| {
            let _ = p3.send_event(UserEvent::Title(t));
        })
        // Two messages only: the "continue over HTTP" button on our own
        // page, and class/id names for generic hiding ("g .a #b ...").
        .with_ipc_handler(move |req| {
            let body = req.body();
            if body == "allow-http" {
                let _ = p4.send_event(UserEvent::AllowHttp);
            } else if let Some(names) = body.strip_prefix("g ")
                && names.len() < 256 * 1024
            {
                let _ = p4.send_event(UserEvent::Generic(names.to_string()));
            }
        })
        .build_as_child(window)
        .expect("create webview")
}

/// Everything the event handler needs, borrowed from `main`.
struct Ctx<'a> {
    wv: &'a WebView,
    window: &'a Window,
    bar: &'a Toolbar,
    session: &'a Rc<RefCell<Session>>,
    shield: &'a Shield,
    script_id: &'a Rc<RefCell<String>>,
    dark: bool,
}

fn handle(e: UserEvent, c: &Ctx) {
    let Ctx {
        wv,
        window,
        bar,
        session,
        shield,
        script_id,
        dark,
    } = *c;
    match e {
        UserEvent::Go(text) if !text.trim().is_empty() => {
            session.borrow_mut().pending_http = None;
            let _ = wv.load_url(&url::from_input(&text));
            let _ = wv.focus();
        }
        UserEvent::Go(_) => {}
        UserEvent::Cancel => {
            let _ = wv.focus();
            bar.set_url(&wv.url().unwrap_or_default());
        }
        UserEvent::Back => win::navigate(wv, Nav::Back),
        UserEvent::Forward => win::navigate(wv, Nav::Forward),
        UserEvent::Stop => win::navigate(wv, Nav::Stop),
        UserEvent::Reload => {
            let _ = wv.reload();
        }
        UserEvent::Loaded => bar.set_loading(false),
        UserEvent::History(back, forward) => bar.set_history(back, forward),
        UserEvent::FocusBar => bar.focus_address(),
        UserEvent::Url(u) => {
            if !u.starts_with("about:") && !u.starts_with("data:") {
                bar.set_url(&u);
            }
            bar.advance(0.6);
        }
        UserEvent::Title(t) => {
            session.borrow_mut().page_title = t;
            set_title(window, &session.borrow());
        }
        UserEvent::Blocked => bar.set_blocked(session.borrow().blocked),
        UserEvent::Navigating(u) => {
            let c = shield.cosmetics(&u);
            let mut s = session.borrow_mut();
            (s.exceptions, s.generichide) = (c.exceptions, c.generichide);
            drop(s);
            win::set_page_script(wv, &c.script, script_id);
            // Websites expect a white canvas; our own blank/internal pages
            // keep the chrome colour so dark mode never flashes white.
            let web = u.starts_with("http://") || u.starts_with("https://");
            let _ = wv.set_background_color(if web {
                (255, 255, 255, 255)
            } else {
                toolbar::page_background(dark)
            });
            bar.set_loading(true);
            bar.set_blocked(0);
        }
        UserEvent::Generic(names) => {
            let s = session.borrow();
            if !s.generichide {
                let css = shield.generic_css(&names, &s.exceptions);
                if !css.is_empty() {
                    let js = format!(
                        "window.__zurferHide&&__zurferHide({})",
                        shield::js_string(&css)
                    );
                    let _ = wv.evaluate_script(&js);
                }
            }
        }
        UserEvent::Failed(u) => {
            let mut s = session.borrow_mut();
            if s.upgraded.remove(&u) {
                let http = u.replacen("https://", "http://", 1);
                let page = not_secure_page(url::host(&http));
                bar.set_url(&http);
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

/// "Page title - Zurfer".
fn set_title(window: &Window, s: &Session) {
    window.set_title(&if s.page_title.is_empty() {
        "Zurfer".to_string()
    } else {
        format!("{} - Zurfer", s.page_title)
    });
}

/// Address bar on top, page below, in physical pixels.
fn layout(window: &Window, bar: &Toolbar, wv: &WebView) {
    let size = window.inner_size();
    let scale = window.scale_factor();
    let bar_px = (toolbar::HEIGHT * scale).round() as u32;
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
