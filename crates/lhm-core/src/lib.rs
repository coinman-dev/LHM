//! Hardware sensor collection for LinuxHardwareMonitor.
//!
//! Everything is read from unprivileged kernel interfaces (`/proc`, `/sys`,
//! the udev database) plus NVML for NVIDIA cards. No root is required.

mod battery;
mod cpu;
mod gpu;
mod hwmon;
mod memory;
mod network;
mod storage;
mod util;

use std::collections::HashSet;
use std::time::Instant;

use serde::{Deserialize, Serialize};

/// What kind of device a [`Group`] describes (drives the icon in the UI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HardwareKind {
    Cpu,
    Memory,
    Gpu,
    Storage,
    Network,
    Chip,
    Battery,
}

/// A single measured value with its physical meaning.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Value {
    /// Degrees Celsius.
    Temperature(f32),
    /// Megahertz.
    Clock(f32),
    /// Utilisation, 0..=100 %.
    Load(f32),
    /// Bytes, shown in GB.
    Data(u64),
    /// Bytes, shown in MB.
    SmallData(u64),
    /// Bytes of drive space, shown in decimal GB like drive labels are.
    Capacity(u64),
    /// Bytes per second.
    Throughput(f64),
    /// Revolutions per minute.
    Fan(f32),
    /// Control level (fan duty and similar), 0..=100 %.
    Level(f32),
    /// Watts.
    Power(f32),
    /// Volts.
    Voltage(f32),
}

impl Value {
    /// The bare number, in the unit documented on the variant.
    pub fn number(self) -> f64 {
        match self {
            Value::Temperature(v)
            | Value::Clock(v)
            | Value::Load(v)
            | Value::Fan(v)
            | Value::Level(v)
            | Value::Power(v)
            | Value::Voltage(v) => f64::from(v),
            Value::Data(v) | Value::SmallData(v) | Value::Capacity(v) => v as f64,
            Value::Throughput(v) => v,
        }
    }

    /// The same kind of value holding another number.
    pub fn with_number(self, n: f64) -> Self {
        match self {
            Value::Temperature(_) => Value::Temperature(n as f32),
            Value::Clock(_) => Value::Clock(n as f32),
            Value::Load(_) => Value::Load(n as f32),
            Value::Fan(_) => Value::Fan(n as f32),
            Value::Level(_) => Value::Level(n as f32),
            Value::Power(_) => Value::Power(n as f32),
            Value::Voltage(_) => Value::Voltage(n as f32),
            Value::Data(_) => Value::Data(n as u64),
            Value::SmallData(_) => Value::SmallData(n as u64),
            Value::Capacity(_) => Value::Capacity(n as u64),
            Value::Throughput(_) => Value::Throughput(n),
        }
    }

    /// Category name, used to group sensors and in their identifiers.
    pub fn category(self) -> &'static str {
        match self {
            Value::Voltage(_) => "Voltages",
            Value::Power(_) => "Powers",
            Value::Clock(_) => "Clocks",
            Value::Temperature(_) => "Temperatures",
            Value::Load(_) => "Load",
            Value::Fan(_) => "Fans",
            Value::Level(_) => "Levels",
            Value::Data(_) | Value::SmallData(_) | Value::Capacity(_) => "Data",
            Value::Throughput(_) => "Throughput",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Sensor {
    /// Stable identifier; filled in by [`Monitor::poll`].
    pub id: String,
    pub name: String,
    pub value: Value,
    /// Whether the gadget shows this sensor unless the user says otherwise.
    pub gadget: bool,
}

impl Sensor {
    pub fn new(name: impl Into<String>, value: Value) -> Self {
        Self { id: String::new(), name: name.into(), value, gadget: true }
    }

    /// A sensor the gadget leaves out by default.
    pub fn extra(name: impl Into<String>, value: Value) -> Self {
        Self { gadget: false, ..Self::new(name, value) }
    }
}

/// One piece of hardware with its sensors, in display order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Group {
    /// Stable identifier such as `cpu` or `disk/S3Z8NB0K`.
    pub id: String,
    pub kind: HardwareKind,
    pub name: String,
    pub sensors: Vec<Sensor>,
}

/// Which hardware classes to collect.
#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub cpu: bool,
    /// Put a clock row per physical core into the gadget by default, instead
    /// of the average and maximum.
    pub cpu_core_clocks: bool,
    pub memory: bool,
    pub swap: bool,
    pub gpu: bool,
    pub storage: bool,
    pub network: bool,
    /// Remaining hwmon chips (motherboard super-I/O, ACPI zones, ...).
    pub chips: bool,
    pub batteries: bool,
    /// Leave out drives attached over USB.
    pub exclude_usb: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            cpu: true,
            cpu_core_clocks: true,
            memory: true,
            swap: true,
            gpu: true,
            storage: true,
            network: true,
            chips: true,
            batteries: true,
            exclude_usb: false,
        }
    }
}

