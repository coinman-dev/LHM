//! The background process: sensors, tray, main window launcher and the
//! gadget, a wlr-layer-shell surface drawn through wl_shm.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Arc;
use std::sync::mpsc::Sender as StdSender;
use std::time::{Duration, Instant, SystemTime};

use smithay_client_toolkit::compositor::{CompositorHandler, CompositorState, Region};
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop::EventLoop;
use smithay_client_toolkit::reexports::calloop::channel;
use smithay_client_toolkit::reexports::calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::pointer::{
    CursorIcon, PointerData, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec,
    ThemedPointer,
};
use smithay_client_toolkit::seat::relative_pointer::{
    RelativeMotionEvent, RelativePointerHandler, RelativePointerState,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::wlr_layer::{
    Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface,
    LayerSurfaceConfigure,
};
use smithay_client_toolkit::shell::xdg::popup::{Popup, PopupConfigure, PopupHandler};
use smithay_client_toolkit::shell::xdg::window::{
    Window as XdgWindow, WindowConfigure, WindowHandler,
};
use smithay_client_toolkit::shell::xdg::{XdgPositioner, XdgShell};
use smithay_client_toolkit::shm::slot::SlotPool;
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::relative_pointer::zv1::client::zwp_relative_pointer_v1::ZwpRelativePointerV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use wayland_protocols::xdg::shell::client::xdg_positioner;

use crate::config::{self, Config, Position};
use crate::engine::{self, Engine, PollerMsg};
use crate::gadget_menu::{self, Action, Entry, Kind};
use crate::ipc::{self, Client, ToDaemon, ToWindow};
use crate::logger::Logger;
use crate::prefs::Prefs;
use crate::render::Renderer;
use crate::scene::{self, Scene};
use crate::tray::{TrayEvent, Trays};
use crate::web;

/// Linux input event codes of the mouse buttons.
const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

const DOUBLE_CLICK: Duration = Duration::from_millis(400);
/// Width of the zones at the sides that resize the gadget.
const RESIZE_EDGE: f64 = 7.0;
/// How often the config files are checked for edits.
const CONFIG_CHECK: Duration = Duration::from_millis(500);

/// Something from another thread for the main loop.
pub enum Event {
    Groups(Vec<lhm_core::Group>),
    Client(ToDaemon, Client),
    Tray(TrayEvent),
}

/// The layer surface and the per-surface protocol objects hanging off it.
struct Window {
    layer: LayerSurface,
    viewport: Option<WpViewport>,
    fractional: Option<WpFractionalScaleV1>,
    /// Size acknowledged by the compositor; `None` until the first configure.
    size: Option<(u32, u32)>,
    /// Size we last asked for.
    requested: (u32, u32),
    /// Output the surface is currently shown on.
    output: Option<wl_output::WlOutput>,
}

/// The right-click menu.
struct Menu {
    popup: Popup,
    viewport: Option<WpViewport>,
    entries: Vec<Entry>,
    size: (u32, u32),
    hover: Option<usize>,
    configured: bool,
}

impl Drop for Menu {
    fn drop(&mut self) {
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DragKind {
    Move,
    ResizeLeft,
    ResizeRight,
}

struct Drag {
    kind: DragKind,
    /// Last pointer position (only used without relative-pointer).
    last: (f64, f64),
    moved: bool,
}

/// The main window process.
#[derive(Default)]
struct MainWindow {
    child: Option<Child>,
    clients: Vec<Client>,
    /// Start it again once the current one has closed.
    reopen: bool,
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(viewport) = &self.viewport {
            viewport.destroy();
        }
        if let Some(fractional) = &self.fractional {
            fractional.destroy();
        }
    }
}

struct Pointer {
    themed: ThemedPointer,
    relative: Option<ZwpRelativePointerV1>,
}

struct App {
    registry: RegistryState,
    compositor: CompositorState,
    layer_shell: Option<LayerShell>,
    xdg_shell: Option<XdgShell>,
    shm: Shm,
    seats: SeatState,
    outputs: OutputState,
    relative_pointers: RelativePointerState,
    viewporter: Option<WpViewporter>,
    fractional_scale: Option<WpFractionalScaleManagerV1>,
    pool: SlotPool,
    qh: QueueHandle<App>,

    config_path: PathBuf,
    prefs_path: PathBuf,
    config_mtime: Option<SystemTime>,
    prefs_mtime: Option<SystemTime>,
    config: Config,
    prefs: Prefs,
    poller: StdSender<PollerMsg>,
    engine: Engine,
    logger: Logger,
    web: Option<web::Server>,
    /// Settings the web server last failed to start with.
    web_failed: Option<config::Web>,
    trays: Trays,
    main_window: MainWindow,
    renderer: Renderer,
    scene: Scene,

    window: Option<Window>,
    menu: Option<Menu>,
    /// Preferred scale in 120ths (wp_fractional_scale_v1 units).
    scale_120: u32,
    /// Distance from the anchored corner, in logical pixels.
    margin: (f64, f64),
    /// Width while it is being changed with the mouse.
    drag_width: Option<f64>,
    pointer: Option<Pointer>,
    drag: Option<Drag>,
    last_click: Option<Instant>,
    exit: bool,
}

pub fn run(
    server: ipc::Server,
    config_path: PathBuf,
    config: Config,
    open_window: bool,
) -> Result<(), Box<dyn Error>> {
    let conn = Connection::connect_to_env()
        .map_err(|e| format!("cannot connect to a Wayland compositor: {e}"))?;
    let (globals, mut event_queue) = registry_queue_init::<App>(&conn)?;
    let qh = event_queue.handle();

    let compositor = CompositorState::bind(&globals, &qh)?;
    let layer_shell = LayerShell::bind(&globals, &qh).ok();
    if layer_shell.is_none() {
        eprintln!(
            "lhm: the compositor does not support wlr-layer-shell (GNOME Shell does not), so \
             there is no gadget; the main window and the tray still work"
        );
    }
    let shm = Shm::bind(&globals, &qh)?;
    let pool = SlotPool::new(256 * 1024, &shm)?;
    let renderer = Renderer::new(&config.style)?;

    let prefs_path = Prefs::path_for(&config_path);
    let prefs = Prefs::load(&prefs_path).unwrap_or_else(|e| {
        eprintln!("lhm: {}: {e}; using the defaults", prefs_path.display());
        Prefs::default()
    });

    let (tx, events) = channel::channel::<Event>();
    let poller = engine::spawn_poller(
        config.options(),
        Duration::from_millis(config.interval_ms),
        {
            let tx = tx.clone();
            move |groups| tx.send(Event::Groups(groups)).is_ok()
        },
    );
    let _guard = server.serve({
        let tx = tx.clone();
        move |message, client| tx.send(Event::Client(message, client)).is_ok()
    });
    let trays = Trays::new(tx, config.russian(), config.window.show);

    let margin = initial_margin(&config);
    let mut app = App {
        registry: RegistryState::new(&globals),
        seats: SeatState::new(&globals, &qh),
        outputs: OutputState::new(&globals, &qh),
        relative_pointers: RelativePointerState::bind(&globals, &qh),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        fractional_scale: globals.bind(&qh, 1..=1, ()).ok(),
        xdg_shell: XdgShell::bind(&globals, &qh).ok(),
        compositor,
        layer_shell,
        shm,
        pool,
        qh,
        config_mtime: modified(&config_path),
        prefs_mtime: modified(&prefs_path),
        config_path,
        prefs_path,
        config,
        prefs,
        poller,
        engine: Engine::default(),
        logger: Logger::default(),
        web: None,
        web_failed: None,
        trays,
        main_window: MainWindow::default(),
        renderer,
        scene: Scene::new(),
        window: None,
        menu: None,
        scale_120: 120,
        margin,
        drag_width: None,
        pointer: None,
        drag: None,
        last_click: None,
        exit: false,
    };

    // Learn about the outputs (and their names) before placing the surface.
    event_queue.roundtrip(&mut app)?;
    event_queue.roundtrip(&mut app)?;
    app.update_web();

    let mut event_loop: EventLoop<App> = EventLoop::try_new()?;
    WaylandSource::new(conn, event_queue).insert(event_loop.handle())?;
    event_loop
        .handle()
        .insert_source(events, |event, _, app| {
            if let channel::Event::Msg(event) = event {
                app.handle_event(event);
            }
        })
        .map_err(|e| e.to_string())?;
    event_loop
        .handle()
        .insert_source(Timer::from_duration(CONFIG_CHECK), |_, _, app| {
            app.reload(false);
            app.check_main_window();
            TimeoutAction::ToDuration(CONFIG_CHECK)
        })
        .map_err(|e| e.to_string())?;

    if open_window {
        app.open_main_window();
    }
    while !app.exit {
        event_loop.dispatch(None, &mut app)?;
    }
    Ok(())
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

/// A dragged position wins over the configured margins.
fn initial_margin(config: &Config) -> (f64, f64) {
    let window = &config.window;
    match Position::load(window.anchor) {
        Some(saved) => (saved.margin_x as f64, saved.margin_y as f64),
        None => (window.margin_x as f64, window.margin_y as f64),
    }
}

impl App {
    fn handle_event(&mut self, event: Event) {
        match event {
            Event::Groups(groups) => self.apply_groups(groups),
            Event::Client(message, client) => match message {
                ToDaemon::Subscribe => {
                    let history = ToWindow::History(self.engine.history.clone());
                    let snapshot = ToWindow::Snapshot(self.engine.snapshot.clone());
                    if client.send(ipc::encode(&history).into())
                        && client.send(ipc::encode(&snapshot).into())
                    {
                        self.main_window.clients.push(client);
                    }
                }
                ToDaemon::ResetMinMax => {
                    self.engine.reset_range();
                    self.publish();
                }
                ToDaemon::ResetPlot => self.engine.reset_history(),
                ToDaemon::Reload => self.reload(true),
                ToDaemon::ShowWindow => self.show_main_window(),
                ToDaemon::Exit => self.exit = true,
            },
            Event::Tray(event) => match event {
                TrayEvent::ToggleWindow => self.toggle_main_window(),
                TrayEvent::ShowGadget(show) => self.change_config(|c| c.window.show = show),
                TrayEvent::RemoveSensor(id) => {
                    let removed = Prefs::update(&self.prefs_path, |prefs| {
                        prefs.sensors.entry(id).or_default().tray = false;
                    });
                    if let Err(e) = removed {
                        eprintln!("lhm: {}: {e}", self.prefs_path.display());
                    }
                    self.reload(true);
                }
                TrayEvent::Exit => self.exit = true,
            },
        }
    }

    fn apply_groups(&mut self, groups: Vec<lhm_core::Group>) {
        self.engine.apply(groups, engine::unix_time(), self.config.time_window_s);
        self.logger.tick(&self.config.logging, &self.engine.snapshot.groups, &self.prefs);
        self.publish();
        self.refresh();
    }

    /// Pass the current snapshot to everyone outside this process.
    fn publish(&mut self) {
        if !self.main_window.clients.is_empty() {
            let message = ToWindow::Snapshot(self.engine.snapshot.clone());
            let line: Arc<str> = ipc::encode(&message).into();
            self.main_window.clients.retain(|client| client.send(line.clone()));
        }
        if let Some(web) = &self.web {
            web.publish(web::data_json(&self.engine.snapshot, &self.prefs, self.config.units()));
        }
    }

    /// Bring the gadget and the tray up to date with sensors and settings.
    fn refresh(&mut self) {
        let units = self.config.units();
        let russian = self.config.russian();
        let groups = &self.engine.snapshot.groups;
        self.trays.update(russian, self.config.window.show);
        self.trays.update_sensors(groups, &self.prefs, units, russian, &self.renderer);

        let names = self.config.window.hardware_names;
        let scene = scene::build(groups, &self.prefs, names, units);
        let changed = scene != self.scene;
        self.scene = scene;
        if !self.config.window.show {
            self.close_gadget();
            return;
        }
        if self.scene.is_empty() {
            // No data yet.
            return;
        }
        if self.window.is_none() {
            self.create_window();
            return;
        }
        let wanted = self.wanted_size();
        let Some(window) = &mut self.window else { return };
        if window.requested != wanted {
            // The redraw happens once the compositor acknowledges the size.
            window.requested = wanted;
            window.layer.set_size(wanted.0, wanted.1);
            window.layer.commit();
        } else if changed {
            self.draw();
        }
    }

    fn wanted_size(&self) -> (u32, u32) {
        let width = self.drag_width.map_or(self.config.window.width, |w| w.round() as u32);
        (width, self.renderer.height(&self.scene))
    }

    fn close_gadget(&mut self) {
        self.menu = None;
        self.drag = None;
        self.drag_width = None;
        self.window = None;
    }

    /// Re-read the config and the sensor settings if they changed on disk.
    fn reload(&mut self, force: bool) {
        let prefs_mtime = modified(&self.prefs_path);
        if force || prefs_mtime != self.prefs_mtime {
            self.prefs_mtime = prefs_mtime;
            match Prefs::load(&self.prefs_path) {
                Ok(prefs) if prefs != self.prefs => {
                    self.prefs = prefs;
                    self.publish();
                    self.refresh();
                }
                Ok(_) => {}
                Err(e) => eprintln!("lhm: {}: {e}", self.prefs_path.display()),
            }
        }
        let mtime = modified(&self.config_path);
        if force || mtime != self.config_mtime {
            self.config_mtime = mtime;
            match Config::load(&self.config_path) {
                Ok(new) => self.apply_config(new),
                Err(e) => eprintln!(
                    "lhm: {}: {e}; keeping the previous settings",
                    self.config_path.display()
                ),
            }
        }
    }

    /// Change settings from the gadget or the tray.
    fn change_config(&mut self, change: impl FnOnce(&mut Config)) {
        match Config::update(&self.config_path, change) {
            Ok(new) => {
                self.config_mtime = modified(&self.config_path);
                self.apply_config(new);
            }
            Err(e) => eprintln!("lhm: {}: {e}", self.config_path.display()),
        }
    }

    fn apply_config(&mut self, new: Config) {
        if new == self.config {
            return;
        }
        if new.style != self.config.style {
            match Renderer::new(&new.style) {
                Ok(renderer) => self.renderer = renderer,
                Err(e) => eprintln!("lhm: {e}; keeping the previous font"),
            }
        }
        if new.options() != self.config.options() {
            let _ = self.poller.send(PollerMsg::Options(new.options()));
        }
        if new.interval_ms != self.config.interval_ms {
            let interval = Duration::from_millis(new.interval_ms);
            let _ = self.poller.send(PollerMsg::Interval(interval));
        }
        let place = |w: &config::Window| (w.anchor, w.margin_x, w.margin_y);
        let kind = |w: &config::Window| (w.layer, w.output.clone(), w.click_through);
        let old = std::mem::replace(&mut self.config, new);
        let window = &self.config.window;
        let moved = place(window) != place(&old.window);
        if moved {
            // An explicit edit of the position replaces the dragged one.
            if let Err(e) = Position::reset() {
                eprintln!("lhm: cannot reset the saved position: {e}");
            }
        }
        if moved || kind(window) != kind(&old.window) {
            self.margin = initial_margin(&self.config);
            self.close_gadget();
        }
        if self.config.web != old.web {
            self.update_web();
        }
        // Forces a redraw even if the sensor values did not change.
        self.scene.clear();
        self.refresh();
        self.publish();
    }

    fn update_web(&mut self) {
        let wanted = &self.config.web;
        if self.web.as_ref().is_some_and(|w| !wanted.enabled || w.settings() != wanted) {
            self.web = None;
        }
        if wanted.enabled && self.web.is_none() && self.web_failed.as_ref() != Some(wanted) {
            match web::Server::start(wanted) {
                Ok(server) => {
                    self.web = Some(server);
                    self.web_failed = None;
                }
                Err(e) => {
                    eprintln!("lhm: web server: {e}");
                    self.web_failed = Some(wanted.clone());
                }
            }
        }
        if !self.config.web.enabled {
            self.web_failed = None;
        }
    }

    fn open_main_window(&mut self) {
        let spawned = crate::autostart::executable().and_then(|exe| {
            Command::new(exe).arg("--window").arg("--config").arg(&self.config_path).spawn()
        });
        match spawned {
            Ok(child) => self.main_window.child = Some(child),
            Err(e) => eprintln!("lhm: cannot open the main window: {e}"),
        }
    }

    fn main_window_open(&mut self) -> bool {
        if let Some(child) = &mut self.main_window.child
            && !matches!(child.try_wait(), Ok(None))
        {
            self.main_window.child = None;
            self.main_window.clients.clear();
        }
        self.main_window.child.is_some()
    }

    fn close_main_window(&mut self) {
        let line: Arc<str> = ipc::encode(&ToWindow::Close).into();
        for client in &self.main_window.clients {
            client.send(line.clone());
        }
    }

    fn toggle_main_window(&mut self) {
        if self.main_window_open() {
            self.close_main_window();
        } else {
            self.open_main_window();
        }
    }

    /// A Wayland client cannot raise its window, so an open one is replaced.
    fn show_main_window(&mut self) {
        if self.main_window_open() {
            self.main_window.reopen = true;
            self.close_main_window();
        } else {
            self.open_main_window();
        }
    }

    fn check_main_window(&mut self) {
        if !self.main_window_open() && std::mem::take(&mut self.main_window.reopen) {
            self.open_main_window();
        }
    }

    fn create_window(&mut self) {
        let cfg = &self.config.window;
        let output = (!cfg.output.is_empty())
            .then(|| {
                let found = self.outputs.outputs().find(|o| {
                    self.outputs.info(o).and_then(|i| i.name).as_deref() == Some(cfg.output.as_str())
                });
                if found.is_none() {
                    eprintln!("lhm: output {:?} not found, letting the compositor choose", cfg.output);
                }
                found
            })
            .flatten();
        let layer_kind = match cfg.layer {
            config::Layer::Background => Layer::Background,
            config::Layer::Bottom => Layer::Bottom,
            config::Layer::Top => Layer::Top,
            config::Layer::Overlay => Layer::Overlay,
        };

        let Some(layer_shell) = &self.layer_shell else { return };
        let surface = self.compositor.create_surface(&self.qh);
        let layer = layer_shell.create_layer_surface(
            &self.qh,
            surface,
            layer_kind,
            Some("lhm"),
            output.as_ref(),
        );
        let horizontal = if cfg.anchor.is_right() { Anchor::RIGHT } else { Anchor::LEFT };
        let vertical = if cfg.anchor.is_bottom() { Anchor::BOTTOM } else { Anchor::TOP };
        layer.set_anchor(horizontal | vertical);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        // Stay inside the area panels leave free, without reserving any.
        layer.set_exclusive_zone(0);
        if cfg.click_through
            && let Ok(empty) = Region::new(&self.compositor)
        {
            layer.wl_surface().set_input_region(Some(empty.wl_region()));
        }

        let requested = self.wanted_size();
        layer.set_size(requested.0, requested.1);
        let window = Window {
            viewport: self.viewporter.as_ref().map(|v| v.get_viewport(layer.wl_surface(), &self.qh, ())),
            fractional: self
                .fractional_scale
                .as_ref()
                .map(|f| f.get_fractional_scale(layer.wl_surface(), &self.qh, ())),
            layer,
            size: None,
            requested,
            output: None,
        };
        self.window = Some(window);
        self.apply_margin();
        // The initial commit carries no buffer; the compositor answers with a
        // configure event, and drawing starts from there.
        if let Some(window) = &self.window {
            window.layer.commit();
        }
    }

    fn apply_margin(&self) {
        let Some(window) = &self.window else { return };
        let (x, y) = (self.margin.0.round() as i32, self.margin.1.round() as i32);
        let anchor = self.config.window.anchor;
        let (left, right) = if anchor.is_right() { (0, x) } else { (x, 0) };
        let (top, bottom) = if anchor.is_bottom() { (0, y) } else { (y, 0) };
        window.layer.set_margin(top, right, bottom, left);
    }

    /// Buffer scale: fractional when the compositor supports it, otherwise
    /// the integer scale of the output.
    fn scale(&self) -> f64 {
        self.scale_120 as f64 / 120.0
    }

    /// Whether buffers are scaled through wp_viewport (fractional scaling)
    /// rather than wl_surface.set_buffer_scale.
    fn uses_viewport(window: &Window) -> bool {
        window.viewport.is_some() && window.fractional.is_some()
    }

    fn draw(&mut self) {
        let scale = self.scale();
        let Some(window) = &self.window else { return };
        let Some((width, height)) = window.size else { return };
        let (buf_w, buf_h) = if Self::uses_viewport(window) {
            ((width as f64 * scale).round() as u32, (height as f64 * scale).round() as u32)
        } else {
            // Without a viewport the buffer must be an integer multiple.
            let factor = scale.ceil() as u32;
            (width * factor, height * factor)
        };
        let render_scale = buf_w as f32 / width as f32;
        let Some(pixmap) = self.renderer.draw(&self.scene, buf_w, buf_h, render_scale) else {
            return;
        };

        let stride = buf_w as i32 * 4;
        let (buffer, canvas) = match self.pool.create_buffer(
            buf_w as i32,
            buf_h as i32,
            stride,
            wl_shm::Format::Argb8888,
        ) {
            Ok(created) => created,
            Err(e) => {
                eprintln!("lhm: cannot allocate a buffer: {e}");
                return;
            }
        };
        copy_pixels(canvas, pixmap.data(), self.config.window.opacity);

        let surface = window.layer.wl_surface();
        match &window.viewport {
            Some(viewport) if window.fractional.is_some() => {
                surface.set_buffer_scale(1);
                viewport.set_destination(width as i32, height as i32);
            }
            _ => surface.set_buffer_scale((buf_w / width) as i32),
        }
        surface.damage_buffer(0, 0, buf_w as i32, buf_h as i32);
        if let Err(e) = buffer.attach_to(surface) {
            eprintln!("lhm: cannot attach the buffer: {e}");
            return;
        }
        window.layer.commit();
    }

    fn set_scale(&mut self, scale_120: u32) {
        if scale_120 != 0 && scale_120 != self.scale_120 {
            self.scale_120 = scale_120;
            self.draw();
            self.draw_menu();
        }
    }

    /// Continue a drag by a pointer delta given in logical pixels.
    fn drag_by(&mut self, dx: f64, dy: f64) {
        let Some(drag) = &mut self.drag else { return };
        drag.moved |= dx != 0.0 || dy != 0.0;
        let kind = drag.kind;
        let anchor = self.config.window.anchor;
        let Some(window) = &self.window else { return };
        let Some((width, height)) = window.size else { return };
        let output =
            window.output.as_ref().and_then(|o| self.outputs.info(o)).and_then(|i| i.logical_size);

        if kind == DragKind::Move {
            // Margins grow away from the anchored edge.
            self.margin.0 += if anchor.is_right() { -dx } else { dx };
            self.margin.1 += if anchor.is_bottom() { -dy } else { dy };
            // Keep the gadget on screen when the output size is known.
            let limit = |total: i32, own: u32| f64::from((total - own as i32).max(0));
            let (max_x, max_y) =
                output.map_or((f64::MAX, f64::MAX), |(w, h)| (limit(w, width), limit(h, height)));
            self.margin.0 = self.margin.0.clamp(0.0, max_x);
            self.margin.1 = self.margin.1.clamp(0.0, max_y);
            self.apply_margin();
        } else {
            let grow = if kind == DragKind::ResizeRight { dx } else { -dx };
            let old = self.drag_width.unwrap_or(f64::from(width));
            let max = output.map_or(4000.0, |(w, _)| f64::from(w).min(4000.0));
            let new = (old + grow).clamp(80.0, max);
            // The edge opposite to the dragged one stays where it is. When
            // the dragged edge is the anchored one, that takes a new margin.
            if (kind == DragKind::ResizeRight) == anchor.is_right() {
                self.margin.0 = (self.margin.0 - (new - old)).max(0.0);
                self.apply_margin();
            }
            self.drag_width = Some(new);
            let wanted = self.wanted_size();
            if let Some(window) = &mut self.window {
                window.requested = wanted;
                window.layer.set_size(wanted.0, wanted.1);
            }
        }
        if let Some(window) = &self.window {
            window.layer.commit();
        }
    }

    fn finish_drag(&mut self) {
        let Some(drag) = self.drag.take() else { return };
        let width = self.drag_width.take();
        if !drag.moved {
            return;
        }
        let position = Position {
            anchor: self.config.window.anchor,
            margin_x: self.margin.0.round() as i32,
            margin_y: self.margin.1.round() as i32,
        };
        if let Err(e) = position.save() {
            eprintln!("lhm: cannot save the position: {e}");
        }
        if let Some(width) = width {
            self.change_config(|c| c.window.width = width.round() as u32);
        }
    }

    /// What a press at this position would do.
    fn drag_kind(&self, x: f64) -> Option<DragKind> {
        let (width, _) = self.window.as_ref()?.size?;
        if self.config.window.locked {
            None
        } else if x < RESIZE_EDGE {
            Some(DragKind::ResizeLeft)
        } else if x >= f64::from(width) - RESIZE_EDGE {
            Some(DragKind::ResizeRight)
        } else {
            Some(DragKind::Move)
        }
    }

    fn hover_cursor(&self, x: f64) -> CursorIcon {
        match self.drag_kind(x) {
            Some(DragKind::ResizeLeft | DragKind::ResizeRight) => CursorIcon::EwResize,
            _ => CursorIcon::Default,
        }
    }

    fn open_menu(&mut self, at: (f64, f64), seat: &wl_seat::WlSeat, serial: u32) {
        let entries = gadget_menu::entries(&self.config);
        let width = self.renderer.menu_width(&entries);
        let size = (width, gadget_menu::height(&entries).ceil() as u32);
        let (Some(window), Some(xdg)) = (&self.window, &self.xdg_shell) else { return };
        let Ok(positioner) = XdgPositioner::new(xdg) else { return };
        positioner.set_size(size.0 as i32, size.1 as i32);
        positioner.set_anchor_rect(at.0 as i32, at.1 as i32, 1, 1);
        positioner.set_anchor(xdg_positioner::Anchor::BottomRight);
        positioner.set_gravity(xdg_positioner::Gravity::BottomRight);
        positioner.set_constraint_adjustment(
            xdg_positioner::ConstraintAdjustment::FlipX
                | xdg_positioner::ConstraintAdjustment::FlipY
                | xdg_positioner::ConstraintAdjustment::SlideX
                | xdg_positioner::ConstraintAdjustment::SlideY,
        );
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = self
            .viewporter
            .as_ref()
            .filter(|_| Self::uses_viewport(window))
            .map(|v| v.get_viewport(&surface, &self.qh, ()));
        let Ok(popup) = Popup::from_surface(None, &positioner, &self.qh, surface, xdg) else {
            return;
        };
        window.layer.get_popup(popup.xdg_popup());
        // Makes the compositor dismiss the menu on a click elsewhere.
        popup.xdg_popup().grab(seat, serial);
        popup.xdg_surface().set_window_geometry(0, 0, size.0 as i32, size.1 as i32);
        popup.wl_surface().commit();
        self.menu = Some(Menu { popup, viewport, entries, size, hover: None, configured: false });
    }

    fn draw_menu(&mut self) {
        let scale = self.scale();
        let Some(menu) = self.menu.as_ref().filter(|m| m.configured) else { return };
        let (width, height) = menu.size;
        let factor = if menu.viewport.is_some() { scale } else { scale.ceil() };
        let size = (
            (f64::from(width) * factor).round() as u32,
            (f64::from(height) * factor).round() as u32,
        );
        let pixmap = self.renderer.draw_menu(&menu.entries, menu.hover, size, factor as f32);
        let Some(pixmap) = pixmap else { return };
        let Ok((buffer, canvas)) = self.pool.create_buffer(
            size.0 as i32,
            size.1 as i32,
            size.0 as i32 * 4,
            wl_shm::Format::Argb8888,
        ) else {
            return;
        };
        copy_pixels(canvas, pixmap.data(), 100);
        let surface = menu.popup.wl_surface();
        match &menu.viewport {
            Some(viewport) => viewport.set_destination(width as i32, height as i32),
            None => surface.set_buffer_scale(factor as i32),
        }
        surface.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        if buffer.attach_to(surface).is_ok() {
            surface.commit();
        }
    }

    fn menu_event(&mut self, event: &PointerEvent) {
        let Some(menu) = &mut self.menu else { return };
        match event.kind {
            PointerEventKind::Enter { .. } | PointerEventKind::Motion { .. } => {
                let hover = gadget_menu::hit(&menu.entries, event.position.1);
                if hover != menu.hover {
                    menu.hover = hover;
                    self.draw_menu();
                }
            }
            PointerEventKind::Leave { .. } => {
                menu.hover = None;
                self.draw_menu();
            }
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                let Some(i) = gadget_menu::hit(&menu.entries, event.position.1) else { return };
                let Entry::Item { action, kind, .. } = menu.entries[i].clone() else { return };
                let step = match kind {
                    Kind::Stepper(_) => {
                        gadget_menu::step_at(event.position.0, f64::from(menu.size.0))
                    }
                    _ => 0,
                };
                self.menu_action(action, step);
            }
            _ => {}
        }
    }

    fn menu_action(&mut self, action: Action, step: i32) {
        match action {
            Action::ToggleWindow => {
                self.menu = None;
                self.toggle_main_window();
            }
            Action::Exit => self.exit = true,
            Action::FontSize | Action::Opacity if step == 0 => {}
            _ => {
                let mut keep_open = false;
                let stepper = matches!(action, Action::FontSize | Action::Opacity);
                if !stepper {
                    // The change may recreate the gadget under the menu.
                    self.menu = None;
                }
                self.change_config(|c| keep_open = gadget_menu::apply(action, step, c));
                if keep_open && let Some(menu) = &mut self.menu {
                    menu.entries = gadget_menu::entries(&self.config);
                    self.draw_menu();
                }
            }
        }
    }

    fn is_own_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.window.as_ref().is_some_and(|w| w.layer.wl_surface() == surface)
    }
}

/// Premultiplied RGBA -> ARGB8888 (B, G, R, A in memory), faded to `opacity`
/// percent.
fn copy_pixels(canvas: &mut [u8], pixels: &[u8], opacity: u8) {
    let (dst, _) = canvas.as_chunks_mut::<4>();
    let (src, _) = pixels.as_chunks::<4>();
    let fade = |c: u8| (u32::from(c) * u32::from(opacity) / 100) as u8;
    for (dst, src) in dst.iter_mut().zip(src) {
        *dst = [fade(src[2]), fade(src[1]), fade(src[0]), fade(src[3])];
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        factor: i32,
    ) {
        // The fractional-scale protocol, when present, is more precise.
        let fractional = self.window.as_ref().is_some_and(Self::uses_viewport);
        if self.is_own_surface(surface) && !fractional {
            self.set_scale(factor.max(1) as u32 * 120);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: wl_output::Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &wl_surface::WlSurface,
        output: &wl_output::WlOutput,
    ) {
        if self.is_own_surface(surface)
            && let Some(window) = &mut self.window
        {
            let first = window.output.replace(output.clone()).is_none();
            if !first {
                return;
            }
            let name = self.outputs.info(output).and_then(|i| i.name).unwrap_or_default();
            let hint = match self.config.window.layer {
                config::Layer::Background | config::Layer::Bottom => " (underneath the windows)",
                config::Layer::Top | config::Layer::Overlay => "",
            };
            eprintln!("lhm: shown on {name}{hint}; settings: {}", self.config_path.display());
        }
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &wl_surface::WlSurface,
        _: &wl_output::WlOutput,
    ) {
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        // Usually the output went away (unplugged, powered off). Drop the
        // surface; the next refresh creates a fresh one.
        self.close_gadget();
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &LayerSurface,
        configure: LayerSurfaceConfigure,
        _serial: u32,
    ) {
        let Some(window) = &mut self.window else { return };
        // A zero dimension means "pick your own".
        let pick = |given: u32, wanted: u32| if given == 0 { wanted } else { given };
        window.size = Some((
            pick(configure.new_size.0, window.requested.0),
            pick(configure.new_size.1, window.requested.1),
        ));
        self.draw();
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        // The monitor the gadget belongs on came back: move there.
        let wanted = &self.config.window.output;
        let name = self.outputs.info(&output).and_then(|i| i.name);
        if !wanted.is_empty() && name.as_ref() == Some(wanted) && self.window.is_some() {
            self.close_gadget();
            self.refresh();
        }
    }

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability != Capability::Pointer || self.pointer.is_some() {
            return;
        }
        let cursor_surface = self.compositor.create_surface(qh);
        let themed = self.seats.get_pointer_with_theme::<_, ()>(
            qh,
            &seat,
            self.shm.wl_shm(),
            cursor_surface,
            ThemeSpec::default(),
        );
        match themed {
            Ok(themed) => {
                // Relative motion makes dragging independent of the surface
                // moving under the pointer.
                let relative =
                    self.relative_pointers.get_relative_pointer(themed.pointer(), qh).ok();
                self.pointer = Some(Pointer { themed, relative });
            }
            Err(e) => eprintln!("lhm: cannot use the pointer: {e}"),
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: wl_seat::WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Pointer {
            if let Some(relative) = self.pointer.take().and_then(|pointer| pointer.relative) {
                relative.destroy();
            }
            self.drag = None;
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(
        &mut self,
        conn: &Connection,
        _: &QueueHandle<Self>,
        pointer: &wl_pointer::WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if self.menu.as_ref().is_some_and(|m| *m.popup.wl_surface() == event.surface) {
                if matches!(event.kind, PointerEventKind::Enter { .. }) {
                    self.set_cursor(conn, CursorIcon::Default);
                }
                self.menu_event(event);
                continue;
            }
            if !self.is_own_surface(&event.surface) {
                continue;
            }
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.set_cursor(conn, self.hover_cursor(event.position.0));
                }
                PointerEventKind::Press { button: BTN_LEFT, .. } => {
                    self.menu = None;
                    if self.last_click.take().is_some_and(|t| t.elapsed() < DOUBLE_CLICK) {
                        self.toggle_main_window();
                        continue;
                    }
                    self.last_click = Some(Instant::now());
                    if let Some(kind) = self.drag_kind(event.position.0) {
                        self.drag = Some(Drag { kind, last: event.position, moved: false });
                        if kind == DragKind::Move {
                            self.set_cursor(conn, CursorIcon::Grabbing);
                        }
                    }
                }
                PointerEventKind::Press { button: BTN_RIGHT, serial, .. } => {
                    self.finish_drag();
                    self.menu = None;
                    let seat = pointer.data::<PointerData<()>>().map(|d| d.seat().clone());
                    if let Some(seat) = seat {
                        self.open_menu(event.position, &seat, serial);
                    }
                }
                PointerEventKind::Release { button: BTN_LEFT, .. } => {
                    if self.drag.as_ref().is_some_and(|d| d.moved) {
                        self.last_click = None;
                    }
                    self.finish_drag();
                    self.set_cursor(conn, self.hover_cursor(event.position.0));
                }
                PointerEventKind::Leave { .. } => self.finish_drag(),
                PointerEventKind::Motion { .. } => {
                    // Fallback for compositors without relative-pointer:
                    // surface-local positions shift as the surface moves, so
                    // this is less smooth than the relative path below.
                    let has_relative = self.pointer.as_ref().is_some_and(|p| p.relative.is_some());
                    match &self.drag {
                        None => self.set_cursor(conn, self.hover_cursor(event.position.0)),
                        Some(drag) if !has_relative => {
                            let last = drag.last;
                            self.drag_by(event.position.0 - last.0, event.position.1 - last.1);
                        }
                        Some(_) => {}
                    }
                }
                _ => {}
            }
        }
    }
}

/// Required to bind the xdg shell for popups; there are no toplevel windows.
impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &XdgWindow) {}

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &XdgWindow,
        _: WindowConfigure,
        _: u32,
    ) {
    }
}

