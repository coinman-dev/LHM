//! Per-sensor choices made in the main window (`sensors.toml`, next to the
//! config). Unlike the config this file is written by the program only.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use lhm_core::{Group, Sensor};
use serde::{Deserialize, Serialize};

use crate::config::{self, Color};

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub hardware: BTreeMap<String, HardwarePref>,
    pub sensors: BTreeMap<String, SensorPref>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct HardwarePref {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SensorPref {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "is_false")]
    pub hidden: bool,
    /// `None` follows the sensor's built-in default.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gadget: Option<bool>,
    #[serde(skip_serializing_if = "is_false")]
    pub plot: bool,
    #[serde(skip_serializing_if = "is_false")]
    pub tray: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<Color>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

impl Prefs {
    /// The file accompanying a config file.
    pub fn path_for(config: &Path) -> PathBuf {
        config.with_file_name("sensors.toml")
    }

    pub fn load(path: &Path) -> Result<Self, String> {
        match fs::read_to_string(path) {
            Ok(text) => toml::from_str(&text).map_err(|e| e.to_string()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(e) => Err(format!("cannot read: {e}")),
        }
    }

    pub fn update(path: &Path, change: impl FnOnce(&mut Prefs)) -> Result<Self, String> {
        let old = Self::load(path)?;
        let mut new = old.clone();
        change(&mut new);
        new.sensors.retain(|_, p| *p != SensorPref::default());
        new.hardware.retain(|_, p| *p != HardwarePref::default());
        if new != old {
            let text = toml::to_string(&new).map_err(|e| e.to_string())?;
            config::write_atomic(path, &text).map_err(|e| format!("cannot write: {e}"))?;
        }
        Ok(new)
    }

    pub fn group_name<'a>(&'a self, group: &'a Group) -> &'a str {
        self.hardware.get(&group.id).and_then(|p| p.name.as_deref()).unwrap_or(&group.name)
    }

    pub fn group_hidden(&self, group: &Group) -> bool {
        self.hardware.get(&group.id).is_some_and(|p| p.hidden)
    }

    pub fn name<'a>(&'a self, sensor: &'a Sensor) -> &'a str {
        self.sensors.get(&sensor.id).and_then(|p| p.name.as_deref()).unwrap_or(&sensor.name)
    }

    pub fn hidden(&self, sensor: &Sensor) -> bool {
        self.sensors.get(&sensor.id).is_some_and(|p| p.hidden)
    }

    pub fn in_gadget(&self, sensor: &Sensor) -> bool {
        self.sensors.get(&sensor.id).and_then(|p| p.gadget).unwrap_or(sensor.gadget)
    }

    pub fn in_plot(&self, sensor: &Sensor) -> bool {
        self.sensors.get(&sensor.id).is_some_and(|p| p.plot)
    }

    pub fn in_tray(&self, sensor: &Sensor) -> bool {
        self.sensors.get(&sensor.id).is_some_and(|p| p.tray)
    }

    pub fn color(&self, sensor: &Sensor) -> Option<Color> {
        self.sensors.get(&sensor.id)?.color
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_drops_defaults() {
        let dir = std::env::temp_dir().join(format!("lhm-prefs-{}", std::process::id()));
        let path = dir.join("sensors.toml");
        Prefs::update(&path, |p| {
            p.sensors.entry("a/b".into()).or_default().gadget = Some(false);
            p.sensors.entry("c".into()).or_default().color = Some(Color([1, 2, 3, 255]));
            p.sensors.entry("unused".into()).or_default();
        })
        .unwrap();
        let loaded = Prefs::load(&path).unwrap();
        assert_eq!(loaded.sensors.len(), 2);
        assert_eq!(loaded.sensors["a/b"].gadget, Some(false));
        assert_eq!(loaded.sensors["c"].color, Some(Color([1, 2, 3, 255])));
        fs::remove_dir_all(dir).unwrap();
    }
}
