//! User configuration (`~/.config/lhm/config.toml`) and the saved gadget
//! position (`~/.local/state/lhm/position`).
//!
//! The file belongs to the user: when the program changes a setting it edits
//! just that value and leaves comments and formatting alone.

use std::env;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use serde::de::{self, Deserializer};
use serde::{Deserialize, Serialize, Serializer};

/// Written on first start so the user has something to edit. Must stay in
/// sync with the `Default` impls below (checked by a test).
pub const DEFAULT_CONFIG: &str = r##"# LinuxHardwareMonitor configuration. Changes are applied on save.

# Sensor refresh period in milliseconds.
interval_ms = 1000
# Interface language: "auto", "en" or "ru".
language = "auto"
# "celsius" or "fahrenheit".
temperature_unit = "celsius"
# How long sensor values are kept for the plot, in seconds.
time_window_s = 600

[app]
# Do not open the main window on start, only the gadget and the tray icon.
start_minimized = false
# Closing the main window leaves the program running in the tray.
close_to_tray = true

[main]
# Main window: "system", "dark" or "light".
theme = "system"
column_value = true
column_min = true
column_max = true
show_hidden = false
show_plot = false
# "bottom" or "right".
plot_location = "bottom"
plot_stroke = 1

# The gadget.
[window]
show = true
# Forbid moving and resizing with the mouse.
locked = false
# Show the hardware names above their sensors.
hardware_names = true
# Overall opacity in percent.
opacity = 100
# Screen corner the gadget is attached to:
# "top-left", "top-right", "bottom-left" or "bottom-right".
anchor = "top-right"
# Distance from that corner in pixels. Dragging the gadget with the left
# mouse button overrides these (run `lhm --reset-position` to undo).
margin_x = 8
margin_y = 8
# Gadget width in pixels; the height follows the content.
width = 260
# Stacking layer: "background", "bottom" (on the desktop, under windows),
# "top" (above windows) or "overlay" (above everything).
layer = "bottom"
# Monitor name such as "DP-2"; empty lets the compositor choose.
output = ""
# Let mouse clicks pass through to the desktop (disables dragging).
click_through = false

[style]
# Font family name or a path to a .ttf/.otf file.
font = "sans-serif"
font_size = 13.0
# Colors are "#rrggbb" or "#rrggbbaa".
background = "#0c1c2ea6"
text = "#ffffff"
header = "#ffffff"
bar_fill = "#7fb6dc"
bar_track = "#ffffff24"
corner_radius = 0.0
# Decimal separator: "auto" (from the locale), "comma" or "point".
decimal = "auto"

[sections]
cpu = true
memory = true
swap = true
gpu = true
storage = true
network = true
# Other hwmon chips: motherboard temperatures and fans, ACPI zones.
chips = true
batteries = true

[cpu]
# One clock row per core in the gadget; false shows only the average and
# maximum.
core_clocks = true

[storage]
exclude_usb = false

# Write sensor values to CSV files.
[logging]
enabled = false
interval_s = 1
# New file per "session" or "daily".
rotation = "session"
# Empty means ~/.local/state/lhm/logs.
directory = ""

