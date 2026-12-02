// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Zurfer: a minimalist, private web browser.
//!
//! `zurfer [address ...]` opens one window with a tab per address. Browsing
//! data lives in memory (WebView2 InPrivate) and the temporary profile
//! folder is deleted on exit, or on the next start after a crash.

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
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::platform::windows::{IconExtWindows, WindowBuilderExtWindows, WindowExtWindows};
use tao::window::Icon;
use tao::window::{Theme, Window, WindowBuilder};
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder};

use shield::Shield;
use toolbar::{BarEvent, TabInfo, Toolbar};
use win::{EngineEvent, Nav};

const PROFILE_PREFIX: &str = "zurfer-profile-";
/// Hidden tabs are suspended after this long, then fully unloaded.
const FREEZE_AFTER: Duration = Duration::from_secs(2 * 60);
const UNLOAD_AFTER: Duration = Duration::from_secs(10 * 60);
/// How many closed tabs Ctrl+Shift+T can bring back (this session only).
const CLOSED_TABS: usize = 25;

enum UserEvent {
    Bar(BarEvent),
    Tab(u32, TabEvent),
}

enum TabEvent {
    /// Load this URL in the tab (cleaned / upgraded address).
    Load(String),
    /// A top-level navigation to this URL is starting.
    Navigating(String),
    Url(String),
    Title(String),
    Loaded,
    Failed(String),
    History(bool, bool),
    Blocked,
    /// Class/id names reported by the page, for generic hiding rules.
    Generic(String),
    AllowHttp,
    /// The page asked for a new window: open this URL in a new tab.
    Open(String),
}

/// One tab's state that its engine callbacks also use. Callbacks can fire
/// while the app is busy (e.g. creating a tab), so they only ever
/// `try_borrow` it, briefly.
#[derive(Default)]
struct Page {
    /// The page being shown: the "source" of every request it makes.
    url: String,
    blocked: usize,
    /// HTTPS URLs we upgraded from HTTP, to spot failed upgrades.
    upgraded: HashSet<String>,
    /// Blocking turned off for this page's site.
    shield_off: bool,
}

/// Session-wide choices, also read by callbacks. Gone when Zurfer exits.
#[derive(Default)]
struct Global {
    /// Hosts the user chose to open over plain HTTP.
    http_allowed: HashSet<String>,
    /// Hosts with blocking turned off.
    shield_off: HashSet<String>,
}

struct Tab {
    id: u32,
    /// `None` once the tab has been unloaded to save memory.
    wv: Option<WebView>,
    page: Rc<RefCell<Page>>,
    script_id: Rc<RefCell<String>>,
    url: String,
    title: String,
    loading: bool,
    can_back: bool,
    can_forward: bool,
    exceptions: HashSet<String>,
    generichide: bool,
    /// The HTTP URL offered on the "not secure" page.
    pending_http: Option<String>,
    last_active: Instant,
    frozen: bool,
}

struct App {
    window: Window,
    ctx: WebContext,
    bar: Toolbar,
    proxy: EventLoopProxy<UserEvent>,
    shield: Rc<Shield>,
    global: Rc<RefCell<Global>>,
    tabs: Vec<Tab>,
    active: usize,
    closed: Vec<String>,
    next_id: u32,
    dark: bool,
    quit: bool,
}

