# LinuxHardwareMonitor (LHM)

Hardware sensors for Linux, in the spirit of LibreHardwareMonitor: CPU
clocks, temperatures and load, memory, GPU, drives, network, motherboard and
batteries. Needs no root.

- **Main window**: a tree of all sensors with value, minimum and maximum, a
  plot, renaming and hiding, and menus with every setting.
- **Gadget**: selected sensors on the desktop, a `wlr-layer-shell` surface
  drawn in software.
- **Tray**: the program icon, plus an icon for any sensor you choose.
- **Log** to CSV files and an optional read-only **web page**.

## Where the numbers come from

| Section | Source |
| --- | --- |
| CPU | `/proc/cpuinfo`, `/proc/stat`, `cpufreq` and the `coretemp` / `k10temp` hwmon chip |
| Memory, swap | `/proc/meminfo`; module name from SPD (`ee1004`), else the layout from the DMI data udev exports |
| NVIDIA GPU | NVML (`libnvidia-ml.so.1`, loaded at run time if present) |
| AMD / Intel GPU | DRM sysfs (`gpu_busy_percent`, `mem_info_vram_*`) and the card's hwmon chip |
| Drives | `/sys/block/*/stat`, the `nvme` / `drivetemp` hwmon chips, `statvfs` of mounted filesystems |
| Network | `/sys/class/net/*/statistics` of active physical adapters |
| Motherboard | remaining hwmon chips: temperatures, voltages and fans |
| Batteries | `/sys/class/power_supply` |

SATA drive temperatures need the `drivetemp` kernel module and motherboard
fans need the driver of the board's super-I/O chip (for example `nct6775`).

## Build and install

    packaging/build-deb.sh                      # target/lhm_<version>_<arch>.deb
    sudo apt install ./target/lhm_*_amd64.deb

Or just `cargo build --release` and run `target/release/lhm`.

## Usage

`lhm` opens the main window and starts the background process with the
gadget and the tray icon; `lhm --minimized` starts only the latter two, which
is what *Options → Run On Startup* does. `lhm --quit` stops it and
`lhm --dump` prints all sensors to the terminal.

Right-click a sensor in the main window to show it in the gadget, the tray or
the plot. Drag the gadget with the left mouse button to move it, drag its
left or right edge to change the width, double-click it for the main window
and right-click it for its menu.

Settings live in `~/.config/lhm/config.toml`, which may be edited by hand
(changes apply on save; the program keeps your comments). Choices made for
individual sensors are in `sensors.toml` next to it.

## Requirements

A Wayland session. The gadget needs a compositor with `wlr-layer-shell`: KWin
(Plasma 6), Sway, Hyprland, niri, COSMIC and others; GNOME Shell does not
implement it. X11 sessions are not supported.

## Layout

- `crates/lhm-core`: sensor collection, no UI dependencies
- `crates/lhm`: the program (background process, gadget, tray, main window)
- `packaging`: desktop entry, icon and the Debian package script

## License

[MIT](LICENSE)
