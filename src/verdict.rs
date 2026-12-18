use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verdict {
    pub at: u64,
    pub what: String,
    pub right: bool,
}

fn path(data: &Path) -> PathBuf {
    data.join("verdicts.jsonl")
}

pub fn load(data: &Path) -> Vec<Verdict> {
    std::fs::read_to_string(path(data)).unwrap_or_default().lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

pub fn record(data: &Path, what: &str, right: bool, at: u64) -> std::io::Result<()> {
    std::fs::create_dir_all(data)?;
    let mut f = std::fs::OpenOptions::new().create(true).append(true).open(path(data))?;
    let line = serde_json::to_string(&Verdict { at, what: what.into(), right }).unwrap_or_default();
    writeln!(f, "{line}")
}

pub fn tally(all: &[Verdict]) -> (usize, usize) {
    (all.iter().filter(|v| v.right).count(), all.len())
}

pub fn trend(all: &[Verdict]) -> Vec<f64> {
    let mut right = 0usize;
    all.iter()
        .enumerate()
        .map(|(i, v)| {
            if v.right {
                right += 1;
            }
            right as f64 * 100.0 / (i + 1) as f64
        })
        .collect()
}

pub fn line(right: usize, total: usize) -> String {
    format!("You said slf was right {right} of {total} times")
}
