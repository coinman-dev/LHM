use std::fs;

use crate::util::{list, squeeze, udev_props};
use crate::{Group, HardwareKind, Sensor, Value};

pub struct Memory {
    name: String,
}

#[derive(Debug, Default, PartialEq)]
struct MemInfo {
    total: u64,
    available: u64,
    swap_total: u64,
    swap_free: u64,
}

impl Memory {
    pub fn new() -> Self {
        Self { name: spd_name().or_else(module_summary).unwrap_or_else(|| "Memory".to_owned()) }
    }

    pub fn poll(&self, memory: bool, swap: bool, out: &mut Vec<Group>) {
        let info = parse_meminfo(&fs::read_to_string("/proc/meminfo").unwrap_or_default());
        if memory && info.total > 0 {
            let used = info.total.saturating_sub(info.available);
            out.push(Group {
                id: "memory".to_owned(),
                kind: HardwareKind::Memory,
                name: self.name.clone(),
                sensors: vec![
                    Sensor::new("Memory", Value::Load(percent(used, info.total))),
                    Sensor::new("Memory Used", Value::Data(used)),
                    Sensor::new("Memory Available", Value::Data(info.available)),
                ],
            });
        }
        if swap && info.swap_total > 0 {
            let used = info.swap_total.saturating_sub(info.swap_free);
            out.push(Group {
                id: "swap".to_owned(),
                kind: HardwareKind::Memory,
                name: "Swap".to_owned(),
                sensors: vec![
                    Sensor::new("Swap", Value::Load(percent(used, info.swap_total))),
                    Sensor::new("Swap Used", Value::Data(used)),
                    Sensor::new("Swap Free", Value::Data(info.swap_free)),
                ],
            });
        }
    }
}

fn percent(part: u64, whole: u64) -> f32 {
    (part as f64 / whole as f64 * 100.0) as f32
}

fn parse_meminfo(text: &str) -> MemInfo {
    let mut info = MemInfo::default();
    for line in text.lines() {
        let Some((key, rest)) = line.split_once(':') else { continue };
        // Values are in kB.
        let Some(kb) = rest.split_whitespace().next().and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        let slot = match key {
            "MemTotal" => &mut info.total,
            "MemAvailable" => &mut info.available,
            "SwapTotal" => &mut info.swap_total,
            "SwapFree" => &mut info.swap_free,
            _ => continue,
        };
        *slot = kb * 1024;
    }
    info
}

/// Module name from the SPD EEPROMs, which the `ee1004` driver (DDR4) exposes
/// world-readable. `None` when the driver is not bound.
fn spd_name() -> Option<String> {
    let mut parts: Vec<String> = list("/sys/bus/i2c/drivers/ee1004")
        .iter()
        .filter_map(|dev| fs::read(format!("/sys/bus/i2c/drivers/ee1004/{dev}/eeprom")).ok())
        .filter_map(|spd| ddr4_name(&spd))
        .collect();
    parts.dedup();
    // Mixed kits have no single name.
    if parts.len() == 1 { parts.pop() } else { None }
}

/// "DDR4 <maker> <part number>" from a DDR4 SPD image (JEDEC 21-C, annex L).
fn ddr4_name(spd: &[u8]) -> Option<String> {
    const DDR4: u8 = 0x0c;
    if *spd.get(2)? != DDR4 {
        return None;
    }
    let part = String::from_utf8_lossy(spd.get(329..349)?);
    let part = squeeze(&part.replace(|c: char| !c.is_ascii_graphic(), " "));
    if part.is_empty() {
        return None;
    }
    // JEP-106 ids (parity bits kept) of common module makers.
    let maker = match (*spd.get(320)?, *spd.get(321)?) {
        (0x80, 0xce) => "Samsung ",
        (0x80, 0xad) => "SK hynix ",
        (0x80, 0x2c) => "Micron ",
        (0x01, 0x98) => "Kingston ",
        (0x02, 0x9e) => "Corsair ",
        (0x04, 0xcd) => "G.Skill ",
        (0x85, 0x9b) => "Crucial ",
        _ => "",
    };
    Some(format!("DDR4 {maker}{part}"))
}

/// Describe the installed modules ("DDR4 4×8 GB 2133 MT/s") from the DMI data
/// that udev exports; reading the DMI tables directly would need root.
fn module_summary() -> Option<String> {
    let props = udev_props("+dmi:id");
    let prop = |index: u32, key: &str| {
        let wanted = format!("MEMORY_DEVICE_{index}_{key}");
        props.iter().find(|(k, _)| *k == wanted).map(|(_, v)| v.as_str())
    };
    let mut sizes = Vec::new();
    let mut kind = None;
    let mut speed = None;
    for index in 0..64 {
        // Empty slots have no SIZE property (or a zero one).
        let Some(size) = prop(index, "SIZE").and_then(|s| s.parse::<u64>().ok()) else {
            if prop(index, "PRESENT").is_none() && prop(index, "TYPE").is_none() {
                break;
            }
            continue;
        };
        if size == 0 {
            continue;
        }
        sizes.push(size);
        kind = kind.or(prop(index, "TYPE").filter(|t| !t.is_empty() && *t != "Unknown"));
        speed = speed.or(prop(index, "CONFIGURED_SPEED_MTS").or(prop(index, "SPEED_MTS")));
    }
    if sizes.is_empty() {
        return None;
    }
    const GIB: u64 = 1 << 30;
    let layout = if sizes.iter().all(|s| *s == sizes[0]) && sizes[0] % GIB == 0 {
        format!("{}×{} GB", sizes.len(), sizes[0] / GIB)
    } else {
        format!("{} GB", sizes.iter().sum::<u64>() / GIB)
    };
    let mut name = match kind {
        Some(kind) => format!("{kind} {layout}"),
        None => format!("Memory {layout}"),
    };
    if let Some(speed) = speed {
        name.push_str(&format!(" {speed} MT/s"));
    }
    Some(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spd() {
        let mut spd = vec![0u8; 512];
        assert_eq!(ddr4_name(&spd), None);
        spd[2] = 0x0c;
        assert_eq!(ddr4_name(&spd), None);
        spd[320..322].copy_from_slice(&[0x04, 0xcd]);
        spd[329..349].copy_from_slice(b"F4-3200C16-8GVK     ");
        assert_eq!(ddr4_name(&spd).as_deref(), Some("DDR4 G.Skill F4-3200C16-8GVK"));
        assert_eq!(ddr4_name(&spd[..340]), None);
    }

    #[test]
    fn meminfo() {
        let text = "MemTotal:       32000 kB\nMemFree: 1 kB\nMemAvailable:   16000 kB\nSwapTotal: 8 kB\nSwapFree: 2 kB\n";
        assert_eq!(
            parse_meminfo(text),
            MemInfo { total: 32000 << 10, available: 16000 << 10, swap_total: 8 << 10, swap_free: 2 << 10 }
        );
    }
}
