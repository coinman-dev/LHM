//! Turns sensor groups into the list of lines the gadget displays, and
//! values into text.

use lhm_core::{Group, HardwareKind, Value};

use crate::config::Units;
use crate::prefs::Prefs;

#[derive(Debug, Clone, PartialEq)]
pub enum Cell {
    Text(String),
    /// Filled fraction, 0..=1.
    Bar(f32),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    Header { kind: HardwareKind, title: String },
    Row { label: String, cell: Cell },
}

pub type Scene = Vec<Item>;

pub fn build(groups: &[Group], prefs: &Prefs, hardware_names: bool, units: Units) -> Scene {
    let mut scene = Vec::new();
    for group in groups.iter().filter(|g| !prefs.group_hidden(g)) {
        let mut rows = group
            .sensors
            .iter()
            .filter(|s| !prefs.hidden(s) && prefs.in_gadget(s))
            .map(|s| Item::Row { label: prefs.name(s).to_owned(), cell: cell(s.value, units) })
            .peekable();
        if hardware_names && rows.peek().is_some() {
            scene.push(Item::Header { kind: group.kind, title: prefs.group_name(group).to_owned() });
        }
        scene.extend(rows);
    }
    if scene.is_empty() && !groups.is_empty() {
        // An invisible gadget could not be configured with the mouse.
        scene.push(Item::Row { label: "LHM".to_owned(), cell: Cell::Text("–".to_owned()) });
    }
    scene
}

/// How the gadget shows a value: percentages become bars.
pub fn cell(value: Value, units: Units) -> Cell {
    match value {
        Value::Load(pct) | Value::Level(pct) if pct.is_finite() => {
            Cell::Bar((pct / 100.0).clamp(0.0, 1.0))
        }
        Value::Load(_) | Value::Level(_) => Cell::Bar(0.0),
        other => Cell::Text(text(other, units)),
    }
}

pub fn text(value: Value, units: Units) -> String {
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let text = match value {
        Value::Load(pct) | Value::Level(pct) => format!("{pct:.1} %"),
        Value::Temperature(c) if units.fahrenheit => format!("{:.1} °F", c * 1.8 + 32.0),
        Value::Temperature(c) => format!("{c:.1} °C"),
        Value::Clock(mhz) => format!("{mhz:.0} MHz"),
        Value::Data(bytes) => format!("{:.1} GB", bytes as f64 / GIB),
        Value::SmallData(bytes) => format!("{:.0} MB", bytes as f64 / MIB),
        Value::Capacity(bytes) => format!("{:.1} GB", bytes as f64 / 1e9),
        Value::Throughput(bps) if bps < MIB => format!("{:.1} KB/s", bps / 1024.0),
        Value::Throughput(bps) => format!("{:.1} MB/s", bps / MIB),
        Value::Fan(rpm) => format!("{rpm:.0} RPM"),
        Value::Power(watts) => format!("{watts:.1} W"),
        Value::Voltage(volts) => format!("{volts:.3} V"),
    };
    if units.comma { text.replace('.', ",") } else { text }
}

/// At most three or four characters, for a tray icon.
pub fn short(value: Value, units: Units) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    let n = match value {
        Value::Temperature(c) if units.fahrenheit => f64::from(c) * 1.8 + 32.0,
        Value::Clock(mhz) => f64::from(mhz) / 1000.0,
        Value::Fan(rpm) => f64::from(rpm) / 1000.0,
        Value::Data(b) | Value::SmallData(b) => b as f64 / GIB,
        Value::Capacity(b) => b as f64 / 1e9,
        Value::Throughput(bps) => bps / (1024.0 * 1024.0),
        other => other.number(),
    };
    let whole = matches!(value, Value::Temperature(_) | Value::Load(_) | Value::Level(_));
    let text = if whole || n >= 10.0 { format!("{n:.0}") } else { format!("{n:.1}") };
    if units.comma { text.replace('.', ",") } else { text }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prefs::SensorPref;
    use lhm_core::Sensor;

    const COMMA: Units = Units { comma: true, fahrenheit: false };
    const POINT: Units = Units { comma: false, fahrenheit: false };

    #[test]
    fn formats() {
        assert_eq!(text(Value::Temperature(58.0), COMMA), "58,0 °C");
        assert_eq!(text(Value::Temperature(58.04), POINT), "58.0 °C");
        assert_eq!(text(Value::Temperature(100.0), Units { comma: false, fahrenheit: true }), "212.0 °F");
        assert_eq!(text(Value::Clock(4309.4), COMMA), "4309 MHz");
        assert_eq!(text(Value::Data(15 << 30), COMMA), "15,0 GB");
        assert_eq!(text(Value::SmallData(609 << 20), COMMA), "609 MB");
        assert_eq!(text(Value::Capacity(2_000_398_934_016), COMMA), "2000,4 GB");
        assert_eq!(text(Value::Throughput(0.0), COMMA), "0,0 KB/s");
        assert_eq!(text(Value::Throughput(1536.0), POINT), "1.5 KB/s");
        assert_eq!(text(Value::Throughput(3.0 * 1024.0 * 1024.0), POINT), "3.0 MB/s");
        assert_eq!(text(Value::Power(37.906), POINT), "37.9 W");
        assert_eq!(short(Value::Clock(4400.0), COMMA), "4,4");
        assert_eq!(short(Value::Temperature(58.4), COMMA), "58");
        assert_eq!(short(Value::Load(100.0), COMMA), "100");
    }

    #[test]
    fn bars_are_clamped() {
        assert_eq!(cell(Value::Load(50.0), POINT), Cell::Bar(0.5));
        assert_eq!(cell(Value::Load(250.0), POINT), Cell::Bar(1.0));
        assert_eq!(cell(Value::Load(f32::NAN), POINT), Cell::Bar(0.0));
    }

    #[test]
    fn prefs_select_rows() {
        let sensor = |id: &str, gadget| Sensor {
            id: id.into(),
            name: id.into(),
            value: Value::Clock(1.0),
            gadget,
        };
        let groups = [Group {
            id: "g".into(),
            kind: HardwareKind::Cpu,
            name: "G".into(),
            sensors: vec![sensor("a", true), sensor("b", false), sensor("c", true)],
        }];
        let mut prefs = Prefs::default();
        prefs.sensors.insert("a".into(), SensorPref { hidden: true, ..Default::default() });
        prefs.sensors.insert("b".into(), SensorPref { gadget: Some(true), ..Default::default() });
        prefs.sensors.insert("c".into(), SensorPref { name: Some("see".into()), ..Default::default() });
        let labels: Vec<String> = build(&groups, &prefs, true, POINT)
            .into_iter()
            .map(|i| match i {
                Item::Header { title, .. } => title,
                Item::Row { label, .. } => label,
            })
            .collect();
        assert_eq!(labels, ["G", "b", "see"]);
        assert_eq!(build(&groups, &prefs, false, POINT).len(), 2);
    }
}
