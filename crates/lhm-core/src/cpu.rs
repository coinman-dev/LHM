use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use crate::hwmon::{Channel, Hwmon};
use crate::util::{list, read_num, squeeze};
use crate::{Group, HardwareKind, Sensor, Value};

const CPU_CHIPS: &[&str] = &["coretemp", "k10temp", "zenpower", "cpu_thermal"];

/// Cumulative jiffies of one `/proc/stat` cpu line.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Ticks {
    busy: u64,
    total: u64,
}

impl Ticks {
    /// Load in percent between two samples.
    fn load_since(self, prev: Ticks) -> f32 {
        let total = self.total.saturating_sub(prev.total);
        if total == 0 {
            return 0.0;
        }
        let busy = self.busy.saturating_sub(prev.busy);
        (busy as f32 / total as f32 * 100.0).clamp(0.0, 100.0)
    }
}

pub struct Cpu {
    name: String,
    /// Logical CPU numbers of each physical core.
    cores: Vec<Vec<u32>>,
    package_temp: Option<Channel>,
    core_temps: Vec<Channel>,
    prev_total: Option<Ticks>,
    prev_cpus: BTreeMap<u32, Ticks>,
}

impl Cpu {
    pub fn new(hwmons: &[Hwmon]) -> Self {
        let mut package_temp = None;
        let mut core_temps = Vec::new();
        if let Some(chip) = hwmons.iter().find(|h| CPU_CHIPS.contains(&h.name.as_str())) {
            let channels = chip.channels("temp");
            let labelled = |prefixes: &[&str]| {
                channels.iter().find(|c| {
                    c.label.as_deref().is_some_and(|l| prefixes.iter().any(|p| l.starts_with(p)))
                })
            };
            // coretemp: "Package id 0"; k10temp: Tdie (real) or Tctl (offset).
            package_temp = labelled(&["Package id"])
                .or_else(|| labelled(&["Tdie"]))
                .or_else(|| labelled(&["Tctl"]))
                .or_else(|| channels.first())
                .cloned();
            core_temps = channels
                .iter()
                .filter(|c| c.label.as_deref().is_some_and(|l| l.starts_with("Core ")))
                .cloned()
                .collect();
        }
        Self {
            name: cpu_name(),
            cores: topology(),
            package_temp,
            core_temps,
            prev_total: None,
            prev_cpus: BTreeMap::new(),
        }
    }

    pub fn poll(&mut self, core_clocks: bool) -> Group {
        let mut sensors = Vec::new();

        let clocks: Vec<f32> = self.cores.iter().filter_map(|c| core_clock(c)).collect();
        for (i, mhz) in clocks.iter().enumerate() {
            let mut sensor = Sensor::new(format!("CPU Core #{}", i + 1), Value::Clock(*mhz));
            sensor.gadget = core_clocks;
            sensors.push(sensor);
        }
        if !clocks.is_empty() {
            let avg = clocks.iter().sum::<f32>() / clocks.len() as f32;
            let max = clocks.iter().copied().fold(0.0, f32::max);
            for (name, mhz) in [("Clock Average", avg), ("Clock Max", max)] {
                let mut sensor = Sensor::new(name, Value::Clock(mhz));
                sensor.gadget = !core_clocks;
                sensors.push(sensor);
            }
        }

        let temps: Vec<f32> = self.core_temps.iter().filter_map(Channel::celsius).collect();
        if !temps.is_empty() {
            let max = temps.iter().copied().fold(f32::MIN, f32::max);
            let avg = temps.iter().sum::<f32>() / temps.len() as f32;
            sensors.push(Sensor::new("Core Max", Value::Temperature(max)));
            sensors.push(Sensor::new("Core Average", Value::Temperature(avg)));
        }
        if let Some(t) = self.package_temp.as_ref().and_then(Channel::celsius) {
            sensors.push(Sensor::new("CPU Package", Value::Temperature(t)));
        }
        for (i, t) in temps.iter().enumerate() {
            sensors.push(Sensor::extra(format!("CPU Core #{}", i + 1), Value::Temperature(*t)));
        }

        let (total, cpus) = read_stat();
        let total_load = match (total, self.prev_total) {
            (Some(now), Some(prev)) => now.load_since(prev),
            _ => 0.0,
        };
        let max_load = cpus
            .iter()
            .filter_map(|(n, now)| Some(now.load_since(*self.prev_cpus.get(n)?)))
            .fold(0.0, f32::max);
        let mut thread_loads = Vec::new();
        for (i, threads) in self.cores.iter().enumerate() {
            for (t, n) in threads.iter().enumerate() {
                let name = match threads.len() {
                    1 => format!("CPU Core #{}", i + 1),
                    _ => format!("CPU Core #{} Thread #{}", i + 1, t + 1),
                };
                let load = match (cpus.get(n), self.prev_cpus.get(n)) {
                    (Some(now), Some(prev)) => now.load_since(*prev),
                    _ => 0.0,
                };
                thread_loads.push(Sensor::extra(name, Value::Load(load)));
            }
        }
        self.prev_total = total;
        self.prev_cpus = cpus;
        sensors.push(Sensor::new("CPU Total", Value::Load(total_load)));
        sensors.push(Sensor::new("CPU Core Max", Value::Load(max_load)));
        sensors.extend(thread_loads);

        Group { id: "cpu".to_owned(), kind: HardwareKind::Cpu, name: self.name.clone(), sensors }
    }
}

