use crate::strip::Strip;
use config::Config;
use config::{MenuIcon, Surface};
use eframe::egui::{self, ViewportCommand};
use engine::{Command, Engine};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState, hotkey::HotKey};
use model::Section;
use panel::{Action, NetworkView, Panel, Tab, View};
use std::{
    path::PathBuf,
    str::FromStr,
    sync::{Arc, Mutex, atomic::Ordering, mpsc},
    time::{Duration, Instant},
};
use tray_icon::{
    Icon, MouseButton, MouseButtonState, Rect, TrayIcon, TrayIconBuilder, TrayIconEvent,
    menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_OBJECT_0},
    System::{
        StationsAndDesktops::{
            CloseDesktop, DESKTOP_SWITCHDESKTOP, OpenInputDesktop, SwitchDesktop,
        },
        Threading::{
            CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
            WaitForSingleObject,
        },
    },
    UI::{
        HiDpi::{GetDpiForSystem, GetSystemMetricsForDpi},
        WindowsAndMessaging::{SM_CXSMICON, SPI_GETSCREENSAVERRUNNING, SystemParametersInfoW},
    },
};

enum UiEvent {
    Tray(TrayIconEvent),
    Menu(MenuEvent),
    Hotkey(GlobalHotKeyEvent),
    StripClick,
    /// Another launch found this one running and asked it to show the Panel.
    Relaunched,
    /// An installer's Restart Manager, or sign-out, asked the app to close.
    EndSession,
    /// The command line asked the tray to quit (ADR 0024).
    Quit,
    /// The command line's `set`: apply these settings, then say whether they were saved.
    Apply(Box<Config>, mpsc::Sender<Result<(), String>>),
}

const SHOW_EVENT: &str = "Local\\blinkengraphs-show\0";

pub fn run() {
    let name: Vec<u16> = "Local\\blinkengraphs-single-instance\0"
        .encode_utf16()
        .collect();
    unsafe {
        CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let show: Vec<u16> = SHOW_EVENT.encode_utf16().collect();
            let e = OpenEventW(EVENT_MODIFY_STATE, 0, show.as_ptr());
            if !e.is_null() {
                SetEvent(e);
                CloseHandle(e);
            }
            return;
        }
    }
    install_crash_log();
    let path = config::dir().join("config.toml");
    // A config from before Probes were URLs is set aside as config.pre-10.toml; nothing says so.
    let (config, _, error) = Config::load(&path);
    config::remove_old_history();
    let viewport = egui::ViewportBuilder::default()
        .with_title("blinkengraphs")
        .with_inner_size([config::PANEL_WIDTH, config::PANEL_HEIGHT])
        // Height only: the edge handles in `draw` start the resize, and the cards are laid out
        // for one width.
        .with_resizable(true)
        .with_min_inner_size([config::PANEL_WIDTH, config::PANEL_MIN_HEIGHT])
        .with_max_inner_size([config::PANEL_WIDTH, 100_000.0])
        .with_decorations(false)
        .with_taskbar(false)
        .with_always_on_top()
        .with_visible(false)
        .with_position([-32000.0, -32000.0]);
    let options = eframe::NativeOptions {
        viewport: viewport.clone(),
        ..Default::default()
    };
    if !opengl2() {
        // A VM or VDI host without a GPU driver offers only Windows' OpenGL 1.1; egui_glow needs 2.0.
        if let Err(e) = crate::soft::run(viewport, move |ctx| App::new(ctx, config, error, path)) {
            crash_log(&format!("software window failed: {e}"));
        }
        return;
    }
    if let Err(e) = eframe::run_native(
        "blinkengraphs",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, config, error, path)))),
    ) {
        crash_log(&format!("window failed to start: {e}"));
    }
}

/// Whether the default OpenGL driver is 2.0 or later, from a throwaway legacy WGL context.
/// winit allows one event loop per process, so this has to be known before eframe starts.
fn opengl2() -> bool {
    use windows_sys::Win32::{
        Graphics::{Gdi::*, OpenGL::*},
        System::LibraryLoader::GetModuleHandleW,
        UI::WindowsAndMessaging::*,
    };
    unsafe {
        let hwnd = CreateWindowExW(
            0,
            windows_sys::core::w!("STATIC"),
            std::ptr::null(),
            WS_POPUP,
            0,
            0,
            1,
            1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            GetModuleHandleW(std::ptr::null()),
            std::ptr::null(),
        );
        let dc = GetDC(hwnd);
        let pfd = PIXELFORMATDESCRIPTOR {
            nSize: size_of::<PIXELFORMATDESCRIPTOR>() as u16,
            nVersion: 1,
            dwFlags: PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER,
            iPixelType: PFD_TYPE_RGBA,
            cColorBits: 32,
            iLayerType: PFD_MAIN_PLANE as u8,
            ..std::mem::zeroed()
        };
        let mut major = 0;
        if SetPixelFormat(dc, ChoosePixelFormat(dc, &pfd), &pfd) != 0 {
            let rc = wglCreateContext(dc);
            if !rc.is_null() && wglMakeCurrent(dc, rc) != 0 {
                let v = glGetString(GL_VERSION);
                if !v.is_null() {
                    major = std::ffi::CStr::from_ptr(v.cast())
                        .to_bytes()
                        .iter()
                        .take_while(|b| b.is_ascii_digit())
                        .fold(0u32, |n, b| n * 10 + u32::from(b - b'0'));
                }
                wglMakeCurrent(std::ptr::null_mut(), std::ptr::null_mut());
            }
            if !rc.is_null() {
                wglDeleteContext(rc);
            }
        }
        ReleaseDC(hwnd, dc);
        DestroyWindow(hwnd);
        major >= 2
    }
}

