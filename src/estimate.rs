use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::setup::Mac;
use crate::train::{Base, Example};

const MEASURED_SECS_PER_STEP: f64 = 3.18;
const MEASURED_PARAMS: f64 = 4.0;
const MEASURED_CHARS: f64 = 277.0;
const MEASURED_BANDWIDTH: f64 = 200.0;
const START_SECS: f64 = 60.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Speed {
    pub secs_per_unit: f64,
}

pub fn bandwidth(chip: &str) -> f64 {
    let c = chip.to_lowercase();
    let family = ["m5", "m4", "m3", "m2", "m1"].into_iter().find(|g| c.contains(g)).unwrap_or("m1");
    let tier = if c.contains("ultra") { "ultra" } else if c.contains("max") { "max" } else if c.contains("pro") { "pro" } else { "base" };
    match (family, tier) {
        ("m1", "base") => 68.0,
        ("m1", "pro") => 200.0,
        ("m1", "max") => 400.0,
        ("m1", "ultra") => 800.0,
        ("m2", "base") => 100.0,
        ("m2", "pro") => 200.0,
        ("m2", "max") => 400.0,
        ("m2", "ultra") => 800.0,
        ("m3", "base") => 100.0,
        ("m3", "pro") => 150.0,
        ("m3", "max") => 400.0,
        ("m3", "ultra") => 819.0,
        ("m4", "base") => 120.0,
        ("m4", "pro") => 273.0,
        ("m4", "max") => 546.0,
        ("m5", "base") => 153.0,
        _ => 200.0,
    }
}

pub fn params(base: &Base) -> f64 {
    base.params.trim_end_matches(['B', 'b']).parse::<f64>().unwrap_or(MEASURED_PARAMS)
}

pub fn chars_per_example(examples: &[Example]) -> f64 {
    if examples.is_empty() {
        return MEASURED_CHARS;
    }
    let total: usize = examples.iter().map(|e| serde_json::to_string(e).map(|s| s.len()).unwrap_or(0).min(4096)).sum();
    (total as f64 / examples.len() as f64).max(40.0)
}

fn work(base: &Base, chars: f64) -> f64 {
    (params(base) / MEASURED_PARAMS) * (chars / MEASURED_CHARS)
}

fn path(data: &Path) -> PathBuf {
    data.join("train-speed.json")
}

pub fn load(data: &Path) -> Option<Speed> {
    std::fs::read(path(data)).ok().and_then(|b| serde_json::from_slice::<Speed>(&b).ok()).filter(|s| s.secs_per_unit > 0.0)
}

pub fn record(data: &Path, base: &Base, chars: f64, secs_per_step: f64) {
    let unit = work(base, chars);
    if unit <= 0.0 || secs_per_step <= 0.0 {
        return;
    }
    let speed = Speed { secs_per_unit: secs_per_step / unit };
    if let Ok(bytes) = serde_json::to_vec(&speed) {
        std::fs::write(path(data), bytes).ok();
    }
}

pub fn fitted_steps(asked: u32, examples: usize) -> u32 {
    let train = examples * 65 / 100;
    asked.min((train as u32).max(60)).max(1)
}

pub fn seconds(base: &Base, mac: &Mac, chars: f64, steps: u32, measured: Option<Speed>) -> u64 {
    let unit = measured.map(|s| s.secs_per_unit).unwrap_or(MEASURED_SECS_PER_STEP * MEASURED_BANDWIDTH / bandwidth(&mac.chip));
    (unit * work(base, chars) * steps as f64 + START_SECS).round() as u64
}

pub fn label(secs: u64) -> String {
    let mins = secs.div_ceil(60).max(1);
    if mins < 60 {
        return format!("about {mins} min");
    }
    let h = mins / 60;
    let m = (mins % 60).div_ceil(5) * 5;
    if m == 0 || m == 60 { format!("about {} h", if m == 60 { h + 1 } else { h }) } else { format!("about {h} h {m} min") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_and_chips() {
        assert_eq!(label(30), "about 1 min");
        assert_eq!(label(1500), "about 25 min");
        assert_eq!(label(3600), "about 1 h");
        assert_eq!(label(5400), "about 1 h 30 min");
        assert_eq!(bandwidth("Apple M1 Pro"), 200.0);
        assert_eq!(bandwidth("Apple M4 Max"), 546.0);
        assert_eq!(bandwidth("Apple M2"), 100.0);
    }
}
