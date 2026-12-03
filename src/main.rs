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

mod config;
mod shield;
mod toolbar;
mod updater;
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
use wry::{NewWindowResponse, Rect, WebContext, WebView, WebViewBuilder, WebViewBuilderExtWindows};

use config::Config;
use shield::Shield;
use toolbar::{BarEvent, MenuEntry, TabInfo, Toolbar};
use win::{EngineEvent, Nav};

const PROFILE_PREFIX: &str = "zurfer-profile-";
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
    Audio(bool),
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
    /// Images and video blocked for this page's site (lite mode).
    images_off: bool,
}

/// Session-wide choices, also read by callbacks. Gone when Zurfer exits.
#[derive(Default)]
struct Global {
    /// Ad and tracker blocking on (from the settings).
    blocking: bool,
    /// Hosts the user chose to open over plain HTTP.
    http_allowed: HashSet<String>,
    /// Hosts with blocking, JavaScript or images turned off (session only).
    shield_off: HashSet<String>,
    js_off: HashSet<String>,
    images_off: HashSet<String>,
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
    audio: bool,
    muted: bool,
    /// An isolated tab has its own engine profile, shared with nothing and
    /// wiped when the tab closes. Declared after `wv`, so it drops after it.
    isolated: bool,
    ctx: Option<WebContext>,
    dir: Option<PathBuf>,
}

struct App {
    cfg: Config,
    window: Window,
    ctx: WebContext,
    /// The shared profile folder; replaced by Burn.
    profile: PathBuf,
    generation: u32,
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
    // No console in release builds: show unexpected errors instead of
    // vanishing. (The temporary profile is wiped on the next start.)
    std::panic::set_hook(Box::new(|info| {
        win::message_box(
            0,
            "Zurfer",
            &format!(
                "Zurfer stopped because of an unexpected error:

{info}

                 Please report it at github.com/danielmonge25/Zurfer/issues"
            ),
        );
    }));
    // The engine ships with Windows 10/11, but can be missing.
    if !win::engine_installed() {
        win::message_box(
            0,
            "Zurfer",
            "Zurfer needs the Microsoft Edge WebView2 Runtime, which is missing              on this PC. The download page will open now; install it and start              Zurfer again.",
        );
        win::open_external("https://go.microsoft.com/fwlink/p/?LinkId=2124703");
        return;
    }
    wipe_stale_profiles();
    let profile = std::env::temp_dir().join(format!("{PROFILE_PREFIX}{}", std::process::id()));
    let cfg = Config::load();
    let search = cfg.search.template().to_string();
    let mut start: Vec<String> = std::env::args()
        .skip(1)
        .map(|a| url::from_input(&a, &search))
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
    let dark = is_dark(&cfg, &window);
    let p = proxy.clone();
    let bar = Toolbar::new(window.hwnd(), dark, move |e| {
        let _ = p.send_event(UserEvent::Bar(e));
    });
    let global = Rc::new(RefCell::new(Global {
        blocking: cfg.blocking,
        ..Global::default()
    }));
    let mut app = App {
        cfg,
        window,
        ctx: WebContext::new(Some(profile.clone())),
        profile,
        generation: 0,
        bar,
        proxy,
        // Loaded after the window exists, so it appears without waiting.
        shield: Rc::new(Shield::new(
            updater::cache_path().and_then(|p| std::fs::read(p).ok()),
        )),
        global,
        tabs: Vec::new(),
        active: 0,
        closed: Vec::new(),
        next_id: 0,
        dark,
        quit: false,
    };
    for (i, u) in start.iter().enumerate() {
        app.open_tab(u, i, i == 0, false);
    }
    app.layout();
    if app.cfg.list_updates {
        updater::spawn_if_due(false);
    }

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
    let dirs = app.profile_dirs();
    app.tabs.clear();
    drop(app);
    for dir in dirs {
        wipe_profile(&dir);
    }
}

impl App {
    /// Every profile folder in use (shared + isolated tabs).
    fn profile_dirs(&self) -> Vec<PathBuf> {
        let mut dirs = vec![self.profile.clone()];
        dirs.extend(self.tabs.iter().filter_map(|t| t.dir.clone()));
        dirs
    }

