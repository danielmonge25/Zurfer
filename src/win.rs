// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Windows-only code: the native address bar and WebView2 hooks.
//!
//! The address bar is a plain Win32 EDIT control: it costs no extra process
//! or memory, unlike an HTML toolbar in a second webview.

use std::cell::RefCell;
use std::rc::Rc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;

use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    NavigationCompletedEventHandler, SourceChangedEventHandler, WebResourceRequestedEventHandler,
};
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::Graphics::Gdi::{
    CreateFontW, CreateSolidBrush, DeleteObject, HBRUSH, HDC, HFONT, SetBkColor, SetTextColor,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, SetFocus, VK_CONTROL, VK_L};
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Interface, PWSTR, w};
use wry::{WebView, WebViewExtWindows};

/// What the user did in the address bar.
pub enum BarEvent {
    /// Pressed Enter with this text.
    Go(String),
    /// Pressed Escape.
    Cancel,
}

struct BarState {
    edit: HWND,
    brush: HBRUSH,
    fg: COLORREF,
    bg: COLORREF,
    on_event: Box<dyn Fn(BarEvent)>,
}

/// The address bar: a single EDIT control spanning the top of the window.
pub struct Bar {
    edit: HWND,
    font: HFONT,
}

const BAR_ID: usize = 1;
// EDIT control messages (winuser.h); defined here to avoid the large
// `Win32_UI_Controls` feature for two constants.
const EM_SETSEL: u32 = 0x00B1;
const EM_SETRECTNP: u32 = 0x00B4;

impl Bar {
    /// Creates the bar inside `parent` (a tao window handle).
    pub fn new(parent: isize, dark: bool, on_event: impl Fn(BarEvent) + 'static) -> Bar {
        let parent = HWND(parent as _);
        let (fg, bg) = if dark {
            (rgb(232, 234, 237), rgb(53, 54, 58))
        } else {
            (rgb(32, 33, 36), rgb(241, 243, 244))
        };
        // SAFETY: standard Win32 window creation on the UI thread. The
        // state box is leaked on purpose: it lives as long as the window,
        // which lives as long as the process.
        unsafe {
            // Multi-line style only so the text can be padded and centred
            // vertically (EM_SETRECTNP); Enter is intercepted below.
            let style =
                WINDOW_STYLE((ES_MULTILINE | ES_AUTOHSCROLL) as u32) | WS_CHILD | WS_VISIBLE;
            let edit = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("EDIT"),
                w!(""),
                style,
                0,
                0,
                0,
                0,
                Some(parent),
                Some(HMENU(BAR_ID as _)),
                None,
                None,
            )
            .expect("create address bar");
            let state = Box::into_raw(Box::new(BarState {
                edit,
                brush: CreateSolidBrush(bg),
                fg,
                bg,
                on_event: Box::new(on_event),
            }));
            let _ = SetWindowSubclass(edit, Some(edit_proc), BAR_ID, state as usize);
            let _ = SetWindowSubclass(parent, Some(parent_proc), BAR_ID, state as usize);
            Bar {
                edit,
                font: HFONT::default(),
            }
        }
    }

    /// Places the bar at the top, `height` physical pixels tall, and sets
    /// the font for the given DPI scale.
    pub fn layout(&mut self, width: u32, height: u32, scale: f64) {
        let px = |v: f64| (v * scale).round() as i32;
        // SAFETY: plain messages to our own EDIT control.
        unsafe {
            let font = CreateFontW(
                -px(15.0),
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
                Default::default(),
                0,
                w!("Segoe UI"),
            );
            SendMessageW(
                self.edit,
                WM_SETFONT,
                Some(WPARAM(font.0 as _)),
                Some(LPARAM(1)),
            );
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
            self.font = font;
            let _ = MoveWindow(self.edit, 0, 0, width as i32, height as i32, true);
            let line = px(20.0);
            let top = (height as i32 - line) / 2;
            let rect = windows::Win32::Foundation::RECT {
                left: px(12.0),
                top,
                right: width as i32 - px(12.0),
                bottom: top + line,
            };
            SendMessageW(
                self.edit,
                EM_SETRECTNP,
                None,
                Some(LPARAM(&rect as *const _ as _)),
            );
        }
    }

    /// Shows `url`, unless the user is typing in the bar.
    pub fn set_text(&self, url: &str) {
        // SAFETY: plain calls on our own EDIT control.
        unsafe {
            if windows::Win32::UI::Input::KeyboardAndMouse::GetFocus() != self.edit {
                let wide: Vec<u16> = url.encode_utf16().chain([0]).collect();
                let _ = SetWindowTextW(self.edit, windows::core::PCWSTR(wide.as_ptr()));
            }
        }
    }

    /// Focuses the bar and selects its text (Ctrl+L).
    pub fn focus_all(&self) {
        // SAFETY: plain calls on our own EDIT control.
        unsafe {
            let _ = SetFocus(Some(self.edit));
            SendMessageW(self.edit, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
        }
    }
}

