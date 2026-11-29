//! LinuxHardwareMonitor: hardware sensors in a window, a desktop gadget and
//! the system tray.

mod app;
mod autostart;
mod config;
mod engine;
mod gadget_menu;
mod i18n;
mod ipc;
mod logger;
mod prefs;
mod render;
mod report;
mod scene;
mod tray;
mod web;
mod window;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Duration;

use config::Config;

const HELP: &str = "\
LinuxHardwareMonitor: hardware sensors for the Linux desktop

Usage: lhm [OPTIONS]

Options:
  -m, --minimized       Start with the gadget and the tray icon only
  -d, --dump            Print all sensors once to the terminal and exit
  -c, --config <FILE>   Use this configuration file
      --reset-position  Forget the position chosen by dragging and exit
  -q, --quit            Stop the running instance
  -h, --help            Show this help
  -V, --version         Show the version

Without options the main window is opened, starting the background process
with the gadget and the tray icon if it is not running yet. Settings live in
~/.config/lhm/config.toml and are applied as soon as the file is saved.";

enum Mode {
    Normal,
    Minimized,
    /// The main window process, started by the background process.
    Window,
    Dump,
}

fn main() -> ExitCode {
    let mut mode = Mode::Normal;
    let mut config_path = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-d" | "--dump" => mode = Mode::Dump,
            "-m" | "--minimized" => mode = Mode::Minimized,
            "--window" => mode = Mode::Window,
            "-q" | "--quit" => {
                let stopped = ipc::Connection::open().and_then(|mut c| c.send(&ipc::ToDaemon::Exit));
                return match stopped {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(_) => fail("not running"),
                };
            }
            "-c" | "--config" => match args.next() {
                Some(path) => config_path = Some(PathBuf::from(path)),
                None => return usage_error("--config needs a file path"),
            },
            "--reset-position" => {
                return match config::Position::reset() {
                    Ok(()) => ExitCode::SUCCESS,
                    Err(e) => fail(&format!("cannot reset the position: {e}")),
                };
            }
            "-h" | "--help" => {
                println!("{HELP}");
                return ExitCode::SUCCESS;
            }
            "-V" | "--version" => {
                println!("lhm {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            other => return usage_error(&format!("unknown option {other:?}")),
        }
    }

    // An explicitly given file must exist. The default one is created by the
    // program on first start; --dump only reads and never writes files.
    let explicit = config_path.is_some();
    let config_path = config_path.unwrap_or_else(config::default_config_path);
    let missing = !config_path.exists();
    if missing && !explicit && !matches!(mode, Mode::Dump) {
        write_default_config(&config_path);
    }
    let config = match Config::load(&config_path) {
        Ok(config) => config,
        Err(_) if missing && !explicit => Config::default(),
        Err(e) if explicit => return fail(&format!("{}: {e}", config_path.display())),
        Err(e) => {
            eprintln!("lhm: {}: {e}; using the defaults", config_path.display());
            Config::default()
        }
    };

    match mode {
        Mode::Dump => {
            dump(&config);
            ExitCode::SUCCESS
        }
        Mode::Window => match window::run(config_path, config) {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => fail(&e),
        },
        Mode::Normal | Mode::Minimized => {
            let minimized = matches!(mode, Mode::Minimized);
            match ipc::Server::bind() {
                Ok(Some(server)) => {
                    let open = !minimized && !config.app.start_minimized;
                    // Absolute, because it is passed on to the main window.
                    let path = fs::canonicalize(&config_path).unwrap_or(config_path);
                    match app::run(server, path, config, open) {
                        Ok(()) => ExitCode::SUCCESS,
                        Err(e) => fail(&e.to_string()),
                    }
                }
                Ok(None) if minimized => ExitCode::SUCCESS,
                Ok(None) => {
                    let shown = ipc::Connection::open()
                        .and_then(|mut c| c.send(&ipc::ToDaemon::ShowWindow));
                    match shown {
                        Ok(()) => ExitCode::SUCCESS,
                        Err(e) => fail(&format!("cannot reach the running instance: {e}")),
                    }
                }
                Err(e) => fail(&format!("cannot create the control socket: {e}")),
            }
        }
    }
}

fn fail(message: &str) -> ExitCode {
    eprintln!("lhm: {message}");
    ExitCode::FAILURE
}

fn usage_error(message: &str) -> ExitCode {
    eprintln!("lhm: {message}\nTry 'lhm --help'.");
    ExitCode::from(2)
}

fn write_default_config(path: &Path) {
    let written = path
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(path, config::DEFAULT_CONFIG));
    if let Err(e) = written {
        eprintln!("lhm: cannot create {}: {e}", path.display());
    }
}

/// Print every sensor as text; handy for checking what the machine exposes.
fn dump(config: &Config) {
    // Show everything regardless of which sections the gadget displays.
    let options = lhm_core::Options { chips: true, batteries: true, ..config.options() };
    let mut monitor = lhm_core::Monitor::new(options);
    monitor.poll();
    std::thread::sleep(Duration::from_millis(500));
    print!("{}", report::sensors(&monitor.poll(), config.units()));
}
