#![windows_subsystem = "windows"]
use std::{cell::{Cell, RefCell}, rc::Rc};
use euclid::{Point2D, Rect, Scale, Size2D};
use servo::*;
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{ElementState, MouseButton as Btn, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey as WNamed};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{ResizeDirection, Window, WindowId};

const BAR: f64 = 96.0;

struct Tab { view: WebView, ctx: Rc<OffscreenRenderingContext> }

struct State {
    window: Window,
    servo: Servo,
    screen: Rc<WindowRenderingContext>,
    chrome: RefCell<Option<Tab>>,
    tabs: RefCell<Vec<Tab>>,
    popups: RefCell<Vec<Tab>>,
    commands: RefCell<Vec<Url>>,
    active: Cell<usize>,
    dirty: Cell<bool>,
    in_page: Cell<bool>,
    mouse: Cell<(f64, f64)>,
    mods: Cell<ModifiersState>,
    home: Url,
}

impl WebViewDelegate for State {
    fn notify_new_frame_ready(&self, _: WebView) { self.window.request_redraw(); }
    fn notify_url_changed(&self, _: WebView, _: Url) { self.dirty.set(true); }
    fn notify_page_title_changed(&self, _: WebView, _: Option<String>) { self.dirty.set(true); }
    fn request_navigation(&self, webview: WebView, request: NavigationRequest) {
        if request.url.scheme() != "ember" { return request.allow(); }
        // Only the toolbar may send commands; web pages must not.
        if self.chrome.borrow().as_ref().is_some_and(|c| c.view.id() == webview.id()) {
            self.commands.borrow_mut().push(request.url.clone());
        }
        request.deny();
    }
    fn request_create_new(&self, parent: WebView, request: CreateNewWebViewRequest) {
        let ctx = Rc::new(self.screen.offscreen_context(self.page_size()));
        let view = request.builder(ctx.clone()).delegate(parent.delegate()).hidpi_scale_factor(self.scale()).build();
        self.popups.borrow_mut().push(Tab { view, ctx });
    }
}

