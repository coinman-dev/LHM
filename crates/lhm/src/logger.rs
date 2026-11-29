//! CSV log of all sensor values.

use std::fs::{self, File, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use jiff::Zoned;
use lhm_core::Group;

use crate::config::{Logging, Rotation};
use crate::prefs::Prefs;

#[derive(Default)]
pub struct Logger {
    open: Option<Open>,
    last: Option<Instant>,
    /// Reported once, not on every tick.
    failed: bool,
}

struct Open {
    file: File,
    ids: Vec<String>,
    /// Date the file was started on.
    day: String,
    settings: Logging,
}

impl Logger {
    pub fn tick(&mut self, settings: &Logging, groups: &[Group], prefs: &Prefs) {
        if !settings.enabled {
            *self = Self::default();
            return;
        }
        // Ticks jitter a little; half a tick early is close enough.
        let interval = Duration::from_secs(settings.interval_s).saturating_sub(Duration::from_millis(300));
        if self.last.is_some_and(|t| t.elapsed() < interval) {
            return;
        }
        self.last = Some(Instant::now());
        match self.write(settings, groups, prefs) {
            Ok(()) => self.failed = false,
            Err(e) => {
                if !self.failed {
                    eprintln!("lhm: cannot write the log in {}: {e}", settings.path().display());
                }
                self.failed = true;
                self.open = None;
            }
        }
    }

    fn write(&mut self, settings: &Logging, groups: &[Group], prefs: &Prefs) -> io::Result<()> {
        let now = Zoned::now();
        let day = now.strftime("%Y-%m-%d").to_string();
        let sensors: Vec<_> = groups.iter().flat_map(|g| g.sensors.iter().map(move |s| (g, s))).collect();
        let ids: Vec<String> = sensors.iter().map(|(_, s)| s.id.clone()).collect();

        // Columns are fixed per file, so a new drive starts a new one.
        let reusable = self.open.as_ref().is_some_and(|open| {
            open.ids == ids
                && open.settings == *settings
                && (settings.rotation == Rotation::Session || open.day == day)
        });
        if !reusable {
            let names = sensors
                .iter()
                .map(|(g, s)| format!("{} {}", prefs.group_name(g), prefs.name(s)));
            let header = format!("Time,{}\n", names.map(|n| quote(&n)).collect::<Vec<_>>().join(","));
            let stem = match settings.rotation {
                Rotation::Session => now.strftime("LHM-%Y-%m-%d_%H-%M-%S").to_string(),
                Rotation::Daily => format!("LHM-{day}"),
            };
            let file = create(&settings.path(), &stem, &header)?;
            self.open = Some(Open { file, ids, day, settings: settings.clone() });
        }

        let mut row = now.strftime("%Y-%m-%d %H:%M:%S").to_string();
        for (_, s) in &sensors {
            // Always a decimal point: the file is for programs.
            row.push_str(&format!(",{}", (s.value.number() * 1000.0).round() / 1000.0));
        }
        row.push('\n');
        match &mut self.open {
            Some(open) => open.file.write_all(row.as_bytes()),
            None => Ok(()),
        }
    }
}

/// Continue `stem.csv` if it has the same columns, otherwise use a free name.
fn create(dir: &Path, stem: &str, header: &str) -> io::Result<File> {
    fs::create_dir_all(dir)?;
    for n in 1..1000 {
        let name = if n == 1 { format!("{stem}.csv") } else { format!("{stem}-{n}.csv") };
        let path: PathBuf = dir.join(name);
        match OpenOptions::new().create_new(true).append(true).open(&path) {
            Ok(mut file) => {
                file.write_all(header.as_bytes())?;
                return Ok(file);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let mut first = String::new();
                BufReader::new(File::open(&path)?).read_line(&mut first)?;
                if first == header {
                    return OpenOptions::new().append(true).open(&path);
                }
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::other("too many log files"))
}

fn quote(s: &str) -> String {
    format!("\"{}\"", s.replace('"', "\"\""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use lhm_core::{HardwareKind, Sensor, Value};

    #[test]
    fn csv() {
        let dir = std::env::temp_dir().join(format!("lhm-log-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let settings = Logging {
            enabled: true,
            rotation: Rotation::Daily,
            directory: dir.to_string_lossy().into_owned(),
            ..Logging::default()
        };
        let group = |n: usize| Group {
            id: "g".into(),
            kind: HardwareKind::Cpu,
            name: "My \"CPU\"".into(),
            sensors: (0..n).map(|_| Sensor::new("T", Value::Temperature(41.5))).collect(),
        };
        let prefs = Prefs::default();
        Logger::default().tick(&settings, &[group(1)], &prefs);
        // A restart on the same day continues the same file ...
        Logger::default().tick(&settings, &[group(1)], &prefs);
        // ... but other columns need another one.
        Logger::default().tick(&settings, &[group(2)], &prefs);
        let mut files: Vec<_> = fs::read_dir(&dir).unwrap().map(|f| f.unwrap().path()).collect();
        files.sort_by_key(|f| f.to_string_lossy().len());
        assert_eq!(files.len(), 2);
        let text = fs::read_to_string(&files[0]).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert_eq!(lines[0], "Time,\"My \"\"CPU\"\" T\"");
        assert!(lines[1].ends_with(",41.5"));
        fs::remove_dir_all(dir).unwrap();
    }
}
