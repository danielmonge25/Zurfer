// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phase 0 proof-of-concept: WebView2 through `wry`.
//!
//! Usage:
//!   zurfer-poc-wry --selftest [--no-private]   run the four requirement checks
//!   zurfer-poc-wry --url <URL> [--seconds N]   load a site (compat / RAM)
//!   zurfer-poc-wry [--seconds N]               blank page (startup / idle RAM)
//!
//! Prints `READY <ms>` after the first page load and `LOADED <url> blocked=<n>`
//! after every load. `--no-private` turns off InPrivate as a control run, to
//! prove the self-test detects data written to disk.

#[path = "../../common/selftest.rs"]
mod selftest;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant, SystemTime};

use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::run_return::EventLoopExtRunReturn;
use tao::window::WindowBuilder;
use wry::{PageLoadEvent, WebContext, WebViewBuilder};

enum UserEvent {
    PageLoaded(String),
}

fn main() {
    let t0 = Instant::now();
    let wall0 = SystemTime::now();
    let args: Vec<String> = std::env::args().collect();
    let flag = |f: &str| args.iter().any(|a| a == f);
    let value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let selftest = flag("--selftest");
    let private = !flag("--no-private");
    let deadline = value("--seconds")
        .and_then(|s| s.parse().ok())
        .map(|s: u64| t0 + Duration::from_secs(s));

    let (url, results) = if selftest {
        let (u, r) = selftest::start_server();
        (u, Some(r))
    } else {
        (value("--url").unwrap_or_else(|| "about:blank".into()), None)
    };
    let profile = selftest::fresh_profile_dir("wry");

    let mut event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    let window = WindowBuilder::new()
        .with_title("Zurfer PoC (WebView2)")
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .build(&event_loop)
        .expect("window");

    let css_js = format!(
        "document.addEventListener('DOMContentLoaded',()=>{{const s=document.createElement('style');\
         s.textContent={:?};document.documentElement.appendChild(s);}});",
        selftest::COSMETIC_CSS
    );
    let mut ctx = WebContext::new(Some(profile.clone()));
    let webview = WebViewBuilder::new_with_web_context(&mut ctx)
        .with_url(&url)
        .with_incognito(private)
        .with_initialization_script(css_js)
        .with_on_page_load_handler(move |e, u| {
            if let PageLoadEvent::Finished = e {
                let _ = proxy.send_event(UserEvent::PageLoaded(u));
            }
        })
        .build(&window)
        .expect("webview");

    let blocked = Arc::new(AtomicUsize::new(0));
    #[cfg(windows)]
    win::install_blocker(&webview, blocked.clone()).expect("install request blocker");

    let mut webview = Some(webview);
    let mut ready = false;
    event_loop.run_return(|event, _, cf| {
        *cf = if selftest {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(100))
        } else {
            deadline.map_or(ControlFlow::Wait, ControlFlow::WaitUntil)
        };
        match event {
            Event::UserEvent(UserEvent::PageLoaded(u)) => {
                if !ready {
                    ready = true;
                    println!("READY {}", t0.elapsed().as_millis());
                }
                println!("LOADED {u} blocked={}", blocked.load(Ordering::Relaxed));
            }
            Event::NewEvents(StartCause::ResumeTimeReached { .. })
                if deadline.is_some_and(|d| Instant::now() >= d) =>
            {
                *cf = ControlFlow::Exit
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *cf = ControlFlow::Exit,
            _ => {}
        }
        if let Some(r) = &results
            && r.lock().unwrap().report.is_some()
        {
            *cf = ControlFlow::Exit;
        }
        if *cf == ControlFlow::Exit {
            webview.take();
        }
    });
    drop(window);
    drop(ctx);

    match results {
        Some(r) => selftest::finish(
            "wry-webview2",
            &profile,
            wall0,
            &r.lock().unwrap(),
            blocked.load(Ordering::Relaxed),
        ),
        None => {
            if let Some(dir) = selftest::wait_until_released(&profile, Duration::from_secs(20)) {
                let _ = std::fs::remove_dir_all(dir);
            }
        }
    }
}

/// WebView2-specific glue: network request interception.
#[cfg(windows)]
mod win {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use webview2_com::WebResourceRequestedEventHandler;
    use windows::core::{Interface, PWSTR, w};
    use wry::{WebView, WebViewExtWindows};

    /// Blocks matching requests from every source (main frame, iframes,
    /// workers) by answering them with an empty 403 before they leave.
    pub fn install_blocker(
        webview: &WebView,
        blocked: Arc<AtomicUsize>,
    ) -> windows::core::Result<()> {
        let core = webview.webview();
        let env = webview.environment();
        // SAFETY: plain COM calls on interfaces owned by `webview`, made on
        // the UI thread that created them.
        unsafe {
            let core22: ICoreWebView2_22 = core.cast()?;
            core22.AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
            )?;
            let handler = WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let mut uri = PWSTR::null();
                args.Request()?.Uri(&mut uri)?;
                let uri = webview2_com::take_pwstr(uri);
                if crate::selftest::should_block(&uri) {
                    blocked.fetch_add(1, Ordering::Relaxed);
                    let resp = env.CreateWebResourceResponse(None, 403, w!("Blocked"), w!(""))?;
                    args.SetResponse(&resp)?;
                }
                Ok(())
            }));
            let mut token = Default::default();
            core.add_WebResourceRequested(&handler, &mut token)?;
        }
        Ok(())
    }
}