pub(crate) struct App {
    engine: Engine,
    config: Config,
    path: PathBuf,
    error: Option<String>,
    panel: Panel,
    /// The Network View, in its own window while `network_open` (ADR 0047).
    network: NetworkView,
    network_open: bool,
    icons: Vec<(Section, TrayIcon)>,
    menu: Vec<(MenuId, MenuAction)>,
    events: mpsc::Receiver<UiEvent>,
    hotkeys: Option<GlobalHotKeyManager>,
    hotkey: Option<HotKey>,
    drawn_samples: u64,
    /// The Theme hovered in Settings, drawn on the taskbar until the pointer leaves it.
    previewing: Option<palette::Preset>,
    visible: bool,
    shown_at: Instant,
    px: u32,
    strip: Strip,
    strip_attached: bool,
    font: Option<render::FontRef<'static>>,
    styled: bool,
    elevated: bool,
    db: PathBuf,
    export: Arc<Mutex<Option<String>>>,
    /// The Config the command line's `status` reads.
    served: Arc<Mutex<Config>>,
    /// Where the Panel last opened, to reopen it there at a new height.
    anchor: Option<Rect>,
    /// The height the Panel was last given, in points; a different one is the user's drag.
    height: f32,
    /// The user is dragging an edge, or has since the Panel opened: the Panel no longer fits
    /// its height to the tab, and the height it is left at is kept.
    resized: bool,
    updates: Arc<Mutex<Updates>>,
}

/// The newest release offered, and what installing it is doing (ADR 0028).
#[derive(Default)]
struct Updates {
    checked: update::Checked,
    step: update::Step,
    /// Set by Cancel; the download stops at its next read.
    cancel: Arc<std::sync::atomic::AtomicBool>,
}

#[derive(Clone, Copy)]
enum MenuAction {
    Open,
    Network,
    Settings,
    Quit,
}

impl App {
    fn new(ctx: &egui::Context, config: Config, error: Option<String>, path: PathBuf) -> Self {
        let ctx = ctx.clone();
        panel::theme::install(&ctx);

        let (tx, events) = mpsc::channel();
        let forward = |tx: mpsc::Sender<UiEvent>, ctx: egui::Context| {
            move |e: UiEvent| {
                let _ = tx.send(e);
                ctx.request_repaint();
            }
        };
        let f = forward(tx.clone(), ctx.clone());
        TrayIconEvent::set_event_handler(Some(move |e| f(UiEvent::Tray(e))));
        let f = forward(tx.clone(), ctx.clone());
        MenuEvent::set_event_handler(Some(move |e| f(UiEvent::Menu(e))));
        let strip_click = forward(tx.clone(), ctx.clone());
        let strip = Strip::new(move || strip_click(UiEvent::StripClick));
        let relaunch = forward(tx.clone(), ctx.clone());
        watch_relaunch(move || relaunch(UiEvent::Relaunched));
        let end = forward(tx.clone(), ctx.clone());
        watch_session_end(move || end(UiEvent::EndSession));
        let quit = forward(tx.clone(), ctx.clone());
        let f = forward(tx.clone(), ctx.clone());
        GlobalHotKeyEvent::set_event_handler(Some(move |e| f(UiEvent::Hotkey(e))));

        let db = config::history_db();
        let wake_ctx = ctx.clone();
        watch_display();
        // The Run value passes it (installer, ADR 0041); a launch by hand measures at once.
        let at_sign_in = std::env::args().any(|a| a == "--at-sign-in");
        let engine = Engine::start(
            config.clone(),
            Some(db.clone()),
            at_sign_in,
            move || wake_ctx.request_repaint(),
            Box::new(idle),
        );
        watch_power(engine.commands());
        let served = Arc::new(Mutex::new(config.clone()));
        let apply = forward(tx.clone(), ctx.clone());
        serve_cli(
            engine.shared.clone(),
            served.clone(),
            move || quit(UiEvent::Quit),
            move |c: Config| {
                let (reply, answer) = mpsc::channel();
                apply(UiEvent::Apply(Box::new(c), reply));
                answer
                    .recv_timeout(Duration::from_secs(10))
                    .unwrap_or_else(|_| Err("the tray didn't apply it in time".into()))
            },
        );

        let px = unsafe { GetSystemMetricsForDpi(SM_CXSMICON, GetDpiForSystem()) }.max(16) as u32;
        let mut menu = Vec::new();
        let icons = Section::ALL
            .iter()
            .map(|&section| {
                let m = Menu::new();
                for (label, action) in [
                    ("Open", MenuAction::Open),
                    ("Network", MenuAction::Network),
                    ("Settings", MenuAction::Settings),
                ] {
                    let item = MenuItem::new(label, true, None);
                    menu.push((item.id().clone(), action));
                    m.append(&item).unwrap();
                }
                m.append(&PredefinedMenuItem::separator()).unwrap();
                let quit = MenuItem::new("Quit blinkengraphs", true, None);
                menu.push((quit.id().clone(), MenuAction::Quit));
                m.append(&quit).unwrap();
                let icon = TrayIconBuilder::new()
                    .with_id(format!("blinkengraphs-{section:?}"))
                    .with_tooltip(section.label())
                    .with_menu(Box::new(m))
                    .with_menu_on_left_click(false)
                    .build()
                    .expect("tray icon");
                (section, icon)
            })
            .collect();

        let mut app = Self {
            engine,
            config,
            path,
            error,
            panel: Panel::default(),
            network: NetworkView::default(),
            network_open: false,
            icons,
            menu,
            events,
            hotkeys: GlobalHotKeyManager::new().ok(),
            hotkey: None,
            drawn_samples: u64::MAX,
            previewing: None,
            visible: false,
            shown_at: Instant::now(),
            px,
            strip,
            strip_attached: false,
            font: system_font(),
            styled: false,
            elevated: elevated(),
            db,
            export: Arc::default(),
            updates: check_for_updates(served.clone()),
            served,
            anchor: None,
            height: config::PANEL_HEIGHT,
            resized: false,
        };
        app.apply_visibility();
        app.register_hotkey();
        app
    }

