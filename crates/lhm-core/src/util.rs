use std::fs;
use std::path::Path;
use std::str::FromStr;

/// Read a small sysfs/procfs file, trimmed. `None` if missing or unreadable.
pub fn read(path: impl AsRef<Path>) -> Option<String> {
    let s = fs::read_to_string(path).ok()?;
    Some(s.trim().to_owned())
}

pub fn read_num<T: FromStr>(path: impl AsRef<Path>) -> Option<T> {
    read(path)?.parse().ok()
}

/// Parse `0x10de`-style hex ids.
pub fn read_hex(path: impl AsRef<Path>) -> Option<u32> {
    let s = read(path)?;
    u32::from_str_radix(s.trim_start_matches("0x"), 16).ok()
}

/// Sorted directory entry names; empty if the directory cannot be read.
pub fn list(dir: impl AsRef<Path>) -> Vec<String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort_by_cached_key(|name| natural_key(name));
    names
}

/// Sort key that orders `hwmon10` after `hwmon9` and `cpu2` before `cpu10`.
fn natural_key(s: &str) -> (String, u64, String) {
    let digits_at = s.find(|c: char| c.is_ascii_digit()).unwrap_or(s.len());
    let (prefix, rest) = s.split_at(digits_at);
    let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
    (prefix.to_owned(), rest[..end].parse().unwrap_or(0), rest[end..].to_owned())
}

/// Properties (`E:KEY=value` lines) of a udev database entry such as
/// `/run/udev/data/b8:0`. The database is world-readable.
pub fn udev_props(entry: &str) -> Vec<(String, String)> {
    let Ok(text) = fs::read_to_string(format!("/run/udev/data/{entry}")) else {
        return Vec::new();
    };
    text.lines()
        .filter_map(|l| l.strip_prefix("E:"))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.to_owned(), v.to_owned()))
        .collect()
}

/// Decode udev's `\x20` escapes (used by `*_ENC` properties).
pub fn udev_unescape(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && bytes.get(i + 1) == Some(&b'x')
            && let Some(Ok(b)) = s.get(i + 2..i + 4).map(|digits| u8::from_str_radix(digits, 16))
        {
            out.push(b);
            i += 4;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Lowercase identifier: `/` is kept, everything else that is not
/// alphanumeric collapses into single dashes.
pub fn slug(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if c.is_alphanumeric() || c == '/' {
            out.extend(c.to_lowercase());
        } else if !out.ends_with(['-', '/']) && !out.is_empty() {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_owned()
}

/// Collapse runs of whitespace into single spaces and trim.
pub fn squeeze(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn natural_order() {
        let mut v = vec!["hwmon10", "hwmon2", "hwmon1"];
        v.sort_by_cached_key(|name| natural_key(name));
        assert_eq!(v, ["hwmon1", "hwmon2", "hwmon10"]);
    }

    #[test]
    fn unescape() {
        assert_eq!(udev_unescape(r"SSD\x20960GB\x20\x20"), "SSD 960GB  ");
        assert_eq!(udev_unescape(r"plain\x"), r"plain\x");
    }
}
