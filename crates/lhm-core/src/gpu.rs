use std::ffi::OsStr;
use std::fs;
use std::path::PathBuf;

use nvml_wrapper::enum_wrappers::device::{Clock, PcieUtilCounter, TemperatureSensor};
use nvml_wrapper::{Device, Nvml};

use crate::hwmon::Hwmon;
use crate::util::{list, read_hex, read_num};
use crate::{Group, HardwareKind, Sensor, Value};

const VENDOR_AMD: u32 = 0x1002;
const VENDOR_NVIDIA: u32 = 0x10de;
const VENDOR_INTEL: u32 = 0x8086;

pub struct Gpus {
    nvml: Option<Nvml>,
    drm: Vec<DrmGpu>,
}

impl Gpus {
    pub fn new(hwmons: &[Hwmon]) -> Self {
        // Only the versioned soname exists unless the -dev package is installed.
        let nvml = Nvml::builder()
            .lib_path(OsStr::new("libnvidia-ml.so.1"))
            .init()
            .or_else(|_| Nvml::init())
            .ok();
        let drm = list("/sys/class/drm")
            .into_iter()
            .filter(|n| n.strip_prefix("card").is_some_and(|i| i.parse::<u32>().is_ok()))
            .filter_map(|card| DrmGpu::new(&card, hwmons))
            // NVML covers the proprietary driver far better than sysfs does.
            .filter(|gpu| !(nvml.is_some() && gpu.vendor == VENDOR_NVIDIA))
            .collect();
        Self { nvml, drm }
    }

    pub fn poll(&self, out: &mut Vec<Group>) {
        if let Some(nvml) = &self.nvml {
            for index in 0..nvml.device_count().unwrap_or(0) {
                if let Some(group) = poll_nvidia(nvml, index) {
                    out.push(group);
                }
            }
        }
        out.extend(self.drm.iter().map(DrmGpu::poll));
    }
}

fn poll_nvidia(nvml: &Nvml, index: u32) -> Option<Group> {
    let dev = nvml.device_by_index(index).ok()?;
    let mut name = dev.name().unwrap_or_else(|_| "GPU".to_owned());
    if !name.to_ascii_lowercase().contains("nvidia") {
        name = format!("NVIDIA {name}");
    }

    // Every query is optional: older cards and drivers lack some of them.
    let mut sensors = Vec::new();
    if let Ok(mhz) = dev.clock_info(Clock::Graphics) {
        sensors.push(Sensor::new("GPU Core", Value::Clock(mhz as f32)));
    }
    if let Ok(mhz) = dev.clock_info(Clock::Memory) {
        sensors.push(Sensor::extra("GPU Memory", Value::Clock(mhz as f32)));
    }
    if let Ok(t) = dev.temperature(TemperatureSensor::Gpu) {
        sensors.push(Sensor::new("GPU Core Temp", Value::Temperature(t as f32)));
    }
    if let Ok(util) = dev.utilization_rates() {
        sensors.push(Sensor::new("GPU Core Load", Value::Load(util.gpu as f32)));
    }
    let encoder = dev.encoder_utilization().map(|u| u.utilization).ok();
    let decoder = dev.decoder_utilization().map(|u| u.utilization).ok();
    if let Some(video) = encoder.max(decoder) {
        sensors.push(Sensor::new("GPU Video Engine", Value::Load(video as f32)));
    }
    let memory = dev.memory_info().ok();
    if let Some(mem) = memory.as_ref().filter(|m| m.total > 0) {
        let load = mem.used as f64 / mem.total as f64 * 100.0;
        sensors.push(Sensor::new("GPU Memory", Value::Load(load as f32)));
    }
    if let Some(load) = pcie_load(&dev) {
        sensors.push(Sensor::new("GPU Bus", Value::Load(load)));
    }
    if let Ok(duty) = dev.fan_speed(0) {
        sensors.push(Sensor::new("GPU Fan", Value::Level(duty as f32)));
    }
    if let Ok(milliwatts) = dev.power_usage() {
        sensors.push(Sensor::new("GPU Power", Value::Power(milliwatts as f32 / 1000.0)));
    }
    if let Some(mem) = memory {
        sensors.push(Sensor::new("GPU Memory Used", Value::SmallData(mem.used)));
        sensors.push(Sensor::new("GPU Memory Total", Value::SmallData(mem.total)));
    }
    let id = dev.uuid().unwrap_or_else(|_| index.to_string());
    Some(Group { id: format!("gpu/{id}"), kind: HardwareKind::Gpu, name, sensors })
}

/// Busier direction of the PCIe link as a percentage of its current capacity.
/// NVML samples each counter for about 20 ms.
fn pcie_load(dev: &Device) -> Option<f32> {
    // Usable MB/s per lane after encoding overhead.
    let per_lane = match dev.current_pcie_link_gen().ok()? {
        1 => 250.0,
        2 => 500.0,
        3 => 985.0,
        4 => 1969.0,
        5 => 3938.0,
        _ => return None,
    };
    let capacity = per_lane * dev.current_pcie_link_width().ok()? as f32;
    let rx = dev.pcie_throughput(PcieUtilCounter::Receive).ok()?;
    let tx = dev.pcie_throughput(PcieUtilCounter::Send).ok()?;
    if capacity <= 0.0 {
        return None;
    }
    // Throughput is reported in KB/s.
    Some((rx.max(tx) as f32 / 1000.0 / capacity * 100.0).clamp(0.0, 100.0))
}

/// A GPU driven by an in-kernel DRM driver (amdgpu, i915, xe, nouveau),
/// read through sysfs and its hwmon chip.
struct DrmGpu {
    id: String,
    name: String,
    vendor: u32,
    /// `/sys/class/drm/cardN`
    card: PathBuf,
    hwmon: Option<PathBuf>,
}

