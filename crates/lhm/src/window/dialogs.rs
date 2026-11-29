//! Dialogs of the main window.

use eframe::egui;
use egui::{DragValue, Grid, RichText, TextEdit, Ui};

use super::{Window, layer_label, open_file};
use crate::config::{Anchor, Color, Config, Layer, Style, Web};
use crate::i18n;
use crate::prefs::Prefs;
use crate::report;

pub enum Dialog {
    About,
    Error(String),
    Saved(std::path::PathBuf),
    ResetPrefs,
    Gadget,
    Rename { id: String, hardware: bool, text: String },
    Color { id: String, color: [u8; 3] },
    Report(String),
    Log(String),
    Web(Web),
}

impl Dialog {
    pub fn report() -> Self {
        let path = crate::config::home().join("LHM.Report.txt");
        Dialog::Report(path.to_string_lossy().into_owned())
    }
}

/// What a dialog asks for after being shown.
enum Outcome {
    Keep,
    Close,
    Replace(Dialog),
}

impl Window {
    pub(super) fn dialogs(&mut self, ctx: egui::Context) {
        let Some(mut dialog) = self.dialog.take() else { return };
        if matches!(dialog, Dialog::Gadget) {
            // Not modal, so the gadget can be watched and moved meanwhile.
            let mut open = true;
            egui::Window::new(self.t("Gadget"))
                .id(egui::Id::unique("gadget-settings"))
                .open(&mut open)
                .collapsible(false)
                .resizable(false)
                .show(&ctx, |ui| self.gadget_dialog(ui));
            if !open {
                self.write_gadget(&ctx);
            } else if self.dialog.is_none() {
                self.dialog = Some(Dialog::Gadget);
            }
            return;
        }
        let modal = egui::Modal::new(egui::Id::unique("dialog")).show(&ctx, |ui| {
            ui.set_min_width(320.0);
            ui.set_max_width(480.0);
            self.dialog_contents(ui, &mut dialog)
        });
        let outcome = if modal.should_close() { Outcome::Close } else { modal.inner };
        match outcome {
            // Saving may have failed and put an error up.
            _ if self.dialog.is_some() => {}
            Outcome::Keep => self.dialog = Some(dialog),
            Outcome::Replace(next) => self.dialog = Some(next),
            Outcome::Close => {}
        }
    }

    /// OK and Cancel; Enter confirms. `Some(true)` for OK.
    fn buttons(&self, ui: &mut Ui) -> Option<bool> {
        ui.add_space(8.0);
        let enter = ui.input(|i| i.key_pressed(egui::Key::Enter));
        let mut result = enter.then_some(true);
        ui.horizontal(|ui| {
            if ui.button(self.t("OK")).clicked() {
                result = Some(true);
            }
            if ui.button(self.t("Cancel")).clicked() {
                result = Some(false);
            }
        });
        result
    }