    /// With the Strip attached only the Latency icon's slot stays, as the Menu Icon.
    fn shown(&self, s: Section) -> bool {
        if self.strip_attached {
            s == Section::Latency
        } else {
            !self.config.meter(s).is_empty()
        }
    }

    fn apply_visibility(&self) {
        for (s, icon) in &self.icons {
            let _ = icon.set_visible(self.shown(*s));
        }
    }

    /// Asks where to save with Windows' Save dialog, then writes off the UI thread with its own
    /// read-only connection; the result lands in the Panel's notice.
    fn export_history(&self, ctx: egui::Context) {
        let (db, status) = (self.db.clone(), self.export.clone());
        let aliases = link_aliases(&self.engine.shared.lock().unwrap().links);
        std::thread::spawn(move || {
            let Some(out) = save_dialog(&format!(
                "blinkengraphs-history-{}.csv",
                history::utc_string(model::now())
                    .replace([':', '-'], "")
                    .trim_end_matches("00Z")
                    .to_owned()
                    + "Z"
            )) else {
                return;
            };
            *status.lock().unwrap() = Some("Exporting…".into());
            ctx.request_repaint();
            let format = if out.extension().is_some_and(|e| e == "jsonl") {
                history::Format::Jsonl
            } else {
                history::Format::Csv
            };
            let written = std::fs::File::create(&out).and_then(|mut f| {
                let names = history::ExportNames {
                    steps: config::Config::archive_steps(),
                    interface: &|luid| aliases.get(&luid).cloned(),
                };
                history::export(&db, &history::Filter::default(), format, &names, &mut f)
            });
            let msg = match written {
                Ok(rows) => {
                    let _ = std::process::Command::new("explorer")
                        .arg(format!("/select,{}", out.display()))
                        .spawn();
                    format!("Saved {rows} rows to {}", out.display())
                }
                Err(e) => format!("Export failed: {e}"),
            };
            *status.lock().unwrap() = Some(msg);
            ctx.request_repaint();
        });
    }

    fn register_hotkey(&mut self) {
        let Some(m) = &self.hotkeys else { return };
        if let Some(old) = self.hotkey.take() {
            let _ = m.unregister(old);
        }
        match HotKey::from_str(&self.config.hotkey) {
            Ok(k) => match m.register(k) {
                Ok(()) => self.hotkey = Some(k),
                Err(e) => self.error = Some(format!("hotkey {}: {e}", self.config.hotkey)),
            },
            Err(e) => self.error = Some(format!("hotkey {}: {e}", self.config.hotkey)),
        }
    }

    fn redraw_icons(&mut self) {
        let s = self.engine.shared.lock().unwrap();
        if s.sample_count == self.drawn_samples {
            return;
        }
        self.drawn_samples = s.sample_count;
        // A copy, as apply_visibility below needs all of self; a hovered Theme replaces both.
        let mut config = self.config.clone();
        if let Some(p) = self.previewing {
            config.appearance.theme = config::Themes::both(p);
        }
        let taskbar = taskbar_theme();
        let now = model::now();
        let attached = config.surface == Surface::TaskbarStrip
            && self.strip.geometry().is_some_and(|(scale, h)| {
                let img = meters::strip(
                    &s.history,
                    &config,
                    h,
                    scale,
                    self.font.as_ref(),
                    taskbar,
                    now,
                );
                self.strip.show(&img)
            });
        if !attached {
            self.strip.destroy();
        }
        if attached != self.strip_attached {
            self.strip_attached = attached;
            self.apply_visibility();
        }
        for (section, icon) in &self.icons {
            if !self.shown(*section) {
                continue;
            }
            let img = if attached {
                meters::menu_icon(&s.history, &config, &s.findings, self.px, taskbar, now)
            } else {
                meters::draw(
                    *section,
                    &s.history,
                    &config,
                    &config.meter(*section),
                    self.px,
                    taskbar,
                    now,
                )
            };
            if let Ok(i) = Icon::from_rgba(render::to_rgba(&img), self.px, self.px) {
                let _ = icon.set_icon(Some(i));
            }
            let tip = match config.menu_icon {
                MenuIcon::Meter(m) if attached => m,
                _ => *section,
            };
            let _ = icon.set_tooltip(Some(meters::tooltip(
                tip,
                &s.history,
                &config,
                &s.findings,
                now,
            )));
        }
    }

    /// Opens the Panel on `tab`, or, with none, on the tab it was closed on.
    fn show(&mut self, ctx: &egui::Context, anchor: Option<Rect>, tab: Option<Tab>) {
        if let Some(t) = tab {
            self.panel.tab = t;
        }
        self.anchor = anchor;
        self.resized = false;
        self.place(ctx, self.fitted(ctx));
        ctx.send_viewport_cmd(ViewportCommand::Visible(true));
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        self.visible = true;
        self.shown_at = Instant::now();
        self.engine.send(Command::PanelOpen(true));
    }

    /// The work area's height in points, less the 12-point gaps either side of the Panel.
    fn room(&self, ctx: &egui::Context) -> f32 {
        let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
        let monitor = ctx
            .input(|i| i.viewport().monitor_size)
            .unwrap_or(egui::vec2(1920.0, 1080.0));
        let at = self
            .anchor
            .map(|r| (r.position.x as i32, r.position.y as i32));
        work_height(at).map_or(monitor.y - 88.0, |h| h / scale - 24.0)
    }

    /// The Panel's height: the dragged or default one, but no taller than the open tab needs.
    fn fitted(&self, ctx: &egui::Context) -> f32 {
        let h = self.config.panel_height(self.room(ctx));
        self.panel.fit_height().map_or(h, |fit| h.min(fit))
    }