impl PopupHandler for App {
    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup, _: PopupConfigure) {
        if let Some(menu) = self.menu.as_mut().filter(|m| m.popup == *popup) {
            menu.configured = true;
            self.draw_menu();
        }
    }

    fn done(&mut self, _: &Connection, _: &QueueHandle<Self>, popup: &Popup) {
        if self.menu.as_ref().is_some_and(|m| m.popup == *popup) {
            self.menu = None;
        }
    }
}

impl RelativePointerHandler for App {
    fn relative_pointer_motion(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpRelativePointerV1,
        _: &wl_pointer::WlPointer,
        event: RelativeMotionEvent,
    ) {
        if self.drag.is_some() {
            self.drag_by(event.delta.0, event.delta.1);
        }
    }
}

impl App {
    fn set_cursor(&self, conn: &Connection, icon: CursorIcon) {
        if let Some(pointer) = &self.pointer {
            // Fails harmlessly when no cursor theme is installed.
            let _ = pointer.themed.set_cursor(conn, icon);
        }
    }
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

impl Dispatch<WpFractionalScaleV1, ()> for App {
    fn event(
        app: &mut Self,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            app.set_scale(scale);
        }
    }
}

delegate_noop!(App: WpViewporter);
delegate_noop!(App: WpViewport);
delegate_noop!(App: WpFractionalScaleManagerV1);
delegate_registry!(App);
delegate_dispatch2!(App);
