// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! The toolbar: one custom-drawn Win32 window holding back / forward /
//! reload, the address pill (a native EDIT control), the shield count and a
//! thin loading line. Plain GDI and Windows' own icon font: no images, no
//! extra process, a few KB of code. It animates only while a page loads.

use std::ffi::c_void;

use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, RECT, WPARAM};
use windows::Win32::Graphics::Dwm::{
    DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWINDOWATTRIBUTE, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetKeyState, SetFocus, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_CONTROL,
};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{PCWSTR, w};

use crate::url;

/// What the user did in the toolbar.
pub enum BarEvent {
    /// Pressed Enter in the address pill with this text.
    Go(String),
    /// Pressed Escape in the address pill.
    Cancel,
    Back,
    Forward,
    Reload,
    Stop,
}

/// Toolbar height in logical pixels.
pub const HEIGHT: f64 = 44.0;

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

/// Neo-minimal palette: graphite surfaces, one teal accent.
#[derive(Clone, Copy)]
struct Palette {
    bg: COLORREF,
    pill: COLORREF,
    pill_focus: COLORREF,
    text: COLORREF,
    muted: COLORREF,
    hover: COLORREF,
    accent: COLORREF,
    line: COLORREF,
}

const fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

const DARK: Palette = Palette {
    bg: rgb(20, 21, 25),
    pill: rgb(34, 35, 40),
    pill_focus: rgb(40, 41, 47),
    text: rgb(232, 232, 236),
    muted: rgb(139, 141, 150),
    hover: rgb(38, 39, 45),
    accent: rgb(45, 212, 191),
    line: rgb(30, 31, 36),
};

const LIGHT: Palette = Palette {
    bg: rgb(243, 243, 246),
    pill: rgb(255, 255, 255),
    pill_focus: rgb(255, 255, 255),
    text: rgb(27, 27, 31),
    muted: rgb(107, 109, 117),
    hover: rgb(228, 228, 233),
    accent: rgb(13, 148, 136),
    line: rgb(222, 222, 228),
};

