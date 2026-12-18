use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const STEP_CHOICES: [u32; 4] = [200, 400, 600, 1000];
pub const RATE_CHOICES: [f64; 4] = [5e-6, 1e-5, 2e-5, 5e-5];

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(default = "yes")]
    pub check_on_launch: bool,
    #[serde(default = "steps")]
    pub train_steps: u32,
    #[serde(default = "rate")]
    pub learning_rate: f64,
}

fn yes() -> bool {
    true
}

fn steps() -> u32 {
    crate::train::Settings::default().steps
}

fn rate() -> f64 {
    crate::train::Settings::default().learning_rate
}

impl Default for Settings {
    fn default() -> Self {
        Settings { check_on_launch: true, train_steps: steps(), learning_rate: rate() }
    }
}

impl Settings {
    pub fn load(data: &Path) -> Settings {
        std::fs::read(data.join("settings.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, data: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(data)?;
        std::fs::write(data.join("settings.json"), serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?)
    }

    pub fn training(&self) -> crate::train::Settings {
        crate::train::Settings { steps: self.train_steps.max(1), learning_rate: if self.learning_rate > 0.0 { self.learning_rate } else { rate() }, ..crate::train::Settings::default() }
    }
}

pub fn rate_label(rate: f64) -> String {
    let exp = rate.log10().floor() as i32;
    let mant = rate / 10f64.powi(exp);
    if (mant - 1.0).abs() < 1e-9 { format!("1e{exp}") } else { format!("{}e{exp}", (mant * 10.0).round() / 10.0) }
}

pub fn data_dir() -> PathBuf {
    if let Ok(dir) = std::env::var("SLF_DATA") {
        return PathBuf::from(dir);
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".into());
    PathBuf::from(home).join("Library/Application Support/slf")
}

pub fn locked<T>(path: &Path, f: impl FnOnce() -> T) -> std::io::Result<T> {
    let lock = path.with_extension("lock");
    if let Some(parent) = lock.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::OpenOptions::new().create(true).truncate(false).write(true).open(&lock)?;
    file.lock()?;
    let out = f();
    file.unlock().ok();
    Ok(out)
}

pub fn move_old_data() -> Option<String> {
    if std::env::var("SLF_DATA").is_ok() {
        return None;
    }
    let home = std::env::var("HOME").ok()?;
    let support = PathBuf::from(home).join("Library/Application Support");
    move_from(&support.join("moot"), &data_dir()).ok().flatten()
}

pub fn move_from(old: &std::path::Path, new: &std::path::Path) -> std::io::Result<Option<String>> {
    if new.exists() || !old.is_dir() {
        return Ok(None);
    }
    if let Some(parent) = new.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::rename(old, new)?;
    let (from, to) = (old.to_string_lossy().to_string(), new.to_string_lossy().to_string());
    let bin = new.join("train-engine/venv/bin");
    for entry in std::fs::read_dir(&bin).into_iter().flatten().flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::symlink_metadata(&path) else { continue };
        if !meta.is_file() || meta.len() > 1 << 20 {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&path) else { continue };
        if text.contains(&from) {
            std::fs::write(&path, text.replace(&from, &to))?;
        }
    }
    let cfg = new.join("train-engine/venv/pyvenv.cfg");
    if let Ok(text) = std::fs::read_to_string(&cfg) {
        if text.contains(&from) {
            std::fs::write(&cfg, text.replace(&from, &to))?;
        }
    }
    Ok(Some(to))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_folder_moves_once_with_its_engine_paths_fixed() {
        let root = std::env::temp_dir().join(format!("slf-move-{}", std::process::id()));
        std::fs::remove_dir_all(&root).ok();
        let old = root.join("moot");
        let new = root.join("slf");
        let bin = old.join("train-engine/venv/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("pip"), format!("#!{}/train-engine/venv/bin/python\nimport pip\n", old.display())).unwrap();
        std::os::unix::fs::symlink("/usr/bin/python3", bin.join("python")).unwrap();
        std::fs::write(old.join("settings.json"), "{}").unwrap();
        assert_eq!(move_from(&old, &new).unwrap(), Some(new.to_string_lossy().to_string()));
        assert!(!old.exists());
        assert_eq!(std::fs::read_to_string(new.join("settings.json")).unwrap(), "{}");
        let pip = std::fs::read_to_string(new.join("train-engine/venv/bin/pip")).unwrap();
        assert!(pip.starts_with(&format!("#!{}/train-engine", new.display())), "{pip}");
        assert_eq!(std::fs::read_link(new.join("train-engine/venv/bin/python")).unwrap(), PathBuf::from("/usr/bin/python3"));
        std::fs::create_dir_all(&old).unwrap();
        assert_eq!(move_from(&old, &new).unwrap(), None);
        assert!(old.exists());
        std::fs::remove_dir_all(root).ok();
    }

    #[test]
    fn settings_round_trip_with_defaults() {
        let dir = std::env::temp_dir().join(format!("slf-settings-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(Settings::load(&dir), Settings::default());
        assert_eq!((Settings::default().train_steps, Settings::default().learning_rate), (600, 1e-5));
        let s = Settings { check_on_launch: false, train_steps: 400, learning_rate: 2e-5 };
        s.save(&dir).unwrap();
        assert_eq!(Settings::load(&dir), s);
        assert_eq!((s.training().steps, s.training().learning_rate), (400, 2e-5));
        std::fs::write(dir.join("settings.json"), r#"{"relay_port":9100,"sample_share":10,"check_on_launch":false}"#).unwrap();
        assert_eq!(Settings::load(&dir), Settings { check_on_launch: false, ..Settings::default() });
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn defaults_are_among_the_choices_and_read_plainly() {
        assert!(STEP_CHOICES.contains(&Settings::default().train_steps));
        assert!(RATE_CHOICES.contains(&Settings::default().learning_rate));
        assert_eq!(rate_label(1e-5), "1e-5");
        assert_eq!(rate_label(5e-6), "5e-6");
        assert_eq!(rate_label(2e-5), "2e-5");
    }
}
