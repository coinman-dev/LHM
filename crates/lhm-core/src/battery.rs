use std::path::Path;

use crate::util::{list, read, read_num, squeeze};
use crate::{Group, HardwareKind, Sensor, Value};

/// Laptop batteries from `/sys/class/power_supply`.
pub struct Batteries;

impl Batteries {
    pub fn poll(&self, out: &mut Vec<Group>) {
        for name in list("/sys/class/power_supply") {
            let dir = Path::new("/sys/class/power_supply").join(&name);
            // Scope "Device" marks batteries of mice, headsets and the like.
            if read(dir.join("type")).as_deref() != Some("Battery")
                || read(dir.join("scope")).as_deref() == Some("Device")
            {
                continue;
            }
            // All values are in micro-units.
            let micro = |file: &str| read_num::<f64>(dir.join(file)).map(|v| v / 1e6);
            let mut sensors = Vec::new();
            if let Some(pct) = read_num::<f32>(dir.join("capacity")) {
                sensors.push(Sensor::new("Charge Level", Value::Level(pct)));
            }
            let volts = micro("voltage_now");
            if let Some(v) = volts {
                sensors.push(Sensor::extra("Voltage", Value::Voltage(v as f32)));
            }
            let watts = micro("power_now").or_else(|| Some(micro("current_now")? * volts?));
            if let Some(w) = watts {
                sensors.push(Sensor::new("Charge/Discharge Rate", Value::Power(w.abs() as f32)));
            }
            let full = micro("energy_full").or_else(|| micro("charge_full"));
            let design = micro("energy_full_design").or_else(|| micro("charge_full_design"));
            if let (Some(full), Some(design)) = (full, design.filter(|d| *d > 0.0)) {
                let health = (full / design * 100.0) as f32;
                sensors.push(Sensor::extra("Health", Value::Level(health)));
            }
            if sensors.is_empty() {
                continue;
            }
            let model = read(dir.join("model_name")).map(|m| squeeze(&m)).filter(|m| !m.is_empty());
            out.push(Group {
                id: format!("battery/{name}"),
                kind: HardwareKind::Battery,
                name: model.unwrap_or(name),
                sensors,
            });
        }
    }
}