fn main() {
    wipe_stale_profiles();
    let profile = std::env::temp_dir().join(format!("{PROFILE_PREFIX}{}", std::process::id()));
    let mut start: Vec<String> = std::env::args()
        .skip(1)
        .map(|a| url::from_input(&a))
        .collect();
    if start.is_empty() {
        start.push("about:blank".into());
    }

    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    // The icon embedded by build.rs (resource 1).
    let icon = || Icon::from_resource(1, None).ok();
    let window = WindowBuilder::new()
        .with_title("Zurfer")
        .with_window_icon(icon())
        .with_taskbar_icon(icon())
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .build(&event_loop)
        .expect("create window");
    let dark = window.theme() == Theme::Dark;
    let p = proxy.clone();
    let bar = Toolbar::new(window.hwnd(), dark, move |e| {
        let _ = p.send_event(UserEvent::Bar(e));
    });
    let mut app = App {
        window,
        ctx: WebContext::new(Some(profile.clone())),
        bar,
        proxy,
        // Loaded after the window exists, so it appears without waiting.
        shield: Rc::new(Shield::new()),
        global: Rc::default(),
        tabs: Vec::new(),
        active: 0,
        closed: Vec::new(),
        next_id: 0,
        dark,
        quit: false,
    };
    for (i, u) in start.iter().enumerate() {
        app.open_tab(u, i, i == 0);
    }
    app.layout();

    event_loop.run_return(|event, _, cf| {
        match event {
            Event::WindowEvent { event, .. } => match event {
                WindowEvent::Resized(_) | WindowEvent::ScaleFactorChanged { .. } => app.layout(),
                WindowEvent::CloseRequested => app.quit = true,
                _ => {}
            },
            Event::UserEvent(UserEvent::Bar(e)) => app.on_bar(e),
            Event::UserEvent(UserEvent::Tab(id, e)) => app.on_tab(id, e),
            _ => {}
        }
        app.maintain();
        *cf = if app.quit {
            ControlFlow::Exit
        } else {
            app.next_deadline()
                .map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
        };
    });
    app.tabs.clear();
    drop(app);
    wipe_profile(&profile);
}

impl App {
    /// Opens `url` in a new tab at `index`.
    fn open_tab(&mut self, url: &str, index: usize, activate: bool) {
        self.next_id += 1;
        let mut tab = Tab {
            id: self.next_id,
            wv: None,
            page: Rc::default(),
            script_id: Rc::default(),
            url: url.to_string(),
            title: String::new(),
            loading: false,
            can_back: false,
            can_forward: false,
            exceptions: HashSet::new(),
            generichide: false,
            pending_http: None,
            last_active: Instant::now(),
            frozen: false,
        };
        tab.wv = Some(self.create_webview(tab.id, url, &tab.page, activate));
        let index = index.min(self.tabs.len());
        if !self.tabs.is_empty() && index <= self.active {
            self.active += 1;
        }
        self.tabs.insert(index, tab);
        if activate {
            self.activate(index);
        } else {
            self.sync_tabs();
        }
    }

