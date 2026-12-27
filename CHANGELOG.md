[English](CHANGELOG.md) | [Русский](CHANGELOG.ru_RU.md)

# Changelog

## 0.2.0-beta — 2026-11-29

First prerelease.

### Added

- **Sensors** without root: processor, memory, swap, graphics (NVIDIA through NVML, AMD and
  Intel through sysfs), drives, network, motherboard and batteries.
- **Main window**: a tree with value, minimum and maximum, a plot, renaming and hiding of
  sensors, light and dark themes, English and Russian.
- **Desktop gadget** for compositors with `wlr-layer-shell` (KDE Plasma 6, Sway, Hyprland and
  others): move, resize, lock, opacity, fonts and colors.
- **Tray icon**, plus an icon for any chosen sensor.
- **CSV log** and an optional read-only **web page**.
- Debian package.