    /// Sizes the Panel to `height` and places it by its anchor, keeping the edge nearest the
    /// taskbar where it is, so a change of height grows or shrinks it away from the taskbar.
    fn place(&mut self, ctx: &egui::Context, height: f32) {
        let scale = unsafe { GetDpiForSystem() } as f32 / 96.0;
        let monitor = ctx
            .input(|i| i.viewport().monitor_size)
            .unwrap_or(egui::vec2(1920.0, 1080.0));
        let anchor = self.anchor;
        let panel = egui::vec2(config::PANEL_WIDTH, height);
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(panel));
        self.height = panel.y;
        let (x, y) = match anchor {
            Some(r) => {
                let cx = (r.position.x as f32 + r.size.width as f32 / 2.0) / scale;
                let top = r.position.y as f32 / scale;
                (
                    cx - panel.x / 2.0,
                    if top > monitor.y / 2.0 {
                        top - panel.y - 12.0
                    } else {
                        top + r.size.height as f32 / scale + 12.0
                    },
                )
            }
            None => (monitor.x - panel.x - 16.0, monitor.y - panel.y - 64.0),
        };
        let pos = egui::pos2(
            x.clamp(8.0, (monitor.x - panel.x - 8.0).max(8.0)),
            y.max(8.0),
        );
        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
    }

    fn hide(&mut self, ctx: &egui::Context) {
        self.keep_dragged_height(ctx);
        ctx.send_viewport_cmd(ViewportCommand::Visible(false));
        self.visible = false;
        self.engine.send(Command::PanelOpen(false));
    }

    fn toggle(&mut self, ctx: &egui::Context, anchor: Option<Rect>) {
        match panel::click(self.visible, self.panel.tab) {
            panel::Click::Reopen => self.show(ctx, anchor, None),
            panel::Click::GoToOverview => self.panel.tab = Tab::Overview,
            panel::Click::Close => self.hide(ctx),
        }
    }

    fn quit(&self) -> ! {
        let _ = self.config.save(&self.path);
        self.engine.shutdown(Duration::from_secs(3));
        std::process::exit(0)
    }
}

impl eframe::App for App {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.tick(ctx)
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.draw(ui)
    }
}

impl App {
    pub(crate) fn tick(&mut self, ctx: &egui::Context) {
        if !self.styled {
            self.styled = style_window();
            // eframe shows the root viewport after its first frame even when built invisible.
            if self.styled && !self.visible {
                ctx.send_viewport_cmd(ViewportCommand::Visible(false));
            }
        }
        while let Ok(e) = self.events.try_recv() {
            match e {
                UiEvent::Tray(TrayIconEvent::Click {
                    rect,
                    button: MouseButton::Left,
                    button_state: MouseButtonState::Up,
                    ..
                }) => self.toggle(ctx, Some(rect)),
                UiEvent::Tray(_) => {}
                UiEvent::Menu(m) => match self
                    .menu
                    .iter()
                    .find(|(id, _)| *id == m.id)
                    .map(|(_, a)| *a)
                {
                    Some(MenuAction::Open) => self.show(ctx, None, Some(Tab::Overview)),
                    Some(MenuAction::Network) => self.open_network(ctx),
                    Some(MenuAction::Settings) => self.show(ctx, None, Some(Tab::Settings)),
                    Some(MenuAction::Quit) => self.quit(),
                    None => {}
                },
                UiEvent::Hotkey(h)
                    if h.state == HotKeyState::Pressed
                        && Some(h.id) == self.hotkey.map(|k| k.id()) =>
                {
                    self.toggle(ctx, None)
                }
                UiEvent::Hotkey(_) => {}
                UiEvent::StripClick => self.toggle(ctx, None),
                UiEvent::Relaunched => self.show(ctx, None, None),
                UiEvent::EndSession | UiEvent::Quit => {
                    self.keep_dragged_height(ctx);
                    self.quit()
                }
                UiEvent::Apply(c, reply) => {
                    let dragged = self.config.panel_height;
                    self.config = *c;
                    let _ = reply.send(self.config_changed(ctx, dragged));
                }
            }
        }
        self.redraw_icons();
        self.network_window(ctx);
        if self.visible {
            let focused = ctx.input(|i| i.viewport().focused);
            if focused == Some(false)
                && !self.panel.pinned
                && self.shown_at.elapsed() > Duration::from_millis(400)
            {
                self.hide(ctx);
            } else {
                ctx.request_repaint_after(Duration::from_secs(1));
            }
        }
    }

    pub(crate) fn draw(&mut self, ui: &mut egui::Ui) {
        if !self.visible {
            return;
        }
        let shared = self.engine.shared.clone();
        let notice = self.export.lock().unwrap().clone();
        let (offer, update_step) = {
            let u = self.updates.lock().unwrap();
            (
                u.checked.newer_than(model::VERSION).cloned(),
                u.step.clone(),
            )
        };
        let s = shared.lock().unwrap();
        let view = View {
            history: &s.history,
            findings: &s.findings,
            walk: &s.walk,
            diagnostics_off: s.diagnostics_off,
            processes: &s.processes,
            episodes: &s.episodes,
            adapters: &s.adapters,
            links: &s.links,
            public: s.public.as_ref(),
            now: model::now(),
            elevated: self.elevated,
            config_error: self.error.as_deref(),
            notice: notice.as_deref(),
            update: offer
                .as_ref()
                // A Check now finds a release with the daily check off, too.
                .filter(|_| !update::managed()),
            updates_managed: update::managed(),
            update_step: &update_step,
        };
        let dragged = self.config.panel_height;
        let actions = self.panel.show(ui, &view, &mut self.config);
        drop(s);
        if self.panel.previewing != self.previewing {
            self.previewing = self.panel.previewing;
            self.drawn_samples = u64::MAX;
        }
        if resize_handles(ui) {
            self.resized = true;
        }
        if !self.resized {
            // Follows the tab's content: a tab switch, a Finding or an open rule walk.
            let h = self.fitted(ui.ctx());
            if (h - self.height).abs() >= 1.0 {
                self.place(ui.ctx(), h);
            }
        }
        for a in actions {
            match a {
                Action::ConfigChanged => {
                    let _ = self.config_changed(ui.ctx(), dragged);
                }
                Action::ExportHistory => self.export_history(ui.ctx().clone()),
                Action::CheckUpdate => check_update(
                    self.config.updates.prereleases,
                    self.updates.clone(),
                    ui.ctx().clone(),
                ),
                Action::InstallUpdate => install_update(
                    self.config.updates.prereleases,
                    self.updates.clone(),
                    ui.ctx().clone(),
                ),
                Action::CancelUpdate => {
                    let u = self.updates.lock().unwrap();
                    u.cancel.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                Action::ReleaseNotes => {
                    if let Some(o) = offer
                        .as_ref()
                        .filter(|o| o.page.starts_with("https://github.com/"))
                    {
                        let _ = std::process::Command::new("explorer").arg(&o.page).spawn();
                    }
                }
                Action::RefreshPublic => self.engine.send(Command::RefreshPublic),
                Action::SignIn => sign_in(&self.config),
                Action::OpenNetwork => {
                    self.hide(ui.ctx());
                    self.open_network(ui.ctx());
                }
                Action::StartupApps => {
                    let _ = std::process::Command::new("explorer")
                        .arg("ms-settings:startupapps")
                        .spawn();
                }
                Action::ClearHistory => {
                    self.engine.send(Command::ClearHistory);
                    self.drawn_samples = u64::MAX;
                }
                Action::Quit => {
                    self.keep_dragged_height(ui.ctx());
                    self.quit()
                }
            }
        }
        if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.hide(ui.ctx());
        }
    }

