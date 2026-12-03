// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! WebView2-specific glue: navigation events, shortcuts, request blocking
//! and per-page scripts. The toolbar lives in `toolbar.rs`.

use std::cell::RefCell;
use std::rc::Rc;
use webview2_com::Microsoft::Web::WebView2::Win32::*;

use webview2_com::{
    AcceleratorKeyPressedEventHandler, AddScriptToExecuteOnDocumentCreatedCompletedHandler,
    CallDevToolsProtocolMethodCompletedHandler, HistoryChangedEventHandler,
    IsDocumentPlayingAudioChangedEventHandler, NavigationCompletedEventHandler,
    NavigationStartingEventHandler, SourceChangedEventHandler, TrySuspendCompletedHandler,
    WebResourceRequestedEventHandler,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};
use windows::core::{BOOL, Interface, PWSTR, w};
use wry::{WebView, WebViewExtWindows};

/// Events from the engine, forwarded to the app.
pub enum EngineEvent {
    /// The page address changed (including single-page-app navigations).
    Url(String),
    /// A browser shortcut (Ctrl+T, Ctrl+L, ...) pressed inside the page.
    Key(crate::toolbar::BarEvent),
    /// A navigation to this URL failed (not a cancellation).
    Failed(String),
    /// A top-level navigation finished (successfully or not).
    Loaded,
    /// Whether back / forward are possible.
    History(bool, bool),
    /// Started or stopped playing sound.
    Audio(bool),
}