# Read-only web page with the sensors.
[web]
enabled = false
# "127.0.0.1" is reachable from this computer only, "0.0.0.0" from the network.
address = "127.0.0.1"
port = 8085
# Basic authentication; only active when both are set. Sent unencrypted.
user = ""
password = ""
"##;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub interval_ms: u64,
    pub language: Language,
    pub temperature_unit: TemperatureUnit,
    pub time_window_s: u64,
    pub app: AppOptions,
    pub main: Main,
    pub window: Window,
    pub style: Style,
    pub sections: Sections,
    pub cpu: Cpu,
    pub storage: StorageOptions,
    pub logging: Logging,
    pub web: Web,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            interval_ms: 1000,
            language: Language::Auto,
            temperature_unit: TemperatureUnit::Celsius,
            time_window_s: 600,
            app: AppOptions::default(),
            main: Main::default(),
            window: Window::default(),
            style: Style::default(),
            sections: Sections::default(),
            cpu: Cpu::default(),
            storage: StorageOptions::default(),
            logging: Logging::default(),
            web: Web::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Language {
    Auto,
    En,
    Ru,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum TemperatureUnit {
    Celsius,
    Fahrenheit,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct AppOptions {
    pub start_minimized: bool,
    pub close_to_tray: bool,
}

impl Default for AppOptions {
    fn default() -> Self {
        Self { start_minimized: false, close_to_tray: true }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Theme {
    System,
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlotLocation {
    Bottom,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Main {
    pub theme: Theme,
    pub column_value: bool,
    pub column_min: bool,
    pub column_max: bool,
    pub show_hidden: bool,
    pub show_plot: bool,
    pub plot_location: PlotLocation,
    pub plot_stroke: u8,
}

impl Default for Main {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            column_value: true,
            column_min: true,
            column_max: true,
            show_hidden: false,
            show_plot: false,
            plot_location: PlotLocation::Bottom,
            plot_stroke: 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageOptions {
    pub exclude_usb: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Rotation {
    Session,
    Daily,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Logging {
    pub enabled: bool,
    pub interval_s: u64,
    pub rotation: Rotation,
    pub directory: String,
}

impl Default for Logging {
    fn default() -> Self {
        Self { enabled: false, interval_s: 1, rotation: Rotation::Session, directory: String::new() }
    }
}

impl Logging {
    pub fn path(&self) -> PathBuf {
        if self.directory.is_empty() {
            state_dir().join("logs")
        } else if let Some(rest) = self.directory.strip_prefix("~/") {
            home().join(rest)
        } else {
            PathBuf::from(&self.directory)
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Web {
    pub enabled: bool,
    pub address: String,
    pub port: u16,
    pub user: String,
    pub password: String,
}

impl Default for Web {
    fn default() -> Self {
        Self {
            enabled: false,
            address: "127.0.0.1".to_owned(),
            port: 8085,
            user: String::new(),
            password: String::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Anchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Anchor {
    pub fn is_right(self) -> bool {
        matches!(self, Anchor::TopRight | Anchor::BottomRight)
    }

    pub fn is_bottom(self) -> bool {
        matches!(self, Anchor::BottomLeft | Anchor::BottomRight)
    }

    fn name(self) -> &'static str {
        match self {
            Anchor::TopLeft => "top-left",
            Anchor::TopRight => "top-right",
            Anchor::BottomLeft => "bottom-left",
            Anchor::BottomRight => "bottom-right",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Layer {
    Background,
    Bottom,
    Top,
    Overlay,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Window {
    pub show: bool,
    pub locked: bool,
    pub hardware_names: bool,
    pub opacity: u8,
    pub anchor: Anchor,
    pub margin_x: i32,
    pub margin_y: i32,
    pub width: u32,
    pub layer: Layer,
    pub output: String,
    pub click_through: bool,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            show: true,
            locked: false,
            hardware_names: true,
            opacity: 100,
            anchor: Anchor::TopRight,
            margin_x: 8,
            margin_y: 8,
            width: 260,
            layer: Layer::Bottom,
            output: String::new(),
            click_through: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Decimal {
    Auto,
    Comma,
    Point,
}

/// Straight (non-premultiplied) RGBA.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(pub [u8; 4]);

impl Color {
    pub fn parse(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if !hex.is_ascii() || !matches!(hex.len(), 6 | 8) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok();
        let alpha = if hex.len() == 8 { byte(3)? } else { 255 };
        Some(Self([byte(0)?, byte(1)?, byte(2)?, alpha]))
    }
}

impl Serialize for Color {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let [r, g, b, a] = self.0;
        let alpha = if a == 255 { String::new() } else { format!("{a:02x}") };
        s.serialize_str(&format!("#{r:02x}{g:02x}{b:02x}{alpha}"))
    }
}

impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        Color::parse(&s)
            .ok_or_else(|| de::Error::custom(format!("invalid color {s:?}, expected \"#rrggbb[aa]\"")))
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub font: String,
    pub font_size: f32,
    pub background: Color,
    pub text: Color,
    pub header: Color,
    pub bar_fill: Color,
    pub bar_track: Color,
    pub corner_radius: f32,
    pub decimal: Decimal,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            font: "sans-serif".to_owned(),
            font_size: 13.0,
            background: Color([0x0c, 0x1c, 0x2e, 0xa6]),
            text: Color([0xff, 0xff, 0xff, 0xff]),
            header: Color([0xff, 0xff, 0xff, 0xff]),
            bar_fill: Color([0x7f, 0xb6, 0xdc, 0xff]),
            bar_track: Color([0xff, 0xff, 0xff, 0x24]),
            corner_radius: 0.0,
            decimal: Decimal::Auto,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Sections {
    pub cpu: bool,
    pub memory: bool,
    pub swap: bool,
    pub gpu: bool,
    pub storage: bool,
    pub network: bool,
    pub chips: bool,
    pub batteries: bool,
}

impl Default for Sections {
    fn default() -> Self {
        Self {
            cpu: true,
            memory: true,
            swap: true,
            gpu: true,
            storage: true,
            network: true,
            chips: true,
            batteries: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Cpu {
    pub core_clocks: bool,
}

impl Default for Cpu {
    fn default() -> Self {
        Self { core_clocks: true }
    }
}

#[derive(Debug)]
pub enum ConfigError {
    Read(std::io::Error),
    Write(std::io::Error),
    Parse(String),
    Invalid(&'static str),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ConfigError::Read(e) => write!(f, "cannot read: {e}"),
            ConfigError::Write(e) => write!(f, "cannot write: {e}"),
            ConfigError::Parse(e) => f.write_str(e),
            ConfigError::Invalid(what) => f.write_str(what),
        }
    }
}

impl Config {
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let cfg: Config = toml::from_str(text).map_err(|e| ConfigError::Parse(e.to_string()))?;
        if !(100..=3_600_000).contains(&cfg.interval_ms) {
            return Err(ConfigError::Invalid("interval_ms must be between 100 and 3600000"));
        }
        if !(80..=4000).contains(&cfg.window.width) {
            return Err(ConfigError::Invalid("window.width must be between 80 and 4000"));
        }
        if !(6.0..=72.0).contains(&cfg.style.font_size) {
            return Err(ConfigError::Invalid("style.font_size must be between 6 and 72"));
        }
        if !(0.0..=64.0).contains(&cfg.style.corner_radius) {
            return Err(ConfigError::Invalid("style.corner_radius must be between 0 and 64"));
        }
        if !(10..=100).contains(&cfg.window.opacity) {
            return Err(ConfigError::Invalid("window.opacity must be between 10 and 100"));
        }
        if !(10..=86_400).contains(&cfg.time_window_s) {
            return Err(ConfigError::Invalid("time_window_s must be between 10 and 86400"));
        }
        if !(1..=4).contains(&cfg.main.plot_stroke) {
            return Err(ConfigError::Invalid("main.plot_stroke must be between 1 and 4"));
        }
        if !(1..=86_400).contains(&cfg.logging.interval_s) {
            return Err(ConfigError::Invalid("logging.interval_s must be between 1 and 86400"));
        }
        Ok(cfg)
    }

    pub fn load(path: &Path) -> Result<Self, ConfigError> {
        Self::parse(&fs::read_to_string(path).map_err(ConfigError::Read)?)
    }

    /// Change settings in the file. Fails without touching it when the file
    /// is currently invalid, so a half-edited config is never clobbered.
    pub fn update(path: &Path, change: impl FnOnce(&mut Config)) -> Result<Config, ConfigError> {
        let text = match fs::read_to_string(path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => DEFAULT_CONFIG.to_owned(),
            Err(e) => return Err(ConfigError::Read(e)),
        };
        let old = Self::parse(&text)?;
        let mut new = old.clone();
        change(&mut new);
        let patched = patch(&text, &old, &new)?;
        // Validates the new values too.
        let new = Self::parse(&patched)?;
        if patched != text {
            write_atomic(path, &patched).map_err(ConfigError::Write)?;
        }
        Ok(new)
    }

    pub fn russian(&self) -> bool {
        match self.language {
            Language::En => false,
            Language::Ru => true,
            Language::Auto => {
                let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
                    .iter()
                    .find_map(|var| env::var(var).ok().filter(|v| !v.is_empty()))
                    .unwrap_or_default();
                locale.starts_with("ru")
            }
        }
    }

    pub fn units(&self) -> Units {
        Units {
            comma: self.decimal_comma(),
            fahrenheit: self.temperature_unit == TemperatureUnit::Fahrenheit,
        }
    }

    pub fn options(&self) -> lhm_core::Options {
        lhm_core::Options {
            cpu: self.sections.cpu,
            cpu_core_clocks: self.cpu.core_clocks,
            memory: self.sections.memory,
            swap: self.sections.swap,
            gpu: self.sections.gpu,
            storage: self.sections.storage,
            network: self.sections.network,
            chips: self.sections.chips,
            batteries: self.sections.batteries,
            exclude_usb: self.storage.exclude_usb,
        }
    }

    /// Whether numbers use a decimal comma.
    pub fn decimal_comma(&self) -> bool {
        match self.style.decimal {
            Decimal::Comma => true,
            Decimal::Point => false,
            Decimal::Auto => locale_uses_comma(),
        }
    }
}

/// How numbers are presented.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Units {
    pub comma: bool,
    pub fahrenheit: bool,
}

/// Apply the differences between two configs to the text of the first.
fn patch(text: &str, old: &Config, new: &Config) -> Result<String, ConfigError> {
    let err = |e: &dyn fmt::Display| ConfigError::Parse(e.to_string());
    let mut doc: toml_edit::DocumentMut = text.parse().map_err(|e| err(&e))?;
    let old = toml::Table::try_from(old).map_err(|e| err(&e))?;
    let new = toml::Table::try_from(new).map_err(|e| err(&e))?;
    patch_table(doc.as_table_mut(), &old, &new);
    Ok(doc.to_string())
}

fn patch_table(doc: &mut dyn toml_edit::TableLike, old: &toml::Table, new: &toml::Table) {
    for (key, value) in new {
        if old.get(key) == Some(value) {
            continue;
        }
        if let toml::Value::Table(sub) = value {
            if doc.get(key).is_none() {
                doc.insert(key, toml_edit::table());
            }
            let empty = toml::Table::new();
            let old_sub = old.get(key).and_then(toml::Value::as_table).unwrap_or(&empty);
            if let Some(table) = doc.get_mut(key).and_then(toml_edit::Item::as_table_like_mut) {
                patch_table(table, old_sub, sub);
            }
            continue;
        }
        let mut edited: toml_edit::Value = match value {
            toml::Value::String(v) => v.as_str().into(),
            toml::Value::Integer(v) => (*v).into(),
            toml::Value::Float(v) => (*v).into(),
            toml::Value::Boolean(v) => (*v).into(),
            // The config has no arrays or dates.
            _ => continue,
        };
        match doc.get_mut(key) {
            Some(item) => {
                if let Some(decor) = item.as_value().map(|v| v.decor().clone()) {
                    *edited.decor_mut() = decor;
                }
                *item = toml_edit::Item::Value(edited);
            }
            None => {
                doc.insert(key, toml_edit::Item::Value(edited));
            }
        }
    }
}

/// Replace a file in one step, so readers never see it half-written. The
/// result is private to the user: the config may hold a password.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    // Write through symlinks (dotfile managers) instead of replacing them.
    let target = fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    if let Some(dir) = target.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut name = target.file_name().unwrap_or_default().to_owned();
    name.push(format!(".{}.tmp", std::process::id()));
    let temp = target.with_file_name(name);
    let _ = fs::remove_file(&temp);
    let mut file = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&temp)?;
    let result = file
        .write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .and_then(|()| fs::rename(&temp, &target));
    if result.is_err() {
        let _ = fs::remove_file(&temp);
    }
    result
}

fn locale_uses_comma() -> bool {
    // Languages whose conventional decimal separator is a comma.
    const COMMA: &[&str] = &[
        "be", "bg", "ca", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hr", "hu", "id", "it",
        "kk", "lt", "lv", "nb", "nl", "nn", "no", "pl", "pt", "ro", "ru", "sk", "sl", "sr", "sv",
        "tr", "uk", "vi",
    ];
    let locale = ["LC_ALL", "LC_NUMERIC", "LANG"]
        .iter()
        .find_map(|var| env::var(var).ok().filter(|v| !v.is_empty()))
        .unwrap_or_default();
    let language = locale.split(['_', '.', '@']).next().unwrap_or_default();
    COMMA.contains(&language)
}

fn xdg_dir(var: &str, home_relative: &str) -> PathBuf {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| home().join(home_relative))
}

pub fn home() -> PathBuf {
    PathBuf::from(env::var_os("HOME").unwrap_or_else(|| "/".into()))
}

pub fn config_home() -> PathBuf {
    xdg_dir("XDG_CONFIG_HOME", ".config")
}

pub fn state_dir() -> PathBuf {
    xdg_dir("XDG_STATE_HOME", ".local/state").join("lhm")
}

pub fn default_config_path() -> PathBuf {
    config_home().join("lhm/config.toml")
}

pub fn position_path() -> PathBuf {
    state_dir().join("position")
}

/// Gadget position chosen by dragging. Kept apart from the config so the
/// user's file (and its comments) is never rewritten by the program.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    pub anchor: Anchor,
    pub margin_x: i32,
    pub margin_y: i32,
}

impl Position {
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split_whitespace();
        let anchor = match parts.next()? {
            "top-left" => Anchor::TopLeft,
            "top-right" => Anchor::TopRight,
            "bottom-left" => Anchor::BottomLeft,
            "bottom-right" => Anchor::BottomRight,
            _ => return None,
        };
        Some(Self { anchor, margin_x: parts.next()?.parse().ok()?, margin_y: parts.next()?.parse().ok()? })
    }

    /// The saved position, if it belongs to the anchor currently configured.
    pub fn load(anchor: Anchor) -> Option<Self> {
        let saved = Self::parse(&fs::read_to_string(position_path()).ok()?)?;
        (saved.anchor == anchor).then_some(saved)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = position_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, format!("{} {} {}\n", self.anchor.name(), self.margin_x, self.margin_y))
    }

    pub fn reset() -> std::io::Result<()> {
        match fs::remove_file(position_path()) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_matches_defaults() {
        assert_eq!(Config::parse(DEFAULT_CONFIG).unwrap(), Config::default());
    }

    #[test]
    fn patch_keeps_comments() {
        let text = "# mine\ninterval_ms = 1000 # fast\n\n[window]\nlayer = \"bottom\" # under\n";
        let old = Config::parse(text).unwrap();
        let mut new = old.clone();
        new.interval_ms = 500;
        new.window.layer = Layer::Top;
        new.style.background = Color([1, 2, 3, 4]);
        let patched = patch(text, &old, &new).unwrap();
        assert!(patched.starts_with("# mine\ninterval_ms = 500 # fast\n"), "{patched}");
        assert!(patched.contains("layer = \"top\" # under"), "{patched}");
        assert_eq!(Config::parse(&patched).unwrap(), new);
        // Only what changed is written.
        assert!(!patched.contains("font"), "{patched}");
    }

    #[test]
    fn update_leaves_broken_files_alone() {
        let dir = env::temp_dir().join(format!("lhm-test-{}", std::process::id()));
        let path = dir.join("config.toml");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, "interval_ms = ").unwrap();
        assert!(Config::update(&path, |c| c.interval_ms = 500).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "interval_ms = ");
        fs::write(&path, "").unwrap();
        // An out-of-range value is refused before anything is written.
        assert!(Config::update(&path, |c| c.interval_ms = 1).is_err());
        assert_eq!(Config::update(&path, |c| c.interval_ms = 500).unwrap().interval_ms, 500);
        assert_eq!(Config::load(&path).unwrap().interval_ms, 500);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn empty_file_is_defaults() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn rejects_bad_input() {
        assert!(Config::parse("interval_ms = 5").is_err());
        assert!(Config::parse("[style]\nbackground = \"blue\"").is_err());
        assert!(Config::parse("[window]\nancor = \"top-left\"").is_err());
    }

    #[test]
    fn colors() {
        assert_eq!(Color::parse("#0c1c2ea6"), Some(Color([0x0c, 0x1c, 0x2e, 0xa6])));
        assert_eq!(Color::parse("#ffffff"), Some(Color([255, 255, 255, 255])));
        assert_eq!(Color::parse("ffffff"), None);
        assert_eq!(Color::parse("#fffff"), None);
        assert_eq!(Color::parse("#ффф"), None);
    }

    #[test]
    fn position_round_trip() {
        let p = Position::parse("bottom-left 12 -3\n").unwrap();
        assert_eq!(p, Position { anchor: Anchor::BottomLeft, margin_x: 12, margin_y: -3 });
        assert_eq!(Position::parse("center 1 2"), None);
        assert_eq!(Position::parse("top-left 1"), None);
    }
}
