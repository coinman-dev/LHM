//! The main window: a tree of all sensors with their minimum and maximum, an
//! optional plot, and the menus with every setting. It runs in a process of
//! its own, fed by the background process, so it costs nothing while closed.

mod dialogs;
mod plot;

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use eframe::egui;
use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, vec2};
use lhm_core::{Group, HardwareKind, Sensor};

use crate::config::{Config, Language, Layer, PlotLocation, Rotation, TemperatureUnit, Theme};
use crate::engine::{self, History, Snapshot};
use crate::ipc::{Connection, ToDaemon, ToWindow};
use crate::prefs::Prefs;
use crate::{autostart, i18n, render, scene};
use dialogs::Dialog;

const APP_ID: &str = "io.github.coinman_dev.LHM";
const ROW: f32 = 20.0;
const COLUMN: f32 = 96.0;
const INDENT: f32 = 18.0;

/// Order of the categories below each piece of hardware.
const CATEGORIES: [&str; 9] = [
    "Voltages", "Powers", "Clocks", "Temperatures", "Load", "Fans", "Levels", "Data", "Throughput",
];

pub fn run(config_path: PathBuf, config: Config) -> Result<(), String> {
    let connection = Connection::open()
        .map_err(|e| format!("cannot reach the background process, start lhm first: {e}"))?;
    let mut viewport = egui::ViewportBuilder::default()
        .with_app_id(APP_ID)
        .with_title("LinuxHardwareMonitor")
        .with_inner_size([560.0, 760.0])
        .with_min_inner_size([320.0, 240.0]);
    if let Some(logo) = render::logo(128) {
        let icon = egui::IconData { rgba: straight(logo.data()), width: 128, height: 128 };
        viewport = viewport.with_icon(icon);
    }
    let options = eframe::NativeOptions { viewport, ..Default::default() };
    eframe::run_native(
        APP_ID,
        options,
        Box::new(move |cc| Ok(Box::new(Window::new(cc, connection, config_path, config)?))),
    )
    .map_err(|e| e.to_string())
}

/// Premultiplied to straight RGBA.
fn straight(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    for px in data.as_chunks::<4>().0 {
        let c = Color32::from_rgba_premultiplied(px[0], px[1], px[2], px[3]);
        out.extend_from_slice(&c.to_srgba_unmultiplied());
    }
    out
}

/// What the reader thread receives from the background process.
#[derive(Default)]
struct Shared {
    snapshot: Option<Snapshot>,
    history: Option<History>,
    close: bool,
}

struct Window {
    shared: Arc<Mutex<Shared>>,
    connection: Connection,
    config_path: PathBuf,
    prefs_path: PathBuf,
    mtimes: (Option<SystemTime>, Option<SystemTime>),
    config: Config,
    prefs: Prefs,
    snapshot: Snapshot,
    history: History,
    last_point: f64,
    /// Ids of collapsed nodes; remembered between runs.
    collapsed: BTreeSet<String>,
    selected: Option<String>,
    icons: HashMap<u8, egui::TextureHandle>,
    dialog: Option<Dialog>,
    /// Gadget settings edited but not written yet.
    pending: bool,
    closing: bool,
}

impl Window {
    fn new(
        cc: &eframe::CreationContext<'_>,
        mut connection: Connection,
        config_path: PathBuf,
        config: Config,
    ) -> Result<Self, String> {
        let shared = Arc::new(Mutex::new(Shared::default()));
        connection
            .listen({
                let (shared, ctx) = (shared.clone(), cc.egui_ctx.clone());
                move |message| {
                    if let Ok(mut shared) = shared.lock() {
                        match message {
                            Some(ToWindow::Snapshot(s)) => shared.snapshot = Some(s),
                            Some(ToWindow::History(h)) => shared.history = Some(h),
                            Some(ToWindow::Close) | None => shared.close = true,
                        }
                    }
                    ctx.request_repaint();
                }
            })
            .and_then(|()| connection.send(&ToDaemon::Subscribe))
            .map_err(|e| format!("cannot talk to the background process: {e}"))?;
        let prefs_path = Prefs::path_for(&config_path);
        let collapsed = cc
            .storage
            .and_then(|s| s.get_string("collapsed"))
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let mut window = Self {
            shared,
            connection,
            mtimes: (None, None),
            prefs: Prefs::load(&prefs_path).unwrap_or_default(),
            config_path,
            prefs_path,
            config,
            snapshot: Snapshot::default(),
            history: History::new(),
            last_point: 0.0,
            collapsed,
            selected: None,
            icons: HashMap::new(),
            dialog: None,
            pending: false,
            closing: false,
        };
        window.mtimes = window.current_mtimes();
        window.apply_theme(&cc.egui_ctx);
        Ok(window)
    }

