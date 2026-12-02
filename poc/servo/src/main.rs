// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.

//! Phase 0 proof-of-concept: Servo embedded (based on Servo's
//! `winit_minimal` example). Same CLI and output as the WebView2 PoC:
//!
//!   zurfer-poc-servo --selftest
//!   zurfer-poc-servo --url <URL> [--seconds N]
//!   zurfer-poc-servo [--seconds N]
//!   add --multiprocess to run content in separate processes.

#[path = "../../common/selftest.rs"]
mod selftest;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use euclid::Scale;
use servo::user_contents::UserStyleSheet;
use servo::{
    EventLoopWaker, LoadStatus, Opts, RenderingContext, Servo, ServoBuilder, UserContentManager,
    WebResourceLoad, WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate,
    WindowRenderingContext,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::event::{StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

// Ask the GPU drivers for the discrete GPU on hybrid laptops.
surfman::declare_surfman!();

struct Config {
    t0: Instant,
    url: Url,
    deadline: Option<Instant>,
    results: Option<Arc<Mutex<selftest::Results>>>,
    multiprocess: bool,
}

struct State {
    window: Window,
    servo: Servo,
    rendering_context: Rc<WindowRenderingContext>,
    webview: RefCell<Option<WebView>>,
    ready: Cell<bool>,
    blocked: Cell<usize>,
    t0: Instant,
}

impl WebViewDelegate for State {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.window.request_redraw();
    }

    fn notify_load_status_changed(&self, webview: WebView, status: LoadStatus) {
        if status == LoadStatus::Complete {
            if !self.ready.replace(true) {
                println!("READY {}", self.t0.elapsed().as_millis());
            }
            let url = webview.url().map(|u| u.to_string()).unwrap_or_default();
            println!("LOADED {url} blocked={}", self.blocked.get());
        }
    }

    /// Network interception: answer blocked requests with an empty 403.
    fn load_web_resource(&self, _: WebView, load: WebResourceLoad) {
        let url = load.request().url.clone();
        if selftest::should_block(url.as_str()) {
            self.blocked.set(self.blocked.get() + 1);
            let response =
                WebResourceResponse::new(url.into_url()).status_code(http::StatusCode::FORBIDDEN);
            load.intercept(response).finish();
        }
    }
}

enum App {
    Initial(Config, Waker),
    Running(Config, Rc<State>),
    Done,
}

impl ApplicationHandler<WakerEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let App::Initial(cfg, waker) = std::mem::replace(self, App::Done) else {
            return;
        };
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("Zurfer PoC (Servo)")
                    .with_inner_size(winit::dpi::LogicalSize::new(1280.0, 800.0)),
            )
            .expect("window");
        let rendering_context = Rc::new(
            WindowRenderingContext::new(
                event_loop.display_handle().unwrap(),
                window.window_handle().unwrap(),
                window.inner_size(),
            )
            .expect("rendering context"),
        );
        let _ = rendering_context.make_current();

        // `config_dir: None` (the default) means Servo persists nothing.
        let opts = Opts {
            multiprocess: cfg.multiprocess,
            ..Default::default()
        };
        let servo = ServoBuilder::default()
            .opts(opts)
            .event_loop_waker(Box::new(waker))
            .build();

        let ucm = Rc::new(UserContentManager::new(&servo));
        ucm.add_stylesheet(Rc::new(UserStyleSheet::new(
            selftest::COSMETIC_CSS.into(),
            Url::parse("zurfer://cosmetic.css").unwrap(),
        )));

        let state = Rc::new(State {
            window,
            servo,
            rendering_context,
            webview: RefCell::new(None),
            ready: Cell::new(false),
            blocked: Cell::new(0),
            t0: cfg.t0,
        });
        let webview = WebViewBuilder::new(&state.servo, state.rendering_context.clone())
            .url(cfg.url.clone())
            .hidpi_scale_factor(Scale::new(state.window.scale_factor() as f32))
            .user_content_manager(ucm)
            .delegate(state.clone())
            .build();
        *state.webview.borrow_mut() = Some(webview);
        *self = App::Running(cfg, state);
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        let App::Running(cfg, state) = self else {
            return;
        };
        state.servo.spin_event_loop();
        let report_in = cfg
            .results
            .as_ref()
            .is_some_and(|r| r.lock().unwrap().report.is_some());
        let timed_out = matches!(cause, StartCause::ResumeTimeReached { .. })
            && cfg.deadline.is_some_and(|d| Instant::now() >= d);
        if report_in || timed_out {
            event_loop.exit();
        } else if cfg.results.is_some() {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(100),
            ));
        } else if let Some(d) = cfg.deadline {
            event_loop.set_control_flow(ControlFlow::WaitUntil(d));
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: WakerEvent) {
        if let App::Running(_, state) = self {
            state.servo.spin_event_loop();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let App::Running(_, state) = self else { return };
        state.servo.spin_event_loop();
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => {
                if let Some(w) = state.webview.borrow().as_ref() {
                    w.paint();
                    state.rendering_context.present();
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(w) = state.webview.borrow().as_ref() {
                    w.resize(size);
                }
            }
            _ => {}
        }
    }
}

#[derive(Clone)]
struct Waker(EventLoopProxy<WakerEvent>);
#[derive(Debug)]
struct WakerEvent;

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        let _ = self.0.send_event(WakerEvent);
    }
}

fn main() {
    let t0 = Instant::now();
    let wall0 = SystemTime::now();
    let args: Vec<String> = std::env::args().collect();
    let value = |f: &str| {
        args.iter()
            .position(|a| a == f)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("crypto provider");
    // Multiprocess mode re-launches this exe as a content process.
    if let Some(token) = value("--content-process") {
        servo::run_content_process(token);
        return;
    }
    let flag = |f: &str| args.iter().any(|a| a == f);

    let (url, results) = if flag("--selftest") {
        let (u, r) = selftest::start_server();
        (u, Some(r))
    } else {
        (value("--url").unwrap_or_else(|| "about:blank".into()), None)
    };
    let profile = selftest::fresh_profile_dir("servo");
    let cfg = Config {
        t0,
        url: Url::parse(&url).expect("valid URL"),
        deadline: value("--seconds")
            .and_then(|s| s.parse().ok())
            .map(|s: u64| t0 + Duration::from_secs(s)),
        results: results.clone(),
        multiprocess: flag("--multiprocess"),
    };

    let event_loop = EventLoop::with_user_event().build().expect("event loop");
    let mut app = App::Initial(cfg, Waker(event_loop.create_proxy()));
    event_loop.run_app(&mut app).expect("run");

    let blocked = match &app {
        App::Running(_, s) => s.blocked.get(),
        _ => 0,
    };
    if let App::Running(_, state) = &app {
        state.webview.borrow_mut().take();
    }
    drop(app); // dropping Servo shuts the engine down

    match results {
        Some(r) => selftest::finish("servo", &profile, wall0, &r.lock().unwrap(), blocked),
        None => {
            let _ = std::fs::remove_dir_all(&profile);
        }
    }
}