impl State {
    fn scale(&self) -> Scale<f32, DeviceIndependentPixel, DevicePixel> { Scale::new(self.window.scale_factor() as f32) }
    fn bar(&self) -> u32 { (BAR * self.window.scale_factor()) as u32 }
    fn page_size(&self) -> PhysicalSize<u32> {
        let s = self.window.inner_size();
        PhysicalSize::new(s.width.max(1), s.height.saturating_sub(self.bar()).max(1))
    }
    fn view(self: &Rc<Self>, url: Url, size: PhysicalSize<u32>) -> Tab {
        let ctx = Rc::new(self.screen.offscreen_context(size));
        let view = WebViewBuilder::new(&self.servo, ctx.clone())
            .url(url).hidpi_scale_factor(self.scale()).delegate(self.clone()).build();
        Tab { view, ctx }
    }
    fn current(&self) -> Option<WebView> { self.tabs.borrow().get(self.active.get()).map(|t| t.view.clone()) }
    fn focused(&self) -> Option<WebView> {
        if self.in_page.get() { self.current() } else { self.chrome.borrow().as_ref().map(|c| c.view.clone()) }
    }
    fn focus(&self, page: bool) {
        if let Some(v) = self.focused() { v.set_focused(false); }
        self.in_page.set(page);
        if let Some(v) = self.focused() { v.set_focused(true); }
    }
    fn select(&self, i: usize) {
        self.active.set(i);
        for (n, t) in self.tabs.borrow().iter().enumerate() {
            if n == i { t.view.show(); t.view.resize(self.page_size()); } else { t.view.hide(); }
        }
        self.dirty.set(true);
        self.window.request_redraw();
    }
    fn add(&self, tab: Tab) {
        self.tabs.borrow_mut().push(tab);
        self.select(self.tabs.borrow().len() - 1);
    }
    fn run(self: &Rc<Self>, name: &str, value: &str, el: &ActiveEventLoop) {
        match name {
            "close" => el.exit(),
            "min" => self.window.set_minimized(true),
            "max" => self.window.set_maximized(!self.window.is_maximized()),
            "drag" => { let _ = self.window.drag_window(); }
            "new" => { let t = self.view(self.home.clone(), self.page_size()); self.add(t); }
            "tab" => self.select(value.parse().unwrap_or(0)),
            "closetab" => {
                let i: usize = value.parse().unwrap_or(self.active.get());
                let len = self.tabs.borrow().len();
                if len <= 1 { return el.exit(); }
                if i < len {
                    let old = self.tabs.borrow_mut().remove(i);
                    drop(old);
                    let a = self.active.get();
                    self.select(if a > i || a == len - 1 { a.saturating_sub(1) } else { a });
                }
            }
            "ready" => self.dirty.set(true),
            _ => {
                let Some(v) = self.current() else { return };
                match name {
                    "back" => { v.go_back(1); }
                    "forward" => { v.go_forward(1); }
                    "reload" => v.reload(),
                    "home" => v.load(self.home.clone()),
                    "go" => { v.load(address(value)); self.focus(true); }
                    _ => {}
                }
            }
        }
    }
    fn pump(self: &Rc<Self>, el: &ActiveEventLoop) {
        self.servo.spin_event_loop();
        let popups: Vec<_> = self.popups.borrow_mut().drain(..).collect();
        for t in popups { self.add(t); }
        let commands: Vec<_> = self.commands.borrow_mut().drain(..).collect();
        for c in commands {
            let value = c.query_pairs().find(|p| p.0 == "v").map(|p| p.1.into_owned()).unwrap_or_default();
            self.run(c.path(), &value, el);
        }
        if self.dirty.replace(false) {
            let titles: Vec<String> = self.tabs.borrow().iter()
                .map(|t| js(&t.view.page_title().unwrap_or_else(|| "تبويب جديد".into()))).collect();
            let url = self.current().and_then(|v| v.url())
                .filter(|u| u != &self.home).map(String::from).unwrap_or_default();
            if let Some(c) = self.chrome.borrow().as_ref() {
                c.view.evaluate_javascript(format!("render([{}],{},{})", titles.join(","), self.active.get(), js(&url)), |_| {});
            }
        }
    }
    fn draw(&self) {
        let size = self.window.inner_size();
        let (chrome, tabs) = (self.chrome.borrow(), self.tabs.borrow());
        let (Some(c), Some(t)) = (chrome.as_ref(), tabs.get(self.active.get())) else { return };
        for tab in [c, t] {
            let _ = tab.ctx.make_current();
            tab.view.paint();
            tab.ctx.present();
        }
        let _ = self.screen.make_current();
        self.screen.prepare_for_rendering();
        let gl = self.screen.glow_gl_api();
        let page_h = self.page_size().height as i32;
        // OpenGL origin is the bottom-left corner.
        for (tab, y, h) in [(c, page_h, self.bar() as i32), (t, 0, page_h)] {
            if let Some(blit) = tab.ctx.render_to_parent_callback() {
                blit(&gl, Rect::new(Point2D::new(0, y), Size2D::new(size.width as i32, h)));
            }
        }
        self.screen.present();
    }
    fn point(&self) -> WebViewPoint {
        let (x, y) = self.mouse.get();
        let top = if y >= self.bar() as f64 { self.bar() as f64 } else { 0.0 };
        DevicePoint::new(x as f32, (y - top) as f32).into()
    }
    fn under_mouse(&self) -> Option<WebView> {
        if self.mouse.get().1 >= self.bar() as f64 { self.current() }
        else { self.chrome.borrow().as_ref().map(|c| c.view.clone()) }
    }
    fn edge(&self) -> Option<ResizeDirection> {
        let (x, y) = self.mouse.get();
        let s = self.window.inner_size();
        let (l, r) = (x < 6.0, x > s.width as f64 - 6.0);
        let (t, b) = (y < 6.0, y > s.height as f64 - 6.0);
        use ResizeDirection::*;
        match (l, r, t, b) {
            (true, _, true, _) => Some(NorthWest), (_, true, true, _) => Some(NorthEast),
            (true, _, _, true) => Some(SouthWest), (_, true, _, true) => Some(SouthEast),
            (true, ..) => Some(West), (_, true, ..) => Some(East),
            (_, _, true, _) => Some(North), (_, _, _, true) => Some(South),
            _ => None,
        }
    }
}