    fn t(&self, key: &'static str) -> &'static str {
        i18n::tr(self.config.russian(), key)
    }

    fn apply_theme(&self, ctx: &egui::Context) {
        ctx.set_theme(match self.config.main.theme {
            Theme::System => egui::ThemePreference::System,
            Theme::Dark => egui::ThemePreference::Dark,
            Theme::Light => egui::ThemePreference::Light,
        });
    }

    fn current_mtimes(&self) -> (Option<SystemTime>, Option<SystemTime>) {
        let mtime = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
        (mtime(&self.config_path), mtime(&self.prefs_path))
    }

    fn send(&mut self, message: ToDaemon) {
        // A dead connection closes the window through the reader thread.
        let _ = self.connection.send(&message);
    }

    fn change(&mut self, ctx: &egui::Context, change: impl FnOnce(&mut Config)) {
        match Config::update(&self.config_path, change) {
            Ok(config) => {
                self.config = config;
                self.apply_theme(ctx);
                self.send(ToDaemon::Reload);
            }
            Err(e) => {
                let text = format!("{}: {e}", self.config_path.display());
                self.dialog = Some(Dialog::Error(text));
            }
        }
        self.mtimes = self.current_mtimes();
    }

    fn change_prefs(&mut self, change: impl FnOnce(&mut Prefs)) {
        match Prefs::update(&self.prefs_path, change) {
            Ok(prefs) => {
                self.prefs = prefs;
                self.send(ToDaemon::Reload);
            }
            Err(e) => {
                let text = format!("{}: {e}", self.prefs_path.display());
                self.dialog = Some(Dialog::Error(text));
            }
        }
        self.mtimes = self.current_mtimes();
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Ok(mut shared) = self.shared.lock() else { return };
        let (history, snapshot, close) = (shared.history.take(), shared.snapshot.take(), shared.close);
        drop(shared);
        if let Some(history) = history {
            self.last_point =
                history.values().filter_map(|p| p.back()).map(|p| p.0).fold(0.0, f64::max);
            self.history = history;
        }
        if let Some(snapshot) = snapshot {
            engine::push_history(
                &mut self.history,
                &mut self.last_point,
                &snapshot.groups,
                snapshot.time,
                self.config.time_window_s,
            );
            self.snapshot = snapshot;
            // The gadget, the tray or an editor may have changed settings.
            let mtimes = self.current_mtimes();
            if mtimes != self.mtimes && !self.pending {
                self.mtimes = mtimes;
                if let Ok(config) = Config::load(&self.config_path) {
                    self.config = config;
                    self.apply_theme(ctx);
                }
                if let Ok(prefs) = Prefs::load(&self.prefs_path) {
                    self.prefs = prefs;
                }
            }
        }
        if close && !self.closing {
            self.closing = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }

    fn check(&mut self, ui: &mut Ui, label: &'static str, value: bool, set: fn(&mut Config, bool)) {
        let mut value = value;
        if ui.checkbox(&mut value, self.t(label)).changed() {
            let ctx = ui.ctx().clone();
            self.change(&ctx, |c| set(c, value));
        }
    }

    /// A submenu of mutually exclusive choices.
    fn choice<T: PartialEq + Copy>(
        &mut self,
        ui: &mut Ui,
        label: &'static str,
        current: T,
        options: &[(T, String)],
        set: fn(&mut Config, T),
    ) {
        let title = self.t(label);
        ui.menu_button(title, |ui| {
            for (value, text) in options {
                if ui.radio(current == *value, text).clicked() {
                    let ctx = ui.ctx().clone();
                    self.change(&ctx, |c| set(c, *value));
                    ui.close();
                }
            }
        });
    }

    fn duration(&self, seconds: u64) -> String {
        match seconds {
            s if s % 3600 == 0 => format!("{} {}", s / 3600, self.t("h")),
            s if s % 60 == 0 => format!("{} {}", s / 60, self.t("min")),
            s => format!("{s} {}", self.t("s")),
        }
    }

    fn durations(&self, list: &[u64]) -> Vec<(u64, String)> {
        list.iter().map(|s| (*s, self.duration(*s))).collect()
    }

    fn menu_bar(&mut self, ui: &mut Ui) {
        let t = {
            let russian = self.config.russian();
            move |key| i18n::tr(russian, key)
        };
        egui::MenuBar::new().ui(ui, |ui| {
            ui.menu_button(t("File"), |ui| {
                if ui.button(t("Save Report…")).clicked() {
                    self.dialog = Some(Dialog::report());
                }
                if ui.button(t("Reset Sensor Settings…")).clicked() {
                    self.dialog = Some(Dialog::ResetPrefs);
                }
                ui.separator();
                ui.menu_button(t("Hardware"), |ui| {
                    let s = self.config.sections.clone();
                    self.check(ui, "Motherboard", s.chips, |c, v| c.sections.chips = v);
                    self.check(ui, "CPU", s.cpu, |c, v| c.sections.cpu = v);
                    self.check(ui, "RAM", s.memory, |c, v| c.sections.memory = v);
                    self.check(ui, "Swap", s.swap, |c, v| c.sections.swap = v);
                    self.check(ui, "GPU", s.gpu, |c, v| c.sections.gpu = v);
                    self.check(ui, "Storage Devices", s.storage, |c, v| c.sections.storage = v);
                    let usb = self.config.storage.exclude_usb;
                    self.check(ui, "Exclude USB Devices", usb, |c, v| c.storage.exclude_usb = v);
                    self.check(ui, "Network", s.network, |c, v| c.sections.network = v);
                    self.check(ui, "Batteries", s.batteries, |c, v| c.sections.batteries = v);
                });
                ui.separator();
                if ui.button(t("Exit")).clicked() {
                    self.send(ToDaemon::Exit);
                }
            });
            ui.menu_button(t("View"), |ui| {
                if ui.button(t("Reset Min/Max")).clicked() {
                    self.send(ToDaemon::ResetMinMax);
                }
                if ui.button(t("Expand All Nodes")).clicked() {
                    self.collapsed.clear();
                }
                if ui.button(t("Collapse All Nodes")).clicked() {
                    self.collapsed = self.snapshot.groups.iter().map(|g| g.id.clone()).collect();
                }
                if ui.button(t("Reset Plot")).clicked() {
                    self.history.clear();
                    self.send(ToDaemon::ResetPlot);
                }
                ui.separator();
                let main = self.config.main.clone();
                self.check(ui, "Show Hidden Sensors", main.show_hidden, |c, v| c.main.show_hidden = v);
                self.check(ui, "Show Plot", main.show_plot, |c, v| c.main.show_plot = v);
                self.check(ui, "Show Gadget", self.config.window.show, |c, v| c.window.show = v);
                ui.separator();
                ui.menu_button(t("Columns"), |ui| {
                    self.check(ui, "Value", main.column_value, |c, v| c.main.column_value = v);
                    self.check(ui, "Min", main.column_min, |c, v| c.main.column_min = v);
                    self.check(ui, "Max", main.column_max, |c, v| c.main.column_max = v);
                });
            });
            ui.menu_button(t("Options"), |ui| self.options_menu(ui));
            ui.menu_button(t("Help"), |ui| {
                if ui.button(t("Open Config File")).clicked()
                    && let Err(e) = open_file(&self.config_path)
                {
                    self.dialog = Some(Dialog::Error(e.to_string()));
                }
                if ui.button(t("About")).clicked() {
                    self.dialog = Some(Dialog::About);
                }
            });
        });
    }

    fn options_menu(&mut self, ui: &mut Ui) {
        let t = {
            let russian = self.config.russian();
            move |key| i18n::tr(russian, key)
        };
        let app = self.config.app.clone();
        self.check(ui, "Start Minimized", app.start_minimized, |c, v| c.app.start_minimized = v);
        self.check(ui, "Minimize to Tray On Close", app.close_to_tray, |c, v| {
            c.app.close_to_tray = v;
        });
        let mut startup = autostart::enabled();
        if ui.checkbox(&mut startup, t("Run On Startup")).changed()
            && let Err(e) = autostart::set(startup)
        {
            self.dialog = Some(Dialog::Error(e.to_string()));
        }
        ui.separator();
        if ui.button(t("Gadget…")).clicked() {
            self.dialog = Some(Dialog::Gadget);
        }
        ui.separator();
        let languages = [
            (Language::Auto, t("Automatic").to_owned()),
            (Language::En, "English".to_owned()),
            (Language::Ru, "Русский".to_owned()),
        ];
        self.choice(ui, "Language", self.config.language, &languages, |c, v| c.language = v);
        let units = [
            (TemperatureUnit::Celsius, t("Celsius").to_owned()),
            (TemperatureUnit::Fahrenheit, t("Fahrenheit").to_owned()),
        ];
        self.choice(ui, "Temperature Unit", self.config.temperature_unit, &units, |c, v| {
            c.temperature_unit = v;
        });
        let themes = [
            (Theme::System, t("System").to_owned()),
            (Theme::Dark, t("Dark").to_owned()),
            (Theme::Light, t("Light").to_owned()),
        ];
        self.choice(ui, "Theme", self.config.main.theme, &themes, |c, v| c.main.theme = v);
        let places = [
            (PlotLocation::Bottom, t("Bottom").to_owned()),
            (PlotLocation::Right, t("Right").to_owned()),
        ];
        self.choice(ui, "Plot Location", self.config.main.plot_location, &places, |c, v| {
            c.main.plot_location = v;
        });
        let strokes: Vec<(u8, String)> = (1..=4).map(|n| (n, format!("{n} pt"))).collect();
        self.choice(ui, "Stroke Thickness", self.config.main.plot_stroke, &strokes, |c, v| {
            c.main.plot_stroke = v;
        });
        ui.separator();
        self.check(ui, "Log Sensors", self.config.logging.enabled, |c, v| c.logging.enabled = v);
        if ui.button(t("Log Settings…")).clicked() {
            self.dialog = Some(Dialog::Log(self.config.logging.directory.clone()));
        }
        let rotations = [
            (Rotation::Session, t("Per Session").to_owned()),
            (Rotation::Daily, t("Daily").to_owned()),
        ];
        self.choice(ui, "File Rotation", self.config.logging.rotation, &rotations, |c, v| {
            c.logging.rotation = v;
        });
        let list =
            self.durations(&[1, 2, 5, 10, 30, 60, 120, 300, 600, 1800, 3600, 7200, 21_600]);
        self.choice(ui, "Logging Interval", self.config.logging.interval_s, &list, |c, v| {
            c.logging.interval_s = v;
        });
        ui.separator();
        let mut list = vec![(250, format!("250 {}", t("ms"))), (500, format!("500 {}", t("ms")))];
        list.extend([1u64, 2, 5, 10].map(|s| (s * 1000, self.duration(s))));
        self.choice(ui, "Update Interval", self.config.interval_ms, &list, |c, v| c.interval_ms = v);
        let list =
            self.durations(&[30, 60, 120, 300, 600, 1800, 3600, 7200, 21_600, 43_200, 86_400]);
        self.choice(ui, "Sensor Values Time Window", self.config.time_window_s, &list, |c, v| {
            c.time_window_s = v;
        });
        ui.separator();
        ui.menu_button(t("Remote Web Server"), |ui| {
            self.check(ui, "Run", self.config.web.enabled, |c, v| c.web.enabled = v);
            if ui.button(t("Web Server Settings…")).clicked() {
                self.dialog = Some(Dialog::Web(self.config.web.clone()));
            }
        });
    }

    fn icon(&mut self, ctx: &egui::Context, kind: HardwareKind) -> Option<egui::TextureId> {
        if let std::collections::hash_map::Entry::Vacant(slot) = self.icons.entry(kind as u8) {
            let size = 48;
            let pixmap = render::hardware_icon(kind, size)?;
            let image = egui::ColorImage::from_rgba_premultiplied(
                [size as usize, size as usize],
                pixmap.data(),
            );
            let name = format!("icon-{kind:?}");
            slot.insert(ctx.load_texture(name, image, egui::TextureOptions::LINEAR));
        }
        self.icons.get(&(kind as u8)).map(egui::TextureHandle::id)
    }

    /// Sensors to plot with their colors.
    fn plotted(&self) -> Vec<(&Group, &Sensor, Color32)> {
        let mut n = 0;
        let mut out = Vec::new();
        for group in &self.snapshot.groups {
            for sensor in group.sensors.iter().filter(|s| self.prefs.in_plot(s)) {
                let color = self.prefs.color(sensor).map_or_else(
                    || plot::PALETTE[n % plot::PALETTE.len()],
                    |c| Color32::from_rgb(c.0[0], c.0[1], c.0[2]),
                );
                n += 1;
                out.push((group, sensor, color));
            }
        }
        out
    }

    fn tree(&mut self, ui: &mut Ui) {
        if self.snapshot.groups.is_empty() {
            ui.centered_and_justified(|ui| ui.label(self.t("Waiting for sensors…")));
            return;
        }
        let colors: HashMap<String, Color32> =
            self.plotted().into_iter().map(|(_, s, c)| (s.id.clone(), c)).collect();
        self.header(ui);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::ZERO;
            let groups = self.snapshot.groups.clone();
            let mut line = 0;
            for group in &groups {
                let hidden = self.prefs.group_hidden(group);
                if hidden && !self.config.main.show_hidden {
                    continue;
                }
                self.group_row(ui, group, hidden, &mut line);
                if self.collapsed.contains(&group.id) {
                    continue;
                }
                for category in CATEGORIES {
                    let sensors: Vec<&Sensor> = group
                        .sensors
                        .iter()
                        .filter(|s| s.value.category() == category)
                        .filter(|s| self.config.main.show_hidden || !self.prefs.hidden(s))
                        .collect();
                    if sensors.is_empty() {
                        continue;
                    }
                    let id = format!("{}/{category}", group.id);
                    self.category_row(ui, category, &id, &mut line);
                    if self.collapsed.contains(&id) {
                        continue;
                    }
                    for sensor in sensors {
                        self.sensor_row(ui, sensor, hidden, &colors, &mut line);
                    }
                }
            }
        });
    }

