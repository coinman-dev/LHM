//! "Run on startup": an XDG autostart entry for the current user.

use std::io;
use std::path::{Path, PathBuf};
use std::{env, fs};

use crate::config;

fn path() -> PathBuf {
    config::config_home().join("autostart/lhm.desktop")
}

pub fn enabled() -> bool {
    fs::read_to_string(path()).is_ok_and(|text| !text.lines().any(|l| l.trim() == "Hidden=true"))
}

pub fn set(enable: bool) -> io::Result<()> {
    let path = path();
    if !enable {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let exec = quote(&executable()?);
    let entry = format!(
        "[Desktop Entry]\nType=Application\nName=LinuxHardwareMonitor\nExec={exec} --minimized\n\
         Icon=io.github.coinman_dev.LHM\nTerminal=false\n"
    );
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    fs::write(path, entry)
}

/// Path of the running program, also after an upgrade replaced the file.
pub fn executable() -> io::Result<PathBuf> {
    let exe = env::current_exe()?;
    Ok(match exe.to_str().and_then(|s| s.strip_suffix(" (deleted)")) {
        Some(original) => PathBuf::from(original),
        None => exe,
    })
}

/// Quote a path for the Exec key (Desktop Entry Specification).
fn quote(path: &Path) -> String {
    let mut out = String::from("\"");
    for c in path.to_string_lossy().chars() {
        match c {
            // Escaped once for the Exec quoting and once for the string type.
            '\\' => out.push_str(r"\\\\"),
            '"' | '`' | '$' => {
                out.push_str(r"\\");
                out.push(c);
            }
            '%' => out.push_str("%%"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_quoting() {
        assert_eq!(quote(Path::new("/usr/bin/lhm")), "\"/usr/bin/lhm\"");
        assert_eq!(quote(Path::new("/a b/100%/$x")), r#""/a b/100%%/\\$x""#);
    }
}