/// Highest current frequency among a core's hardware threads, in MHz.
fn core_clock(cpus: &[u32]) -> Option<f32> {
    cpus.iter()
        .filter_map(|n| {
            read_num::<f32>(format!("/sys/devices/system/cpu/cpu{n}/cpufreq/scaling_cur_freq"))
        })
        .reduce(f32::max)
        .map(|khz| khz / 1000.0)
}

/// Group online logical CPUs into physical cores, in (package, core) order.
fn topology() -> Vec<Vec<u32>> {
    let base = PathBuf::from("/sys/devices/system/cpu");
    let mut cores: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
    for entry in list(&base) {
        let Some(n) = entry.strip_prefix("cpu").and_then(|n| n.parse::<u32>().ok()) else {
            continue;
        };
        let topo = base.join(&entry).join("topology");
        // Offline CPUs have no topology directory.
        let Some(core) = read_num::<u32>(topo.join("core_id")) else { continue };
        let package = read_num::<u32>(topo.join("physical_package_id")).unwrap_or(0);
        cores.entry((package, core)).or_default().push(n);
    }
    cores.into_values().collect()
}

fn read_stat() -> (Option<Ticks>, BTreeMap<u32, Ticks>) {
    let text = fs::read_to_string("/proc/stat").unwrap_or_default();
    parse_stat(&text)
}

fn parse_stat(text: &str) -> (Option<Ticks>, BTreeMap<u32, Ticks>) {
    let mut total = None;
    let mut cpus = BTreeMap::new();
    for line in text.lines() {
        let mut fields = line.split_ascii_whitespace();
        let Some(tag) = fields.next().and_then(|t| t.strip_prefix("cpu")) else {
            // The cpu lines come first; nothing of interest after them.
            break;
        };
        // user nice system idle iowait irq softirq steal (guest time is
        // already included in user/nice).
        let v: Vec<u64> = fields.take(8).filter_map(|f| f.parse().ok()).collect();
        if v.len() < 4 {
            continue;
        }
        let sum: u64 = v.iter().sum();
        let idle = v[3] + v.get(4).copied().unwrap_or(0);
        let ticks = Ticks { busy: sum - idle, total: sum };
        match tag.parse::<u32>() {
            Ok(n) => {
                cpus.insert(n, ticks);
            }
            Err(_) => total = Some(ticks),
        }
    }
    (total, cpus)
}

fn cpu_name() -> String {
    let text = fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let field = |key: &str| {
        text.lines()
            .filter_map(|l| l.split_once(':'))
            .find(|(k, _)| k.trim() == key)
            .map(|(_, v)| v.trim().to_owned())
    };
    field("model name")
        .or_else(|| field("Model"))
        .or_else(|| field("Hardware"))
        .map(|n| clean_cpu_name(&n))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "CPU".to_owned())
}

/// "Intel(R) Core(TM) i7-8086K CPU @ 4.00GHz" -> "Intel Core i7-8086K".
fn clean_cpu_name(raw: &str) -> String {
    let mut name = raw.replace("(R)", " ").replace("(TM)", " ").replace("(tm)", " ");
    if let Some(at) = name.find('@') {
        name.truncate(at);
    }
    let words: Vec<&str> = name
        .split_whitespace()
        .filter(|w| !matches!(*w, "CPU" | "Processor") && !w.ends_with("-Core"))
        .collect();
    squeeze(&words.join(" "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(clean_cpu_name("Intel(R) Core(TM) i7-8086K CPU @ 4.00GHz"), "Intel Core i7-8086K");
        assert_eq!(clean_cpu_name("AMD Ryzen 7 5800X 8-Core Processor"), "AMD Ryzen 7 5800X");
        assert_eq!(clean_cpu_name("12th Gen Intel(R) Core(TM) i5-12400F"), "12th Gen Intel Core i5-12400F");
    }

    #[test]
    fn stat_load() {
        let a = "cpu  100 0 100 800 0 0 0 0 0 0\ncpu0 50 0 50 400 0 0 0 0 0 0\nintr 1\n";
        let b = "cpu  150 0 150 900 0 0 0 0 0 0\ncpu0 100 0 100 400 0 0 0 0 0 0\nintr 1\n";
        let (ta, ca) = parse_stat(a);
        let (tb, cb) = parse_stat(b);
        assert_eq!(tb.unwrap().load_since(ta.unwrap()), 50.0);
        assert_eq!(cb[&0].load_since(ca[&0]), 100.0);
        // No elapsed ticks must not divide by zero.
        assert_eq!(ta.unwrap().load_since(ta.unwrap()), 0.0);
    }
}
