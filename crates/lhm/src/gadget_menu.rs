//! Contents and geometry of the gadget's right-click menu.

use crate::config::{Config, Layer};
use crate::i18n::tr;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    ToggleWindow,
    HardwareNames,
    FontSize,
    Opacity,
    Lock,
    AlwaysOnTop,
    HideGadget,
    Exit,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Plain,
    Check(bool),
    /// A value with − and + buttons.
    Stepper(String),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Entry {
    Item { action: Action, label: &'static str, kind: Kind },
    Separator,
}

pub const ROW: f32 = 26.0;
pub const SEPARATOR: f32 = 9.0;
pub const PAD: f32 = 4.0;
pub const FONT: f32 = 13.0;
/// Width of one stepper button and of the value between the buttons.
pub const STEP_BUTTON: f32 = 28.0;
pub const STEP_VALUE: f32 = 48.0;

pub fn entries(config: &Config) -> Vec<Entry> {
    let t = |key| tr(config.russian(), key);
    let item = |action, label, kind| Entry::Item { action, label, kind };
    let on_top = matches!(config.window.layer, Layer::Top | Layer::Overlay);
    vec![
        item(Action::ToggleWindow, t("Hide/Show Main Window"), Kind::Plain),
        Entry::Separator,
        item(Action::HardwareNames, t("Hardware Names"), Kind::Check(config.window.hardware_names)),
        item(Action::FontSize, t("Font Size"), Kind::Stepper(format!("{}", config.style.font_size))),
        item(Action::Opacity, t("Opacity"), Kind::Stepper(format!("{} %", config.window.opacity))),
        Entry::Separator,
        item(Action::Lock, t("Lock Position and Size"), Kind::Check(config.window.locked)),
        item(Action::AlwaysOnTop, t("Always on Top"), Kind::Check(on_top)),
        Entry::Separator,
        item(Action::HideGadget, t("Hide Gadget"), Kind::Plain),
        item(Action::Exit, t("Exit"), Kind::Plain),
    ]
}

pub fn height(entries: &[Entry]) -> f32 {
    PAD * 2.0 + entries.iter().map(entry_height).sum::<f32>()
}

pub fn entry_height(entry: &Entry) -> f32 {
    match entry {
        Entry::Item { .. } => ROW,
        Entry::Separator => SEPARATOR,
    }
}

/// Index of the item under a point.
pub fn hit(entries: &[Entry], y: f64) -> Option<usize> {
    let mut top = PAD;
    for (i, entry) in entries.iter().enumerate() {
        let bottom = top + entry_height(entry);
        if (f64::from(top)..f64::from(bottom)).contains(&y) {
            return matches!(entry, Entry::Item { .. }).then_some(i);
        }
        top = bottom;
    }
    None
}

/// Which stepper button is under a point: -1, +1 or neither.
pub fn step_at(x: f64, width: f64) -> i32 {
    let (button, value) = (f64::from(STEP_BUTTON), f64::from(STEP_VALUE));
    let plus = width - f64::from(PAD) - button;
    let minus = plus - value - button;
    if (plus..plus + button).contains(&x) {
        1
    } else if (minus..minus + button).contains(&x) {
        -1
    } else {
        0
    }
}

/// Apply a click to the config. Returns whether the menu should stay open.
pub fn apply(action: Action, step: i32, config: &mut Config) -> bool {
    match action {
        Action::HardwareNames => config.window.hardware_names ^= true,
        Action::Lock => config.window.locked ^= true,
        Action::AlwaysOnTop => {
            config.window.layer = match config.window.layer {
                Layer::Top | Layer::Overlay => Layer::Bottom,
                Layer::Background | Layer::Bottom => Layer::Top,
            }
        }
        Action::HideGadget => config.window.show = false,
        Action::FontSize => {
            config.style.font_size = (config.style.font_size + step as f32).clamp(6.0, 72.0);
            return true;
        }
        Action::Opacity => {
            let opacity = i32::from(config.window.opacity) + step * 10;
            config.window.opacity = opacity.clamp(10, 100) as u8;
            return true;
        }
        Action::ToggleWindow | Action::Exit => {}
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hit_testing() {
        let entries = entries(&Config::default());
        assert_eq!(hit(&entries, 1.0), None);
        assert_eq!(hit(&entries, 10.0), Some(0));
        // The separator is not clickable.
        assert_eq!(hit(&entries, f64::from(PAD + ROW + 2.0)), None);
        assert_eq!(hit(&entries, f64::from(height(&entries)) - 10.0), Some(entries.len() - 1));
        assert_eq!(step_at(199.0 - 10.0, 200.0), 1);
        assert_eq!(step_at(10.0, 200.0), 0);
    }

    #[test]
    fn steps_stay_valid() {
        let mut c = Config::default();
        for _ in 0..50 {
            assert!(apply(Action::Opacity, -1, &mut c));
        }
        assert_eq!(c.window.opacity, 10);
    }
}