impl DrmGpu {
    fn new(card: &str, hwmons: &[Hwmon]) -> Option<Self> {
        let card = PathBuf::from("/sys/class/drm").join(card);
        // Virtual outputs (vkms, simpledrm) have no PCI ids.
        let vendor = read_hex(card.join("device/vendor"))?;
        let device = read_hex(card.join("device/device"))?;
        let pci = fs::canonicalize(card.join("device")).ok();
        let hwmon = hwmons
            .iter()
            .find(|h| h.device.is_some() && h.device == pci)
            .map(|h| h.path.clone());
        let slot = pci.as_deref().and_then(|p| p.file_name()).and_then(|n| n.to_str());
        let id = format!("gpu/{}", slot.unwrap_or("0"));
        Some(Self { id, name: pci_name(vendor, device), vendor, card, hwmon })
    }

    fn poll(&self) -> Group {
        let dev = self.card.join("device");
        let hw = |file: &str| self.hwmon.as_ref().and_then(|h| read_num::<f64>(h.join(file)));
        let mut sensors = Vec::new();

        // amdgpu exposes the core clock in Hz; Intel in MHz.
        let clock = hw("freq1_input")
            .map(|hz| hz / 1e6)
            .or_else(|| read_num(self.card.join("gt_cur_freq_mhz")))
            .or_else(|| read_num(self.card.join("gt/gt0/rps_cur_freq_mhz")));
        if let Some(mhz) = clock {
            sensors.push(Sensor::new("GPU Core", Value::Clock(mhz as f32)));
        }
        if let Some(milli) = hw("temp1_input") {
            sensors.push(Sensor::new("GPU Core Temp", Value::Temperature((milli / 1000.0) as f32)));
        }
        if let Some(load) = read_num::<f32>(dev.join("gpu_busy_percent")) {
            sensors.push(Sensor::new("GPU Core Load", Value::Load(load)));
        }
        let used = read_num::<u64>(dev.join("mem_info_vram_used"));
        let total = read_num::<u64>(dev.join("mem_info_vram_total")).filter(|t| *t > 0);
        if let (Some(used), Some(total)) = (used, total) {
            let load = used as f64 / total as f64 * 100.0;
            sensors.push(Sensor::new("GPU Memory", Value::Load(load as f32)));
        }
        if let Some(rpm) = hw("fan1_input") {
            sensors.push(Sensor::new("GPU Fan", Value::Fan(rpm as f32)));
        }
        if let Some(microwatts) = hw("power1_average").or_else(|| hw("power1_input")) {
            sensors.push(Sensor::new("GPU Power", Value::Power((microwatts / 1e6) as f32)));
        }
        if let (Some(used), Some(total)) = (used, total) {
            sensors.push(Sensor::new("GPU Memory Used", Value::SmallData(used)));
            sensors.push(Sensor::new("GPU Memory Total", Value::SmallData(total)));
        }
        Group {
            id: self.id.clone(),
            kind: HardwareKind::Gpu,
            name: self.name.clone(),
            sensors,
        }
    }
}

/// Marketing name from the system's `pci.ids`, e.g. "AMD Radeon RX 6600".
fn pci_name(vendor: u32, device: u32) -> String {
    let brand = match vendor {
        VENDOR_AMD => "AMD",
        VENDOR_NVIDIA => "NVIDIA",
        VENDOR_INTEL => "Intel",
        _ => "GPU",
    };
    let model = ["/usr/share/hwdata/pci.ids", "/usr/share/misc/pci.ids"]
        .iter()
        .find_map(|path| fs::read_to_string(path).ok())
        .and_then(|ids| lookup_pci_ids(&ids, vendor, device));
    match model {
        Some(model) if model.starts_with(brand) => model,
        Some(model) => format!("{brand} {model}"),
        None => format!("{brand} GPU"),
    }
}

fn lookup_pci_ids(ids: &str, vendor: u32, device: u32) -> Option<String> {
    let vendor_tag = format!("{vendor:04x}  ");
    let device_tag = format!("\t{device:04x}  ");
    let mut lines = ids.lines().skip_while(|l| !l.starts_with(&vendor_tag)).skip(1);
    let full = lines
        .by_ref()
        // The vendor block ends at the next unindented, non-comment line.
        .take_while(|l| l.starts_with('\t') || l.starts_with('#') || l.is_empty())
        .find_map(|l| l.strip_prefix(&device_tag))?;
    // "Navi 23 [Radeon RX 6600/6600 XT/6600M]": the bracketed part is the
    // name people know.
    let name = match (full.find('['), full.rfind(']')) {
        (Some(open), Some(close)) if open < close => &full[open + 1..close],
        _ => full,
    };
    Some(name.trim().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pci_ids() {
        let ids = "# comment\n1002  Advanced Micro Devices, Inc. [AMD/ATI]\n\t73ff  Navi 23 [Radeon RX 6600/6600 XT/6600M]\n\t\t1002 0000  Subsystem\n\t7340  Plain Name\n8086  Intel Corporation\n\t4680  AlderLake-S GT1\n";
        assert_eq!(lookup_pci_ids(ids, 0x1002, 0x73ff).as_deref(), Some("Radeon RX 6600/6600 XT/6600M"));
        assert_eq!(lookup_pci_ids(ids, 0x1002, 0x7340).as_deref(), Some("Plain Name"));
        // A device id must not leak in from another vendor's block.
        assert_eq!(lookup_pci_ids(ids, 0x1002, 0x4680), None);
        assert_eq!(lookup_pci_ids(ids, 0x8086, 0x4680).as_deref(), Some("AlderLake-S GT1"));
    }
}