    fn dialog_contents(&mut self, ui: &mut Ui, dialog: &mut Dialog) -> Outcome {
        let close = |ui: &mut Ui, label: &str| {
            ui.add_space(8.0);
            if ui.button(label).clicked() { Outcome::Close } else { Outcome::Keep }
        };
        match dialog {
            Dialog::Gadget => Outcome::Close,
            Dialog::About => {
                ui.heading("LinuxHardwareMonitor");
                ui.label(self.t("Hardware sensors monitor for Linux"));
                ui.label(format!("{} {}", self.t("Version"), env!("CARGO_PKG_VERSION")));
                ui.add_space(6.0);
                ui.label(format!("{}: {}", self.t("Config"), self.config_path.display()));
                close(ui, self.t("Close"))
            }
            Dialog::Error(text) => {
                ui.heading(self.t("Error"));
                ui.label(text.as_str());
                close(ui, self.t("Close"))
            }
            Dialog::Saved(path) => {
                ui.heading(self.t("Saved"));
                if ui.link(path.to_string_lossy()).clicked() {
                    let _ = open_file(path);
                }
                close(ui, self.t("Close"))
            }
            Dialog::ResetPrefs => {
                ui.label(self.t(
                    "Names, visibility, colors, gadget and tray choices of all sensors will be reset.",
                ));
                ui.add_space(8.0);
                let mut outcome = Outcome::Keep;
                ui.horizontal(|ui| {
                    if ui.button(self.t("Reset")).clicked() {
                        self.change_prefs(|p| *p = Prefs::default());
                        outcome = Outcome::Close;
                    }
                    if ui.button(self.t("Cancel")).clicked() {
                        outcome = Outcome::Close;
                    }
                });
                outcome
            }
            Dialog::Rename { id, hardware, text } => {
                ui.heading(self.t("Rename"));
                let edit = ui.add(TextEdit::singleline(text).desired_width(f32::INFINITY));
                if !edit.has_focus() && !edit.lost_focus() {
                    edit.request_focus();
                }
                ui.label(RichText::new(self.t("Empty restores the original name.")).weak());
                match self.buttons(ui) {
                    Some(true) => {
                        let name = text.trim();
                        let original = self.original_name(id);
                        let name = (!name.is_empty() && original.as_deref() != Some(name))
                            .then(|| name.to_owned());
                        if *hardware {
                            self.change_prefs(|p| p.hardware.entry(id.clone()).or_default().name = name);
                        } else {
                            self.change_prefs(|p| p.sensors.entry(id.clone()).or_default().name = name);
                        }
                        Outcome::Close
                    }
                    Some(false) => Outcome::Close,
                    None => Outcome::Keep,
                }
            }
            Dialog::Color { id, color } => {
                ui.heading(self.t("Pen Color"));
                ui.color_edit_button_srgb(color);
                match self.buttons(ui) {
                    Some(true) => {
                        let color = Color([color[0], color[1], color[2], 255]);
                        self.change_prefs(|p| {
                            p.sensors.entry(id.clone()).or_default().color = Some(color);
                        });
                        Outcome::Close
                    }
                    Some(false) => Outcome::Close,
                    None => Outcome::Keep,
                }
            }
            Dialog::Report(path) => {
                ui.heading(self.t("Save Report…").trim_end_matches('…'));
                ui.add(TextEdit::singleline(path).desired_width(f32::INFINITY));
                match self.buttons(ui) {
                    Some(true) => {
                        let text = report::full(&self.snapshot, self.config.units());
                        let target = match path.trim().strip_prefix("~/") {
                            Some(rest) => crate::config::home().join(rest),
                            None => std::path::PathBuf::from(path.trim()),
                        };
                        Outcome::Replace(match std::fs::write(&target, text) {
                            Ok(()) => Dialog::Saved(target),
                            Err(e) => Dialog::Error(format!("{}: {e}", target.display())),
                        })
                    }
                    Some(false) => Outcome::Close,
                    None => Outcome::Keep,
                }
            }
            Dialog::Log(directory) => {
                ui.heading(self.t("Log Settings"));
                ui.label(self.t("Folder (empty = default)"));
                ui.add(TextEdit::singleline(directory).desired_width(f32::INFINITY));
                if ui.link(self.config.logging.path().to_string_lossy()).clicked() {
                    let _ = open_file(&self.config.logging.path());
                }
                match self.buttons(ui) {
                    Some(true) => {
                        let directory = directory.trim().to_owned();
                        self.change(&ui.ctx().clone(), |c| c.logging.directory = directory);
                        Outcome::Close
                    }
                    Some(false) => Outcome::Close,
                    None => Outcome::Keep,
                }
            }
            Dialog::Web(web) => self.web_dialog(ui, web),
        }
    }

    fn original_name(&self, id: &str) -> Option<String> {
        self.snapshot.groups.iter().find_map(|g| {
            if g.id == id {
                return Some(g.name.clone());
            }
            g.sensors.iter().find(|s| s.id == id).map(|s| s.name.clone())
        })
    }

