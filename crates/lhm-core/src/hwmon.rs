//! Enumeration of `/sys/class/hwmon` chips, shared by the other collectors.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use crate::util::{list, read, read_num};
use crate::{Group, HardwareKind, Sensor, Value};

#[derive(Debug, Clone)]
pub struct Hwmon {
    pub path: PathBuf,
    pub name: String,
    /// Canonical sysfs path of the device the chip belongs to.
    pub device: Option<PathBuf>,
}

pub fn scan() -> Vec<Hwmon> {
    list("/sys/class/hwmon")
        .into_iter()
        .map(|entry| {
            let path = PathBuf::from("/sys/class/hwmon").join(entry);
            Hwmon {
                name: read(path.join("name")).unwrap_or_default(),
                device: fs::canonicalize(path.join("device")).ok(),
                path,
            }
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct Channel {
    pub label: Option<String>,
    input: PathBuf,
}

impl Hwmon {
    /// Channels of one type (`temp`, `fan`, `power`, ...) that have an input file.
    pub fn channels(&self, kind: &str) -> Vec<Channel> {
        list(&self.path)
            .into_iter()
            .filter_map(|file| {
                let index = file.strip_prefix(kind)?.strip_suffix("_input")?;
                index.parse::<u32>().ok()?;
                Some(Channel {
                    label: read(self.path.join(format!("{kind}{index}_label")))
                        .filter(|l| !l.is_empty()),
                    input: self.path.join(file),
                })
            })
            .collect()
    }
}

impl Channel {
    pub fn raw(&self) -> Option<f64> {
        read_num(&self.input)
    }

    /// Temperature in °C (the kernel reports millidegrees).
    pub fn celsius(&self) -> Option<f32> {
        self.raw().map(|v| (v / 1000.0) as f32)
    }
}

/// Chips already presented by a dedicated collector.
const CLAIMED: &[&str] = &[
    "coretemp", "k10temp", "zenpower", "cpu_thermal", "nvme", "drivetemp", "amdgpu", "radeon",
    "nouveau", "i915", "xe",
];

struct Chip {
    id: String,
    name: String,
    temps: Vec<Channel>,
    fans: Vec<Channel>,
    volts: Vec<Channel>,
    /// `pwmN` duty files, 0..=255.
    pwms: Vec<PathBuf>,
}

/// Generic view of the chips nobody else claimed: motherboard super-I/O,
/// ACPI thermal zones, laptop embedded controllers and so on.
pub struct Chips {
    chips: Vec<Chip>,
}

impl Chips {
    pub fn new(hwmons: &[Hwmon]) -> Self {
        let mut counts: HashMap<&str, usize> = HashMap::new();
        let mut chips = Vec::new();
        for h in hwmons.iter().filter(|h| !CLAIMED.contains(&h.name.as_str())) {
            let n = counts.entry(&h.name).or_default();
            let id = format!("chip/{}-{n}", h.name);
            *n += 1;
            let pwms = list(&h.path)
                .into_iter()
                .filter(|f| f.strip_prefix("pwm").is_some_and(|i| i.parse::<u32>().is_ok()))
                .map(|f| h.path.join(f))
                .collect();
            chips.push(Chip {
                id,
                name: h.name.clone(),
                temps: h.channels("temp"),
                fans: h.channels("fan"),
                volts: h.channels("in"),
                pwms,
            });
        }
        Self { chips }
    }

    pub fn poll(&self, out: &mut Vec<Group>) {
        for chip in &self.chips {
            let mut sensors = Vec::new();
            for (i, ch) in chip.volts.iter().enumerate() {
                if let Some(mv) = ch.raw() {
                    let name = ch.label.clone().unwrap_or_else(|| format!("Voltage #{}", i + 1));
                    sensors.push(Sensor::extra(name, Value::Voltage((mv / 1000.0) as f32)));
                }
            }
            for (i, ch) in chip.temps.iter().enumerate() {
                // Unconnected inputs report nonsense like -128 °C or 0.
                if let Some(t) = ch.celsius().filter(|t| *t > 0.0 && *t < 150.0) {
                    let name = ch.label.clone().unwrap_or_else(|| format!("Temperature #{}", i + 1));
                    sensors.push(Sensor::extra(name, Value::Temperature(t)));
                }
            }
            for (i, ch) in chip.fans.iter().enumerate() {
                if let Some(rpm) = ch.raw() {
                    let name = ch.label.clone().unwrap_or_else(|| format!("Fan #{}", i + 1));
                    sensors.push(Sensor::extra(name, Value::Fan(rpm as f32)));
                }
            }
            for (i, path) in chip.pwms.iter().enumerate() {
                if let Some(duty) = read_num::<f32>(path) {
                    let name = format!("Fan Control #{}", i + 1);
                    sensors.push(Sensor::extra(name, Value::Level(duty / 255.0 * 100.0)));
                }
            }
            if !sensors.is_empty() {
                out.push(Group {
                    id: chip.id.clone(),
                    kind: HardwareKind::Chip,
                    name: chip.name.clone(),
                    sensors,
                });
            }
        }
    }
}