    /// Opens `url` in a new tab at `index`.
    fn open_tab(&mut self, url: &str, index: usize, activate: bool, isolated: bool) {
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
            audio: false,
            muted: false,
            isolated,
            ctx: None,
            dir: None,
        };
        if isolated {
            let dir = std::env::temp_dir().join(format!(
                "{PROFILE_PREFIX}{}-iso{}",
                std::process::id(),
                tab.id
            ));
            let mut ctx = WebContext::new(Some(dir.clone()));
            tab.wv = Some(self.create_webview(tab.id, url, &tab.page, activate, Some(&mut ctx)));
            (tab.ctx, tab.dir) = (Some(ctx), Some(dir));
        } else {
            tab.wv = Some(self.create_webview(tab.id, url, &tab.page, activate, None));
        }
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
        isolated: Option<&mut WebContext>,
    ) -> WebView {
        let dark = self.dark;
        let p = self.proxy.clone();
        let send = move |e: TabEvent| {
            let _ = p.send_event(UserEvent::Tab(id, e));
        };
        let (s1, s2, s3, s4) = (send.clone(), send.clone(), send.clone(), send.clone());
        let (page1, page2, page3) = (page.clone(), page.clone(), page.clone());
        let (global, global2, global3) = (
            self.global.clone(),
            self.global.clone(),
            self.global.clone(),
        );
        let shield = self.shield.clone();
        let web = url.starts_with("http");
        let bounds = self.page_bounds();
        // wry's defaults (no mini menu, no SmartScreen lookups) + our cap.
        let args = format!(
            "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection \
             --renderer-process-limit={}",
            self.cfg.max_renderers
        );
        let ctx = match isolated {
            Some(ctx) => ctx,
            None => &mut self.ctx,
        };
        let builder = WebViewBuilder::new_with_web_context(ctx);
        // A blank tab shows the built-in new-tab page (mark, clock, date).
        let builder = if url == "about:blank" {
            builder.with_html(include_str!("newtab.html"))
        } else {
            builder.with_url(url)
        };
        let wv = builder
            .with_visible(visible)
            .with_bounds(bounds)
            .with_additional_browser_args(args)
            // Set before the first page loads, so `prefers-color-scheme` is
            // right from the start (changed live by `configure_profile`).
            .with_theme(match theme_scheme(self.cfg.theme) {
                None => wry::Theme::Auto,
                Some(false) => wry::Theme::Light,
                Some(true) => wry::Theme::Dark,
            })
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
                    pg.images_off = g.as_ref().is_ok_and(|g| g.images_off.contains(host));
                }
                s1(TabEvent::Navigating(u));
                true
            })
            // Links that want a new window open in a new tab; sized pop-ups
            // (sign-in) open as pop-ups; ad networks (pop-unders): dropped.
            .with_new_window_req_handler(move |u, features| {
                let Ok(mut pg) = page2.try_borrow_mut() else {
                    return NewWindowResponse::Deny;
                };
                let blocking = global2.try_borrow().is_ok_and(|g| g.blocking);
                let ad = blocking
                    && !pg.shield_off
                    && ["subdocument", "document"]
                        .iter()
                        .any(|kind| shield.blocks(&u, &pg.url, kind, "GET"));
                if ad {
                    pg.blocked += 1;
                    s2(TabEvent::Blocked);
                } else if features.size.is_some() {
                    // A sized pop-up (sign-in, payment): a real pop-up
                    // window that keeps `window.opener`, in the same
                    // private session, so the page gets its answer back.
                    return NewWindowResponse::Allow;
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

        let (p, global) = (self.proxy.clone(), self.global.clone());
        win::install_hooks(
            &wv,
            move |e| {
                let _ = p.send_event(match e {
                    EngineEvent::Url(u) => UserEvent::Tab(id, TabEvent::Url(u)),
                    EngineEvent::Failed(u) => UserEvent::Tab(id, TabEvent::Failed(u)),
                    EngineEvent::Loaded => UserEvent::Tab(id, TabEvent::Loaded),
                    EngineEvent::History(b, f) => UserEvent::Tab(id, TabEvent::History(b, f)),
                    EngineEvent::Audio(a) => UserEvent::Tab(id, TabEvent::Audio(a)),
                    EngineEvent::Key(cmd) => UserEvent::Bar(cmd),
                });
            },
            // Per-site JavaScript switch (shield menu), decided per page.
            move |u: &str| {
                !global
                    .try_borrow()
                    .is_ok_and(|g| g.js_off.contains(url::host(u)))
            },
        );
        win::configure_profile(&wv, theme_scheme(self.cfg.theme), &self.cfg.download_folder);
        let shield = self.shield.clone();
        win::install_blocker(&wv, move |url, kind, method| {
            let Ok(mut pg) = page3.try_borrow_mut() else {
                return false;
            };
            // Lite mode: no images or video for this site.
            if pg.images_off && (kind == "image" || kind == "media") {
                return true;
            }
            if pg.shield_off || !global3.try_borrow().is_ok_and(|g| g.blocking) {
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
            // Only shared-profile tabs are ever unloaded.
            let wv = self.create_webview(id, &url, &page, true, None);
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
        drop(tab.ctx);
        if let Some(dir) = tab.dir {
            // An isolated tab's whole profile goes with it.
            std::thread::spawn(move || wipe_profile(&dir));
        }
        if self.tabs.is_empty() {
            self.quit = true;
            return;
        }
        // A site's data goes when its last tab closes.
        let host = url::host(&tab.url).to_string();
        if !tab.isolated
            && !host.is_empty()
            && !self
                .tabs
                .iter()
                .any(|t| !t.isolated && url::host(&t.url) == host)
            && let Some(wv) = self
                .tabs
                .iter()
                .filter(|t| !t.isolated)
                .find_map(|t| t.wv.as_ref())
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
            BarEvent::Go(text) if text.trim_start().starts_with('>') => {
                self.command(text.trim_start()[1..].trim());
            }
            BarEvent::Go(text) if !text.trim().is_empty() => {
                let tab = &mut self.tabs[self.active];
                tab.pending_http = None;
                if let Some(wv) = &tab.wv {
                    let _ = wv.load_url(&url::from_input(&text, self.cfg.search.template()));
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
            BarEvent::NewTab => self.open_tab("about:blank", self.active + 1, true, false),
            BarEvent::IsolatedTab => self.open_tab("about:blank", self.active + 1, true, true),
            BarEvent::MuteTab(i) => {
                if let Some(tab) = self.tabs.get_mut(i)
                    && let Some(wv) = &tab.wv
                {
                    tab.muted = !tab.muted;
                    win::set_muted(wv, tab.muted);
                    self.sync_tabs();
                }
            }
            BarEvent::CopyLink => {
                let u = self.active_tab().url.clone();
                if u.starts_with("http") {
                    let clean = url::clean(&u).unwrap_or(u);
                    if win::copy_text(self.window.hwnd(), &clean) {
                        self.bar.flash("Clean link copied");
                    }
                }
            }
            BarEvent::Burn => {
                if win::confirm(
                    self.window.hwnd(),
                    "Burn everything?",
                    "Close all tabs and forget everything from this session: cookies, \
                     logins, history, cache. Zurfer starts fresh.",
                ) {
                    self.burn();
                }
            }
            BarEvent::CloseTab(i) => self.close_tab(i),
            BarEvent::CloseActiveTab => self.close_tab(self.active),
            BarEvent::SelectTab(i) => self.activate(i.min(n - 1)),
            BarEvent::NextTab => self.activate((self.active + 1) % n),
            BarEvent::MoveTab(from, to) => self.move_tab(from, to),
            BarEvent::MoveActiveLeft => self.move_tab(self.active, self.active.saturating_sub(1)),
            BarEvent::MoveActiveRight => self.move_tab(self.active, (self.active + 1).min(n - 1)),
            BarEvent::PrevTab => self.activate((self.active + n - 1) % n),
            BarEvent::ReopenTab => {
                if let Some(u) = self.closed.pop() {
                    self.open_tab(&u, self.active + 1, true, false);
                }
            }
            BarEvent::Shield => self.shield_menu(),
            BarEvent::Menu => self.menu(),
            BarEvent::Reader => {
                if let Some(wv) = &self.active_tab().wv {
                    let _ = wv.evaluate_script(include_str!("reader.js"));
                }
            }
        }
    }

    /// Moves tab `from` to position `to`; the moved tab becomes active.
    fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.active = to;
        self.sync_tabs();
    }

    /// Per-site switches for the current page (session only).
    fn shield_menu(&mut self) {
        let host = url::host(&self.active_tab().url).to_string();
        if host.is_empty() {
            return;
        }
        let g = self.global.borrow();
        let entries = [
            MenuEntry::Item {
                id: 1,
                label: format!("Block ads and trackers on {host}"),
                checked: !g.shield_off.contains(&host),
            },
            MenuEntry::Item {
                id: 2,
                label: "JavaScript".into(),
                checked: !g.js_off.contains(&host),
            },
            MenuEntry::Item {
                id: 3,
                label: "Images and video".into(),
                checked: !g.images_off.contains(&host),
            },
        ];
        drop(g);
        if let Some(id) = self.bar.show_menu(&entries, true) {
            self.toggle_site(&host, id);
        }
    }

    /// Flips a per-site switch (1 blocking, 2 JavaScript, 3 images) and
    /// reloads so it takes effect.
    fn toggle_site(&mut self, host: &str, which: u32) {
        let mut g = self.global.borrow_mut();
        let set = match which {
            1 => &mut g.shield_off,
            2 => &mut g.js_off,
            _ => &mut g.images_off,
        };
        let now_off = !set.remove(host);
        if now_off {
            set.insert(host.to_string());
        }
        drop(g);
        // Lite mode on: hide this page's images right away (cached images
        // would survive a reload); later loads block them at the network.
        if which == 3 && now_off {
            let tab = &self.tabs[self.active];
            tab.page.borrow_mut().images_off = true;
            if let Some(wv) = &tab.wv {
                let _ = wv.evaluate_script(
                    "window.__zurferHide&&__zurferHide('img,picture,video{display:none!important}')",
                );
            }
            return;
        }
        self.on_bar(BarEvent::Reload);
    }

    /// `> command` typed in the address pill.
    fn command(&mut self, cmd: &str) {
        let host = url::host(&self.active_tab().url).to_string();
        match cmd {
            "reader" => self.on_bar(BarEvent::Reader),
            "burn" => self.on_bar(BarEvent::Burn),
            "new" => self.on_bar(BarEvent::NewTab),
            "isolated" | "private" => self.on_bar(BarEvent::IsolatedTab),
            "copy" => self.on_bar(BarEvent::CopyLink),
            "mute" => self.on_bar(BarEvent::MuteTab(self.active)),
            "block" if !host.is_empty() => self.toggle_site(&host, 1),
            "js" if !host.is_empty() => self.toggle_site(&host, 2),
            "lite" if !host.is_empty() => self.toggle_site(&host, 3),
            "dark" | "light" | "system" => {
                self.cfg.theme = match cmd {
                    "dark" => config::Theme::Dark,
                    "light" => config::Theme::Light,
                    _ => config::Theme::System,
                };
                self.apply_theme();
                let _ = self.cfg.save();
            }
            _ => win::message_box(
                self.window.hwnd(),
                "Zurfer commands",
                "Type > and a command in the address bar:\n\n\
                 > reader    reader mode\n\
                 > burn      forget everything now\n\
                 > isolated  tab that shares nothing\n\
                 > copy      copy clean link\n\
                 > mute      mute this tab\n\
                 > block / js / lite   per-site blocking, JavaScript, images\n\
                 > dark / light / system   theme\n\n\
                 Site searches: w (Wikipedia), yt (YouTube), gh (GitHub),\n\
                 m (Maps), r (Reddit), e.g. \"w rust\".",
            ),
        }
        let tab = self.active_tab();
        self.bar.set_url(&tab.url);
        if let Some(wv) = &tab.wv {
            let _ = wv.focus();
        }
    }

    /// Closes everything, swaps in a brand-new profile, and wipes the old
    /// ones in the background: a fresh session without restarting.
    fn burn(&mut self) {
        let old = self.profile_dirs();
        self.tabs.clear();
        self.generation += 1;
        self.profile = std::env::temp_dir().join(format!(
            "{PROFILE_PREFIX}{}-{}",
            std::process::id(),
            self.generation
        ));
        self.ctx = WebContext::new(Some(self.profile.clone()));
        *self.global.borrow_mut() = Global {
            blocking: self.cfg.blocking,
            ..Global::default()
        };
        self.closed.clear();
        self.bar.clear_visits();
        std::thread::spawn(move || old.iter().for_each(|d| wipe_profile(d)));
        self.active = 0;
        self.open_tab("about:blank", 0, true, false);
    }

    /// The ... menu: a native popup, built from the current settings.
    fn menu(&mut self) {
        use config::{Search, Theme as T};
        let item = |id: u32, label: &str, checked: bool| MenuEntry::Item {
            id,
            label: label.to_string(),
            checked,
        };
        let c = &self.cfg;
        let entries = [
            item(1, "New tab\tCtrl+T", false),
            item(2, "Reopen closed tab\tCtrl+Shift+T", false),
            item(3, "Reader mode\tF9", false),
            item(4, "New isolated tab\tCtrl+Shift+N", false),
            item(5, "Copy clean link\tCtrl+Shift+C", false),
            item(6, "Burn: forget everything now\tCtrl+Shift+Del", false),
            MenuEntry::Separator,
            item(10, "Block ads and trackers", c.blocking),
            item(11, "Weekly filter-list updates", c.list_updates),
            item(12, "Update filter lists now", false),
            MenuEntry::Sub {
                label: "Search engine".into(),
                items: vec![
                    item(20, "DuckDuckGo", c.search == Search::DuckDuckGo),
                    item(21, "Brave Search", c.search == Search::Brave),
                    item(22, "Startpage", c.search == Search::Startpage),
                ],
            },
            MenuEntry::Sub {
                label: "Theme".into(),
                items: vec![
                    item(30, "System", c.theme == T::System),
                    item(31, "Light", c.theme == T::Light),
                    item(32, "Dark", c.theme == T::Dark),
                ],
            },
            MenuEntry::Separator,
            item(40, "Encrypted DNS (Windows settings)", false),
            item(41, "Open settings file", false),
            item(42, "About Zurfer", false),
        ];
        let Some(id) = self.bar.show_menu(&entries, false) else {
            return;
        };
        match id {
            1 => self.on_bar(BarEvent::NewTab),
            2 => self.on_bar(BarEvent::ReopenTab),
            3 => self.on_bar(BarEvent::Reader),
            4 => self.on_bar(BarEvent::IsolatedTab),
            5 => self.on_bar(BarEvent::CopyLink),
            6 => self.on_bar(BarEvent::Burn),
            11 => self.cfg.list_updates = !self.cfg.list_updates,
            12 => {
                updater::spawn_if_due(true);
                win::message_box(
                    self.window.hwnd(),
                    "Filter lists",
                    "Updating in the background. The new lists are used the next \
                     time Zurfer starts.",
                );
                return;
            }
            10 => {
                self.cfg.blocking = !self.cfg.blocking;
                self.global.borrow_mut().blocking = self.cfg.blocking;
                self.on_bar(BarEvent::Reload);
            }
            20..=22 => {
                self.cfg.search = [Search::DuckDuckGo, Search::Brave, Search::Startpage]
                    [(id - 20) as usize]
                    .clone();
            }
            30..=32 => {
                self.cfg.theme = [T::System, T::Light, T::Dark][(id - 30) as usize];
                self.apply_theme();
            }
            40 => win::open_external("ms-settings:network"),
            41 => {
                if let Some(path) = Config::path() {
                    if !path.exists() {
                        let _ = self.cfg.save();
                    }
                    win::open_external(&path.to_string_lossy());
                }
                return;
            }
            42 => {
                win::message_box(
                    self.window.hwnd(),
                    "About Zurfer",
                    &format!(
                        "Zurfer {}\n\nA minimalist, private web browser.\n\
                         Nothing you browse is kept after it closes.\n\n\
                         MPL-2.0 - github.com/danielmonge25/Zurfer",
                        env!("CARGO_PKG_VERSION")
                    ),
                );
                return;
            }
            _ => return,
        }
        let _ = self.cfg.save();
    }

    /// Re-colours the chrome, internal pages and the colour scheme pages see.
    fn apply_theme(&mut self) {
        self.dark = is_dark(&self.cfg, &self.window);
        self.bar.set_dark(self.dark);
        for wv in self.tabs.iter().filter_map(|t| t.wv.as_ref()) {
            win::configure_profile(wv, theme_scheme(self.cfg.theme), &self.cfg.download_folder);
        }
        let tab = self.active_tab();
        if let Some(wv) = &tab.wv
            && !tab.url.starts_with("http")
        {
            let _ = wv.set_background_color(toolbar::page_background(self.dark));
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
                let off = tab.page.borrow().shield_off || !self.global.borrow().blocking;
                let c = shield.cosmetics(&u);
                (tab.exceptions, tab.generichide) = (c.exceptions, c.generichide || off);
                let mut script = if off { String::new() } else { c.script };
                // Lite mode: also hide images already in the engine's memory
                // cache (they skip the network, so blocking alone misses them).
                if tab.page.borrow().images_off {
                    script.push_str(
                        "if(window.top===window)window.__zurferHide&&\
                         __zurferHide('img,picture,video{display:none!important}');",
                    );
                }
                win::set_page_script(wv, &script, &tab.script_id);
                // Websites expect a white canvas; our own blank/internal pages
                // keep the chrome colour so dark mode never flashes white.
                let web = u.starts_with("http://") || u.starts_with("https://");
                let _ = wv.set_background_color(if web {
                    (255, 255, 255, 255)
                } else {
                    toolbar::page_background(dark)
                });
                tab.loading = true;
                if !tab.isolated {
                    self.bar.add_visit(&u);
                }
                // Built-in pages (new tab, "not secure") load as data: URLs;
                // keep the address the tab stands for.
                if !u.starts_with("data:") {
                    tab.url = u;
                }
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
            TabEvent::Loaded => {
                tab.loading = false;
                // Take the address the tab really shows: a navigation that
                // turned into a download never replaced the page.
                if let Ok(u) = wv.url()
                    && !u.is_empty()
                    && !u.starts_with("data:")
                {
                    tab.url = u;
                }
            }
            TabEvent::History(b, f) => (tab.can_back, tab.can_forward) = (b, f),
            TabEvent::Blocked => {}
            TabEvent::Audio(a) => tab.audio = a,
            TabEvent::Generic(names) => {
                if !tab.generichide && self.global.borrow().blocking {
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
                // Links from an isolated tab stay isolated.
                let isolated = tab.isolated;
                self.open_tab(&u, i + 1, true, isolated);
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
                audio: t.audio,
                muted: t.muted,
                sleeping: t.frozen || t.wv.is_none(),
                isolated: t.isolated,
            })
            .collect();
        self.bar.set_tabs(tabs, self.active);
    }

    /// Background-tab timers from the settings (0 minutes = never).
    fn timers(&self) -> (Option<Duration>, Option<Duration>) {
        let m = |v: u32| (v > 0).then(|| Duration::from_secs(v as u64 * 60));
        (m(self.cfg.freeze_minutes), m(self.cfg.unload_minutes))
    }

    /// Suspends, then unloads, tabs that stay hidden.
    fn maintain(&mut self) {
        let (freeze, unload) = self.timers();
        let now = Instant::now();
        let active = self.active;
        // Unloading every shared-profile tab would end the shared engine
        // session (and its logins) while an isolated tab is in front.
        let active_isolated = self.tabs[active].isolated;
        let mut shared_loaded = self
            .tabs
            .iter()
            .filter(|t| !t.isolated && t.wv.is_some())
            .count();
        let mut changed = false;
        for (i, t) in self.tabs.iter_mut().enumerate() {
            let Some(wv) = &t.wv else { continue };
            if i == active {
                continue;
            }
            let idle = now - t.last_active;
            let may_unload = !t.isolated && !(active_isolated && shared_loaded == 1);
            if may_unload && unload.is_some_and(|u| idle >= u) {
                changed = true;
                if win::playing_audio(wv) {
                    t.last_active = now; // check again later
                } else {
                    t.wv = None;
                    t.frozen = false;
                    shared_loaded -= 1;
                }
            } else if freeze.is_some_and(|f| idle >= f) && !t.frozen {
                win::try_suspend(wv);
                t.frozen = true;
                changed = true;
            }
        }
        if changed {
            self.sync_tabs(); // sleeping tabs are drawn dimmer
        }
    }

    /// When `maintain` next has work to do; `None` means sleep until an event.
    fn next_deadline(&self) -> Option<Instant> {
        let (freeze, unload) = self.timers();
        self.tabs
            .iter()
            .enumerate()
            .filter(|(i, t)| *i != self.active && t.wv.is_some())
            .filter_map(|(_, t)| {
                let next = if t.frozen || freeze.is_none() {
                    // Isolated tabs are only ever suspended.
                    if t.isolated { None } else { unload }
                } else {
                    freeze
                };
                next.map(|d| t.last_active + d)
            })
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

fn is_dark(cfg: &Config, window: &Window) -> bool {
    match cfg.theme {
        config::Theme::System => window.theme() == Theme::Dark,
        config::Theme::Light => false,
        config::Theme::Dark => true,
    }
}

/// The colour scheme websites see (`prefers-color-scheme`).
fn theme_scheme(theme: config::Theme) -> Option<bool> {
    match theme {
        config::Theme::System => None,
        config::Theme::Light => Some(false),
        config::Theme::Dark => Some(true),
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