    fn web_dialog(&mut self, ui: &mut Ui, web: &mut Web) -> Outcome {
        ui.heading(self.t("Web Server Settings"));
        Grid::new("web").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            ui.label(self.t("Address"));
            ui.vertical(|ui| {
                ui.add(TextEdit::singleline(&mut web.address).desired_width(180.0));
                ui.horizontal(|ui| {
                    if ui.small_button(self.t("This computer only")).clicked() {
                        web.address = "127.0.0.1".to_owned();
                    }
                    if ui.small_button(self.t("All interfaces")).clicked() {
                        web.address = "0.0.0.0".to_owned();
                    }
                });
            });
            ui.end_row();
            ui.label(self.t("Port"));
            ui.add(DragValue::new(&mut web.port).range(1..=65535));
            ui.end_row();
            ui.label(self.t("User"));
            ui.add(TextEdit::singleline(&mut web.user).desired_width(180.0));
            ui.end_row();
            ui.label(self.t("Password"));
            ui.add(TextEdit::singleline(&mut web.password).password(true).desired_width(180.0));
            ui.end_row();
        });
        let note = self.t(
            "Authentication is active when both user and password are set. It is sent unencrypted.",
        );
        ui.label(RichText::new(note).weak());
        let local = web.address.starts_with("127.") || web.address == "localhost" || web.address == "::1";
        if !local && (web.user.is_empty() || web.password.is_empty()) {
            let warning = self.t("Anyone on the network can see the sensors.");
            ui.label(RichText::new(warning).color(ui.visuals().warn_fg_color));
        }
        let host = if web.address == "0.0.0.0" { "127.0.0.1" } else { &web.address };
        ui.hyperlink(format!("http://{host}:{}/", web.port));
        match self.buttons(ui) {
            Some(true) => {
                let enabled = self.config.web.enabled;
                let web = Web { enabled, ..web.clone() };
                self.change(&ui.ctx().clone(), |c| c.web = web);
                Outcome::Close
            }
            Some(false) => Outcome::Close,
            None => Outcome::Keep,
        }
    }

    /// Every gadget setting; applied immediately.
    fn gadget_dialog(&mut self, ui: &mut Ui) {
        let t = {
            let russian = self.config.russian();
            move |key| i18n::tr(russian, key)
        };
        let mut new: Config = self.config.clone();
        // Dragging a value or picking a color changes it every frame; the
        // file is only written once the mouse button is released.
        let mut live = false;
        Grid::new("gadget").num_columns(2).spacing([12.0, 6.0]).show(ui, |ui| {
            let w = &mut new.window;
            ui.label("");
            ui.checkbox(&mut w.show, t("Show Gadget"));
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut w.hardware_names, t("Hardware Names"));
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut new.cpu.core_clocks, t("CPU Core Clocks"));
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut w.locked, t("Lock Position and Size"));
            ui.end_row();
            ui.label("");
            ui.checkbox(&mut w.click_through, t("Click-Through"));
            ui.end_row();

            ui.label(t("Layer"));
            egui::ComboBox::from_id_salt("layer").width(200.0).selected_text(t(layer_label(w.layer))).show_ui(
                ui,
                |ui| {
                    for layer in [Layer::Background, Layer::Bottom, Layer::Top, Layer::Overlay] {
                        ui.selectable_value(&mut w.layer, layer, t(layer_label(layer)));
                    }
                },
            );
            ui.end_row();

            ui.label(t("Monitor"));
            let shown = if w.output.is_empty() { t("Automatic").to_owned() } else { w.output.clone() };
            egui::ComboBox::from_id_salt("output").width(200.0).selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut w.output, String::new(), t("Automatic"));
                for name in monitors() {
                    ui.selectable_value(&mut w.output, name.clone(), name);
                }
            });
            ui.end_row();

            ui.label(t("Corner"));
            let anchors = [
                (Anchor::TopLeft, t("Top left")),
                (Anchor::TopRight, t("Top right")),
                (Anchor::BottomLeft, t("Bottom left")),
                (Anchor::BottomRight, t("Bottom right")),
            ];
            let shown = anchors.iter().find(|a| a.0 == w.anchor).map_or("", |a| a.1);
            egui::ComboBox::from_id_salt("anchor").width(200.0).selected_text(shown).show_ui(ui, |ui| {
                for (anchor, label) in anchors {
                    ui.selectable_value(&mut w.anchor, anchor, label);
                }
            });
            ui.end_row();

            ui.label(t("Width"));
            live |= settling(&ui.add(DragValue::new(&mut w.width).range(80..=4000).suffix(" px")));
            ui.end_row();
            ui.label(t("Opacity"));
            live |= settling(&ui.add(DragValue::new(&mut w.opacity).range(10..=100).suffix(" %")));
            ui.end_row();

            let s = &mut new.style;
            ui.label(t("Font"));
            live |= settling(&ui.add(TextEdit::singleline(&mut s.font).desired_width(200.0)));
            ui.end_row();
            ui.label(t("Font Size"));
            live |= settling(&ui.add(DragValue::new(&mut s.font_size).range(6.0..=72.0).speed(0.1).max_decimals(1)));
            ui.end_row();
            ui.label(t("Corner Radius"));
            live |= settling(&ui.add(DragValue::new(&mut s.corner_radius).range(0.0..=64.0).speed(0.1).max_decimals(0)));
            ui.end_row();
            for (label, color) in [
                ("Font Color", &mut s.text),
                ("Header Color", &mut s.header),
                ("Background Color", &mut s.background),
                ("Bar Color", &mut s.bar_fill),
                ("Bar Background", &mut s.bar_track),
            ] {
                ui.label(t(label));
                ui.color_edit_button_srgba_unmultiplied(&mut color.0);
                ui.end_row();
            }
        });
        if ui.button(t("Default Style")).clicked() {
            new.style = Style::default();
            new.window.opacity = 100;
        }
        if new != self.config {
            // Show the pending values right away, write them when settled.
            self.config = new;
            self.pending = true;
        }
        if !live && !ui.input(|i| i.pointer.any_down()) {
            self.write_gadget(&ui.ctx().clone());
        }
    }

    fn write_gadget(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.pending) {
            let wanted = self.config.clone();
            self.change(ctx, |c| {
                c.window = wanted.window;
                c.style = wanted.style;
                c.cpu = wanted.cpu;
            });
        }
    }
}

/// Whether a value is still being edited.
fn settling(response: &egui::Response) -> bool {
    response.dragged() || response.has_focus()
}

/// Connected monitors by their DRM names, which are the names Wayland
/// compositors use too.
fn monitors() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/drm")
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| {
            std::fs::read_to_string(e.path().join("status")).is_ok_and(|s| s.trim() == "connected")
        })
        .filter_map(|e| {
            let name = e.file_name().into_string().ok()?;
            Some(name.split_once('-')?.1.to_owned())
        })
        .collect();
    names.sort();
    names
}
