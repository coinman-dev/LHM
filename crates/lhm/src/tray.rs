//! System tray icons (StatusNotifierItem): the main one and one per sensor
//! the user chose to show.

use std::collections::HashMap;

use ksni::blocking::{Handle, TrayMethods};
use ksni::menu::{CheckmarkItem, StandardItem};
use ksni::{Icon, MenuItem, ToolTip};
use lhm_core::Group;
use smithay_client_toolkit::reexports::calloop::channel::Sender;

use crate::app::Event;
use crate::config::Units;
use crate::i18n::tr;
use crate::prefs::Prefs;
use crate::render::{self, Renderer};
use crate::scene;

#[derive(Debug, Clone, PartialEq)]
pub enum TrayEvent {
    ToggleWindow,
    ShowGadget(bool),
    RemoveSensor(String),
    Exit,
}

/// ksni wants ARGB in network byte order.
fn icon(size: u32, premultiplied_rgba: &[u8]) -> Icon {
    let mut data = Vec::with_capacity(premultiplied_rgba.len());
    for px in premultiplied_rgba.as_chunks::<4>().0 {
        let a = u32::from(px[3]);
        let straight = |c: u8| (u32::from(c) * 255).checked_div(a).unwrap_or(0).min(255) as u8;
        data.extend_from_slice(&[px[3], straight(px[0]), straight(px[1]), straight(px[2])]);
    }
    Icon { width: size as i32, height: size as i32, data }
}

struct MainTray {
    tx: Sender<Event>,
    icons: Vec<Icon>,
    russian: bool,
    gadget: bool,
}

impl ksni::Tray for MainTray {
    fn id(&self) -> String {
        "lhm".into()
    }

    fn title(&self) -> String {
        "LinuxHardwareMonitor".into()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        self.icons.clone()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(Event::Tray(TrayEvent::ToggleWindow));
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { title: "LinuxHardwareMonitor".into(), ..ToolTip::default() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let t = |key| tr(self.russian, key).to_owned();
        vec![
            StandardItem {
                label: t("Hide/Show Main Window"),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(Event::Tray(TrayEvent::ToggleWindow));
                }),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: t("Show Gadget"),
                checked: self.gadget,
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(Event::Tray(TrayEvent::ShowGadget(!tray.gadget)));
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: t("Exit"),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(Event::Tray(TrayEvent::Exit));
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

struct SensorTray {
    tx: Sender<Event>,
    id: String,
    russian: bool,
    icon: Icon,
    tip: String,
}

impl ksni::Tray for SensorTray {
    fn id(&self) -> String {
        format!("lhm-{}", self.id.replace('/', "-"))
    }

    fn title(&self) -> String {
        self.tip.clone()
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        vec![self.icon.clone()]
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(Event::Tray(TrayEvent::ToggleWindow));
    }

    fn tool_tip(&self) -> ToolTip {
        ToolTip { title: self.tip.clone(), ..ToolTip::default() }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let t = |key| tr(self.russian, key).to_owned();
        vec![
            StandardItem {
                label: t("Hide/Show Main Window"),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(Event::Tray(TrayEvent::ToggleWindow));
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t("Remove Icon"),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(Event::Tray(TrayEvent::RemoveSensor(tray.id.clone())));
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: t("Exit"),
                activate: Box::new(|tray: &mut Self| {
                    let _ = tray.tx.send(Event::Tray(TrayEvent::Exit));
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}

/// A shown sensor icon with what it currently displays.
struct Shown {
    handle: Handle<SensorTray>,
    state: (String, String, [u8; 4], bool),
}

pub struct Trays {
    tx: Sender<Event>,
    main: Option<(Handle<MainTray>, (bool, bool))>,
    sensors: HashMap<String, Shown>,
}

impl Trays {
    pub fn new(tx: Sender<Event>, russian: bool, gadget: bool) -> Self {
        let icons = [22, 32, 48, 64]
            .into_iter()
            .filter_map(|size| Some(icon(size, render::logo(size)?.data())))
            .collect();
        let tray = MainTray { tx: tx.clone(), icons, russian, gadget };
        // The panel may come up after us (session start), so do not insist
        // on a tray being present right now.
        let main = match tray.assume_sni_available(true).spawn() {
            Ok(handle) => Some((handle, (russian, gadget))),
            Err(e) => {
                eprintln!("lhm: no tray icon: {e}");
                None
            }
        };
        Self { tx, main, sensors: HashMap::new() }
    }

    pub fn update(&mut self, russian: bool, gadget: bool) {
        if let Some((handle, state)) = &mut self.main
            && *state != (russian, gadget)
        {
            *state = (russian, gadget);
            handle.update(|tray| {
                tray.russian = russian;
                tray.gadget = gadget;
            });
        }
    }

    pub fn update_sensors(
        &mut self,
        groups: &[Group],
        prefs: &Prefs,
        units: Units,
        russian: bool,
        renderer: &Renderer,
    ) {
        const SIZE: u32 = 48;
        let mut gone: Vec<String> = self.sensors.keys().cloned().collect();
        for group in groups {
            for sensor in group.sensors.iter().filter(|s| prefs.in_tray(s)) {
                gone.retain(|id| *id != sensor.id);
                let short = scene::short(sensor.value, units);
                let tip = format!(
                    "{} {}: {}",
                    prefs.group_name(group),
                    prefs.name(sensor),
                    scene::text(sensor.value, units)
                );
                let color = prefs.color(sensor).map_or([255, 255, 255, 255], |c| c.0);
                let state = (short, tip, color, russian);
                if self.sensors.get(&sensor.id).is_some_and(|shown| shown.state == state) {
                    continue;
                }
                let Some(pixmap) = renderer.text_icon(&state.0, SIZE, color) else { continue };
                let icon = icon(SIZE, pixmap.data());
                let tip = state.1.clone();
                match self.sensors.get_mut(&sensor.id) {
                    Some(shown) => {
                        shown.state = state;
                        shown.handle.update(|tray| {
                            tray.icon = icon;
                            tray.tip = tip;
                            tray.russian = russian;
                        });
                    }
                    None => {
                        let tx = self.tx.clone();
                        let tray = SensorTray { tx, id: sensor.id.clone(), russian, icon, tip };
                        match tray.assume_sni_available(true).spawn() {
                            Ok(handle) => {
                                self.sensors.insert(sensor.id.clone(), Shown { handle, state });
                            }
                            Err(e) => eprintln!("lhm: no tray icon for {}: {e}", sensor.id),
                        }
                    }
                }
            }
        }
        for id in gone {
            if let Some(shown) = self.sensors.remove(&id) {
                // Waiting for the confirmation would only stall the gadget.
                let _ = shown.handle.shutdown();
            }
        }
    }
}