    /// Opens the Network View window, or brings it forward. The software renderer draws one
    /// window only, so there it opens the Panel's Network tab instead.
    fn open_network(&mut self, ctx: &egui::Context) {
        if ctx.embed_viewports() {
            return self.show(ctx, None, Some(Tab::Network));
        }
        if self.network_open {
            ctx.send_viewport_cmd_to(network_viewport(), ViewportCommand::Focus);
        }
        self.network_open = true;
        ctx.request_repaint();
    }

    /// The Network View's own window: a normal one with a title bar and a taskbar button, which
    /// stays until closed, unlike the Panel.
    fn network_window(&mut self, ctx: &egui::Context) {
        if !self.network_open {
            return;
        }
        let builder = egui::ViewportBuilder::default()
            .with_title("blinkengraphs · Network")
            .with_inner_size([720.0, 900.0])
            .with_min_inner_size([480.0, 400.0]);
        let shared = self.engine.shared.clone();
        let mut actions = Vec::new();
        let mut closed = false;
        ctx.show_viewport_immediate(network_viewport(), builder, |ui, _| {
            let s = shared.lock().unwrap();
            let view = View {
                history: &s.history,
                findings: &s.findings,
                walk: &s.walk,
                diagnostics_off: s.diagnostics_off,
                processes: &s.processes,
                episodes: &s.episodes,
                adapters: &s.adapters,
                links: &s.links,
                public: s.public.as_ref(),
                now: model::now(),
                elevated: self.elevated,
                config_error: self.error.as_deref(),
                notice: None,
                update: None,
                update_step: &update::Step::Idle,
                updates_managed: update::managed(),
            };
            actions = self.network.show(ui, &view, &self.config);
            closed = ui.input(|i| i.viewport().close_requested());
        });
        for a in actions {
            match a {
                Action::RefreshPublic => self.engine.send(Command::RefreshPublic),
                Action::SignIn => sign_in(&self.config),
                _ => {}
            }
        }
        if closed {
            self.network_open = false;
        } else {
            ctx.request_repaint_after(Duration::from_secs(1));
        }
    }

    /// Saves and applies `self.config` after Settings or `blinkengraphs set` changed it.
    /// `dragged` is the Panel height before the change.
    fn config_changed(&mut self, ctx: &egui::Context, dragged: Option<f32>) -> Result<(), String> {
        if self.visible && dragged.is_some() && self.config.panel_height.is_none() {
            // Reset in Settings: back to the default height, in place.
            self.show(ctx, self.anchor, Some(self.panel.tab));
        }
        let saved = self.config.save(&self.path).map_err(|e| e.to_string());
        if let Err(e) = &saved {
            self.error = Some(e.clone());
        }
        self.engine
            .send(Command::Reconfigure(Box::new(self.config.clone())));
        *self.served.lock().unwrap() = self.config.clone();
        self.apply_visibility();
        self.register_hotkey();
        self.drawn_samples = u64::MAX;
        saved
    }

    /// Saves the height the user dragged the Panel to, if it differs from the one it was given.
    fn keep_dragged_height(&mut self, ctx: &egui::Context) {
        if !self.visible || !self.resized {
            return;
        }
        let Some(h) = ctx.input(|i| i.viewport().inner_rect.map(|r| r.height())) else {
            return;
        };
        if (h - self.height).abs() < 1.0 {
            return;
        }
        self.height = h;
        self.config.panel_height = Some(h.round());
        if let Err(e) = self.config.save(&self.path) {
            self.error = Some(e.to_string());
        }
        *self.served.lock().unwrap() = self.config.clone();
    }
}

/// Windows' Save dialog, starting in Downloads with `name`; `None` if cancelled. It blocks
/// until closed, so it runs on its own thread, which COM needs single-threaded.
/// https://learn.microsoft.com/windows/win32/api/commdlg/nf-commdlg-getsavefilenamew
fn save_dialog(name: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use windows_sys::Win32::{
        System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx},
        UI::Controls::Dialogs::*,
    };
    unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
    let mut file = [0u16; 1024];
    for (d, s) in file.iter_mut().zip(name.encode_utf16()) {
        *d = s;
    }
    let filter: Vec<u16> = "CSV (*.csv)\0*.csv\0JSON Lines (*.jsonl)\0*.jsonl\0\0"
        .encode_utf16()
        .collect();
    let dir: Option<Vec<u16>> = std::env::var_os("USERPROFILE")
        .map(|p| PathBuf::from(p).join("Downloads"))
        .filter(|d| d.is_dir())
        .map(|d| d.as_os_str().encode_wide().chain([0]).collect());
    let ext: Vec<u16> = "csv\0".encode_utf16().collect();
    let title: Vec<u16> = "Export History\0".encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.nFilterIndex = 1;
    ofn.lpstrFile = file.as_mut_ptr();
    ofn.nMaxFile = file.len() as u32;
    ofn.lpstrInitialDir = dir.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
    ofn.lpstrTitle = title.as_ptr();
    ofn.lpstrDefExt = ext.as_ptr();
    ofn.Flags = OFN_EXPLORER | OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
    if unsafe { GetSaveFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let len = file.iter().position(|&c| c == 0).unwrap_or(file.len());
    Some(PathBuf::from(std::ffi::OsString::from_wide(&file[..len])))
}

