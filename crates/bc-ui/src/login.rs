//! Whether the desktop opens a window when the person logs in. The file that tells the desktop is all there is to it, so
//! what somebody changes there by hand or with another program counts too.

use crate::link;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

const ENTRY: &str = include_str!("../assets/battlecruiser.desktop");

#[derive(Clone, Debug)]
pub struct Login {
    file: PathBuf,
    exe: PathBuf,
}

impl Login {
    /// `None` where this does not work, and for a window with data of its own: the desktop would open it with the others.
    pub fn new(exe: &Path) -> Option<Self> {
        let set = |name| env::var_os(name).filter(|v: &OsString| !v.is_empty());
        if !cfg!(target_os = "linux") || link::is_apart() {
            return None;
        }
        let config = set("XDG_CONFIG_HOME").map(PathBuf::from);
        let config = config.or_else(|| Some(PathBuf::from(set("HOME")?).join(".config")))?;
        Some(Self::at(&config, exe))
    }

    pub(crate) fn at(config: &Path, exe: &Path) -> Self {
        Self {
            file: config.join("autostart/battlecruiser.desktop"),
            exe: exe.into(),
        }
    }

    pub fn is_on(&self) -> bool {
        let off = ["Hidden=true", "X-GNOME-Autostart-enabled=false"];
        fs::read_to_string(&self.file)
            .is_ok_and(|text| !text.lines().any(|line| off.contains(&line.trim())))
    }

    pub fn set(&self, on: bool) -> io::Result<()> {
        if !on {
            return match fs::remove_file(&self.file) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
                _ => Ok(()),
            };
        }
        let line = exec(&self.exe).ok_or(io::ErrorKind::InvalidFilename)?;
        let entry = ENTRY.lines().map(|old| match old.starts_with("Exec=") {
            true => line.as_str(),
            false => old,
        });
        let entry: String = entry.flat_map(|line| [line, "\n"]).collect();
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder)?;
        }
        fs::write(&self.file, entry)
    }
}

/// The value is unescaped once as a string and once more as a quoted argument.
fn exec(exe: &Path) -> Option<String> {
    let exe = exe.to_str().filter(|exe| !exe.contains(char::is_control))?;
    let mut line = String::from("Exec=\"");
    for c in exe.chars() {
        match c {
            '\\' => line.push_str(r"\\\\"),
            '"' | '$' | '`' => line.extend(['\\', '\\', c]),
            '%' => line.push_str("%%"),
            c => line.push(c),
        }
    }
    line.push('"');
    Some(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_is_the_setting() {
        let dir = tempfile::tempdir().unwrap();
        let login = Login::at(dir.path(), Path::new("/opt/it's 100%/$a`b\"c\\d"));
        assert!(!login.is_on());
        login.set(false).unwrap();
        login.set(true).unwrap();
        assert!(login.is_on());
        let text = fs::read_to_string(&login.file).unwrap();
        assert!(text.starts_with("[Desktop Entry]\n"));
        let exec: Vec<_> = text.lines().filter(|l| l.starts_with("Exec")).collect();
        assert_eq!(exec, [r#"Exec="/opt/it's 100%%/\\$a\\`b\\"c\\\\d""#]);
        // As the desktop's own settings turn it off.
        fs::write(&login.file, text + "Hidden=true\n").unwrap();
        assert!(!login.is_on());
        login.set(true).unwrap();
        assert!(login.is_on());
        login.set(false).unwrap();
        assert!(!login.is_on() && !login.file.exists());
    }

    #[test]
    fn a_name_that_cannot_be_in_the_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let login = Login::at(dir.path(), Path::new("/opt/a\nExec=b"));
        assert!(login.set(true).is_err());
        assert!(!login.is_on());
    }
}
