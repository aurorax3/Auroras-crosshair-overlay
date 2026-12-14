//! The shared, backwards-compatible text configuration and asset locations.
use std::env;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

#[derive(Clone, Debug, PartialEq)]
pub struct Config {
    pub scale: f32,
    pub crosshair: String,
}

pub type Settings = Config;

impl Default for Config {
    fn default() -> Self {
        Self {
            scale: 1.0,
            crosshair: "dots/osupink.png".into(),
        }
    }
}

/// Parse a complete transaction. Malformed known fields or duplicate keys leave
/// every setting unchanged, while missing keys retain their previous values.
pub fn parse_settings(text: &str, previous: &Settings) -> Settings {
    if text.len() > 65_536 {
        return previous.clone();
    }
    let mut result = previous.clone();
    let (mut saw_scale, mut saw_path) = (false, false);
    for line in text.trim_start_matches('\u{feff}').split('\n') {
        let line = line
            .strip_suffix('\r')
            .unwrap_or(line)
            .trim_matches([' ', '\t']);
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            return previous.clone();
        };
        let key = key.trim_matches([' ', '\t']);
        let value = value.trim_matches([' ', '\t']);
        match key {
            "scale" => {
                if saw_scale {
                    return previous.clone();
                }
                saw_scale = true;
                let Some(scale) = parse_scale(value) else {
                    return previous.clone();
                };
                result.scale = scale;
            }
            "crosshair" => {
                if saw_path {
                    return previous.clone();
                }
                saw_path = true;
                let Some(path) = valid_crosshair(value) else {
                    return previous.clone();
                };
                result.crosshair = path;
            }
            _ => {}
        }
    }
    result
}

fn parse_scale(value: &str) -> Option<f32> {
    // Accept only ASCII decimal notation, matching the controller's format.
    let bytes = value.as_bytes();
    let mut i = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let mut digits = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        digits += 1;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            digits += 1;
            i += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if i < bytes.len() && matches!(bytes[i], b'+' | b'-') {
            i += 1;
        }
        let start = i;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            i += 1;
        }
        if i == start {
            return None;
        }
    }
    if i != bytes.len() {
        return None;
    }
    let number: f64 = value.parse().ok()?;
    if !number.is_finite() {
        return None;
    }
    // Reject nonzero values that underflowed, as the existing reader does.
    if number == 0.0
        && value
            .split(['e', 'E'])
            .next()?
            .chars()
            .any(|c| ('1'..='9').contains(&c))
    {
        return None;
    }
    Some(number.clamp(0.5, 3.0) as f32)
}

pub fn valid_crosshair(value: &str) -> Option<String> {
    let value = value.replace('\\', "/");
    if value.is_empty()
        || value.chars().count() > 4096
        || value.starts_with('/')
        || value
            .chars()
            .any(|c| c.is_ascii_control() || "<>\"|?*:".contains(c))
        || value.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || part.chars().count() > 255
                || part.ends_with('.')
                || part.ends_with(' ')
        })
    {
        return None;
    }
    Some(value)
}

impl Config {
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(parse_settings(&text, &Self::default())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error),
        }
    }

    /// Write a complete config via a unique temporary file in the same folder.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        if !self.scale.is_finite()
            || !(0.5..=3.0).contains(&self.scale)
            || valid_crosshair(&self.crosshair).as_deref() != Some(self.crosshair.as_str())
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "invalid overlay settings",
            ));
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)?;
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let mut temporary = None;
        for _ in 0..100 {
            let candidate = parent.join(format!(
                ".overlay-config-{}-{}.tmp",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(file) => {
                    temporary = Some((candidate, file));
                    break;
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(error),
            }
        }
        let (temporary, mut file) = temporary.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::AlreadyExists,
                "cannot create temporary config",
            )
        })?;
        let result = (|| {
            write!(file, "scale={}\ncrosshair={}\n", self.scale, self.crosshair)?;
            drop(file);
            replace_file(&temporary, path)
        })();
        if result.is_err() {
            cleanup_temporary(&temporary);
        }
        result
    }
}

// Windows scanners can briefly open a newly written file without delete
// sharing. Retry only after a failed publication; normal saves never wait.
fn cleanup_temporary(path: &Path) {
    for attempt in 0..10 {
        match fs::remove_file(path) {
            Ok(()) => return,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return,
            Err(_) if attempt < 9 => std::thread::sleep(std::time::Duration::from_millis(10)),
            Err(_) => return,
        }
    }
}

#[cfg(windows)]
fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "kernel32")]
    extern "system" {
        fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
    }
    let source: Vec<u16> = source.as_os_str().encode_wide().chain(Some(0)).collect();
    let destination: Vec<u16> = destination
        .as_os_str()
        .encode_wide()
        .chain(Some(0))
        .collect();
    // MOVEFILE_REPLACE_EXISTING; both files are on the same filesystem.
    if unsafe { MoveFileExW(source.as_ptr(), destination.as_ptr(), 1) } == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

#[cfg(not(windows))]
fn replace_file(source: &Path, destination: &Path) -> io::Result<()> {
    fs::rename(source, destination)
}