/// Hooks WebView2: URL changes, failed loads, address-bar shortcuts, and
/// privacy settings that the WebView2 API exposes directly.
/// `script_allowed(url)` decides, as each page starts loading, whether
/// it may run JavaScript (the per-site switch in the shield menu).
pub fn install_hooks(
    webview: &WebView,
    emit: impl Fn(EngineEvent) + Clone + 'static,
    script_allowed: impl Fn(&str) -> bool + 'static,
) {
    let core = webview.webview();
    let controller = webview.controller();
    // SAFETY: COM calls on interfaces owned by `webview`, on the UI thread.
    let result: windows::core::Result<()> = unsafe {
        (|| {
            // No password saving or form autofill prompts.
            let settings: ICoreWebView2Settings4 = core.Settings()?.cast()?;
            settings.SetIsPasswordAutosaveEnabled(false)?;
            settings.SetIsGeneralAutofillEnabled(false)?;
            // Plain Chromium user agent (no "Edg/" token): harder to single out.
            let settings2: ICoreWebView2Settings2 = settings.cast()?;
            let mut ua = PWSTR::null();
            settings2.UserAgent(&mut ua)?;
            let plain = crate::url::plain_user_agent(&webview2_com::take_pwstr(ua));
            let wide: Vec<u16> = plain.encode_utf16().chain([0]).collect();
            settings2.SetUserAgent(windows::core::PCWSTR(wide.as_ptr()))?;
            // Edge's built-in tracker blocking at "balanced": the ad blocker
            // covers trackers, and "strict" breaks some sign-ins and embeds.
            let profile: ICoreWebView2Profile3 =
                core.cast::<ICoreWebView2_13>()?.Profile()?.cast()?;
            profile.SetPreferredTrackingPreventionLevel(
                COREWEBVIEW2_TRACKING_PREVENTION_LEVEL_BALANCED,
            )?;

            let mut token = Default::default();
            // Set before the request goes out, so it applies to this page.
            let s2 = settings.clone();
            core.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    if let Some(a) = args {
                        let mut uri = PWSTR::null();
                        a.Uri(&mut uri)?;
                        let allowed = script_allowed(&webview2_com::take_pwstr(uri));
                        s2.SetIsScriptEnabled(allowed)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;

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
                    e(EngineEvent::Loaded);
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

            let e = emit.clone();
            core.add_HistoryChanged(
                &HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                    if let Some(s) = sender {
                        let (mut back, mut forward) = (BOOL(0), BOOL(0));
                        s.CanGoBack(&mut back)?;
                        s.CanGoForward(&mut forward)?;
                        e(EngineEvent::History(back.as_bool(), forward.as_bool()));
                    }
                    Ok(())
                })),
                &mut token,
            )?;

            let e = emit.clone();
            core.cast::<ICoreWebView2_8>()?
                .add_IsDocumentPlayingAudioChanged(
                    &IsDocumentPlayingAudioChangedEventHandler::create(Box::new(
                        move |sender, _| {
                            if let Some(s) = sender {
                                let mut playing = BOOL(0);
                                s.cast::<ICoreWebView2_8>()?
                                    .IsDocumentPlayingAudio(&mut playing)?;
                                e(EngineEvent::Audio(playing.as_bool()));
                            }
                            Ok(())
                        },
                    )),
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
                    // Alt combinations arrive as "system" keys.
                    let alt = match kind {
                        COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN => false,
                        COREWEBVIEW2_KEY_EVENT_KIND_SYSTEM_KEY_DOWN => true,
                        _ => return Ok(()),
                    };
                    let ctrl = GetKeyState(VK_CONTROL.0 as i32) < 0;
                    let shift = GetKeyState(VK_SHIFT.0 as i32) < 0;
                    if let Some(cmd) = crate::toolbar::shortcut(key, ctrl, shift, alt) {
                        a.SetHandled(true)?;
                        e(EngineEvent::Key(cmd));
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            Ok(())
        })()
    };
    // A missing feature on an unusually old runtime degrades, never crashes.
    let _ = result;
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
            // All sources (frames, workers) on current runtimes; older
            // runtimes (before 2024) get the document-level filter.
            match core.cast::<ICoreWebView2_22>() {
                Ok(core22) => core22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?,
                Err(_) => core.AddWebResourceRequestedFilter(
                    w!("*"),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                )?,
            }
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
    let _ = result; // see install_hooks: degrade, never crash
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

/// History and loading commands from the toolbar.
pub enum Nav {
    Back,
    Forward,
    Stop,
}

pub fn navigate(webview: &WebView, nav: Nav) {
    let core = webview.webview();
    // SAFETY: plain COM calls on our own webview, on the UI thread.
    unsafe {
        let _ = match nav {
            Nav::Back => core.GoBack(),
            Nav::Forward => core.GoForward(),
            Nav::Stop => core.Stop(),
        };
    }
}

/// Suspends a hidden tab's page (WebView2 frees most of its memory and
/// stops its timers). Showing the tab resumes it automatically.
pub fn try_suspend(webview: &WebView) {
    // SAFETY: plain COM calls on our own webview, on the UI thread.
    unsafe {
        if let Ok(core) = webview.webview().cast::<ICoreWebView2_3>() {
            let _ = core.TrySuspend(&TrySuspendCompletedHandler::create(Box::new(|_, _| Ok(()))));
        }
    }
}

/// Is the page playing sound? Such tabs are never unloaded.
pub fn playing_audio(webview: &WebView) -> bool {
    let mut playing = BOOL(0);
    // SAFETY: plain COM query on our own webview.
    unsafe {
        if let Ok(core) = webview.webview().cast::<ICoreWebView2_8>() {
            let _ = core.IsDocumentPlayingAudio(&mut playing);
        }
    }
    playing.as_bool()
}

/// Deletes everything an origin stored (cookies, storage, cache) from the
/// in-memory profile, via the DevTools protocol. Used when a site's last
/// tab closes.
pub fn clear_site_data(webview: &WebView, origin: &str) {
    let core = webview.webview();
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let method = wide("Storage.clearDataForOrigin");
    let params = wide(&format!(
        "{{\"origin\":{},\"storageTypes\":\"all\"}}",
        crate::shield::js_string(origin)
    ));
    // SAFETY: COM call on our own webview; the buffers outlive the call.
    unsafe {
        let _ = core.CallDevToolsProtocolMethod(
            windows::core::PCWSTR(method.as_ptr()),
            windows::core::PCWSTR(params.as_ptr()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
    }
}

/// Profile settings shared by all tabs: the colour scheme websites see
/// (`None` = follow Windows) and the download folder (empty = Windows').
pub fn configure_profile(webview: &WebView, dark: Option<bool>, download_folder: &str) {
    let scheme = match dark {
        None => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_AUTO,
        Some(false) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_LIGHT,
        Some(true) => COREWEBVIEW2_PREFERRED_COLOR_SCHEME_DARK,
    };
    // SAFETY: plain COM calls on our own webview; the buffer outlives them.
    unsafe {
        let Ok(profile) = webview
            .webview()
            .cast::<ICoreWebView2_13>()
            .and_then(|c| c.Profile())
        else {
            return;
        };
        let _ = profile.SetPreferredColorScheme(scheme);
        // InPrivate profiles ignore the preferred scheme for page content
        // (only scrollbars/dialogs follow), so also emulate the media
        // feature through the DevTools protocol, per tab. "" = follow Windows.
        let value = match dark {
            None => "",
            Some(false) => "light",
            Some(true) => "dark",
        };
        let method: Vec<u16> = "Emulation.setEmulatedMedia"
            .encode_utf16()
            .chain([0])
            .collect();
        let params: Vec<u16> = format!(
            "{{\"features\":[{{\"name\":\"prefers-color-scheme\",\"value\":\"{value}\"}}]}}"
        )
        .encode_utf16()
        .chain([0])
        .collect();
        let _ = webview.webview().CallDevToolsProtocolMethod(
            windows::core::PCWSTR(method.as_ptr()),
            windows::core::PCWSTR(params.as_ptr()),
            &CallDevToolsProtocolMethodCompletedHandler::create(Box::new(|_, _| Ok(()))),
        );
        if !download_folder.is_empty() {
            let wide: Vec<u16> = download_folder.encode_utf16().chain([0]).collect();
            let _ = profile.SetDefaultDownloadFolderPath(windows::core::PCWSTR(wide.as_ptr()));
        }
    }
}

/// Opens a file or `ms-settings:` page with its default handler.
pub fn open_external(target: &str) {
    let wide: Vec<u16> = target.encode_utf16().chain([0]).collect();
    // SAFETY: plain shell call; the buffer outlives it.
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            w!("open"),
            windows::core::PCWSTR(wide.as_ptr()),
            None,
            None,
            windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL,
        );
    }
}

/// A plain information box.
pub fn message_box(owner: isize, title: &str, text: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{MB_ICONINFORMATION, MB_OK, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (t, m) = (wide(title), wide(text));
    // SAFETY: modal box; the buffers outlive the call.
    unsafe {
        MessageBoxW(
            Some(windows::Win32::Foundation::HWND(owner as _)),
            windows::core::PCWSTR(m.as_ptr()),
            windows::core::PCWSTR(t.as_ptr()),
            MB_OK | MB_ICONINFORMATION,
        );
    }
}

/// Mutes or unmutes a tab.
pub fn set_muted(webview: &WebView, muted: bool) {
    // SAFETY: plain COM call on our own webview.
    unsafe {
        if let Ok(core) = webview.webview().cast::<ICoreWebView2_8>() {
            let _ = core.SetIsMuted(muted);
        }
    }
}

/// Puts `text` on the clipboard.
pub fn copy_text(owner: isize, text: &str) -> bool {
    use windows::Win32::Foundation::{HANDLE, HWND};
    use windows::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
    const CF_UNICODETEXT: u32 = 13;
    let wide: Vec<u16> = text.encode_utf16().chain([0]).collect();
    // SAFETY: standard clipboard sequence; the global block is sized for
    // `wide` and handed to the clipboard, which then owns it.
    unsafe {
        if OpenClipboard(Some(HWND(owner as _))).is_err() {
            return false;
        }
        let ok = (|| {
            EmptyClipboard().ok()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2).ok()?;
            let dst = GlobalLock(mem) as *mut u16;
            if dst.is_null() {
                return None;
            }
            std::ptr::copy_nonoverlapping(wide.as_ptr(), dst, wide.len());
            let _ = GlobalUnlock(mem);
            SetClipboardData(CF_UNICODETEXT, Some(HANDLE(mem.0))).ok()
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

/// A Yes/No question; true for Yes.
pub fn confirm(owner: isize, title: &str, text: &str) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{IDYES, MB_ICONWARNING, MB_YESNO, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (t, m) = (wide(title), wide(text));
    // SAFETY: modal box; the buffers outlive the call.
    unsafe {
        MessageBoxW(
            Some(windows::Win32::Foundation::HWND(owner as _)),
            windows::core::PCWSTR(m.as_ptr()),
            windows::core::PCWSTR(t.as_ptr()),
            MB_YESNO | MB_ICONWARNING,
        ) == IDYES
    }
}

/// Is the WebView2 Runtime (the engine) installed?
pub fn engine_installed() -> bool {
    let mut version = PWSTR::null();
    // SAFETY: documented loader call; the returned string is freed by
    // take_pwstr.
    unsafe {
        let ok = GetAvailableCoreWebView2BrowserVersionString(
            windows::core::PCWSTR::null(),
            &mut version,
        )
        .is_ok();
        let version = webview2_com::take_pwstr(version);
        ok && !version.is_empty()
    }
}
