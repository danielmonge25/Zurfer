// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The browser chrome: one custom-drawn Win32 window with a compact tab
//! row on top and the toolbar below it (back / forward / reload, the address
//! pill, the shield). The tab row is the title bar: the window keeps its
//! real frame (resize edges, shadow, snap) but not its caption strip, and
//! the tab row draws the minimize / maximize / close buttons. Plain GDI and Windows' own icon font: no images, no
//! extra process, a few KB of code. It animates only while a page loads.

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, ReleaseCapture, SetCapture, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
    VK_CONTROL, VK_MENU, VK_SHIFT,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::url;

/// What the user did in the chrome (or with a keyboard shortcut).
#[derive(Debug, Clone, PartialEq)]
pub enum BarEvent {
    /// Pressed Enter in the address pill with this text.
    Go(String),
    /// Pressed Escape in the address pill.
    Cancel,
    Back,
    Forward,
    Reload,
    Stop,
    FocusAddress,
    NewTab,
    CloseTab(usize),
    CloseActiveTab,
    SelectTab(usize),
    NextTab,
    PrevTab,
    ReopenTab,
    /// Toggle blocking for the current site.
    Shield,
    /// The ... button: the app shows its menu (see `Toolbar::show_menu`).
    Menu,
    /// Toggle reader mode on the current page.
    Reader,
    /// Mute or unmute tab `i`.
    MuteTab(usize),
    /// Copy the current address without tracking parameters.
    CopyLink,
    /// Close everything and start a fresh session.
    Burn,
    /// Move tab `from` to position `to` (drag, or Ctrl+Shift+PgUp/PgDn).
    MoveTab(usize, usize),
    /// Move the current tab one place left / right.
    MoveActiveLeft,
    MoveActiveRight,
    /// Open a tab that shares nothing with the others.
    IsolatedTab,
}

/// One entry of the ... menu.
pub enum MenuEntry {
    Item {
        id: u32,
        label: String,
        checked: bool,
    },
    Sub {
        label: String,
        items: Vec<MenuEntry>,
    },
    Separator,
}

/// Height of the tab row and the toolbar, in logical pixels.
const TABS: f64 = 32.0;
const BAR: f64 = 42.0;
/// Total chrome height in logical pixels.
pub const HEIGHT: f64 = TABS + BAR;

// Messages from winuser.h / commctrl.h; defined here to avoid the large
// `Win32_UI_Controls` feature for four constants.
const EM_GETSEL: u32 = 0x00B0;
const EM_SETSEL: u32 = 0x00B1;
const EM_SETCUEBANNER: u32 = 0x1501;
const WM_MOUSELEAVE: u32 = 0x02A3;
const ANIMATION_TIMER: usize = 1;

// Segoe MDL2 Assets glyphs (on every Windows 10 and 11).
const ICON_BACK: &str = "\u{E72B}";
const ICON_FORWARD: &str = "\u{E72A}";
const ICON_RELOAD: &str = "\u{E72C}";
const ICON_STOP: &str = "\u{E711}";
const ICON_SHIELD: &str = "\u{EA18}";
const ICON_CLOSE: &str = "\u{E8BB}";
const ICON_MINIMIZE: &str = "\u{E921}";
const ICON_MAXIMIZE: &str = "\u{E922}";
const ICON_RESTORE: &str = "\u{E923}";
/// Windows' own red for a hovered close button.
const CLOSE_RED: COLORREF = rgb(196, 43, 28);
const ICON_ADD: &str = "\u{E710}";
const ICON_MORE: &str = "\u{E712}";
const ICON_READER: &str = "\u{E736}";
const ICON_SOUND: &str = "\u{E767}";
const ICON_MUTED: &str = "\u{E74F}";
const ICON_LOCK: &str = "\u{E72E}";
const ICON_CHECK: &str = "\u{E73E}";
const ICON_CHEVRON: &str = "\u{E76C}";

// Owner-drawn menu structures (winuser.h), defined here to avoid the large
// `Win32_UI_Controls` feature for two structs.
#[repr(C)]
struct MeasureItem {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_width: u32,
    item_height: u32,
    item_data: usize,
}

#[repr(C)]
struct DrawItem {
    ctl_type: u32,
    ctl_id: u32,
    item_id: u32,
    item_action: u32,
    item_state: u32,
    hwnd_item: HWND,
    hdc: HDC,
    rc_item: RECT,
    item_data: usize,
}

const ODT_MENU: u32 = 1;
const ODS_SELECTED: u32 = 1;
const ODS_CHECKED: u32 = 8;

/// What one owner-drawn menu row shows.
struct MenuRow {
    label: String,
    shortcut: String,
    submenu: bool,
    separator: bool,
}
const FLASH_TIMER: usize = 2;

/// Maps a key press to a browser command. Shared by the address pill and
/// the page (WebView2's accelerator-key event), so shortcuts work anywhere.
pub fn shortcut(vk: u32, ctrl: bool, shift: bool, alt: bool) -> Option<BarEvent> {
    const TAB: u32 = 0x09;
    const PGUP: u32 = 0x21;
    const PGDN: u32 = 0x22;
    const F4: u32 = 0x73;
    const F6: u32 = 0x75;
    const F9: u32 = 0x78;
    Some(match (vk, ctrl, shift, alt) {
        (0x4C, true, false, false) | (F6, false, false, false) | (0x44, false, false, true) => {
            BarEvent::FocusAddress // Ctrl+L, F6, Alt+D
        }
        (0x54, true, false, false) => BarEvent::NewTab, // Ctrl+T
        (0x54, true, true, false) => BarEvent::ReopenTab, // Ctrl+Shift+T
        (0x4E, true, true, false) => BarEvent::IsolatedTab, // Ctrl+Shift+N
        (0x43, true, true, false) => BarEvent::CopyLink, // Ctrl+Shift+C
        (0x2E, true, true, false) => BarEvent::Burn,    // Ctrl+Shift+Del
        (0x57, true, false, false) | (F4, true, false, false) => BarEvent::CloseActiveTab,
        (TAB, true, false, false) | (PGDN, true, false, false) => BarEvent::NextTab,
        (TAB, true, true, false) | (PGUP, true, false, false) => BarEvent::PrevTab,
        (PGUP, true, true, false) => BarEvent::MoveActiveLeft,
        (PGDN, true, true, false) => BarEvent::MoveActiveRight,
        (0x31..=0x38, true, false, false) => BarEvent::SelectTab((vk - 0x31) as usize),
        (0x39, true, false, false) => BarEvent::SelectTab(usize::MAX), // Ctrl+9: last
        (F9, false, false, false) => BarEvent::Reader,
        _ => return None,
    })
}

/// What the tab row shows for one tab.
pub struct TabInfo {
    pub title: String,
    pub loading: bool,
    /// Playing sound / muted: shows a speaker you can click.
    pub audio: bool,
    pub muted: bool,
    /// Suspended or unloaded: title drawn dimmer.
    pub sleeping: bool,
    /// Shares nothing with other tabs: shows a lock.
    pub isolated: bool,
}

