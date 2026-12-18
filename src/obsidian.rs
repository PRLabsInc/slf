use std::path::{Path, PathBuf};

pub fn config(home: &Path) -> PathBuf {
    home.join("Library/Application Support/obsidian/obsidian.json")
}

pub fn vaults_at(config: &Path) -> Vec<PathBuf> {
    let Some(v) = std::fs::read(config).ok().and_then(|b| serde_json::from_slice::<serde_json::Value>(&b).ok()) else { return Vec::new() };
    let mut out: Vec<PathBuf> = v["vaults"].as_object().into_iter().flatten().filter_map(|(_, vault)| vault["path"].as_str().map(PathBuf::from)).filter(|p| p.is_dir()).collect();
    out.sort();
    out.dedup();
    out
}

type Seen = (Option<std::time::Instant>, Vec<PathBuf>, std::collections::BTreeMap<PathBuf, bool>);

static SEEN: std::sync::Mutex<Seen> = std::sync::Mutex::new((None, Vec::new(), std::collections::BTreeMap::new()));

fn fresh(seen: &mut Seen) {
    if seen.0.is_none_or(|t| t.elapsed().as_secs() >= 10) {
        seen.0 = Some(std::time::Instant::now());
        seen.1 = vaults_at(&config(&crate::writing::home()));
        seen.2.clear();
    }
}

pub fn vaults() -> Vec<PathBuf> {
    let Ok(mut seen) = SEEN.lock() else { return Vec::new() };
    fresh(&mut seen);
    seen.1.clone()
}

pub fn is_vault(path: &Path) -> bool {
    let Ok(mut seen) = SEEN.lock() else { return false };
    fresh(&mut seen);
    *seen.2.entry(path.to_path_buf()).or_insert_with(|| path.join(".obsidian").is_dir())
}

fn without_frontmatter(text: &str) -> &str {
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else { return text };
    match rest.find("\n---") {
        Some(end) => rest[end + 4..].trim_start_matches(['-', '\r']).trim_start_matches('\n'),
        None => text,
    }
}

pub fn clean(text: &str) -> String {
    let body = without_frontmatter(text);
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix("%%") {
            match after.find("%%") {
                Some(end) => rest = &after[end + 2..],
                None => rest = "",
            }
        } else if let Some(after) = rest.strip_prefix("![[") {
            match after.find("]]") {
                Some(end) => rest = &after[end + 2..],
                None => {
                    out.push_str("![[");
                    rest = after;
                }
            }
        } else if let Some(after) = rest.strip_prefix("[[") {
            match after.find("]]").filter(|end| !after[..*end].contains('\n')) {
                Some(end) => {
                    let inner = &after[..end];
                    let shown = inner.rsplit_once('|').map(|(_, alias)| alias).unwrap_or_else(|| inner.split('#').next().unwrap_or(inner));
                    out.push_str(shown.trim());
                    rest = &after[end + 2..];
                }
                None => {
                    out.push_str("[[");
                    rest = after;
                }
            }
        } else {
            let mut chars = rest.chars();
            if let Some(c) = chars.next() {
                out.push(c);
            }
            rest = chars.as_str();
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_notes_and_finds_vaults() {
        let note = "---\ntags: [a]\ncreated: 2026\n---\nMet [[Avery Lane|Avery]] about [[Budget#Q4]]. %%private%%Done ![[chart.png]]ok";
        assert_eq!(clean(note), "Met Avery about Budget. Done ok");
        assert_eq!(clean("plain [[x"), "plain [[x");
        let dir = std::env::temp_dir().join(format!("slf-obsidian-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("vault/.obsidian")).unwrap();
        let cfg = dir.join("obsidian.json");
        std::fs::write(&cfg, serde_json::json!({"vaults": {"a": {"path": dir.join("vault")}, "b": {"path": dir.join("gone")}}}).to_string()).unwrap();
        assert_eq!(vaults_at(&cfg), vec![dir.join("vault")]);
        assert!(is_vault(&dir.join("vault")));
        std::fs::remove_dir_all(&dir).ok();
    }
}