/// Background colour for the page area, matching the chrome.
pub fn page_background(dark: bool) -> (u8, u8, u8, u8) {
    if dark {
        (20, 21, 25, 255)
    } else {
        (255, 255, 255, 255)
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Item {
    None,
    Back,
    Forward,
    Reload,
}

struct State {
    hwnd: HWND,
    edit: HWND,
    pal: Palette,
    pill_brush: HBRUSH,
    pill_focus_brush: HBRUSH,
    ui_font: HFONT,
    icon_font: HFONT,
    scale: f64,
    width: i32,
    height: i32,
    hover: Item,
    pressed: Item,
    tracking: bool,
    can_back: bool,
    can_forward: bool,
    loading: bool,
    progress: f64,
    target: f64,
    blocked: usize,
    url: String,
    focused: bool,
    select_on_click: bool,
    on_event: Box<dyn Fn(BarEvent)>,
}

/// Handle to the toolbar. The state lives as long as the window (the whole
/// process), so it is intentionally never freed.
pub struct Toolbar {
    state: *mut State,
}

impl Toolbar {
    /// Creates the toolbar inside `parent` (a tao window handle) and colours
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
                Some(LPARAM(w!("Search or enter address").as_ptr() as isize)),
            );
            let state = Box::into_raw(Box::new(State {
                hwnd,
                edit,
                pal,
                pill_brush: CreateSolidBrush(pal.pill),
                pill_focus_brush: CreateSolidBrush(pal.pill_focus),
                ui_font: HFONT::default(),
                icon_font: HFONT::default(),
                scale: 1.0,
                width: 0,
                height: 0,
                hover: Item::None,
                pressed: Item::None,
                tracking: false,
                can_back: false,
                can_forward: false,
                loading: false,
                progress: 0.0,
                target: 0.0,
                blocked: 0,
                url: String::new(),
                focused: false,
                select_on_click: false,
                on_event: Box::new(on_event),
            }));
            SetWindowLongPtrW(hwnd, GWLP_USERDATA, state as isize);
            let _ = SetWindowSubclass(edit, Some(edit_proc), 1, state as usize);
            set_dwm_color(parent, DWMWA_CAPTION_COLOR, pal.bg);
            set_dwm_color(parent, DWMWA_TEXT_COLOR, pal.muted);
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

    /// Places the toolbar across the top of the window and sizes its fonts.
    pub fn layout(&self, width: u32, height: u32, scale: f64) {
        let s = self.state();
        s.scale = scale;
        s.width = width as i32;
        s.height = height as i32;
        // SAFETY: plain GDI/window calls on our own windows.
        unsafe {
            for f in [s.ui_font, s.icon_font] {
                if !f.is_invalid() {
                    let _ = DeleteObject(f.into());
                }
            }
            s.ui_font = font(w!("Segoe UI"), s.px(14.5));
            s.icon_font = font(w!("Segoe MDL2 Assets"), s.px(15.0));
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
        s.url = url.to_string();
        if !s.focused {
            set_text(s.edit, url::display(url));
        }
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

    pub fn set_blocked(&self, blocked: usize) {
        let s = self.state();
        s.blocked = blocked;
        s.invalidate();
    }
}

impl State {
    fn px(&self, v: f64) -> i32 {
        (v * self.scale).round() as i32
    }

    fn invalidate(&self) {
        // SAFETY: repaint request for our own window.
        unsafe {
            let _ = InvalidateRect(Some(self.hwnd), None, false);
        }
    }

    fn button_rect(&self, index: i32) -> RECT {
        let (size, top) = (self.px(32.0), self.px(6.0));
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
            left: self.width - self.px(72.0),
            top: 0,
            right: self.width - self.px(10.0),
            bottom: self.height,
        }
    }

    fn pill_rect(&self) -> RECT {
        RECT {
            left: self.px(118.0),
            top: self.px(7.0),
            right: self.width - self.px(80.0),
            bottom: self.height - self.px(7.0),
        }
    }

    fn item_at(&self, x: i32, y: i32) -> Item {
        let inside = |r: RECT| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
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
        let full = RECT {
            left: 0,
            top: 0,
            right: self.width,
            bottom: self.height,
        };
        // SAFETY: drawing into a memory DC we own; every GDI object created
        // here is deleted before returning.
        unsafe {
            fill(hdc, full, p.bg);
            let line = self.px(1.0).max(1);
            fill(
                hdc,
                RECT {
                    top: self.height - line,
                    ..full
                },
                p.line,
            );

            SetBkMode(hdc, TRANSPARENT);
            let old_font = SelectObject(hdc, self.icon_font.into());
            let icons = [
                (Item::Back, ICON_BACK),
                (Item::Forward, ICON_FORWARD),
                (
                    Item::Reload,
                    if self.loading { ICON_STOP } else { ICON_RELOAD },
                ),
            ];
            for (i, (item, icon)) in icons.into_iter().enumerate() {
                let r = self.button_rect(i as i32);
                let enabled = self.enabled(item);
                if enabled && self.hover == item {
                    round_rect(hdc, r, self.px(8.0), p.hover, p.hover, 0);
                }
                SetTextColor(hdc, if enabled { p.text } else { rgb_dim(p) });
                text(hdc, icon, r, DT_CENTER);
            }

            // Address pill; the EDIT control draws the text inside it.
            let (fill_c, border) = if self.focused {
                (p.pill_focus, p.accent)
            } else {
                (p.pill, p.pill)
            };
            round_rect(hdc, self.pill_rect(), self.px(10.0), fill_c, border, line);

            // Shield: blocked requests on this page.
            let r = self.shield_rect();
            SetTextColor(hdc, if self.blocked > 0 { p.accent } else { p.muted });
            text(
                hdc,
                ICON_SHIELD,
                RECT {
                    right: r.left + self.px(22.0),
                    ..r
                },
                DT_CENTER,
            );
            SelectObject(hdc, self.ui_font.into());
            let count = if self.blocked > 0 {
                self.blocked.to_string()
            } else {
                String::new()
            };
            text(
                hdc,
                &count,
                RECT {
                    left: r.left + self.px(26.0),
                    ..r
                },
                DT_LEFT,
            );
            SelectObject(hdc, old_font);

            // Loading line along the bottom edge.
            if self.progress > 0.0 {
                let w = (self.width as f64 * self.progress.min(1.0)) as i32;
                let h = self.px(2.0).max(2);
                fill(
                    hdc,
                    RECT {
                        left: 0,
                        top: self.height - h,
                        right: w,
                        bottom: self.height,
                    },
                    p.accent,
                );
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
            Item::Back if self.can_back => BarEvent::Back,
            Item::Forward if self.can_forward => BarEvent::Forward,
            Item::Reload if self.loading => BarEvent::Stop,
            Item::Reload => BarEvent::Reload,
            _ => return,
        };
        (self.on_event)(event);
    }
}

fn rgb_dim(p: Palette) -> COLORREF {
    // Disabled icons: halfway between muted and background.
    let mix = |shift: u32| (((p.muted.0 >> shift) & 0xFF) + ((p.bg.0 >> shift) & 0xFF)) / 2;
    COLORREF(mix(0) | mix(8) << 8 | mix(16) << 16)
}

/// The toolbar window: painting, hover, clicks, animation, pill colours.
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
                if s.pressed == Item::None && x >= pill.left && x < pill.right {
                    let _ = SetFocus(Some(s.edit));
                }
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
            WM_TIMER if wp.0 == ANIMATION_TIMER => {
                s.tick();
                LRESULT(0)
            }
            WM_CTLCOLOREDIT => {
                let hdc = HDC(wp.0 as _);
                SetTextColor(hdc, s.pal.text);
                SetBkColor(
                    hdc,
                    if s.focused {
                        s.pal.pill_focus
                    } else {
                        s.pal.pill
                    },
                );
                LRESULT(if s.focused {
                    s.pill_focus_brush.0
                } else {
                    s.pill_brush.0
                } as isize)
            }
            _ => DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
}

/// Address pill keys and focus: Enter, Escape, Ctrl+A, full URL on focus.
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
        match msg {
            WM_KEYDOWN if wp.0 == 0x0D => {
                (s.on_event)(BarEvent::Go(text_of(hwnd)));
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == 0x1B => {
                (s.on_event)(BarEvent::Cancel);
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == 'A' as usize && GetKeyState(VK_CONTROL.0 as i32) < 0 => {
                SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                return LRESULT(0);
            }
            // Swallow the characters of the keys above: no beep.
            WM_CHAR if matches!(wp.0, 0x0D | 0x0A | 0x1B | 0x01) => return LRESULT(0),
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

fn set_dwm_color(hwnd: HWND, attr: DWMWINDOWATTRIBUTE, color: COLORREF) {
    // SAFETY: documented attribute with a 4-byte COLORREF; failure (Windows
    // 10) is harmless.
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd, attr, &color as *const COLORREF as *const c_void, 4);
    }
}