/// Stateful collector. Rates (CPU load, disk activity, network speed) are
/// computed between consecutive [`Monitor::poll`] calls, so the first poll
/// reports them as zero.
pub struct Monitor {
    options: Options,
    cpu: Option<cpu::Cpu>,
    memory: Option<memory::Memory>,
    gpus: Option<gpu::Gpus>,
    storage: Option<storage::Storage>,
    network: Option<network::Network>,
    chips: Option<hwmon::Chips>,
    batteries: Option<battery::Batteries>,
    last: Option<Instant>,
}

impl Monitor {
    pub fn new(options: Options) -> Self {
        let hwmons = hwmon::scan();
        Self {
            cpu: options.cpu.then(|| cpu::Cpu::new(&hwmons)),
            memory: (options.memory || options.swap).then(memory::Memory::new),
            gpus: options.gpu.then(|| gpu::Gpus::new(&hwmons)),
            storage: options.storage.then(|| storage::Storage::new(&hwmons, options.exclude_usb)),
            network: options.network.then(network::Network::new),
            chips: options.chips.then(|| hwmon::Chips::new(&hwmons)),
            batteries: options.batteries.then_some(battery::Batteries),
            options,
            last: None,
        }
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    pub fn poll(&mut self) -> Vec<Group> {
        let now = Instant::now();
        // Seconds since the previous poll; `None` on the first one.
        let dt = self.last.map(|t| now.duration_since(t).as_secs_f64()).filter(|d| *d > 0.0);
        self.last = Some(now);

        let mut out = Vec::new();
        if let Some(cpu) = &mut self.cpu {
            out.push(cpu.poll(self.options.cpu_core_clocks));
        }
        if let Some(memory) = &mut self.memory {
            memory.poll(self.options.memory, self.options.swap, &mut out);
        }
        if let Some(gpus) = &mut self.gpus {
            gpus.poll(&mut out);
        }
        if let Some(storage) = &mut self.storage {
            storage.poll(dt, &mut out);
        }
        if let Some(network) = &mut self.network {
            network.poll(dt, &mut out);
        }
        if let Some(chips) = &mut self.chips {
            chips.poll(&mut out);
        }
        if let Some(batteries) = &self.batteries {
            batteries.poll(&mut out);
        }
        assign_ids(&mut out);
        out
    }
}

/// Derive unique sensor identifiers from the group, category and name.
fn assign_ids(groups: &mut [Group]) {
    let mut seen = HashSet::new();
    for group in groups {
        for sensor in &mut group.sensors {
            let base = util::slug(&format!(
                "{}/{}/{}",
                group.id,
                sensor.value.category(),
                sensor.name
            ));
            let mut id = base.clone();
            let mut n = 2;
            while !seen.insert(id.clone()) {
                id = format!("{base}-{n}");
                n += 1;
            }
            sensor.id = id;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_are_unique_and_stable() {
        let sensors = vec![
            Sensor::new("CPU Core #1", Value::Clock(1.0)),
            Sensor::new("CPU Core #1", Value::Temperature(1.0)),
            Sensor::new("CPU Core #1", Value::Temperature(1.0)),
        ];
        let mut groups =
            vec![Group { id: "cpu".into(), kind: HardwareKind::Cpu, name: "x".into(), sensors }];
        assign_ids(&mut groups);
        let ids: Vec<&str> = groups[0].sensors.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            ["cpu/clocks/cpu-core-1", "cpu/temperatures/cpu-core-1", "cpu/temperatures/cpu-core-1-2"]
        );
    }
}
