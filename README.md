[English](README.md) | [Русский](README.ru_RU.md)

<p align="center">
  <img src="packaging/io.github.coinman_dev.LHM.svg" alt="LinuxHardwareMonitor" width="128">
</p>

<h1 align="center">LinuxHardwareMonitor</h1>
<p align="center">Temperatures, clocks, load and other hardware sensors for Linux — in a window, on the desktop and in the tray.</p>

[![Release](https://img.shields.io/badge/release-0.2.0--beta-orange)](https://github.com/coinman-dev/LHM/releases/tag/v0.2.0-beta)
[![Linux](https://img.shields.io/badge/Linux-Ubuntu%2026.04%2B-blue)](#download)
[![Display](https://img.shields.io/badge/display-Wayland-blue)](#requirements)
[![Rust](https://img.shields.io/badge/Rust-1.95%2B-orange)](#building)
[![License](https://img.shields.io/badge/license-MIT-blue)](LICENSE)

**LinuxHardwareMonitor** (LHM for short) shows what the sensors of a computer
report: the processor, memory, graphics card, drives, network, motherboard and
batteries. It reads them from the Linux kernel and the NVIDIA driver and needs
no root. The program is written in the spirit of
[LibreHardwareMonitor](https://github.com/LibreHardwareMonitor/LibreHardwareMonitor)
for Windows; it is an independent project and shares no code with it.

> **0.2.0-beta is a prerelease.** It has been tested on one computer: an Intel
> processor, an NVIDIA graphics card and KDE Plasma 6. AMD and Intel graphics
> and batteries are supported but have not been tried on real hardware yet.

## Download

| Edition | Download | Usage |
|---|---|---|
| Linux package | [lhm_0.2.0-beta_amd64.deb](https://github.com/coinman-dev/LHM/releases/download/v0.2.0-beta/lhm_0.2.0-beta_amd64.deb) | `sudo apt install ./lhm_0.2.0-beta_amd64.deb` installs the program with its menu entry and icon. |

Ubuntu 26.04 or newer, amd64: the package needs glibc 2.43. On an older system,
[build it there](#building). No advertising, telemetry or update checks: the
program makes no network connections of its own.
[All releases](https://github.com/coinman-dev/LHM/releases) ·
[Changelog](CHANGELOG.md).

## Quick start

1. Install the package and open **LinuxHardwareMonitor** from the applications
   menu, or run `lhm`. The main window, the desktop gadget and a tray icon
   appear.
2. Right-click a sensor in the main window to show it in the gadget, in the
   tray or in the plot, to rename it or to hide it.
3. Drag the gadget to its place. Colors, font, monitor and layer are under
   **Options → Gadget…**.
4. Turn on **Options → Run On Startup** if the gadget should be there after
   every login. It is off after the installation.

Closing the main window leaves the gadget and the tray icon running;
**File → Exit** stops everything. The interface is in English and Russian, with
light, dark and system themes.

## Features

- **Main window**: a tree of all sensors with the current value, minimum and
  maximum. Hardware and sensors can be renamed and hidden, columns turned off.
- **Plot** of any sensors, one strip per kind of value, for the last 30 seconds
  up to 24 hours, below the list or beside it.
- **Desktop gadget**: chosen sensors on the desktop, under the windows or above
  them. Percentages are drawn as bars. It keeps its place, stays clear of the
  panels and can let clicks through.
- **Tray**: the program's icon, and a separate icon with the number for any
  sensor.
- **Log** of all sensors to CSV files, a new one per run or per day.
- **Web page** with the sensors and the same data as JSON; read-only, off by
  default, and reachable from this computer only unless you change the address.
- **Report** of all sensors to a text file, and `lhm --dump` for the terminal.
- Celsius or Fahrenheit, a refresh interval from 250 ms to 10 s in the menu.
- Settings in a plain TOML file that can be edited by hand while the program
  runs; your comments in it are kept.

### Sensors

| Hardware | What is shown | Source |
|---|---|---|
| Processor | clock per core, core and package temperatures, load in total and per thread | `/proc/stat`, `cpufreq`, the `coretemp` or `k10temp` driver |
| Memory, swap | load, used and available | `/proc/meminfo`; the module name from SPD or DMI |
| NVIDIA graphics | clocks, temperature, load, video engine, bus, fan, power, memory | NVML, which comes with the proprietary driver |
| AMD and Intel graphics | what the driver reports: clock, temperature, load, fan, power, memory | the kernel's DRM and hwmon interfaces |
| Drives | temperatures, activity, read and write rates, used and free space | `/sys/block`, the `nvme` and `drivetemp` drivers |
| Network | data and speed in both directions | `/sys/class/net`, connected physical adapters |
| Motherboard | temperatures, voltages, fans and their duty | the remaining hwmon chips |
| Batteries | charge, voltage, power, health | `/sys/class/power_supply` |

Two kinds of sensors depend on a kernel module that may not be loaded:

- temperatures of SATA drives need `drivetemp`;
- motherboard fans and voltages need the driver of the board's monitoring chip,
  often `nct6775` or `it87`.

`sudo modprobe drivetemp` loads one until the next restart; a file in
`/etc/modules-load.d/` with its name does so on every start.

## Gadget controls

| Action | Result |
|---|---|
| Drag with the left button | moves the gadget |
| Drag the left or right edge | changes its width |
| Double click | opens or closes the main window |
| Right click | menu: hardware names, font size, opacity, lock, always on top, hide |

If the gadget cannot be seen, it is most likely under a window: it lies on the
desktop by default. Choose **Always on Top**, or another monitor in
**Options → Gadget…**.

## Requirements

- A Wayland session; X11 sessions are not supported.
- For the gadget, a compositor with `wlr-layer-shell`: KWin (Plasma 6), Sway,
  Hyprland, niri, COSMIC and others. GNOME does not have it, so there is no
  gadget on GNOME; the main window does not depend on it.
- For the tray icons, a panel that shows StatusNotifierItem icons. GNOME needs
  an extension for that.

## Current boundaries

- Sensors are only read: there is no fan control.
- There is no S.M.A.R.T. data beyond the temperature.
- The space of a drive is the sum of its mounted partitions. Drives with
  nothing mounted show no space.
- A filesystem spread over several drives is counted on the first of them.
- The web page has no encryption, and its password is stored in the settings
  file as plain text. Do not open it to a network you do not trust.

## Settings and data

| What | Where |
|---|---|
| Settings | `~/.config/lhm/config.toml` |
| Names, visibility, colors, gadget and tray choices of the sensors | `~/.config/lhm/sensors.toml` |
| Position of the gadget | `~/.local/state/lhm/position` |
| Sensor logs, if turned on | `~/.local/state/lhm/logs`, or the folder you choose |
| Autostart entry, if turned on | `~/.config/autostart/lhm.desktop` |

Removing the package keeps these files. Turn **Run On Startup** off before
removing it, or delete the autostart entry by hand.

## Command line

```bash
lhm                    # open the main window; start the program if needed
lhm --minimized        # only the gadget and the tray icon
lhm --dump             # print all sensors and exit
lhm --quit             # stop the running program
lhm --reset-position   # forget where the gadget was dragged to
lhm --config FILE      # use another settings file
lhm --help
```

## Building

Rust 1.95 or newer and a C linker (`build-essential`) are enough; no
development packages are needed.

```bash
cargo test --workspace --locked
cargo build --release --locked     # target/release/lhm
packaging/build-deb.sh             # target/lhm_<version>_amd64.deb
sudo apt install ./target/lhm_*_amd64.deb
```

The package requires at least the glibc it was built against, so build it on
the oldest system it should run on.

| Folder | Contents |
|---|---|
| `crates/lhm-core` | reading the sensors, without any interface |
| `crates/lhm` | the program: background process, gadget, tray, main window, log, web page |
| `packaging` | menu entry, icon and the script that builds the package |
| `scripts` | `clean-artifacts.sh`: removes build results or makes a light source archive |

`THIRD-PARTY-NOTICES.txt` is generated with
[cargo-about](https://github.com/EmbarkStudios/cargo-about) after the
dependencies change:
`cargo about generate --locked about.hbs -o THIRD-PARTY-NOTICES.txt`.

## License

[MIT](LICENSE). Third-party libraries and fonts built into the program keep
their own licenses; see [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt).
