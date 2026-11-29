use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use crate::hwmon::{self, Channel};
use crate::util::{list, read, read_num, squeeze, udev_props, udev_unescape};
use crate::{Group, HardwareKind, Sensor, Value};

/// Virtual or media-less block devices that are not physical drives.
const SKIP_PREFIXES: &[&str] = &["loop", "ram", "zram", "dm-", "md", "sr", "fd", "nbd"];

struct Disk {
    name: String,
    model: String,
    temp: Option<Channel>,
    temps: Vec<Channel>,
    id: String,
    prev: Option<IoStat>,
}

/// Cumulative counters from `/sys/block/*/stat`.
#[derive(Clone, Copy)]
struct IoStat {
    read: u64,
    written: u64,
    /// Milliseconds with requests in flight.
    ticks: u64,
}

pub struct Storage {
    names: Vec<String>,
    exclude_usb: bool,
    disks: Vec<Disk>,
}

impl Storage {
    pub fn new(hwmons: &[hwmon::Hwmon], exclude_usb: bool) -> Self {
        let names = disk_names(exclude_usb);
        let disks = names.iter().map(|n| Disk::new(n, hwmons)).collect();
        Self { names, exclude_usb, disks }
    }

    pub fn poll(&mut self, dt: Option<f64>, out: &mut Vec<Group>) {
        // Drives can be hot-plugged; rebuild when the set changes.
        let names = disk_names(self.exclude_usb);
        if names != self.names {
            *self = Self::new(&hwmon::scan(), self.exclude_usb);
        }
        let space = mounted_space();
        for disk in &mut self.disks {
            let mut sensors = Vec::new();
            if let Some(ch) = &disk.temp
                && let Some(t) = ch.celsius()
            {
                let name = match ch.label.as_deref() {
                    Some("Composite") => "Composite Temperature",
                    _ => "Temperature",
                };
                sensors.push(Sensor::new(name, Value::Temperature(t)));
            }
            for (i, ch) in disk.temps.iter().enumerate() {
                if let Some(t) = ch.celsius() {
                    let name = ch.label.clone().unwrap_or_else(|| format!("Temperature #{}", i + 2));
                    sensors.push(Sensor::extra(name, Value::Temperature(t)));
                }
            }
            if let Some(now) = io_stat(&disk.name) {
                let (mut load, mut read, mut written) = (0.0, 0.0, 0.0);
                if let (Some(prev), Some(dt)) = (disk.prev, dt) {
                    let busy_ms = now.ticks.saturating_sub(prev.ticks) as f64;
                    load = (busy_ms / (dt * 1000.0) * 100.0).clamp(0.0, 100.0);
                    read = now.read.saturating_sub(prev.read) as f64 / dt;
                    written = now.written.saturating_sub(prev.written) as f64 / dt;
                }
                disk.prev = Some(now);
                sensors.push(Sensor::new("Total Activity", Value::Load(load as f32)));
                sensors.push(Sensor::extra("Read Rate", Value::Throughput(read)));
                sensors.push(Sensor::extra("Write Rate", Value::Throughput(written)));
            }
            if let Some((free, total)) = space.get(&disk.name).filter(|s| s.1 > 0) {
                let used = total.saturating_sub(*free) as f64 / *total as f64 * 100.0;
                sensors.push(Sensor::extra("Used Space", Value::Load(used as f32)));
            }
            if let Some((free, total)) = space.get(&disk.name) {
                sensors.push(Sensor::new("Free Space", Value::Capacity(*free)));
                sensors.push(Sensor::new("Total Space", Value::Capacity(*total)));
            }
            out.push(Group {
                id: disk.id.clone(),
                kind: HardwareKind::Storage,
                name: disk.model.clone(),
                sensors,
            });
        }
    }
}

impl Disk {
    fn new(name: &str, hwmons: &[hwmon::Hwmon]) -> Self {
        let sys = Path::new("/sys/block").join(name);
        let device = fs::canonicalize(sys.join("device")).ok();
        let mut temps: Vec<Channel> = hwmons
            .iter()
            .filter(|h| h.device.is_some() && h.device == device)
            .flat_map(|h| h.channels("temp"))
            .collect();
        let temp = (!temps.is_empty()).then(|| temps.remove(0));
        // The serial survives renumbering of sdX across boots.
        let serial = udev_prop(&sys, "ID_SERIAL_SHORT").unwrap_or_else(|| name.to_owned());
        Self {
            id: format!("disk/{serial}"),
            name: name.to_owned(),
            model: model(name, &sys),
            temp,
            temps,
            prev: None,
        }
    }
}