/// Checks GitHub once a day, while Settings allow it, and again at once when the prerelease
/// choice changes. The result is also written for the command line (`update::Checked`).
fn check_for_updates(config: Arc<Mutex<Config>>) -> Arc<Mutex<Updates>> {
    let updates = Arc::new(Mutex::new(Updates {
        checked: update::Checked::load(),
        ..Default::default()
    }));
    let state = updates.clone();
    std::thread::spawn(move || {
        let mut asked_for: Option<bool> = None;
        loop {
            let want = config.lock().unwrap().updates.clone();
            let due = state.lock().unwrap().checked.due(model::now());
            if want.check && !update::managed() && (due || asked_for != Some(want.prereleases)) {
                let mut checked = state.lock().unwrap().checked.clone();
                checked.record(
                    model::now(),
                    update::win::check(model::VERSION, want.prereleases),
                );
                let _ = checked.save();
                state.lock().unwrap().checked = checked;
                asked_for = Some(want.prereleases);
            }
            std::thread::sleep(Duration::from_secs(600));
        }
    });
    updates
}

/// Moves the Panel's update step on and redraws it.
fn reporter(
    state: &Arc<Mutex<Updates>>,
    ctx: egui::Context,
) -> impl Fn(update::Step) + Send + use<> {
    let state = state.clone();
    move |step: update::Step| {
        state.lock().unwrap().step = step;
        ctx.request_repaint();
    }
}

/// Asks GitHub for the newest release and records it, which offers it.
fn check_newest(
    prereleases: bool,
    state: &Arc<Mutex<Updates>>,
) -> Result<Option<update::Offer>, String> {
    let found = update::win::check(model::VERSION, prereleases);
    let failed = found.as_ref().err().cloned();
    let offer = {
        let mut u = state.lock().unwrap();
        u.checked.record(model::now(), found);
        let _ = u.checked.save();
        u.checked.offer.clone()
    };
    match failed {
        Some(e) => Err(e),
        None => Ok(offer),
    }
}

/// Check for updates: offers a newer release without installing it.
fn check_update(prereleases: bool, state: Arc<Mutex<Updates>>, ctx: egui::Context) {
    let say = reporter(&state, ctx);
    say(update::Step::Checking);
    std::thread::spawn(move || {
        say(match check_newest(prereleases, &state) {
            Err(error) => update::Step::Failed {
                during: update::Stage::Check,
                error,
            },
            Ok(None) => update::Step::Newest,
            Ok(Some(_)) => update::Step::Idle,
        })
    });
}

/// Asks GitHub for the newest release first, since the offer shown may be a day old and
/// superseded, then, off the UI thread, downloads and checks it and hands it to Windows
/// Installer, which closes this tray and starts the new one.
fn install_update(prereleases: bool, state: Arc<Mutex<Updates>>, ctx: egui::Context) {
    use std::sync::atomic::Ordering::Relaxed;
    let say = reporter(&state, ctx);
    let cancel = state.lock().unwrap().cancel.clone();
    cancel.store(false, Relaxed);
    say(update::Step::Checking);
    std::thread::spawn(move || {
        let failed = |error: String| update::Step::Failed {
            during: update::Stage::Install,
            error,
        };
        let offer = match check_newest(prereleases, &state) {
            Err(e) => {
                return say(failed(format!(
                    "Couldn't check for the newest release: {e}"
                )));
            }
            Ok(None) => return say(update::Step::Newest),
            Ok(Some(offer)) => offer,
        };
        let Some(scope) = update::win::scope() else {
            return say(failed(
                "This copy isn't installed by the MSI, so it can't update itself; use Release notes to download it.".into(),
            ));
        };
        let downloaded = update::win::download(&offer, &mut |step| {
            say(step);
            !cancel.load(Relaxed)
        });
        if cancel.load(Relaxed) {
            return say(update::Step::Idle);
        }
        match downloaded.and_then(|msi| update::win::install(&msi, scope)) {
            Ok(_) => say(update::Step::Installing),
            Err(e) => say(failed(e)),
        }
    });
}

/// The usable height, in physical pixels, of the monitor holding `at` (the primary one
/// without it): the screen less the taskbar and any docked app bars.
/// https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-getmonitorinfow
fn work_height(at: Option<(i32, i32)>) -> Option<f32> {
    use windows_sys::Win32::{
        Foundation::POINT,
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint},
    };
    let (x, y) = at.unwrap_or((0, 0));
    unsafe {
        let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTOPRIMARY);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..std::mem::zeroed()
        };
        (GetMonitorInfoW(m, &mut info) != 0).then(|| (info.rcWork.bottom - info.rcWork.top) as f32)
    }
}

/// Thin bands along the Panel's top and bottom edges that start a resize, as a window frame's
/// edges would. The Panel has no frame, so Windows offers none of its own. True when a drag
/// starts.
fn resize_handles(ui: &mut egui::Ui) -> bool {
    use egui::{CursorIcon, ResizeDirection, Sense};
    let r = ui.ctx().content_rect();
    let band = 5.0;
    let mut started = false;
    for (edge, dir) in [
        (
            egui::Rect::from_min_max(r.min, egui::pos2(r.max.x, r.min.y + band)),
            ResizeDirection::North,
        ),
        (
            egui::Rect::from_min_max(egui::pos2(r.min.x, r.max.y - band), r.max),
            ResizeDirection::South,
        ),
    ] {
        let id = egui::Id::unique(("panel-resize", dir == ResizeDirection::North));
        let resp = ui.interact(edge, id, Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
        }
        if resp.drag_started() {
            ui.ctx()
                .send_viewport_cmd(ViewportCommand::BeginResize(dir));
            started = true;
        }
    }
    started
}

