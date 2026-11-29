use std::collections::HashMap;
use std::path::Path;

use crate::util::{list, read, read_num};
use crate::{Group, HardwareKind, Sensor, Value};

#[derive(Clone, Copy)]
struct Counters {
    rx: u64,
    tx: u64,
}

pub struct Network {
    prev: HashMap<String, Counters>,
}

impl Network {
    pub fn new() -> Self {
        Self { prev: HashMap::new() }
    }

    pub fn poll(&mut self, dt: Option<f64>, out: &mut Vec<Group>) {
        let mut current = HashMap::new();
        let mut groups = Vec::new();
        for name in list("/sys/class/net") {
            let dir = Path::new("/sys/class/net").join(&name);
            // Physical adapters only: bridges, tunnels and loopback have no
            // backing device.
            if !dir.join("device").exists() {
                continue;
            }
            if read(dir.join("operstate")).as_deref() != Some("up") {
                continue;
            }
            let stat = |file: &str| read_num::<u64>(dir.join("statistics").join(file));
            let (Some(rx), Some(tx)) = (stat("rx_bytes"), stat("tx_bytes")) else { continue };
            let now = Counters { rx, tx };
            let rate = |now: u64, prev: u64| match dt {
                Some(dt) => now.saturating_sub(prev) as f64 / dt,
                None => 0.0,
            };
            let (up, down) = match self.prev.get(&name) {
                Some(prev) => (rate(now.tx, prev.tx), rate(now.rx, prev.rx)),
                None => (0.0, 0.0),
            };
            current.insert(name.clone(), now);

            let kind = if dir.join("wireless").exists() || dir.join("phy80211").exists() {
                "Wi-Fi"
            } else {
                "Ethernet"
            };
            groups.push((
                kind,
                name,
                vec![
                    Sensor::new("Data Uploaded", Value::Data(tx)),
                    Sensor::new("Data Downloaded", Value::Data(rx)),
                    Sensor::new("Upload Speed", Value::Throughput(up)),
                    Sensor::new("Download Speed", Value::Throughput(down)),
                ],
            ));
        }
        self.prev = current;

        for (kind, iface, sensors) in &groups {
            // The interface name only matters when the kind is ambiguous.
            let ambiguous = groups.iter().filter(|(k, ..)| k == kind).count() > 1;
            let name = if ambiguous { format!("{kind} ({iface})") } else { (*kind).to_owned() };
            out.push(Group {
                id: format!("net/{iface}"),
                kind: HardwareKind::Network,
                name,
                sensors: sensors.clone(),
            });
        }
    }
}