/// Neo-minimal palette: graphite surfaces, one teal accent.
#[derive(Clone, Copy)]
struct Palette {
    strip: COLORREF,
    bg: COLORREF,
    pill: COLORREF,
    pill_focus: COLORREF,
    text: COLORREF,
    muted: COLORREF,
    hover: COLORREF,
    accent: COLORREF,
    line: COLORREF,
    /// Highlighted menu row.
    select: COLORREF,
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

const DARK: Palette = Palette {
    strip: rgb(13, 14, 17),
    bg: rgb(22, 23, 27),
    pill: rgb(34, 35, 40),
    pill_focus: rgb(40, 41, 47),
    text: rgb(232, 232, 236),
    muted: rgb(139, 141, 150),
    hover: rgb(38, 39, 45),
    accent: rgb(45, 212, 191),
    line: rgb(30, 31, 36),
    select: rgb(50, 52, 60),
};

const LIGHT: Palette = Palette {
    strip: rgb(228, 229, 234),
    bg: rgb(246, 246, 248),
    pill: rgb(255, 255, 255),
    pill_focus: rgb(255, 255, 255),
    text: rgb(27, 27, 31),
    muted: rgb(107, 109, 117),
    hover: rgb(232, 232, 237),
    accent: rgb(13, 148, 136),
    line: rgb(222, 222, 228),
    select: rgb(234, 235, 240),
};

/// Background colour for Zurfer's own pages, matching the chrome.
pub fn page_background(dark: bool) -> (u8, u8, u8, u8) {
    if dark {
        (22, 23, 27, 255)
    } else {
        (255, 255, 255, 255)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Item {
    None,
    Tab(usize),
    Close(usize),
    NewTab,
    Back,
    Forward,
    Reload,
    Shield,
    Menu,
    Reader,
    WinMinimize,
    WinMaximize,
    WinClose,
    Mute(usize),
}

struct State {
    hwnd: HWND,
    /// The top-level window (tao's), whose caption the tab row replaces.
    parent: HWND,
    edit: HWND,
    pal: Palette,
    pill_brush: HBRUSH,
    pill_focus_brush: HBRUSH,
    ui_font: HFONT,
    small_font: HFONT,
    icon_font: HFONT,
    small_icon_font: HFONT,
    scale: f64,
    width: i32,
    height: i32,
    hover: Item,
    pressed: Item,
    /// The tab being dragged, by its current position.
    dragging: Option<usize>,
    tracking: bool,
    tabs: Vec<TabInfo>,
    active: usize,
    can_back: bool,
    can_forward: bool,
    loading: bool,
    progress: f64,
    target: f64,
    blocked: usize,
    shield_off: bool,
    url: String,
    focused: bool,
    select_on_click: bool,
    /// Visited sites and pages this session (RAM only), most recent first,
    /// for inline completion in the address pill.
    hosts: Vec<String>,
    pages: Vec<String>,
    on_event: Box<dyn Fn(BarEvent)>,
}

/// Handle to the chrome. The state lives as long as the window (the whole
/// process), so it is intentionally never freed.
pub struct Toolbar {
    state: *mut State,
}

impl Toolbar {
    /// Creates the chrome inside `parent` (a tao window handle) and colours
    /// the parent's title bar to match (Windows 11; ignored on Windows 10).
    pub fn new(parent: isize, dark: bool, on_event: impl Fn(BarEvent) + 'static) -> Toolbar {
        let parent = HWND(parent as _);
        let pal = if dark { DARK } else { LIGHT };
        // SAFETY: standard Win32 class/window creation on the UI thread.
        // `state` is leaked on purpose and only touched on this thread.
        unsafe {
            let instance = GetModuleHandleW(None).expect("module handle");
            let class = WNDCLASSW {
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(toolbar_proc),
                hInstance: instance.into(),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                lpszClassName: w!("ZurferToolbar"),
                ..Default::default()
            };
            RegisterClassW(&class);
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("ZurferToolbar"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WS_CLIPCHILDREN,
                0,
                0,
                0,
                0,
                Some(parent),
                None,
                Some(instance.into()),
                None,
            )
            .expect("create toolbar");
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!(""),
                WS_CHILD | WS_VISIBLE | WINDOW_STYLE(ES_AUTOHSCROLL as u32),
                0,
                0,
                0,
                0,
                Some(hwnd),
                None,
                Some(instance.into()),
                None,
            )
            .expect("create address field");
            SendMessageW(
                edit,
                EM_SETCUEBANNER,
                Some(WPARAM(1)),
                Some(LPARAM(
                    w!("Search, enter address, or > command").as_ptr() as isize
                )),
            );
            let state = Box::into_raw(Box::new(State {
                hwnd,
                parent,
                edit,
                pal,
                pill_brush: CreateSolidBrush(pal.pill),
                pill_focus_brush: CreateSolidBrush(pal.pill_focus),
                ui_font: HFONT::default(),
                small_font: HFONT::default(),
                icon_font: HFONT::default(),
                small_icon_font: HFONT::default(),
                scale: 1.0,
                width: 0,
                height: 0,
                hover: Item::None,
                pressed: Item::None,
                dragging: None,
                tracking: false,
                tabs: Vec::new(),
                active: 0,
                can_back: false,
                can_forward: false,
                loading: false,
                progress: 0.0,
                target: 0.0,
                blocked: 0,
                shield_off: false,
                url: String::new(),
                focused: false,
                select_on_click: false,
                hosts: Vec::new(),
                pages: Vec::new(),
                on_event: Box::new(on_event),
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            let _ = SetWindowSubclass(edit, Some(edit_proc), 1, state as usize);
            let _ = SetWindowSubclass(parent, Some(frame_proc), 2, state as usize);
            // Recompute the frame now that frame_proc drops the caption.
            let _ = SetWindowPos(
                parent,
                None,
                0,
                0,
                0,
                0,
                SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER,
            );
            Toolbar { state }
        }
    }

    // The state is shared with Windows' callbacks on the single UI thread,
    // which is how Win32 controls work; Rust's borrow rules can't see that.
    #[allow(clippy::mut_from_ref)]
    fn state(&self) -> &mut State {
        // SAFETY: single-threaded UI; the state outlives the toolbar.
        unsafe { &mut *self.state }
    }

    /// Places the chrome across the top of the window and sizes its fonts.
    pub fn layout(&self, width: u32, height: u32, scale: f64) {
        let s = self.state();
        s.scale = scale;
        s.width = width as i32;
        s.height = height as i32;
        // SAFETY: plain GDI/window calls on our own windows.
        unsafe {
            for f in [s.ui_font, s.small_font, s.icon_font, s.small_icon_font] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            s.ui_font = font(w!("Segoe UI"), s.px(14.5));
            s.small_font = font(w!("Segoe UI"), s.px(12.5));
            s.icon_font = font(w!("Segoe MDL2 Assets"), s.px(15.0));
            s.small_icon_font = font(w!("Segoe MDL2 Assets"), s.px(9.0));
            SendMessageW(
                s.edit,
                WM_SETFONT,
                Some(WPARAM(s.ui_font.0 as usize)),
                Some(LPARAM(1)),
            );
            let _ = MoveWindow(s.hwnd, 0, 0, s.width, s.height, true);
            let pill = s.pill_rect();
            let line = s.px(20.0);
            let _ = MoveWindow(
                s.edit,
                pill.left + s.px(14.0),
                (pill.top + pill.bottom - line) / 2,
                pill.right - pill.left - s.px(28.0),
                line,
                true,
            );
        }
    }

    /// Shows `url` (cleaned up), unless the user is typing in the pill.
    pub fn set_url(&self, url: &str) {
        let s = self.state();
        // Internal pages (about:blank) show the empty pill and its hint.
        s.url = if url.starts_with("about:") {
            String::new()
        } else {
            url.to_string()
        };
        set_text(s.edit, if s.focused { &s.url } else { url::display(url) });
    }

    /// Focuses the address pill and selects its text (Ctrl+L).
    pub fn focus_address(&self) {
        let s = self.state();
        // SAFETY: plain calls on our own EDIT control.
        unsafe {
            let _ = SetFocus(Some(s.edit));
            SendMessageW(s.edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
        s.select_on_click = false;
    }

    /// Starts or ends the loading animation.
    pub fn set_loading(&self, loading: bool) {
        let s = self.state();
        if loading == s.loading {
            return;
        }
        s.loading = loading;
        if loading {
            s.progress = 0.05;
            s.target = 0.3;
        } else {
            s.target = 1.0;
        }
        // SAFETY: timer on our own window; killed when the line is done.
        unsafe {
            SetTimer(Some(s.hwnd), ANIMATION_TIMER, 16, None);
        }
        s.invalidate();
    }

    /// Moves the loading line forward (0..1), e.g. when the page commits.
    pub fn advance(&self, to: f64) {
        let s = self.state();
        if s.loading && to > s.target {
            s.target = to;
        }
    }

    pub fn set_history(&self, can_back: bool, can_forward: bool) {
        let s = self.state();
        (s.can_back, s.can_forward) = (can_back, can_forward);
        s.invalidate();
    }

    /// Blocked requests on this page, and whether blocking is off for it.
    pub fn set_shield(&self, blocked: usize, off: bool) {
        let s = self.state();
        (s.blocked, s.shield_off) = (blocked, off);
        s.invalidate();
    }

    pub fn set_tabs(&self, tabs: Vec<TabInfo>, active: usize) {
        let s = self.state();
        (s.tabs, s.active) = (tabs, active);
        s.invalidate();
    }

    /// Remembers a visited address for inline completion (this session).
    pub fn add_visit(&self, url: &str) {
        if !url.starts_with("http") {
            return;
        }
        let s = self.state();
        let page = url::display(url).to_string();
        let host = page.split(['/', '?', '#']).next().unwrap_or("").to_string();
        for (list, item) in [(&mut s.hosts, host), (&mut s.pages, page)] {
            list.retain(|x| *x != item);
            list.insert(0, item);
            list.truncate(500);
        }
    }

    /// Forgets this session's visits (used by Burn).
    pub fn clear_visits(&self) {
        let s = self.state();
        s.hosts.clear();
        s.pages.clear();
    }

    /// Shows a short confirmation in the address pill for 1.5 s.
    pub fn flash(&self, message: &str) {
        let s = self.state();
        if !s.focused {
            set_text(s.edit, message);
            // SAFETY: timer on our own window; killed when it fires.
            unsafe {
                SetTimer(Some(s.hwnd), FLASH_TIMER, 1500, None);
            }
        }
    }

    /// Switches between the dark and light palettes.
    pub fn set_dark(&self, dark: bool) {
        let s = self.state();
        s.pal = if dark { DARK } else { LIGHT };
        // SAFETY: replacing our own brushes and colours on the UI thread.
        unsafe {
            let _ = DeleteObject(s.pill_brush.into());
            let _ = DeleteObject(s.pill_focus_brush.into());
            s.pill_brush = CreateSolidBrush(s.pal.pill);
            s.pill_focus_brush = CreateSolidBrush(s.pal.pill_focus);
            let _ = InvalidateRect(Some(s.edit), None, true);
        }
        s.invalidate();
    }

    /// Shows the ... menu under its button; returns the chosen item's id.
    pub fn show_menu(&self, entries: &[MenuEntry], under_shield: bool) -> Option<u32> {
        let s = self.state();
        // SAFETY: a popup menu owned and destroyed here, on the UI thread.
        unsafe {
            // Rows live until the menu is destroyed below.
            let mut rows = Vec::new();
            let menu = build_menu(entries, &mut rows)?;
            let brush = CreateSolidBrush(s.pal.pill);
            let info = MENUINFO {
                cbSize: size_of::<MENUINFO>() as u32,
                fMask: MIM_BACKGROUND | MIM_APPLYTOSUBMENUS,
                hbrBack: brush,
                ..Default::default()
            };
            let _ = SetMenuInfo(menu, &info);
            let r = if under_shield {
                s.shield_rect()
            } else {
                s.menu_rect()
            };
            let mut pt = windows::Win32::Foundation::POINT {
                x: r.right,
                y: r.bottom,
            };
            let _ = ClientToScreen(s.hwnd, &mut pt);
            let id = TrackPopupMenu(
                menu,
                TPM_RETURNCMD | TPM_RIGHTALIGN | TPM_TOPALIGN | TPM_NONOTIFY,
                pt.x,
                pt.y,
                None,
                s.hwnd,
                None,
            );
            let _ = DestroyMenu(menu);
            let _ = DeleteObject(brush.into());
            drop(rows);
            (id.0 > 0).then_some(id.0 as u32)
        }
    }
}

/// The part of the first candidate that extends `typed` (sites first, then
/// pages). ASCII case-insensitive: lowercasing other scripts can change byte
/// lengths, and slicing must stay on character boundaries.
fn completion<'a>(
    mut candidates: impl Iterator<Item = &'a String>,
    typed: &str,
) -> Option<&'a str> {
    let t = typed.to_ascii_lowercase();
    let t = t.strip_prefix("https://").unwrap_or(&t);
    let t = t.strip_prefix("www.").unwrap_or(t);
    if t.is_empty() {
        return None;
    }
    candidates
        .find(|c| {
            c.len() > t.len() && c.is_char_boundary(t.len()) && c[..t.len()].eq_ignore_ascii_case(t)
        })
        .map(|c| &c[t.len()..])
}

/// SAFETY: plain menu construction; the caller destroys the returned menu
/// (submenus with it) and keeps `rows` alive until then: each owner-drawn
/// item carries a pointer to its row.
// Boxed on purpose: menu items point at their row, and a plain Vec would
// move rows when it grows.
#[allow(clippy::vec_box)]
unsafe fn build_menu(entries: &[MenuEntry], rows: &mut Vec<Box<MenuRow>>) -> Option<HMENU> {
    unsafe {
        let menu = CreatePopupMenu().ok()?;
        for e in entries {
            let (label, submenu, separator) = match e {
                MenuEntry::Item { label, .. } | MenuEntry::Sub { label, .. } => {
                    (label.as_str(), matches!(e, MenuEntry::Sub { .. }), false)
                }
                MenuEntry::Separator => ("", false, true),
            };
            let (label, shortcut) = label.split_once('\t').unwrap_or((label, ""));
            let row = Box::new(MenuRow {
                label: label.to_string(),
                shortcut: shortcut.to_string(),
                submenu,
                separator,
            });
            let data = PCWSTR(&*row as *const MenuRow as *const u16);
            rows.push(row);
            let _ = match e {
                MenuEntry::Item { id, checked, .. } => {
                    let flags = if *checked {
                        MF_OWNERDRAW | MF_CHECKED
                    } else {
                        MF_OWNERDRAW
                    };
                    AppendMenuW(menu, flags, *id as usize, data)
                }
                MenuEntry::Sub { items, .. } => {
                    let sub = build_menu(items, rows)?;
                    AppendMenuW(menu, MF_POPUP | MF_OWNERDRAW, sub.0 as usize, data)
                }
                MenuEntry::Separator => AppendMenuW(menu, MF_SEPARATOR | MF_OWNERDRAW, 0, data),
            };
        }
        Some(menu)
    }
}

/// Text width in pixels with `font`.
fn text_width(hwnd: HWND, font: HFONT, text: &str) -> i32 {
    if text.is_empty() {
        return 0;
    }
    let wide: Vec<u16> = text.encode_utf16().collect();
    // SAFETY: a screen DC borrowed and released here.
    unsafe {
        let hdc = GetDC(Some(hwnd));
        let old = SelectObject(hdc, font.into());
        let mut size = windows::Win32::Foundation::SIZE::default();
        let _ = GetTextExtentPoint32W(hdc, &wide, &mut size);
        SelectObject(hdc, old);
        ReleaseDC(Some(hwnd), hdc);
        size.cx
    }
}

impl State {
    /// Size of one menu row: roomy, Zurfer's font, shortcut column.
    fn measure_menu(&self, m: &mut MeasureItem) {
        // SAFETY: item_data is a live `MenuRow` (see `build_menu`).
        let row = unsafe { &*(m.item_data as *const MenuRow) };
        if row.separator {
            m.item_height = self.px(9.0) as u32;
            return;
        }
        let label = text_width(self.hwnd, self.ui_font, &row.label);
        let shortcut = text_width(self.hwnd, self.ui_font, &row.shortcut);
        m.item_width = (self.px(34.0) + label + self.px(40.0) + shortcut + self.px(24.0)) as u32;
        m.item_height = self.px(32.0) as u32;
    }

    /// Paints one menu row in the toolbar's palette.
    fn draw_menu(&self, d: &DrawItem) {
        // SAFETY: item_data is a live `MenuRow`; the DC belongs to the menu
        // for the duration of this message.
        unsafe {
            let row = &*(d.item_data as *const MenuRow);
            let p = self.pal;
            let r = d.rc_item;
            let hdc = d.hdc;
            fill(hdc, r, p.pill);
            if row.separator {
                let y = (r.top + r.bottom) / 2;
                fill(
                    hdc,
                    rect(r.left + self.px(12.0), y, r.right - self.px(12.0), y + 1),
                    p.select,
                );
                return;
            }
            let inset = RECT {
                left: r.left + self.px(5.0),
                right: r.right - self.px(5.0),
                top: r.top + self.px(1.0),
                bottom: r.bottom - self.px(1.0),
            };
            if d.item_state & ODS_SELECTED != 0 {
                round_rect(hdc, inset, self.px(6.0), p.select, p.select, 0);
            }
            SetBkMode(hdc, TRANSPARENT);
            let old = SelectObject(hdc, self.small_icon_font.into());
            if d.item_state & ODS_CHECKED != 0 {
                SetTextColor(hdc, p.accent);
                text(
                    hdc,
                    ICON_CHECK,
                    RECT {
                        left: r.left + self.px(10.0),
                        right: r.left + self.px(30.0),
                        ..r
                    },
                    DT_CENTER,
                );
            }
            if row.submenu {
                SetTextColor(hdc, p.muted);
                text(
                    hdc,
                    ICON_CHEVRON,
                    RECT {
                        left: r.right - self.px(28.0),
                        right: r.right - self.px(10.0),
                        ..r
                    },
                    DT_CENTER,
                );
            }
            SelectObject(hdc, self.ui_font.into());
            SetTextColor(hdc, p.text);
            text(
                hdc,
                &row.label,
                RECT {
                    left: r.left + self.px(34.0),
                    ..r
                },
                DT_LEFT,
            );
            SetTextColor(hdc, p.muted);
            text(
                hdc,
                &row.shortcut,
                RECT {
                    right: r.right - self.px(16.0),
                    ..r
                },
                DT_RIGHT,
            );
            SelectObject(hdc, old);
            // Keep Windows from painting its own submenu arrow on top.
            let _ = ExcludeClipRect(hdc, r.left, r.top, r.right, r.bottom);
        }
    }

    fn px(&self, v: f64) -> i32 {
        (v * self.scale).round() as i32
    }

    fn invalidate(&self) {
        // SAFETY: repaint request for our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn tabs_bottom(&self) -> i32 {
        self.px(TABS)
    }

    fn tab_width(&self) -> i32 {
        let n = self.tabs.len().max(1) as i32;
        // Leave room for "+", a strip to drag the window by, and the
        // three window buttons.
        let room = self.width - self.px(8.0) - self.px(40.0) - self.px(48.0) - self.px(138.0);
        (room / n).clamp(self.px(48.0), self.px(220.0))
    }

    fn tab_rect(&self, i: usize) -> RECT {
        let w = self.tab_width();
        let left = self.px(8.0) + i as i32 * w;
        RECT {
            left,
            top: self.px(6.0),
            right: left + w - self.px(2.0),
            bottom: self.tabs_bottom(),
        }
    }

    /// The speaker (or lock) spot at the left of tab `i`.
    fn tab_icon_rect(&self, i: usize) -> RECT {
        let r = self.tab_rect(i);
        let size = self.px(18.0);
        let top = (r.top + r.bottom - size) / 2;
        let left = r.left + self.px(8.0);
        RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        }
    }

    fn close_rect(&self, i: usize) -> RECT {
        let r = self.tab_rect(i);
        let size = self.px(20.0);
        let top = (r.top + r.bottom - size) / 2;
        RECT {
            left: r.right - size - self.px(6.0),
            top,
            right: r.right - self.px(6.0),
            bottom: top + size,
        }
    }

    fn new_tab_rect(&self) -> RECT {
        let left = self.tab_rect(self.tabs.len()).left + self.px(2.0);
        let size = self.px(24.0);
        let top = (self.px(6.0) + self.tabs_bottom() - size) / 2;
        RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        }
    }

    /// Window buttons, right to left: 0 close, 1 maximize, 2 minimize.
    fn window_button_rect(&self, index: i32) -> RECT {
        let w = self.px(46.0);
        let right = self.width - index * w;
        RECT {
            left: right - w,
            top: 0,
            right,
            bottom: self.tabs_bottom(),
        }
    }

    fn maximized(&self) -> bool {
        // SAFETY: plain query on our parent window.
        unsafe { IsZoomed(self.parent).as_bool() }
    }

    fn button_rect(&self, index: i32) -> RECT {
        let (size, top) = (self.px(32.0), self.tabs_bottom() + self.px(5.0));
        let left = self.px(8.0) + index * self.px(34.0);
        RECT {
            left,
            top,
            right: left + size,
            bottom: top + size,
        }
    }

    fn shield_rect(&self) -> RECT {
        RECT {
            left: self.width - self.px(110.0),
            top: self.tabs_bottom() + self.px(5.0),
            right: self.width - self.px(46.0),
            bottom: self.height - self.px(5.0),
        }
    }

    fn reader_rect(&self) -> RECT {
        let left = self.width - self.px(146.0);
        RECT {
            left,
            top: self.tabs_bottom() + self.px(5.0),
            right: left + self.px(32.0),
            bottom: self.height - self.px(5.0),
        }
    }

    fn menu_rect(&self) -> RECT {
        let left = self.width - self.px(42.0);
        RECT {
            left,
            top: self.tabs_bottom() + self.px(5.0),
            right: left + self.px(32.0),
            bottom: self.height - self.px(5.0),
        }
    }

    fn pill_rect(&self) -> RECT {
        RECT {
            left: self.px(118.0),
            top: self.tabs_bottom() + self.px(6.0),
            right: self.width - self.px(154.0),
            bottom: self.height - self.px(6.0),
        }
    }

    /// Completes `typed` from this session's visits: sites first, then pages.
    fn complete(&self, typed: &str) -> Option<&str> {
        completion(self.hosts.iter().chain(&self.pages), typed)
    }

    fn item_at(&self, x: i32, y: i32) -> Item {
        let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
        for (i, item) in [Item::WinClose, Item::WinMaximize, Item::WinMinimize]
            .into_iter()
            .enumerate()
        {
            if inside(self.window_button_rect(i as i32)) {
                return item;
            }
        }
        for i in 0..self.tabs.len() {
            if inside(self.tab_rect(i)) {
                let close_visible = self.tab_width() > self.px(70.0) || i == self.active;
                if close_visible && inside(self.close_rect(i)) {
                    return Item::Close(i);
                }
                let tab = &self.tabs[i];
                if (tab.audio || tab.muted) && inside(self.tab_icon_rect(i)) {
                    return Item::Mute(i);
                }
                return Item::Tab(i);
            }
        }
        if inside(self.new_tab_rect()) {
            return Item::NewTab;
        }
        if inside(self.shield_rect()) {
            return Item::Shield;
        }
        if inside(self.menu_rect()) {
            return Item::Menu;
        }
        if inside(self.reader_rect()) {
            return Item::Reader;
        }
        [Item::Back, Item::Forward, Item::Reload]
            .into_iter()
            .enumerate()
            .find(|(i, _)| inside(self.button_rect(*i as i32)))
            .map_or(Item::None, |(_, item)| item)
    }

    fn enabled(&self, item: Item) -> bool {
        match item {
            Item::Back => self.can_back,
            Item::Forward => self.can_forward,
            _ => true,
        }
    }

    fn paint(&self, hdc: HDC) {
        let p = self.pal;
        let line = self.px(1.0).max(1);
        // SAFETY: drawing into a memory DC we own; every GDI object created
        // here is deleted before returning.
        unsafe {
            fill(hdc, rect(0, 0, self.width, self.tabs_bottom()), p.strip);
            fill(
                hdc,
                rect(0, self.tabs_bottom(), self.width, self.height),
                p.bg,
            );
            fill(
                hdc,
                rect(0, self.height - line, self.width, self.height),
                p.line,
            );
            SetBkMode(hdc, TRANSPARENT);
            let old_font = SelectObject(hdc, self.small_font.into());

            // Tab row: the active tab merges into the toolbar below it.
            let radius = self.px(8.0);
            for (i, tab) in self.tabs.iter().enumerate() {
                let r = self.tab_rect(i);
                let active = i == self.active;
                if active || self.hover == Item::Tab(i) || self.hover == Item::Close(i) {
                    let color = if active { p.bg } else { p.hover };
                    round_rect(
                        hdc,
                        RECT {
                            bottom: r.bottom + radius,
                            ..r
                        },
                        radius,
                        color,
                        color,
                        0,
                    );
                    if active {
                        fill(
                            hdc,
                            rect(r.left, r.bottom - radius, r.right, r.bottom),
                            p.bg,
                        );
                    }
                } else {
                    // Thin divider between neighbouring inactive tabs.
                    let next_lit = i + 1 == self.active
                        || matches!(self.hover, Item::Tab(n) | Item::Close(n) if n == i + 1);
                    if i + 1 < self.tabs.len() && !next_lit {
                        let h = (r.bottom - r.top) * 2 / 5;
                        let y = (r.top + r.bottom - h) / 2;
                        fill(
                            hdc,
                            rect(r.right, y, r.right + self.px(1.0).max(1), y + h),
                            p.hover,
                        );
                    }
                }
                let mut text_r = RECT {
                    left: r.left + self.px(12.0),
                    right: r.right - self.px(30.0),
                    ..r
                };
                // Speaker (click to mute) or lock (isolated tab).
                let icon = if tab.muted {
                    Some((ICON_MUTED, p.muted))
                } else if tab.audio {
                    Some((ICON_SOUND, p.text))
                } else if tab.isolated {
                    Some((ICON_LOCK, p.accent))
                } else {
                    None
                };
                if let Some((glyph, color)) = icon {
                    let ir = self.tab_icon_rect(i);
                    if self.hover == Item::Mute(i) {
                        round_rect(hdc, ir, self.px(4.0), p.pill, p.pill, 0);
                    }
                    SelectObject(hdc, self.small_icon_font.into());
                    SetTextColor(hdc, color);
                    text(hdc, glyph, ir, DT_CENTER);
                    SelectObject(hdc, self.small_font.into());
                    text_r.left = ir.right + self.px(6.0);
                }
                if tab.loading {
                    let d = self.px(6.0);
                    let cy = (r.top + r.bottom) / 2;
                    let dot = rect(text_r.left, cy - d / 2, text_r.left + d, cy + d / 2);
                    round_rect(hdc, dot, d / 2, p.accent, p.accent, 0);
                    text_r.left += d + self.px(8.0);
                }
                let color = match (active, tab.sleeping) {
                    (true, _) => p.text,
                    (false, true) => dim(p),
                    (false, false) => p.muted,
                };
                SetTextColor(hdc, color);
                let title = if tab.title.is_empty() {
                    "New tab"
                } else {
                    &tab.title
                };
                text(hdc, title, text_r, DT_LEFT | DT_END_ELLIPSIS);
                if self.tab_width() > self.px(70.0) || active {
                    let c = self.close_rect(i);
                    if self.hover == Item::Close(i) {
                        round_rect(hdc, c, self.px(4.0), p.pill, p.pill, 0);
                    }
                    if active || self.hover == Item::Tab(i) || self.hover == Item::Close(i) {
                        SelectObject(hdc, self.small_icon_font.into());
                        text(hdc, ICON_CLOSE, c, DT_CENTER);
                        SelectObject(hdc, self.small_font.into());
                    }
                }
            }
            let plus = self.new_tab_rect();
            if self.hover == Item::NewTab {
                round_rect(hdc, plus, self.px(6.0), p.hover, p.hover, 0);
            }
            SelectObject(hdc, self.small_icon_font.into());
            SetTextColor(hdc, p.muted);
            text(hdc, ICON_ADD, plus, DT_CENTER);

            // Window buttons, flat like Windows' own.
            let max_icon = if self.maximized() {
                ICON_RESTORE
            } else {
                ICON_MAXIMIZE
            };
            let buttons = [
                (Item::WinClose, ICON_CLOSE),
                (Item::WinMaximize, max_icon),
                (Item::WinMinimize, ICON_MINIMIZE),
            ];
            for (i, (item, icon)) in buttons.into_iter().enumerate() {
                let r = self.window_button_rect(i as i32);
                let hot = self.hover == item;
                if hot {
                    fill(
                        hdc,
                        r,
                        if item == Item::WinClose {
                            CLOSE_RED
                        } else {
                            p.hover
                        },
                    );
                }
                let white = rgb(255, 255, 255);
                SetTextColor(
                    hdc,
                    if hot && item == Item::WinClose {
                        white
                    } else {
                        p.text
                    },
                );
                text(hdc, icon, r, DT_CENTER);
            }

            // Toolbar buttons.
            SelectObject(hdc, self.icon_font.into());
            let reload_icon = if self.loading { ICON_STOP } else { ICON_RELOAD };
            let icons = [
                (Item::Back, ICON_BACK),
                (Item::Forward, ICON_FORWARD),
                (Item::Reload, reload_icon),
            ];
            for (i, (item, icon)) in icons.into_iter().enumerate() {
                let r = self.button_rect(i as i32);
                let enabled = self.enabled(item);
                if enabled && self.hover == item {
                    round_rect(hdc, r, self.px(8.0), p.hover, p.hover, 0);
                }
                SetTextColor(hdc, if enabled { p.text } else { dim(p) });
                text(hdc, icon, r, DT_CENTER);
            }

            // Address pill; the EDIT control draws the text inside it.
            let (fill_c, border) = if self.focused {
                (p.pill_focus, p.accent)
            } else {
                (p.pill, p.pill)
            };
            round_rect(hdc, self.pill_rect(), self.px(10.0), fill_c, border, line);

            // Shield: blocked requests on this page (click: off for site).
            let r = self.shield_rect();
            if self.hover == Item::Shield {
                round_rect(hdc, r, self.px(8.0), p.hover, p.hover, 0);
            }
            let color = match (self.shield_off, self.blocked) {
                (true, _) => dim(p),
                (false, 0) => p.muted,
                _ => p.accent,
            };
            SetTextColor(hdc, color);
            let icon_r = RECT {
                left: r.left + self.px(6.0),
                right: r.left + self.px(28.0),
                ..r
            };
            text(hdc, ICON_SHIELD, icon_r, DT_CENTER);
            SelectObject(hdc, self.ui_font.into());
            let label = match (self.shield_off, self.blocked) {
                (true, _) => "off".to_string(),
                (false, 0) => String::new(),
                (false, n) => n.to_string(),
            };
            let label_r = RECT {
                left: r.left + self.px(32.0),
                ..r
            };
            text(hdc, &label, label_r, DT_LEFT);

            // Reader mode button.
            let rd = self.reader_rect();
            if self.hover == Item::Reader {
                round_rect(hdc, rd, self.px(8.0), p.hover, p.hover, 0);
            }
            SelectObject(hdc, self.icon_font.into());
            SetTextColor(hdc, p.text);
            text(hdc, ICON_READER, rd, DT_CENTER);

            // The ... menu button.
            let m = self.menu_rect();
            if self.hover == Item::Menu {
                round_rect(hdc, m, self.px(8.0), p.hover, p.hover, 0);
            }
            SelectObject(hdc, self.icon_font.into());
            SetTextColor(hdc, p.text);
            text(hdc, ICON_MORE, m, DT_CENTER);
            SelectObject(hdc, old_font);

            // Loading line along the bottom edge.
            if self.progress > 0.0 {
                let w = (self.width as f64 * self.progress.min(1.0)) as i32;
                let h = self.px(2.0).max(2);
                fill(hdc, rect(0, self.height - h, w, self.height), p.accent);
            }
        }
    }

    /// One animation frame: ease toward the target; hide when complete.
    fn tick(&mut self) {
        if self.loading {
            // Creep toward 90% so long loads still show motion.
            self.target = (self.target + 0.002).min(0.9).max(self.target);
        }
        self.progress += (self.target - self.progress) * 0.18;
        if !self.loading && self.progress > 0.995 {
            self.progress = 0.0;
            // SAFETY: our own timer.
            unsafe {
                let _ = KillTimer(Some(self.hwnd), ANIMATION_TIMER);
            }
        }
        self.invalidate();
    }

    fn click(&self, item: Item) {
        let event = match item {
            Item::Tab(i) => BarEvent::SelectTab(i),
            Item::Close(i) => BarEvent::CloseTab(i),
            Item::NewTab => BarEvent::NewTab,
            Item::Back if self.can_back => BarEvent::Back,
            Item::Forward if self.can_forward => BarEvent::Forward,
            Item::Reload if self.loading => BarEvent::Stop,
            Item::Reload => BarEvent::Reload,
            Item::Shield => BarEvent::Shield,
            Item::Menu => BarEvent::Menu,
            Item::Reader => BarEvent::Reader,
            Item::Mute(i) => BarEvent::MuteTab(i),
            Item::WinMinimize | Item::WinMaximize | Item::WinClose => {
                // SAFETY: plain window commands on our parent window.
                unsafe {
                    let _ = match item {
                        Item::WinMinimize => ShowWindow(self.parent, SW_MINIMIZE),
                        Item::WinMaximize if self.maximized() => {
                            ShowWindow(self.parent, SW_RESTORE)
                        }
                        Item::WinMaximize => ShowWindow(self.parent, SW_MAXIMIZE),
                        _ => PostMessageW(Some(self.parent), WM_CLOSE, WPARAM(0), LPARAM(0))
                            .is_ok()
                            .into(),
                    };
                }
                return;
            }
            _ => return,
        };
        (self.on_event)(event);
    }

    /// True where the tab row should act as title bar or top resize edge,
    /// so the toolbar lets the mouse through to the parent window.
    fn is_frame(&self, x: i32, y: i32) -> bool {
        (y < self.tabs_bottom() && self.item_at(x, y) == Item::None)
            || (!self.maximized() && y < self.px(5.0))
    }
}

fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn dim(p: Palette) -> COLORREF {
    // Disabled icons: halfway between muted and background.
    let mix = |shift: u32| (((p.muted.0 >> shift) & 0xFF) + ((p.bg.0 >> shift) & 0xFF)) / 2;
    COLORREF(mix(0) | mix(8) << 8 | mix(16) << 16)
}

fn key_down(vk: windows::Win32::UI::Input::KeyboardAndMouse::VIRTUAL_KEY) -> bool {
    // SAFETY: plain keyboard state query.
    unsafe { GetKeyState(vk.0 as i32) < 0 }
}

/// The chrome window: painting, hover, clicks, animation, pill colours.
extern "system" fn toolbar_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    // SAFETY: GWLP_USERDATA holds the leaked `State` (or 0 during creation).
    unsafe {
        let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut State;
        let Some(s) = ptr.as_mut() else {
            return DefWindowProcW(hwnd, msg, wp, lp);
        };
        let (x, y) = (
            (lp.0 & 0xFFFF) as i16 as i32,
            ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
        );
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let hdc = BeginPaint(hwnd, &mut ps);
                // Nothing to draw until the first layout (size and fonts).
                if s.width == 0 || s.ui_font.is_invalid() {
                    let _ = EndPaint(hwnd, &ps);
                    return LRESULT(0);
                }
                // Double-buffered to avoid flicker while resizing.
                let mem = CreateCompatibleDC(Some(hdc));
                let bmp = CreateCompatibleBitmap(hdc, s.width.max(1), s.height.max(1));
                let old = SelectObject(mem, bmp.into());
                s.paint(mem);
                let _ = BitBlt(hdc, 0, 0, s.width, s.height, Some(mem), 0, 0, SRCCOPY);
                SelectObject(mem, old);
                let _ = DeleteObject(bmp.into());
                let _ = DeleteDC(mem);
                let _ = EndPaint(hwnd, &ps);
                LRESULT(0)
            }
            WM_ERASEBKGND => LRESULT(1),
            WM_MOUSEMOVE => {
                if !s.tracking {
                    let mut t = TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: hwnd,
                        dwHoverTime: 0,
                    };
                    s.tracking = TrackMouseEvent(&mut t).is_ok();
                }
                // Dragging a tab: move it once the pointer reaches another slot.
                if let Some(from) = s.dragging
                    && !s.tabs.is_empty()
                {
                    let slot = (x - s.px(8.0)).max(0) / s.tab_width().max(1);
                    let to = (slot as usize).min(s.tabs.len() - 1);
                    if to != from {
                        let tab = s.tabs.remove(from);
                        s.tabs.insert(to, tab);
                        s.active = to;
                        s.dragging = Some(to);
                        s.invalidate();
                        (s.on_event)(BarEvent::MoveTab(from, to));
                    }
                    return LRESULT(0);
                }
                let item = s.item_at(x, y);
                if item != s.hover {
                    s.hover = item;
                    s.invalidate();
                }
                LRESULT(0)
            }
            WM_MOUSELEAVE => {
                (s.tracking, s.hover, s.pressed) = (false, Item::None, Item::None);
                s.invalidate();
                LRESULT(0)
            }
            WM_LBUTTONDOWN => {
                s.pressed = s.item_at(x, y);
                let pill = s.pill_rect();
                if s.pressed == Item::None && x >= pill.left && x < pill.right && y >= pill.top {
                    let _ = SetFocus(Some(s.edit));
                }
                // Tabs switch on press, like other browsers, and can be dragged.
                if let Item::Tab(i) = s.pressed {
                    (s.on_event)(BarEvent::SelectTab(i));
                    s.pressed = Item::None;
                    s.dragging = Some(i);
                    SetCapture(hwnd);
                }
                LRESULT(0)
            }
            WM_LBUTTONUP if s.dragging.is_some() => {
                s.dragging = None;
                let _ = ReleaseCapture();
                LRESULT(0)
            }
            WM_LBUTTONUP => {
                let item = s.item_at(x, y);
                if item != Item::None && item == s.pressed {
                    s.click(item);
                }
                s.pressed = Item::None;
                LRESULT(0)
            }
            // Middle click closes a tab.
            WM_MBUTTONUP => {
                if let Item::Tab(i) | Item::Close(i) = s.item_at(x, y) {
                    (s.on_event)(BarEvent::CloseTab(i));
                }
                LRESULT(0)
            }
            // Empty tab row and top edge: let the parent window handle the
            // mouse (drag, double-click to maximize, snap, resize).
            WM_NCHITTEST => {
                let mut pt = POINT { x, y };
                let _ = ScreenToClient(hwnd, &mut pt);
                if s.is_frame(pt.x, pt.y) {
                    LRESULT(-1) // HTTRANSPARENT
                } else {
                    DefWindowProcW(hwnd, msg, wp, lp)
                }
            }
            WM_TIMER if wp.0 == ANIMATION_TIMER => {
                s.tick();
                LRESULT(0)
            }
            WM_TIMER if wp.0 == FLASH_TIMER => {
                let _ = KillTimer(Some(hwnd), FLASH_TIMER);
                if !s.focused {
                    set_text(s.edit, url::display(&s.url));
                }
                LRESULT(0)
            }
            WM_MEASUREITEM => {
                let m = &mut *(lp.0 as *mut MeasureItem);
                if m.ctl_type == ODT_MENU {
                    s.measure_menu(m);
                }
                LRESULT(1)
            }
            WM_DRAWITEM => {
                let d = &*(lp.0 as *const DrawItem);
                if d.ctl_type == ODT_MENU {
                    s.draw_menu(d);
                }
                LRESULT(1)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wp.0 as _);
                SetTextColor(hdc, s.pal.text);
                let (color, brush) = if s.focused {
                    (s.pal.pill_focus, s.pill_focus_brush)
                } else {
                    (s.pal.pill, s.pill_brush)
                };
                SetBkColor(hdc, color);
                LRESULT(brush.0 as isize)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Address pill keys and focus: Enter, Escape, Ctrl+A, browser shortcuts,
/// full URL on focus.
extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` is the leaked `State`; calls target our own controls.
    unsafe {
        let s = &mut *(data as *mut State);
        let ctrl = key_down(VK_CONTROL);
        match msg {
            WM_KEYDOWN | WM_SYSKEYDOWN => {
                let vk = wp.0 as u32;
                if let Some(e) = shortcut(vk, ctrl, key_down(VK_SHIFT), key_down(VK_MENU)) {
                    if e == BarEvent::FocusAddress {
                        SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                    } else {
                        (s.on_event)(e);
                    }
                    return LRESULT(0);
                }
                match vk {
                    0x0D => {
                        (s.on_event)(BarEvent::Go(text_of(hwnd)));
                        return LRESULT(0);
                    }
                    0x1B => {
                        (s.on_event)(BarEvent::Cancel);
                        return LRESULT(0);
                    }
                    0x41 if ctrl => {
                        SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                        return LRESULT(0);
                    }
                    _ => {}
                }
            }
            // Swallow the characters of handled keys: no beep, no tab char.
            WM_CHAR if matches!(wp.0, 0x0D | 0x0A | 0x1B | 0x01 | 0x09 | 0x14 | 0x17) => {
                return LRESULT(0);
            }
            // Typing a character: complete inline from this session's visits,
            // with the added part selected so the next key replaces it.
            WM_CHAR if wp.0 >= 0x20 && !ctrl => {
                let r = DefSubclassProc(hwnd, msg, wp, lp);
                let typed = text_of(hwnd);
                let sel = SendMessageW(hwnd, EM_GETSEL, None, None).0 as u32;
                let caret = (sel >> 16) as usize;
                if caret == typed.encode_utf16().count()
                    && let Some(rest) = s.complete(&typed)
                {
                    let full = format!("{typed}{rest}");
                    set_text(hwnd, &full);
                    let (a, b) = (caret, full.encode_utf16().count());
                    SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(a)), Some(LPARAM(b as isize)));
                }
                return r;
            }
            WM_SETFOCUS => {
                s.focused = true;
                s.select_on_click = true;
                set_text(hwnd, &s.url);
                SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                s.invalidate();
            }
            WM_KILLFOCUS => {
                s.focused = false;
                set_text(hwnd, url::display(&s.url));
                s.invalidate();
            }
            // First click into the pill selects everything, like browsers do.
            WM_LBUTTONUP if s.select_on_click => {
                s.select_on_click = false;
                let r = DefSubclassProc(hwnd, msg, wp, lp);
                let sel = SendMessageW(hwnd, EM_GETSEL, None, None).0 as u32;
                if sel & 0xFFFF == sel >> 16 {
                    SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                }
                return r;
            }
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

fn set_text(hwnd: HWND, s: &str) {
    let wide: Vec<u16> = s.encode_utf16().chain([0]).collect();
    // SAFETY: `wide` is NUL-terminated and outlives the call.
    unsafe {
        let _ = SetWindowTextW(hwnd, PCWSTR(wide.as_ptr()));
    }
}

fn text_of(hwnd: HWND) -> String {
    // SAFETY: buffer is sized from GetWindowTextLengthW plus the terminator.
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n])
    }
}

/// SAFETY (all helpers below): plain GDI calls on a DC owned by the caller;
/// every object created here is deleted here.
unsafe fn font(face: PCWSTR, px: i32) -> HFONT {
    unsafe {
        CreateFontW(
            -px,
            0,
            0,
            0,
            400,
            0,
            0,
            0,
            Default::default(),
            Default::default(),
            Default::default(),
            CLEARTYPE_QUALITY,
            0,
            face,
        )
    }
}

unsafe fn fill(hdc: HDC, r: RECT, color: COLORREF) {
    unsafe {
        let brush = CreateSolidBrush(color);
        FillRect(hdc, &r, brush);
        let _ = DeleteObject(brush.into());
    }
}

unsafe fn round_rect(hdc: HDC, r: RECT, radius: i32, fill: COLORREF, border: COLORREF, width: i32) {
    unsafe {
        let brush = CreateSolidBrush(fill);
        let pen = CreatePen(PS_SOLID, width.max(1), border);
        let (ob, op) = (
            SelectObject(hdc, brush.into()),
            SelectObject(hdc, pen.into()),
        );
        let _ = RoundRect(
            hdc,
            r.left,
            r.top,
            r.right,
            r.bottom,
            radius * 2,
            radius * 2,
        );
        SelectObject(hdc, ob);
        SelectObject(hdc, op);
        let _ = DeleteObject(brush.into());
        let _ = DeleteObject(pen.into());
    }
}

unsafe fn text(hdc: HDC, s: &str, mut r: RECT, align: DRAW_TEXT_FORMAT) {
    // An empty slice would hand DrawTextW a dangling pointer.
    if s.is_empty() {
        return;
    }
    let mut wide: Vec<u16> = s.encode_utf16().collect();
    unsafe {
        DrawTextW(
            hdc,
            &mut wide,
            &mut r,
            align | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        );
    }
}

/// Hook on the top-level window: removes the caption strip (keeping the
/// resize frame and shadow) and makes the empty tab row its title bar.
extern "system" fn frame_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` is the leaked `State`; `lp` points to the documented
    // NCCALCSIZE_PARAMS when `wp` is non-zero.
    unsafe {
        let s = &*(data as *const State);
        match msg {
            WM_NCCALCSIZE if wp.0 != 0 => {
                let params = &mut *(lp.0 as *mut NCCALCSIZE_PARAMS);
                let (top, left) = (params.rgrc[0].top, params.rgrc[0].left);
                let r = DefSubclassProc(hwnd, msg, wp, lp);
                // Keep Windows' side/bottom frame, drop the caption. A
                // maximized window hangs its frame off-screen: inset the top
                // by the same thickness as the sides.
                let frame = params.rgrc[0].left - left;
                params.rgrc[0].top = if IsZoomed(hwnd).as_bool() {
                    top + frame
                } else {
                    top
                };
                r
            }
            WM_NCHITTEST => {
                let r = DefSubclassProc(hwnd, msg, wp, lp);
                if r.0 != HTCLIENT as isize {
                    return r;
                }
                let mut pt = POINT {
                    x: (lp.0 & 0xFFFF) as i16 as i32,
                    y: ((lp.0 >> 16) & 0xFFFF) as i16 as i32,
                };
                let _ = ScreenToClient(hwnd, &mut pt);
                if !s.maximized() && pt.y < s.px(5.0) {
                    let edge = s.px(12.0);
                    let hit = if pt.x < edge {
                        HTTOPLEFT
                    } else if pt.x >= s.width - edge {
                        HTTOPRIGHT
                    } else {
                        HTTOP
                    };
                    return LRESULT(hit as isize);
                }
                if pt.y < s.tabs_bottom() && s.item_at(pt.x, pt.y) == Item::None {
                    return LRESULT(HTCAPTION as isize);
                }
                r
            }
            _ => DefSubclassProc(hwnd, msg, wp, lp),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completion_works_and_never_panics() {
        let sites = ["wikipedia.org".to_string(), "youtube.com".to_string()];
        assert_eq!(completion(sites.iter(), "Wi"), Some("kipedia.org"));
        assert_eq!(
            completion(sites.iter(), "https://www.you"),
            Some("tube.com")
        );
        assert_eq!(completion(sites.iter(), "x"), None);
        let junk = crate::url::tests::random_inputs(3_000);
        for typed in &junk {
            let _ = completion(junk.iter(), typed);
            let _ = completion(sites.iter(), typed);
        }
    }

    #[test]
    fn shortcuts_map_to_commands() {
        assert_eq!(shortcut(0x54, true, false, false), Some(BarEvent::NewTab));
        assert_eq!(shortcut(0x54, true, true, false), Some(BarEvent::ReopenTab));
        assert_eq!(
            shortcut(0x57, true, false, false),
            Some(BarEvent::CloseActiveTab)
        );
        assert_eq!(shortcut(0x09, true, true, false), Some(BarEvent::PrevTab));
        assert_eq!(
            shortcut(0x33, true, false, false),
            Some(BarEvent::SelectTab(2))
        );
        assert_eq!(
            shortcut(0x44, false, false, true),
            Some(BarEvent::FocusAddress)
        );
        assert_eq!(
            shortcut(0x4E, true, true, false),
            Some(BarEvent::IsolatedTab)
        );
        assert_eq!(shortcut(0x2E, true, true, false), Some(BarEvent::Burn));
        assert_eq!(shortcut(0x54, false, false, false), None);
    }
}
