//! Plain-text listing of the sensors.

use std::fmt::Write;

use lhm_core::Group;

use crate::config::Units;
use crate::engine::Snapshot;
use crate::scene;

pub fn sensors(groups: &[Group], units: Units) -> String {
    let mut out = String::new();
    for group in groups {
        let _ = writeln!(out, "{}", group.name);
        for s in &group.sensors {
            let _ = writeln!(out, "  {:<28} {:>14}", s.name, scene::text(s.value, units));
        }
    }
    out
}

/// The file written by "Save Report": system information and all sensors
/// with their identifiers, minimum and maximum.
pub fn full(snapshot: &Snapshot, units: Units) -> String {
    let read = |path: &str| std::fs::read_to_string(path).unwrap_or_default().trim().to_owned();
    let os = read("/etc/os-release");
    let os = os
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .unwrap_or("Linux")
        .trim_matches('"');
    let mut out = String::new();
    let _ = writeln!(out, "LinuxHardwareMonitor {} report", env!("CARGO_PKG_VERSION"));
    let _ = writeln!(out, "Time:   {}", jiff::Zoned::now().strftime("%Y-%m-%d %H:%M:%S"));
    let _ = writeln!(out, "System: {os}");
    let _ = writeln!(out, "Kernel: {}", read("/proc/sys/kernel/osrelease"));
    let board = ["board_vendor", "board_name"].map(|f| read(&format!("/sys/class/dmi/id/{f}")));
    let _ = writeln!(out, "Board:  {}", board.join(" "));
    for group in &snapshot.groups {
        let _ = writeln!(out, "\n{}  [{}]", group.name, group.id);
        for s in &group.sensors {
            let text = |n: f64| scene::text(s.value.with_number(n), units);
            let (min, max) = snapshot.range.get(&s.id).map_or(Default::default(), |r| (text(r.0), text(r.1)));
            let _ = writeln!(
                out,
                "  {:<28} {:>14} {min:>14} {max:>14}  {}",
                s.name,
                scene::text(s.value, units),
                s.id
            );
        }
    }
    out
}