pub fn read_settings(path: &Path, previous: &Settings) -> Settings {
    match fs::read_to_string(path) {
        Ok(text) => parse_settings(&text, previous),
        Err(_) => previous.clone(),
    }
}

pub fn overlay_home() -> PathBuf {
    env::var_os("AURORA_OVERLAY_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            PathBuf::from(
                env::var_os("USERPROFILE")
                    .or_else(|| env::var_os("HOME"))
                    .unwrap_or_default(),
            )
            .join("Documents")
            .join("Crosshair overlay")
        })
}

pub fn config_path() -> PathBuf {
    overlay_home().join("overlay_config.txt")
}

const RESOURCE_SUFFIX: &str = "AuroraCrosshairDX/resources/crosshairs";

fn resolve_resources(home: &Path, executable: &Path, source: &Path) -> PathBuf {
    let preferred = home.join(RESOURCE_SUFFIX);
    if preferred.is_dir() {
        return preferred;
    }
    for ancestor in executable.ancestors().chain(source.ancestors()) {
        let candidate = ancestor.join(RESOURCE_SUFFIX);
        if candidate.is_dir() {
            return candidate;
        }
    }
    preferred
}

pub fn resource_root() -> PathBuf {
    let executable = env::current_exe().unwrap_or_default();
    resolve_resources(
        &overlay_home(),
        &executable,
        Path::new(env!("CARGO_MANIFEST_DIR")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir() -> PathBuf {
        let path = env::temp_dir().join(format!(
            "aurora-config-test-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&path).unwrap();
        path
    }

    #[test]
    fn parses_compatible_transactions() {
        let old = Settings {
            scale: 1.5,
            crosshair: "dots/a.png".into(),
        };
        assert_eq!(
            parse_settings(
                "\u{feff}# hello\r\nscale=9\r\ncrosshair=crosses\\é.png\nunknown=x",
                &old
            ),
            Settings {
                scale: 3.0,
                crosshair: "crosses/é.png".into()
            }
        );
        assert_eq!(parse_settings("scale=0.1\n", &old).scale, 0.5);
        assert_eq!(parse_settings("crosshair=circles/a.png", &old).scale, 1.5);
        for text in [
            "scale=nan",
            "scale=inf",
            "scale=1_0",
            "scale=1e-9999",
            "scale=2\nscale=2",
            "scale=2\ncrosshair=../bad.png",
            "scale=2\nbroken",
        ] {
            assert_eq!(parse_settings(text, &old), old, "{text}");
        }
        for path in [
            "../bad.png",
            "/a.png",
            "C:/a.png",
            "a//b.png",
            "a/./b.png",
            "a?.png",
            "a./b.png",
            "a\u{7f}.png",
        ] {
            assert_eq!(valid_crosshair(path), None, "{path}");
        }
        assert_eq!(
            valid_crosshair("nested\\é.png").as_deref(),
            Some("nested/é.png")
        );
    }

    #[test]
    fn saves_and_replaces_complete_files() {
        let dir = temp_dir();
        let path = dir.join("overlay_config.txt");
        let first = Settings {
            scale: 1.75,
            crosshair: "dots/é.png".into(),
        };
        first.save(&path).unwrap();
        assert_eq!(Config::load(&path).unwrap(), first);
        let second = Settings {
            scale: 2.0,
            crosshair: "crosses/new.png".into(),
        };
        second.save(&path).unwrap();
        assert_eq!(read_settings(&path, &first), second);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::write(&path, "scale=2\ncrosshair=../bad.png").unwrap();
        assert_eq!(read_settings(&path, &first), first);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_replacement_cleans_up_the_temporary_file() {
        let dir = temp_dir();
        let destination = dir.join("existing-directory");
        fs::create_dir(&destination).unwrap();
        let marker = destination.join("marker");
        fs::write(&marker, b"unchanged").unwrap();
        assert!(Config::default().save(&destination).is_err());
        assert_eq!(fs::read(marker).unwrap(), b"unchanged");
        // On Windows a successful delete can remain visible until other open
        // handles close. Allow that pending deletion to finish before checking.
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(1);
        while fs::read_dir(&dir).unwrap().count() != 1 && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        assert_eq!(
            entries,
            vec![destination.file_name().unwrap().to_os_string()]
        );
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn finds_assets_in_priority_order() {
        let dir = temp_dir();
        let home = dir.join("home");
        let install = dir.join("install");
        let executable = install.join("bin/program.exe");
        let source = dir.join("source");
        fs::create_dir_all(install.join(RESOURCE_SUFFIX)).unwrap();
        assert_eq!(
            resolve_resources(&home, &executable, &source),
            install.join(RESOURCE_SUFFIX)
        );
        fs::create_dir_all(home.join(RESOURCE_SUFFIX)).unwrap();
        assert_eq!(
            resolve_resources(&home, &executable, &source),
            home.join(RESOURCE_SUFFIX)
        );
        fs::remove_dir_all(dir).unwrap();
    }
}