fn js(s: &str) -> String {
    let body: String = s.chars().map(|c| format!("\\u{{{:x}}}", c as u32)).collect();
    format!("\"{body}\"")
}

fn address(input: &str) -> Url {
    let s = input.trim();
    if s.starts_with("http://") || s.starts_with("https://") {
        if let Ok(u) = Url::parse(s) { return u; }
    }
    if s.contains('.') && !s.contains(' ') {
        if let Ok(u) = Url::parse(&format!("https://{s}")) { return u; }
    }
    Url::parse_with_params("https://duckduckgo.com/", &[("q", s)]).unwrap()
}

fn page(name: &str, html: &str) -> Url {
    let dir = std::env::temp_dir().join("ember-browser");
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(dir.join(name), html).expect("write page");
    Url::from_file_path(dir.join(name)).expect("file url")
}

#[derive(Clone)]
struct Waker(EventLoopProxy<()>);
impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> { Box::new(self.clone()) }
    fn wake(&self) { let _ = self.0.send_event(()); }
}

struct App { waker: Waker, state: Option<Rc<State>> }

impl ApplicationHandler<()> for App {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.state.is_some() { return; }
        let window = el.create_window(Window::default_attributes().with_title("جمرة").with_decorations(false)
            .with_inner_size(winit::dpi::LogicalSize::new(1200.0, 800.0))).expect("window");
        let screen = Rc::new(WindowRenderingContext::new(el.display_handle().unwrap(),
            window.window_handle().unwrap(), window.inner_size()).expect("rendering context"));
        let _ = screen.make_current();
        let servo = ServoBuilder::default().event_loop_waker(Box::new(self.waker.clone())).build();
        let state = Rc::new(State {
            window, servo, screen,
            chrome: Default::default(), tabs: Default::default(), popups: Default::default(),
            commands: Default::default(), active: Cell::new(0), dirty: Cell::new(true),
            in_page: Cell::new(true), mouse: Default::default(), mods: Default::default(),
            home: page("home.html", include_str!("home.html")),
        });
        let size = PhysicalSize::new(state.window.inner_size().width, state.bar());
        let chrome = state.view(page("chrome.html", include_str!("chrome.html")), size);
        *state.chrome.borrow_mut() = Some(chrome);
        let first = state.view(state.home.clone(), state.page_size());
        state.add(first);
        self.state = Some(state);
    }
    fn user_event(&mut self, el: &ActiveEventLoop, _: ()) {
        if let Some(s) = &self.state { s.pump(el); }
    }
    fn window_event(&mut self, el: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(s) = self.state.clone() else { return };
        match event {
            WindowEvent::CloseRequested => return el.exit(),
            WindowEvent::RedrawRequested => s.draw(),
            WindowEvent::Resized(size) if size.width > 0 && size.height > 0 => {
                s.screen.resize(size);
                if let Some(c) = s.chrome.borrow().as_ref() { c.view.resize(PhysicalSize::new(size.width, s.bar())); }
                s.select(s.active.get());
            }
            WindowEvent::ModifiersChanged(m) => s.mods.set(m.state()),
            WindowEvent::CursorMoved { position, .. } => {
                s.mouse.set((position.x, position.y));
                if let Some(v) = s.under_mouse() { v.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(s.point()))); }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                if down && button == Btn::Left {
                    if let Some(edge) = s.edge() { let _ = s.window.drag_resize_window(edge); return; }
                }
                if down { s.focus(s.mouse.get().1 >= s.bar() as f64); }
                let button = match button {
                    Btn::Left => MouseButton::Primary, Btn::Right => MouseButton::Secondary,
                    Btn::Middle => MouseButton::Auxiliary, _ => return,
                };
                let action = if down { MouseButtonAction::Down } else { MouseButtonAction::Up };
                if let Some(v) = s.under_mouse() {
                    v.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, button, s.point())));
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y, mode) = match delta {
                    MouseScrollDelta::LineDelta(x, y) => ((x * 76.0) as f64, (y * 76.0) as f64, WheelMode::DeltaLine),
                    MouseScrollDelta::PixelDelta(p) => (p.x, p.y, WheelMode::DeltaPixel),
                };
                if let Some(v) = s.under_mouse() {
                    v.notify_input_event(InputEvent::Wheel(WheelEvent::new(WheelDelta { x, y, z: 0.0, mode }, s.point())));
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let down = event.state == ElementState::Pressed;
                let m = s.mods.get();
                if m.control_key() && !m.alt_key() {
                    use winit::keyboard::{KeyCode as C, PhysicalKey};
                    // Physical keys, so shortcuts also work with an Arabic layout.
                    if let PhysicalKey::Code(code) = event.physical_key {
                        let edit = match code {
                            C::KeyC => Some(ClipboardAction::Copy), C::KeyX => Some(ClipboardAction::Cut),
                            C::KeyV => Some(ClipboardAction::Paste), _ => None,
                        };
                        if down {
                            if let (Some(a), Some(v)) = (edit, s.focused()) { v.notify_input_event(InputEvent::EditingAction(a)); }
                            match code {
                                C::KeyT => s.run("new", "", el),
                                C::KeyW => s.run("closetab", "", el),
                                C::KeyR => s.run("reload", "", el),
                                C::KeyL => {
                                    s.focus(false);
                                    if let Some(v) = s.focused() { v.evaluate_javascript("url.focus();url.select()", |_| {}); }
                                }
                                _ => {}
                            }
                        }
                        if edit.is_some() || matches!(code, C::KeyT | C::KeyW | C::KeyR | C::KeyL) { return s.pump(el); }
                    }
                }
                let key = match &event.logical_key {
                    WKey::Character(c) => Key::Character(c.to_string()),
                    WKey::Named(n) => match n {
                        WNamed::Space => Key::Character(" ".into()),
                        WNamed::Enter => Key::Named(NamedKey::Enter), WNamed::Tab => Key::Named(NamedKey::Tab),
                        WNamed::Backspace => Key::Named(NamedKey::Backspace), WNamed::Delete => Key::Named(NamedKey::Delete),
                        WNamed::Escape => Key::Named(NamedKey::Escape),
                        WNamed::ArrowLeft => Key::Named(NamedKey::ArrowLeft), WNamed::ArrowRight => Key::Named(NamedKey::ArrowRight),
                        WNamed::ArrowUp => Key::Named(NamedKey::ArrowUp), WNamed::ArrowDown => Key::Named(NamedKey::ArrowDown),
                        WNamed::Home => Key::Named(NamedKey::Home), WNamed::End => Key::Named(NamedKey::End),
                        _ => return,
                    },
                    _ => return,
                };
                let mut mods = Modifiers::empty();
                mods.set(Modifiers::SHIFT, m.shift_key());
                mods.set(Modifiers::CONTROL, m.control_key());
                mods.set(Modifiers::ALT, m.alt_key());
                let state = if down { KeyState::Down } else { KeyState::Up };
                if let Some(v) = s.focused() {
                    v.notify_input_event(InputEvent::Keyboard(KeyboardEvent::new_without_event(
                        state, key, Code::Unidentified, Location::Standard, mods, event.repeat, false)));
                }
            }
            _ => {}
        }
        s.pump(el);
    }
}

fn main() {
    rustls::crypto::aws_lc_rs::default_provider().install_default().expect("crypto provider");
    let event_loop = EventLoop::<()>::with_user_event().build().expect("event loop");
    let mut app = App { waker: Waker(event_loop.create_proxy()), state: None };
    event_loop.run_app(&mut app).expect("run");
}