    fn columns(&self) -> Vec<&'static str> {
        let main = &self.config.main;
        [(main.column_value, "Value"), (main.column_min, "Min"), (main.column_max, "Max")]
            .into_iter()
            .filter_map(|(shown, name)| shown.then_some(name))
            .collect()
    }

    fn header(&self, ui: &mut Ui) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW + 2.0), Sense::hover());
        let color = ui.visuals().weak_text_color();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let painter = ui.painter();
        let left = rect.left_center() + vec2(8.0, 0.0);
        painter.text(left, egui::Align2::LEFT_CENTER, self.t("Sensor"), font.clone(), color);
        let columns = self.columns();
        for (i, column) in columns.iter().enumerate() {
            let x = rect.right() - SCROLLBAR - COLUMN * (columns.len() - 1 - i) as f32;
            let at = egui::pos2(x, rect.center().y);
            let text = i18n::tr(self.config.russian(), column);
            painter.text(at, egui::Align2::RIGHT_CENTER, text, font.clone(), color);
        }
        painter.hline(rect.x_range(), rect.bottom(), ui.visuals().widgets.noninteractive.bg_stroke);
    }

    /// Allocate a row and paint its background. Returns the row's rectangle.
    fn row(&self, ui: &mut Ui, id: &str, line: &mut usize) -> (Rect, egui::Response) {
        let size = vec2(ui.available_width(), ROW);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let response = ui.interact(rect, ui.scope_id().with(id), Sense::click());
        *line += 1;
        let visuals = ui.visuals();
        let fill = if self.selected.as_deref() == Some(id) {
            visuals.selection.bg_fill.gamma_multiply(0.5)
        } else if response.hovered() {
            visuals.widgets.hovered.weak_bg_fill.gamma_multiply(0.6)
        } else if (*line).is_multiple_of(2) {
            visuals.faint_bg_color
        } else {
            Color32::TRANSPARENT
        };
        ui.painter().rect_filled(rect, 0.0, fill);
        (rect, response)
    }

    fn toggle(&mut self, id: &str) {
        if !self.collapsed.remove(id) {
            self.collapsed.insert(id.to_owned());
        }
    }

    /// Paint the expand triangle; clicking the row's left part toggles it.
    fn triangle(&mut self, ui: &mut Ui, rect: Rect, x: f32, id: &str, response: &egui::Response) {
        let center = egui::pos2(x + 6.0, rect.center().y);
        let open = !self.collapsed.contains(id);
        let points = if open {
            vec![center + vec2(-4.0, -2.0), center + vec2(4.0, -2.0), center + vec2(0.0, 3.5)]
        } else {
            vec![center + vec2(-2.0, -4.0), center + vec2(3.5, 0.0), center + vec2(-2.0, 4.0)]
        };
        let color = ui.visuals().weak_text_color();
        ui.painter().add(egui::Shape::convex_polygon(points, color, egui::Stroke::NONE));
        let on_triangle = response.interact_pointer_pos().is_some_and(|p| p.x < x + 14.0);
        if response.double_clicked() || (response.clicked() && on_triangle) {
            self.toggle(id);
        }
    }

    fn group_row(&mut self, ui: &mut Ui, group: &Group, hidden: bool, line: &mut usize) {
        let (rect, response) = self.row(ui, &group.id, line);
        self.triangle(ui, rect, rect.left() + 6.0, &group.id, &response);
        let icon = Rect::from_center_size(
            egui::pos2(rect.left() + 32.0, rect.center().y),
            Vec2::splat(16.0),
        );
        let uv = Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0));
        if let Some(texture) = self.icon(ui.ctx(), group.kind) {
            let tint = if hidden { Color32::from_white_alpha(90) } else { Color32::WHITE };
            ui.painter().image(texture, icon, uv, tint);
        }
        let color = if hidden { ui.visuals().weak_text_color() } else { ui.visuals().strong_text_color() };
        let at = egui::pos2(rect.left() + 46.0, rect.center().y);
        let font = egui::TextStyle::Body.resolve(ui.style());
        let name = self.prefs.group_name(group).to_owned();
        ui.painter().text(at, egui::Align2::LEFT_CENTER, name, font, color);
        if response.clicked() || response.secondary_clicked() {
            self.selected = Some(group.id.clone());
        }
        response.context_menu(|ui| {
            if ui.button(self.t("Rename")).clicked() {
                self.dialog = Some(Dialog::Rename {
                    id: group.id.clone(),
                    hardware: true,
                    text: self.prefs.group_name(group).to_owned(),
                });
            }
            let label = if hidden { self.t("Unhide") } else { self.t("Hide") };
            if ui.button(label).clicked() {
                self.change_prefs(|p| p.hardware.entry(group.id.clone()).or_default().hidden = !hidden);
            }
            ui.separator();
            let mut set_all = None;
            if ui.button(self.t("Show All in Gadget")).clicked() {
                set_all = Some(Some(true));
            }
            if ui.button(self.t("Remove All from Gadget")).clicked() {
                set_all = Some(Some(false));
            }
            if ui.button(self.t("Gadget Defaults")).clicked() {
                set_all = Some(None);
            }
            if let Some(gadget) = set_all {
                self.change_prefs(|p| {
                    for sensor in &group.sensors {
                        p.sensors.entry(sensor.id.clone()).or_default().gadget = gadget;
                    }
                });
            }
        });
    }

    fn category_row(&mut self, ui: &mut Ui, category: &'static str, id: &str, line: &mut usize) {
        let (rect, response) = self.row(ui, id, line);
        let x = rect.left() + 6.0 + INDENT;
        self.triangle(ui, rect, x, id, &response);
        let at = egui::pos2(x + 18.0, rect.center().y);
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter().text(at, egui::Align2::LEFT_CENTER, self.t(category), font, ui.visuals().weak_text_color());
        if response.clicked() {
            self.selected = Some(id.to_owned());
        }
    }

    fn sensor_row(
        &mut self,
        ui: &mut Ui,
        sensor: &Sensor,
        group_hidden: bool,
        colors: &HashMap<String, Color32>,
        line: &mut usize,
    ) {
        let (rect, response) = self.row(ui, &sensor.id, line);
        let hidden = self.prefs.hidden(sensor);
        let mut x = rect.left() + 6.0 + INDENT * 2.0;
        if self.config.main.show_plot {
            let at = Rect::from_min_size(egui::pos2(x, rect.top()), vec2(18.0, ROW));
            let mut plot = self.prefs.in_plot(sensor);
            if ui.put(at, egui::Checkbox::without_text(&mut plot)).changed() {
                self.change_prefs(|p| p.sensors.entry(sensor.id.clone()).or_default().plot = plot);
            }
            if let Some(color) = colors.get(&sensor.id) {
                let swatch = Rect::from_min_size(egui::pos2(x + 21.0, rect.top() + 3.0), vec2(3.0, ROW - 6.0));
                ui.painter().rect_filled(swatch, 1.0, *color);
            }
            x += 30.0;
        }
        let color = if hidden || group_hidden {
            ui.visuals().weak_text_color()
        } else {
            ui.visuals().widgets.hovered.text_color()
        };
        let font = egui::TextStyle::Body.resolve(ui.style());
        let columns = self.columns();
        let units = self.config.units();
        let range = self.snapshot.range.get(&sensor.id);
        let mut clip = rect;
        clip.set_right(rect.right() - SCROLLBAR - COLUMN * columns.len() as f32 + 12.0);
        ui.painter().with_clip_rect(clip.intersect(ui.clip_rect())).text(
            egui::pos2(x, rect.center().y),
            egui::Align2::LEFT_CENTER,
            self.prefs.name(sensor),
            font.clone(),
            color,
        );
        for (i, column) in columns.iter().enumerate() {
            let text = match (*column, range) {
                ("Value", _) => scene::text(sensor.value, units),
                ("Min", Some(r)) => scene::text(sensor.value.with_number(r.0), units),
                ("Max", Some(r)) => scene::text(sensor.value.with_number(r.1), units),
                _ => String::new(),
            };
            let x = rect.right() - SCROLLBAR - COLUMN * (columns.len() - 1 - i) as f32;
            let at = egui::pos2(x, rect.center().y);
            ui.painter().text(at, egui::Align2::RIGHT_CENTER, text, font.clone(), color);
        }
        if response.clicked() || response.secondary_clicked() {
            self.selected = Some(sensor.id.clone());
        }
        response.context_menu(|ui| self.sensor_menu(ui, sensor, hidden));
    }

    fn sensor_menu(&mut self, ui: &mut Ui, sensor: &Sensor, hidden: bool) {
        let id = sensor.id.clone();
        if ui.button(self.t("Rename")).clicked() {
            self.dialog = Some(Dialog::Rename {
                id: id.clone(),
                hardware: false,
                text: self.prefs.name(sensor).to_owned(),
            });
        }
        let label = if hidden { self.t("Unhide") } else { self.t("Hide") };
        if ui.button(label).clicked() {
            self.change_prefs(|p| p.sensors.entry(id.clone()).or_default().hidden = !hidden);
        }
        ui.separator();
        let mut gadget = self.prefs.in_gadget(sensor);
        if ui.checkbox(&mut gadget, self.t("Show in Gadget")).changed() {
            let choice = (gadget != sensor.gadget).then_some(gadget);
            self.change_prefs(|p| p.sensors.entry(id.clone()).or_default().gadget = choice);
        }
        let mut tray = self.prefs.in_tray(sensor);
        if ui.checkbox(&mut tray, self.t("Show in Tray")).changed() {
            self.change_prefs(|p| p.sensors.entry(id.clone()).or_default().tray = tray);
        }
        let mut plot = self.prefs.in_plot(sensor);
        if ui.checkbox(&mut plot, self.t("Show in Plot")).changed() {
            self.change_prefs(|p| p.sensors.entry(id.clone()).or_default().plot = plot);
        }
        ui.separator();
        if ui.button(self.t("Pen Color…")).clicked() {
            let color = self.prefs.color(sensor).map_or([255, 255, 255], |c| [c.0[0], c.0[1], c.0[2]]);
            self.dialog = Some(Dialog::Color { id: id.clone(), color });
        }
        if ui.button(self.t("Reset Pen Color")).clicked() {
            self.change_prefs(|p| p.sensors.entry(id.clone()).or_default().color = None);
        }
    }

    fn plot(&mut self, ui: &mut Ui) {
        let plotted = self.plotted();
        if plotted.is_empty() {
            let hint = self.t("Select sensors for the plot with the checkboxes in the list.");
            ui.centered_and_justified(|ui| ui.label(RichText::new(hint).weak()));
            return;
        }
        let lines: Vec<plot::Line> = plotted
            .into_iter()
            .map(|(group, sensor, color)| plot::Line {
                name: format!("{} · {}", self.prefs.name(sensor), self.prefs.group_name(group)),
                value: sensor.value,
                points: self.history.get(&sensor.id),
                color,
            })
            .collect();
        plot::show(
            ui,
            &lines,
            self.snapshot.time,
            self.config.time_window_s as f64,
            f32::from(self.config.main.plot_stroke),
            self.config.units(),
            |seconds| self.duration(seconds),
        );
    }
}