    fn create_webview(
        &mut self,
        id: u32,
        url: &str,
        page: &Rc<RefCell<Page>>,
        visible: bool,
    ) -> WebView {
        let dark = self.dark;
        let p = self.proxy.clone();
        let send = move |e: TabEvent| {
            let _ = p.send_event(UserEvent::Tab(id, e));
        };
        let (s1, s2, s3, s4) = (send.clone(), send.clone(), send.clone(), send.clone());
        let (page1, page2, page3) = (page.clone(), page.clone(), page.clone());
        let global = self.global.clone();
        let shield = self.shield.clone();
        let web = url.starts_with("http");
        let bounds = self.page_bounds();
        let wv = WebViewBuilder::new_with_web_context(&mut self.ctx)
            .with_url(url)
            .with_visible(visible)
            .with_bounds(bounds)
            .with_incognito(true)
            .with_initialization_script(shield::PAGE_SCRIPT)
            .with_background_color(if web {
                (255, 255, 255, 255)
            } else {
                toolbar::page_background(dark)
            })
            // Every top-level navigation: drop tracking parameters, force HTTPS.
            .with_navigation_handler(move |u| {
                if let Some(clean) = url::clean(&u) {
                    s1(TabEvent::Load(clean));
                    return false;
                }
                let g = global.try_borrow();
                let host = url::host(&u);
                let http_ok = g.as_ref().is_ok_and(|g| g.http_allowed.contains(host));
                if !http_ok && let Some(https) = url::upgrade(&u) {
                    if let Ok(mut pg) = page1.try_borrow_mut() {
                        pg.upgraded.insert(https.clone());
                    }
                    s1(TabEvent::Load(https));
                    return false;
                }
                if let Ok(mut pg) = page1.try_borrow_mut() {
                    pg.url = u.clone();
                    pg.blocked = 0;
                    pg.shield_off = g.as_ref().is_ok_and(|g| g.shield_off.contains(host));
                }
                s1(TabEvent::Navigating(u));
                true
            })
            // Links that want a new window open in a new tab, unless the
            // address is an ad network (pop-ups / pop-unders): dropped.
            .with_new_window_req_handler(move |u, _| {
                let Ok(mut pg) = page2.try_borrow_mut() else {
                    return NewWindowResponse::Deny;
                };
                let ad = !pg.shield_off
                    && ["subdocument", "document"]
                        .iter()
                        .any(|kind| shield.blocks(&u, &pg.url, kind, "GET"));
                if ad {
                    pg.blocked += 1;
                    s2(TabEvent::Blocked);
                } else {
                    s2(TabEvent::Open(u));
                }
                NewWindowResponse::Deny
            })
            .with_document_title_changed_handler(move |t| s3(TabEvent::Title(t)))
            // Two messages only: the "continue over HTTP" button on our own
            // page, and class/id names for generic hiding ("g .a #b ...").
            .with_ipc_handler(move |req| {
                let body = req.body();
                if body == "allow-http" {
                    s4(TabEvent::AllowHttp);
                } else if let Some(names) = body.strip_prefix("g ")
                    && names.len() < 256 * 1024
                {
                    s4(TabEvent::Generic(names.to_string()));
                }
            })
            .build_as_child(&self.window)
            .expect("create webview");

        let p = self.proxy.clone();
        win::install_hooks(&wv, move |e| {
            let _ = p.send_event(match e {
                EngineEvent::Url(u) => UserEvent::Tab(id, TabEvent::Url(u)),
                EngineEvent::Failed(u) => UserEvent::Tab(id, TabEvent::Failed(u)),
                EngineEvent::Loaded => UserEvent::Tab(id, TabEvent::Loaded),
                EngineEvent::History(b, f) => UserEvent::Tab(id, TabEvent::History(b, f)),
                EngineEvent::Key(cmd) => UserEvent::Bar(cmd),
            });
        });
        let shield = self.shield.clone();
        win::install_blocker(&wv, move |url, kind, method| {
            let Ok(mut pg) = page3.try_borrow_mut() else {
                return false;
            };
            if pg.shield_off {
                return false;
            }
            let kind = if kind == "subdocument" && url == pg.url {
                "document"
            } else {
                kind
            };
            let block = shield.blocks(url, &pg.url, kind, method);
            if block {
                pg.blocked += 1;
                send(TabEvent::Blocked);
            }
            block
        });
        wv
    }

    fn active_tab(&self) -> &Tab {
        &self.tabs[self.active]
    }

    /// Shows tab `i`, reloading it first if it was unloaded.
    fn activate(&mut self, i: usize) {
        let i = i.min(self.tabs.len() - 1);
        if i != self.active
            && let Some(old) = self.tabs.get_mut(self.active)
        {
            old.last_active = Instant::now();
            if let Some(wv) = &old.wv {
                let _ = wv.set_visible(false);
            }
        }
        self.active = i;
        if self.tabs[i].wv.is_none() {
            let (id, url, page) = (
                self.tabs[i].id,
                self.tabs[i].url.clone(),
                self.tabs[i].page.clone(),
            );
            let wv = self.create_webview(id, &url, &page, true);
            self.tabs[i].wv = Some(wv);
        }
        let bounds = self.page_bounds();
        let tab = &mut self.tabs[i];
        tab.frozen = false;
        tab.last_active = Instant::now();
        if let Some(wv) = &tab.wv {
            let _ = wv.set_bounds(bounds);
            let _ = wv.set_visible(true);
            let _ = wv.focus();
        }
        let blank = tab.url == "about:blank";
        self.sync_bar();
        if blank {
            self.bar.focus_address();
        }
    }

    fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        let tab = self.tabs.remove(i);
        if tab.url.starts_with("http") {
            self.closed.push(tab.url.clone());
            if self.closed.len() > CLOSED_TABS {
                self.closed.remove(0);
            }
        }
        drop(tab.wv);
        if self.tabs.is_empty() {
            self.quit = true;
            return;
        }
        // A site's data goes when its last tab closes.
        let host = url::host(&tab.url).to_string();
        if !host.is_empty()
            && !self.tabs.iter().any(|t| url::host(&t.url) == host)
            && let Some(wv) = self.tabs.iter().find_map(|t| t.wv.as_ref())
        {
            win::clear_site_data(wv, &format!("https://{host}"));
            win::clear_site_data(wv, &format!("http://{host}"));
        }
        if i < self.active || self.active >= self.tabs.len() {
            self.active = self.active.saturating_sub(1);
        }
        let a = self.active;
        self.active = usize::MAX; // force a full switch
        self.activate(a);
    }

    fn on_bar(&mut self, e: BarEvent) {
        let n = self.tabs.len();
        match e {
            BarEvent::Go(text) if !text.trim().is_empty() => {
                let tab = &mut self.tabs[self.active];
                tab.pending_http = None;
                if let Some(wv) = &tab.wv {
                    let _ = wv.load_url(&url::from_input(&text));
                    let _ = wv.focus();
                }
            }
            BarEvent::Go(_) => {}
            BarEvent::Cancel => {
                let tab = self.active_tab();
                if let Some(wv) = &tab.wv {
                    let _ = wv.focus();
                }
                self.bar.set_url(&tab.url);
            }
            BarEvent::Back => self.nav(Nav::Back),
            BarEvent::Forward => self.nav(Nav::Forward),
            BarEvent::Stop => self.nav(Nav::Stop),
            BarEvent::Reload => {
                if let Some(wv) = &self.active_tab().wv {
                    let _ = wv.reload();
                }
            }
            BarEvent::FocusAddress => self.bar.focus_address(),
            BarEvent::NewTab => self.open_tab("about:blank", self.active + 1, true),
            BarEvent::CloseTab(i) => self.close_tab(i),
            BarEvent::CloseActiveTab => self.close_tab(self.active),
            BarEvent::SelectTab(i) => self.activate(i.min(n - 1)),
            BarEvent::NextTab => self.activate((self.active + 1) % n),
            BarEvent::PrevTab => self.activate((self.active + n - 1) % n),
            BarEvent::ReopenTab => {
                if let Some(u) = self.closed.pop() {
                    self.open_tab(&u, self.active + 1, true);
                }
            }
            BarEvent::Shield => {
                let host = url::host(&self.active_tab().url).to_string();
                if host.is_empty() {
                    return;
                }
                let mut g = self.global.borrow_mut();
                if !g.shield_off.remove(&host) {
                    g.shield_off.insert(host);
                }
                drop(g);
                if let Some(wv) = &self.active_tab().wv {
                    let _ = wv.reload();
                }
            }
        }
    }

    fn nav(&self, nav: Nav) {
        if let Some(wv) = &self.active_tab().wv {
            win::navigate(wv, nav);
        }
    }

    fn on_tab(&mut self, id: u32, e: TabEvent) {
        let Some(i) = self.tabs.iter().position(|t| t.id == id) else {
            return;
        };
        let active = i == self.active;
        let (shield, dark) = (self.shield.clone(), self.dark);
        let tab = &mut self.tabs[i];
        let Some(wv) = tab.wv.as_ref() else { return };
        match e {
            TabEvent::Load(u) => {
                let _ = wv.load_url(&u);
            }
            TabEvent::Navigating(u) => {
                let off = tab.page.borrow().shield_off;
                let c = shield.cosmetics(&u);
                (tab.exceptions, tab.generichide) = (c.exceptions, c.generichide || off);
                win::set_page_script(wv, if off { "" } else { &c.script }, &tab.script_id);
                // Websites expect a white canvas; our own blank/internal pages
                // keep the chrome colour so dark mode never flashes white.
                let web = u.starts_with("http://") || u.starts_with("https://");
                let _ = wv.set_background_color(if web {
                    (255, 255, 255, 255)
                } else {
                    toolbar::page_background(dark)
                });
                tab.loading = true;
                tab.url = u;
            }
            TabEvent::Url(u) => {
                if !u.starts_with("data:") {
                    tab.url = u;
                }
                if active {
                    self.bar.advance(0.6);
                }
            }
            TabEvent::Title(t) => tab.title = t,
            TabEvent::Loaded => tab.loading = false,
            TabEvent::History(b, f) => (tab.can_back, tab.can_forward) = (b, f),
            TabEvent::Blocked => {}
            TabEvent::Generic(names) => {
                if !tab.generichide {
                    let css = shield.generic_css(&names, &tab.exceptions);
                    if !css.is_empty() {
                        let js = format!(
                            "window.__zurferHide&&__zurferHide({})",
                            shield::js_string(&css)
                        );
                        let _ = wv.evaluate_script(&js);
                    }
                }
                return;
            }
            TabEvent::Failed(u) => {
                if tab.page.borrow_mut().upgraded.remove(&u) {
                    let http = u.replacen("https://", "http://", 1);
                    let _ = wv.load_html(&not_secure_page(url::host(&http)));
                    tab.url = http.clone();
                    tab.pending_http = Some(http);
                }
            }
            TabEvent::AllowHttp => {
                // Validate: only from our own page, and only while it is shown.
                let on_our_page = wv
                    .url()
                    .is_ok_and(|u| u.starts_with("about:") || u.starts_with("data:"));
                if let (true, Some(http)) = (on_our_page, tab.pending_http.take()) {
                    let host = url::host(&http).to_string();
                    self.global.borrow_mut().http_allowed.insert(host);
                    let _ = wv.load_url(&http);
                }
            }
            TabEvent::Open(u) => {
                self.open_tab(&u, i + 1, true);
                return;
            }
        }
        if active {
            self.sync_bar();
        } else {
            self.sync_tabs();
        }
    }

    /// Pushes the active tab's state to the chrome and window title.
    fn sync_bar(&self) {
        let tab = self.active_tab();
        let pg = tab.page.borrow();
        self.bar.set_url(&tab.url);
        self.bar.set_history(tab.can_back, tab.can_forward);
        self.bar.set_shield(pg.blocked, pg.shield_off);
        self.bar.set_loading(tab.loading);
        self.window.set_title(&if tab.title.is_empty() {
            "Zurfer".to_string()
        } else {
            format!("{} - Zurfer", tab.title)
        });
        drop(pg);
        self.sync_tabs();
    }

    fn sync_tabs(&self) {
        let tabs = self
            .tabs
            .iter()
            .map(|t| TabInfo {
                title: t.title.clone(),
                loading: t.loading,
            })
            .collect();
        self.bar.set_tabs(tabs, self.active);
    }

    /// Suspends, then unloads, tabs that stay hidden.
    fn maintain(&mut self) {
        let now = Instant::now();
        let active = self.active;
        for (i, t) in self.tabs.iter_mut().enumerate() {
            let Some(wv) = &t.wv else { continue };
            if i == active {
                continue;
            }
            let idle = now - t.last_active;
            if idle >= UNLOAD_AFTER {
                if win::playing_audio(wv) {
                    t.last_active = now - FREEZE_AFTER; // check again later
                } else {
                    t.wv = None;
                    t.frozen = false;
                }
            } else if idle >= FREEZE_AFTER && !t.frozen {
                win::try_suspend(wv);
                t.frozen = true;
            }
        }
    }

    /// When `maintain` next has work to do; `None` means sleep until an event.
    fn next_deadline(&self) -> Option<Instant> {
        self.tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != self.active && t.wv.is_some())
            .map(|(_, t)| t.last_active + if t.frozen { UNLOAD_AFTER } else { FREEZE_AFTER })
            .min()
    }

    fn page_bounds(&self) -> Rect {
        let size = self.window.inner_size();
        let bar_px = (toolbar::HEIGHT * self.window.scale_factor()).round() as u32;
        Rect {
            position: PhysicalPosition::new(0, bar_px as i32).into(),
            size: PhysicalSize::new(size.width, size.height.saturating_sub(bar_px)).into(),
        }
    }

    /// Chrome on top, pages below, in physical pixels.
    fn layout(&self) {
        let size = self.window.inner_size();
        let scale = self.window.scale_factor();
        let bar_px = (toolbar::HEIGHT * scale).round() as u32;
        self.bar.layout(size.width, bar_px, scale);
        let bounds = self.page_bounds();
        for wv in self.tabs.iter().filter_map(|t| t.wv.as_ref()) {
            let _ = wv.set_bounds(bounds);
        }
    }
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