fn disk_names(exclude_usb: bool) -> Vec<String> {
    list("/sys/block")
        .into_iter()
        .filter(|name| !SKIP_PREFIXES.iter().any(|p| name.starts_with(p)))
        .filter(|name| {
            let sys = Path::new("/sys/block").join(name);
            let usb = || {
                fs::canonicalize(&sys)
                    .is_ok_and(|p| p.components().any(|c| c.as_os_str().to_string_lossy().starts_with("usb")))
            };
            sys.join("device").exists()
                && read_num::<u64>(sys.join("size")).unwrap_or(0) > 0
                && !(exclude_usb && usb())
        })
        .collect()
}

fn udev_prop(sys: &Path, key: &str) -> Option<String> {
    let dev = read(sys.join("dev"))?;
    udev_props(&format!("b{dev}")).into_iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Full model string. sysfs truncates SCSI/SATA models to 16 characters, so
/// the udev database is preferred.
fn model(name: &str, sys: &Path) -> String {
    udev_prop(sys, "ID_MODEL_ENC")
        .map(|m| udev_unescape(&m))
        .or_else(|| udev_prop(sys, "ID_MODEL"))
        .or_else(|| read(sys.join("device/model")))
        .map(|m| squeeze(&m))
        .filter(|m| !m.is_empty())
        .unwrap_or_else(|| name.to_owned())
}

fn io_stat(name: &str) -> Option<IoStat> {
    // Documentation/block/stat.rst; sectors there are always 512 bytes.
    let text = read(format!("/sys/block/{name}/stat"))?;
    let fields: Vec<u64> = text.split_whitespace().filter_map(|f| f.parse().ok()).collect();
    Some(IoStat {
        read: fields.get(2)? * 512,
        written: fields.get(6)? * 512,
        ticks: *fields.get(9)?,
    })
}

/// (free, total) bytes of the mounted filesystems living on each drive,
/// keyed by drive name. Layers such as partitions, LUKS and LVM are resolved
/// down to the physical drive.
fn mounted_space() -> HashMap<String, (u64, u64)> {
    let mut space: HashMap<String, (u64, u64)> = HashMap::new();
    let mut seen = HashSet::new();
    let mounts = fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    for (source, mount_point) in mounts.lines().filter_map(parse_mount) {
        if !source.starts_with("/dev/") {
            continue;
        }
        // /dev/mapper/* and /dev/disk/by-* are symlinks to the kernel name.
        let Ok(dev) = fs::canonicalize(&source) else { continue };
        let Some(dev_name) = dev.file_name().and_then(|n| n.to_str()) else { continue };
        // One filesystem may be mounted several times (btrfs subvolumes).
        if !seen.insert(dev_name.to_owned()) {
            continue;
        }
        let Some(disk) = root_disk(dev_name, 0) else { continue };
        let Ok(st) = rustix::fs::statvfs(&mount_point) else { continue };
        let entry = space.entry(disk).or_default();
        entry.0 += st.f_bavail * st.f_frsize;
        entry.1 += st.f_blocks * st.f_frsize;
    }
    space
}

/// Extract (source, mount point) from a `/proc/self/mountinfo` line.
fn parse_mount(line: &str) -> Option<(String, PathBuf)> {
    // "36 35 98:0 /root /mnt rw shared:1 - ext4 /dev/sda1 rw": the optional
    // fields end at the " - " separator.
    let (head, tail) = line.split_once(" - ")?;
    let mount_point = head.split(' ').nth(4)?;
    let source = tail.split(' ').nth(1)?;
    Some((unescape_octal(source), PathBuf::from(unescape_octal(mount_point))))
}

/// Decode the `\040`-style escapes the kernel uses for spaces etc.
fn unescape_octal(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && let Some(Ok(b)) = s.get(i + 1..i + 4).map(|digits| u8::from_str_radix(digits, 8))
        {
            out.push(b);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Walk from a block device (partition, dm-crypt, LVM volume, ...) down to
/// the drive that ultimately backs it. Multi-device volumes are attributed to
/// their first member.
fn root_disk(name: &str, depth: u32) -> Option<String> {
    let class = Path::new("/sys/class/block").join(name);
    if class.join("partition").exists() {
        let real = fs::canonicalize(&class).ok()?;
        return real.parent()?.file_name()?.to_str().map(str::to_owned);
    }
    match list(class.join("slaves")).first() {
        Some(slave) if depth < 8 => root_disk(slave, depth + 1),
        _ => Some(name.to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mountinfo_line() {
        let line = r"97 29 0:42 /@home /home/my\040dir rw,noatime shared:50 master:1 - btrfs /dev/mapper/luks-1 rw,ssd";
        assert_eq!(
            parse_mount(line),
            Some(("/dev/mapper/luks-1".to_owned(), PathBuf::from("/home/my dir")))
        );
        assert_eq!(parse_mount("garbage"), None);
        // Escapes cut short or followed by non-ASCII must pass through intact.
        assert_eq!(unescape_octal(r"a\04"), r"a\04");
        assert_eq!(unescape_octal(r"a\0яb"), r"a\0яb");
    }
}