/// Space kept free at the right for the scroll bar.
const SCROLLBAR: f32 = 16.0;

pub(super) fn open_file(path: &std::path::Path) -> std::io::Result<()> {
    std::process::Command::new("xdg-open").arg(path).spawn().map(|_| ())
}

/// Whether a gadget layer lies above normal windows.
pub(super) fn layer_label(layer: Layer) -> &'static str {
    match layer {
        Layer::Background => "Desktop, below icons",
        Layer::Bottom => "Desktop, below windows",
        Layer::Top => "Above windows",
        Layer::Overlay => "Above everything",
    }
}

impl eframe::App for Window {
    fn logic(&mut self, ctx: &egui::Context, _: &mut eframe::Frame) {
        self.receive(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && !self.closing {
            self.closing = true;
            if !self.config.app.close_to_tray {
                self.send(ToDaemon::Exit);
            }
        }
    }

    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        egui::Panel::top("menu").show(ui, |ui| self.menu_bar(ui));
        if self.config.main.show_plot {
            match self.config.main.plot_location {
                PlotLocation::Bottom => {
                    egui::Panel::bottom("plot-bottom")
                        .resizable(true)
                        .default_size(240.0)
                        .size_range(100.0..=2000.0)
                        .show(ui, |ui| self.plot(ui));
                }
                PlotLocation::Right => {
                    egui::Panel::right("plot-right")
                        .resizable(true)
                        .default_size(420.0)
                        .size_range(160.0..=4000.0)
                        .show(ui, |ui| self.plot(ui));
                }
            }
        }
        let frame = egui::Frame::central_panel(ui.style()).inner_margin(0.0);
        egui::CentralPanel::default().frame(frame).show(ui, |ui| self.tree(ui));
        self.dialogs(ui.ctx().clone());
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        if let Ok(text) = serde_json::to_string(&self.collapsed) {
            storage.set_string("collapsed", text);
        }
    }
}