fn rgb(r: u8, g: u8, b: u8) -> COLORREF {
    COLORREF(r as u32 | (g as u32) << 8 | (b as u32) << 16)
}

fn text_of(hwnd: HWND) -> String {
    // SAFETY: buffer is sized from GetWindowTextLengthW plus the terminator.
    unsafe {
        let mut buf = vec![0u16; GetWindowTextLengthW(hwnd) as usize + 1];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        String::from_utf16_lossy(&buf[..n]).replace(['\r', '\n'], " ")
    }
}

/// Address bar key handling: Enter, Escape, Ctrl+A.
extern "system" fn edit_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` is the leaked `BarState` set in `Bar::new`.
    let state = unsafe { &*(data as *const BarState) };
    // SAFETY: GetKeyState and SendMessageW on our own control.
    unsafe {
        match msg {
            WM_KEYDOWN if wp.0 == 0x0D => {
                (state.on_event)(BarEvent::Go(text_of(hwnd)));
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == 0x1B => {
                (state.on_event)(BarEvent::Cancel);
                return LRESULT(0);
            }
            WM_KEYDOWN if wp.0 == 'A' as usize && GetKeyState(VK_CONTROL.0 as i32) < 0 => {
                SendMessageW(hwnd, EM_SETSEL, Some(WPARAM(0)), Some(LPARAM(-1)));
                return LRESULT(0);
            }
            // Swallow the characters of the keys above: no newline, no beep.
            WM_CHAR if matches!(wp.0, 0x0D | 0x0A | 0x1B | 0x01) => return LRESULT(0),
            _ => {}
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// Parent window hook: paints the address bar in the theme colours.
extern "system" fn parent_proc(
    hwnd: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _id: usize,
    data: usize,
) -> LRESULT {
    // SAFETY: `data` is the leaked `BarState`; `wp` is the control's HDC.
    unsafe {
        let state = &*(data as *const BarState);
        if msg == WM_CTLCOLOREDIT && lp.0 == state.edit.0 as isize {
            let hdc = HDC(wp.0 as _);
            SetTextColor(hdc, state.fg);
            SetBkColor(hdc, state.bg);
            return LRESULT(state.brush.0 as isize);
        }
        DefSubclassProc(hwnd, msg, wp, lp)
    }
}

/// Events from the engine, forwarded to the app.
pub enum EngineEvent {
    /// The page address changed (including single-page-app navigations).
    Url(String),
    /// Ctrl+L / Alt+D / F6 pressed inside the page.
    FocusBar,
    /// A navigation to this URL failed (not a cancellation).
    Failed(String),
}

/// Hooks WebView2: URL changes, failed loads, address-bar shortcuts, and
/// privacy settings that the WebView2 API exposes directly.
pub fn install_hooks(webview: &WebView, emit: impl Fn(EngineEvent) + Clone + 'static) {
    let core = webview.webview();
    let controller = webview.controller();
    // SAFETY: COM calls on interfaces owned by `webview`, on the UI thread.
    let result: windows::core::Result<()> = unsafe {
        (|| {
            // No password saving or form autofill prompts.
            let settings: ICoreWebView2Settings4 = core.Settings()?.cast()?;
            settings.SetIsPasswordAutosaveEnabled(false)?;
            settings.SetIsGeneralAutofillEnabled(false)?;
            // Edge's built-in tracker blocking, strictest level.
            let profile: ICoreWebView2Profile3 =
                core.cast::<ICoreWebView2_13>()?.Profile()?.cast()?;
            profile.SetPreferredTrackingPreventionLevel(
                COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_STRICT,
            )?;

            let mut token = Default::default();
            let e = emit.clone();
            core.add_SourceChanged(
                &SourceChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(s) = sender {
                        let mut uri = PWSTR::null();
                        s.Source(&mut uri)?;
                        e(EngineEvent::Url(webview2_com::take_pwstr(uri)));
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let e = emit.clone();
            core.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    let (Some(s), Some(a)) = (sender, args) else {
                        return Ok(());
                    };
                    let mut ok = BOOL(0);
                    a.IsSuccess(&mut ok)?;
                    let mut status = COREWEBVIEW2_WEB_ERROR_STATUS_UNKNOWN;
                    a.WebErrorStatus(&mut status)?;
                    if !ok.as_bool() && status != COREWEBVIEW2_WEB_ERROR_STATUS_OPERATION_CANCELED {
                        let mut uri = PWSTR::null();
                        s.Source(&mut uri)?;
                        e(EngineEvent::Failed(webview2_com::take_pwstr(uri)));
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let e = emit;
            controller.add_AcceleratorKeyPressed(
                &AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                    let Some(a) = args else { return Ok(()) };
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN;
                    a.KeyEventKind(&mut kind)?;
                    let mut key = 0u32;
                    a.VirtualKey(&mut key)?;
                    let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                    let hit = match kind {
                        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN => {
                            (ctrl && key == VK_L.0 as u32) || key == 0x75 // F6
                        }
                        // Alt+D arrives as a "system" key.
                        COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN => key == 'D' as u32,
                        _ => false,
                    };
                    if hit {
                        a.SetHandled(true)?;
                        e(EngineEvent::FocusBar);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            Ok(())
        })()
    };
    result.expect("install WebView2 hooks");
}

/// adblock request type for a WebView2 resource context. Frames arrive as
/// "subdocument"; the app turns the main page into "document".
fn request_kind(ctx: COREWEBVIEW2_WEB_RESOURCE_CONTEXT) -> &'static str {
    match ctx {
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_DOCUMENT => "subdocument",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_STYLESHEET => "stylesheet",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_IMAGE => "image",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA => "media",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FONT => "font",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_SCRIPT => "script",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_XML_HTTP_REQUEST
        | COREWEBVIEW2_WEB_RESOURCE_CONTEXT_FETCH => "xmlhttprequest",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_WEBSOCKET => "websocket",
        COREWEBVIEW2_WEB_RESOURCE_CONTEXT_PING => "ping",
        _ => "other",
    }
}

/// Asks `decide(url, kind, method)` about every request any frame or worker
/// makes; when it returns true the request is answered with an empty 403
/// and never leaves the machine.
pub fn install_blocker(
    webview: &WebView,
    decide: impl Fn(&str, &'static str, &str) -> bool + 'static,
) {
    let core = webview.webview();
    let env = webview.environment();
    // SAFETY: COM calls on interfaces owned by `webview`, on the UI thread.
    let result: windows::core::Result<()> = unsafe {
        (|| {
            core.cast::<ICoreWebView2_22>()?
                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?;
            let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let request = args.Request()?;
                let (mut uri, mut method) = (PWSTR::null(), PWSTR::null());
                request.Uri(&mut uri)?;
                request.Method(&mut method)?;
                let mut ctx = COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL;
                args.ResourceContext(&mut ctx)?;
                let (uri, method) = (
                    webview2_com::take_pwstr(uri),
                    webview2_com::take_pwstr(method),
                );
                if decide(&uri, request_kind(ctx), &method) {
                    let resp = env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?;
                    args.SetResponse(&resp)?;
                }
                Ok(())
            }));
            let mut token = Default::default();
            core.add_WebResourceRequested(&handler, &mut token)
        })()
    };
    result.expect("install request blocker");
}

/// Replaces the document-start script of the page being opened (its
/// site-specific hiding rules and scriptlets). `id` remembers the current
/// script so the next navigation can remove it.
pub fn set_page_script(webview: &WebView, script: &str, id: &Rc<RefCell<String>>) {
    let core = webview.webview();
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let old = id.borrow().clone();
    let slot = id.clone();
    // SAFETY: COM calls on our own webview; the wide buffers outlive them.
    unsafe {
        if !old.is_empty() {
            let old = wide(&old);
            let _ =
                core.RemoveScriptToExecuteOnDocumentCreated(windows::core::PCWSTR(old.as_ptr()));
        }
        let script = wide(script);
        let _ = core.AddScriptToExecuteOnDocumentCreated(
            windows::core::PCWSTR(script.as_ptr()),
            &AddScriptToExecuteOnDocumentCreatedCompletedHandler::create(Box::new(
                move |result, new_id| {
                    if result.is_ok() {
                        *slot.borrow_mut() = new_id;
                    }
                    Ok(())
                },
            )),
        );
    }
}
