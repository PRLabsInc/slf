use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    #[serde(default = "yes")]
    pub learn_on_own: bool,
    #[serde(default)]
    pub use_selection: bool,
    #[serde(default)]
    pub base: Option<String>,
    #[serde(default)]
    pub last_try: u64,
    #[serde(default)]
    pub dismissed: Vec<String>,
    #[serde(default)]
    pub welcomed: bool,
    #[serde(default)]
    pub intro_step: String,
    #[serde(default)]
    pub intro_home: bool,
    #[serde(default)]
    pub model_plan: String,
    #[serde(default)]
    pub told_ready: String,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub pending_access: Vec<String>,
    #[serde(default)]
    pub extra_models: Vec<String>,
    #[serde(default)]
    pub answer_model: Option<String>,
    #[serde(default)]
    pub answer: Answer,
    #[serde(default)]
    pub slim: Option<bool>,
    #[serde(default)]
    pub life_hidden: Vec<String>,
    #[serde(default)]
    pub life_ignored: Vec<String>,
    #[serde(default)]
    pub doc_labels: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub doc_unlabels: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub wrong_sources: std::collections::BTreeMap<String, Vec<String>>,
    #[serde(default)]
    pub look: String,
    #[serde(default = "yes")]
    pub splash_first: bool,
    #[serde(default)]
    pub memory_cap_gb: u32,
    #[serde(default)]
    pub work_level: u8,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Answer {
    #[default]
    Own,
    Served { app: String, url: String, model: String },
    Key { provider: slf::models::Provider, url: String, model: String },
}

impl Answer {
    pub fn leaves_mac(&self) -> bool {
        match self {
            Answer::Own => false,
            Answer::Served { url, model, .. } => slf::models::runs_elsewhere(url, model),
            Answer::Key { .. } => true,
        }
    }

    pub fn label(&self) -> String {
        match self {
            Answer::Own => "slf, trained on you".into(),
            Answer::Served { app, model, .. } => format!("{model} · {app}"),
            Answer::Key { provider, model, .. } => format!("{model} · {}", provider.name()),
        }
    }
}

fn yes() -> bool {
    true
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { learn_on_own: true, use_selection: false, base: None, answer_model: None, last_try: 0, dismissed: Vec::new(), welcomed: false, intro_step: String::new(), intro_home: false, model_plan: String::new(), told_ready: String::new(), language: None, pending_access: Vec::new(), extra_models: Vec::new(), answer: Answer::Own, slim: None, life_hidden: Vec::new(), life_ignored: Vec::new(), doc_labels: Default::default(), doc_unlabels: Default::default(), wrong_sources: Default::default(), look: String::new(), splash_first: true, memory_cap_gb: 0, work_level: 0 }
    }
}

fn path(data: &Path) -> PathBuf {
    data.join("window.json")
}

impl Prefs {
    pub fn load(data: &Path) -> Prefs {
        std::fs::read(path(data)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, data: &Path) {
        if std::fs::create_dir_all(data).is_ok()
            && let Ok(bytes) = serde_json::to_vec_pretty(self)
        {
            std::fs::write(path(data), bytes).ok();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefs_round_trip_and_default_to_learning_on_its_own() {
        let dir = std::env::temp_dir().join(format!("slf-prefs-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        assert!(Prefs::load(&dir).learn_on_own);
        let p = Prefs { learn_on_own: false, use_selection: true, base: Some("b".into()), last_try: 4, dismissed: vec!["k".into()], ..Prefs::default() };
        p.save(&dir);
        assert_eq!(Prefs::load(&dir), p);
        std::fs::remove_dir_all(&dir).ok();
    }
}