/// Win11 rounded corners, dark frame and a hairline border on the borderless Panel window.
fn style_window() -> bool {
    use windows_sys::Win32::Graphics::Dwm::*;
    unsafe {
        let hwnd = windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(
            std::ptr::null(),
            windows_sys::core::w!("blinkengraphs"),
        );
        if hwnd.is_null() {
            return false;
        }
        let set = |attr: i32, v: u32| {
            DwmSetWindowAttribute(hwnd, attr as u32, (&v as *const u32).cast(), 4)
        };
        set(DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND as u32);
        set(DWMWA_USE_IMMERSIVE_DARK_MODE, 1);
        set(DWMWA_BORDER_COLOR, 0x003d312a);
    }
    true
}

/// Windows lets the taskbar be light while apps are dark, so Meters follow the taskbar, not the app theme.
fn taskbar_theme() -> render::Taskbar {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
    let mut light: u32 = 0;
    let mut size = 4u32;
    let ok = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            windows_sys::core::w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
            windows_sys::core::w!("SystemUsesLightTheme"),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            (&mut light as *mut u32).cast(),
            &mut size,
        )
    } == 0;
    if ok && light != 0 {
        render::Taskbar::Light
    } else {
        render::Taskbar::Dark
    }
}

fn system_font() -> Option<render::FontRef<'static>> {
    let bytes = std::fs::read(r"C:\Windows\Fonts\segoeui.ttf").ok()?;
    render::FontRef::try_from_slice(Box::leak(bytes.into_boxed_slice())).ok()
}

static DISPLAY_OFF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// GUID_CONSOLE_DISPLAY_STATE: 0 off, 1 on, 2 dimmed.
/// https://learn.microsoft.com/windows/win32/power/power-setting-guids
fn watch_display() {
    use windows_sys::Win32::System::{Power::*, SystemServices::GUID_CONSOLE_DISPLAY_STATE};
    unsafe extern "system" fn on_change(
        _: *const core::ffi::c_void,
        _: u32,
        setting: *const core::ffi::c_void,
    ) -> u32 {
        let s = unsafe { &*(setting as *const POWERBROADCAST_SETTING) };
        if s.DataLength >= 4 {
            DISPLAY_OFF.store(s.Data[0] == 0, Ordering::Relaxed);
        }
        0
    }
    // Leaked: Windows may read the parameters for the life of the registration.
    let params = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(on_change),
        Context: std::ptr::null_mut(),
    }));
    let mut handle = std::ptr::null_mut();
    unsafe {
        PowerSettingRegisterNotification(
            &GUID_CONSOLE_DISPLAY_STATE,
            windows_sys::Win32::UI::WindowsAndMessaging::DEVICE_NOTIFY_CALLBACK,
            (params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
            &mut handle,
        );
    }
}

static POWER: std::sync::OnceLock<std::sync::mpsc::Sender<engine::Command>> =
    std::sync::OnceLock::new();

/// Suspend begins a Pause and resume ends it (spec `rules/history.md`, Pauses). Registering
/// also opts the app into Modern Standby's suspend notice; PBT_APMRESUMEAUTOMATIC is sent on
/// every resume, PBT_APMRESUMESUSPEND only when a user woke the machine (research 07 §1).
/// https://learn.microsoft.com/windows/win32/api/winuser/nf-winuser-registersuspendresumenotification
fn watch_power(commands: std::sync::mpsc::Sender<engine::Command>) {
    use windows_sys::Win32::{System::Power::*, UI::WindowsAndMessaging::*};
    unsafe extern "system" fn on_power(
        _: *const core::ffi::c_void,
        kind: u32,
        _: *const core::ffi::c_void,
    ) -> u32 {
        // Windows allows about 2 s after PBT_APMSUSPEND; a channel send returns at once and
        // the engine writes Raw on its own thread.
        let c = match kind {
            PBT_APMSUSPEND => engine::Command::Suspend(model::now_f64()),
            PBT_APMRESUMEAUTOMATIC => engine::Command::Resume(model::now_f64()),
            _ => return 0,
        };
        if let Some(tx) = POWER.get() {
            let _ = tx.send(c);
        }
        0
    }
    if POWER.set(commands).is_err() {
        return;
    }
    // Leaked: Windows may read the parameters for the life of the registration.
    let params = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
        Callback: Some(on_power),
        Context: std::ptr::null_mut(),
    }));
    unsafe {
        RegisterSuspendResumeNotification(
            (params as *mut DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS).cast(),
            DEVICE_NOTIFY_CALLBACK,
        );
    }
}

fn elevated() -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut e = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            (&mut e as *mut TOKEN_ELEVATION).cast(),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        ok != 0 && e.TokenIsElevated != 0
    }
}

/// A locked session can't switch to the input desktop, so `SwitchDesktop` failing means locked.
fn idle() -> bool {
    if DISPLAY_OFF.load(Ordering::Relaxed) {
        return true;
    }
    unsafe {
        let mut saver = 0i32;
        SystemParametersInfoW(
            SPI_GETSCREENSAVERRUNNING,
            0,
            (&mut saver as *mut i32).cast(),
            0,
        );
        if saver != 0 {
            return true;
        }
        let desk = OpenInputDesktop(0, 0, DESKTOP_SWITCHDESKTOP);
        if desk.is_null() {
            return true;
        }
        let ok = SwitchDesktop(desk);
        CloseDesktop(desk);
        ok == 0
    }
}

/// A second launch sets the named event; this thread turns that into showing the Panel.
fn watch_relaunch(on_show: impl Fn() + Send + 'static) {
    let name: Vec<u16> = SHOW_EVENT.encode_utf16().collect();
    let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, name.as_ptr()) } as usize;
    if event == 0 {
        return;
    }
    std::thread::spawn(move || {
        loop {
            if unsafe { WaitForSingleObject(event as HANDLE, INFINITE) } != WAIT_OBJECT_0 {
                return;
            }
            on_show();
        }
    });
}

/// Answers the command line over the pipe (ADR 0024). Without the pipe, which only fails if
/// another process holds its name, the tray runs on and the command line reports it.
fn serve_cli(
    shared: Arc<Mutex<engine::Shared>>,
    config: Arc<Mutex<Config>>,
    quit: impl Fn() + Send + Sync + Clone + 'static,
    apply: impl Fn(Config) -> Result<(), String> + Send + Sync + Clone + 'static,
) {
    std::thread::spawn(move || {
        let me = ipc::Hello::me(ipc::Role::Tray);
        let r = ipc::pipe::serve(
            move |file| {
                let mut w = match file.try_clone() {
                    Ok(w) => w,
                    Err(_) => return,
                };
                let mut r = std::io::BufReader::new(file);
                let answered = ipc::serve(&mut r, &mut w, &me, |req| match req {
                    ipc::Request::Status => {
                        let config = config.lock().unwrap().clone();
                        let s = shared.lock().unwrap();
                        let public = s
                            .public
                            .iter()
                            .flat_map(|[v4, v6]| {
                                [
                                    panel::public_line(false, v4).0,
                                    panel::public_line(true, v6).0,
                                ]
                            })
                            .collect();
                        ipc::Response::Status(Box::new(meters::status(
                            &s.history,
                            &config,
                            &s.findings,
                            &s.links,
                            public,
                            s.paused,
                            model::now(),
                        )))
                    }
                    ipc::Request::Quit => ipc::Response::Quitting,
                    ipc::Request::Get => ipc::Response::Config {
                        toml: config.lock().unwrap().to_toml(),
                    },
                    ipc::Request::Set { set, reset } => {
                        let keys = set.iter().map(|(k, _)| k.as_str());
                        let next = update::guard(
                            update::managed(),
                            keys.chain(reset.iter().map(String::as_str)),
                        )
                        .and_then(|()| config.lock().unwrap().with(set, reset));
                        match next.and_then(|c| {
                            let toml = c.to_toml();
                            apply(c).map(|()| toml)
                        }) {
                            Ok(toml) => ipc::Response::Config { toml },
                            Err(message) => ipc::Response::Error { message },
                        }
                    }
                });
                if matches!(answered, Ok(true)) {
                    quit();
                }
            },
            |e| crash_log(&format!("command-line pipe: {e}")),
        );
        if let Err(e) = r {
            crash_log(&format!("command-line pipe unavailable: {e}"));
        }
    });
}

/// An MSI upgrade's Restart Manager closes apps holding its files by sending WM_QUERYENDSESSION
/// and WM_ENDSESSION to their top-level windows, then relaunches the ones registered for restart.
/// winit's window ignores both, so this hidden one quits cleanly instead.
/// https://learn.microsoft.com/windows/win32/rstmgr/guidelines-for-applications
fn watch_session_end(on_end: impl Fn() + Send + 'static) {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        System::{LibraryLoader::GetModuleHandleW, Recovery::*},
        UI::WindowsAndMessaging::*,
    };
    thread_local! {
        static ON_END: std::cell::RefCell<Option<Box<dyn Fn()>>> = const { std::cell::RefCell::new(None) };
    }
    unsafe extern "system" fn proc_(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_QUERYENDSESSION => 1,
            WM_ENDSESSION if wp != 0 => {
                ON_END.with(|f| f.borrow().as_ref().map(|f| f()));
                // The UI thread saves and exits the process; returning first would let Windows
                // treat the app as closed while it is still writing.
                std::thread::sleep(Duration::from_secs(10));
                0
            }
            _ => unsafe { DefWindowProcW(h, msg, wp, lp) },
        }
    }
    // No restart after a reboot or crash: the Run value starts the app at sign-in.
    unsafe {
        RegisterApplicationRestart(
            std::ptr::null(),
            RESTART_NO_CRASH | RESTART_NO_HANG | RESTART_NO_REBOOT,
        )
    };
    std::thread::spawn(move || unsafe {
        ON_END.with(|f| *f.borrow_mut() = Some(Box::new(on_end)));
        let hinst = GetModuleHandleW(std::ptr::null());
        let class: Vec<u16> = "blinkengraphs-session\0".encode_utf16().collect();
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc_),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        // Top-level (not message-only): Restart Manager only messages top-level windows.
        CreateWindowExW(
            WS_EX_TOOLWINDOW,
            class.as_ptr(),
            class.as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        let mut msg = std::mem::zeroed();
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
        }
    });
}

/// Release builds abort on panic with no console, so the reason is otherwise lost.
fn install_crash_log() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        crash_log(&format!(
            "{info}\n{}",
            std::backtrace::Backtrace::force_capture()
        ));
        default(info);
    }));
}

pub(crate) fn crash_log(msg: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(config::dir().join("crash.log"))
    {
        let _ = writeln!(f, "{} v{} {msg}", model::now(), model::VERSION);
    }
}

/// Each Link's interface name by NET_LUID, for an export's records.
fn link_aliases(links: &[model::Link]) -> std::collections::HashMap<u64, String> {
    links.iter().map(|l| (l.id.luid, l.alias.clone())).collect()
}

fn network_viewport() -> egui::ViewportId {
    egui::ViewportId::from_hash_of("network")
}

/// Opens the portal's sign-in page in the default browser (spec `rules/verdict.md`, Captive
/// Portal).
fn sign_in(config: &Config) {
    if let Some(url) = config.sign_in_url() {
        let _ = std::process::Command::new("explorer").arg(url).spawn();
    }
}
