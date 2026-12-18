use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use anyhow::{Context, Result, bail};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mac {
    pub chip: String,
    pub memory_gb: f32,
    pub performance_cores: u32,
    pub efficiency_cores: u32,
    pub gpu_cores: Option<u32>,
    pub free_disk_gb: f32,
    pub macos: String,
    pub on_battery: bool,
    pub battery: Option<u32>,
    pub low_power: bool,
}

impl Mac {
    pub fn apple_silicon(&self) -> bool {
        self.chip.starts_with("Apple")
    }

    pub fn model_memory_gb(&self) -> f32 {
        if self.apple_silicon() { self.memory_gb * 0.7 } else { self.memory_gb * 0.5 }
    }
}

fn run(cmd: &str, args: &[&str]) -> String {
    Command::new(cmd).args(args).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

fn sysctl(key: &str) -> String {
    run("/usr/sbin/sysctl", &["-n", key])
}

pub fn parse_gpu_cores(profile: &str) -> Option<u32> {
    profile.lines().find_map(|l| l.trim().strip_prefix("Total Number of Cores:").and_then(|v| v.trim().parse().ok()))
}

pub fn parse_free_kb(df: &str) -> Option<u64> {
    df.lines().nth(1)?.split_whitespace().nth(3)?.parse().ok()
}

pub fn parse_battery(pmset: &str) -> (bool, Option<u32>) {
    let on_battery = pmset.contains("'Battery Power'");
    let percent = pmset.split_whitespace().find_map(|w| w.strip_suffix("%;").and_then(|p| p.parse().ok()));
    (on_battery, percent)
}

static MEMORY_CAP: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
static WORK: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

pub fn set_limits(memory_gb: u32, work: u8) {
    MEMORY_CAP.store(memory_gb, std::sync::atomic::Ordering::SeqCst);
    WORK.store(work, std::sync::atomic::Ordering::SeqCst);
}

pub fn real_memory_gb() -> f32 {
    (sysctl("hw.memsize").parse::<f64>().unwrap_or(0.0) / 1_073_741_824.0) as f32
}

fn capped(gb: f32) -> f32 {
    match MEMORY_CAP.load(std::sync::atomic::Ordering::SeqCst) {
        0 => gb,
        cap => gb.min(cap as f32),
    }
}

pub fn share(workers: usize) -> usize {
    match WORK.load(std::sync::atomic::Ordering::SeqCst) {
        0 => workers,
        1 => workers.div_ceil(2).max(1),
        _ => workers.min(1),
    }
}

pub fn memory_choices() -> Vec<u32> {
    let real = real_memory_gb().round() as u32;
    let mut out = vec![real * 3 / 4, real / 2];
    out.retain(|g| *g >= 8 && *g < real);
    out.dedup();
    out
}

pub fn hardware() -> Mac {
    static HW: std::sync::OnceLock<Mac> = std::sync::OnceLock::new();
    let mac = HW.get_or_init(|| {
        let memory = sysctl("hw.memsize").parse::<f64>().unwrap_or(0.0);
        Mac {
            chip: sysctl("machdep.cpu.brand_string"),
            memory_gb: (memory / 1_073_741_824.0) as f32,
            performance_cores: sysctl("hw.perflevel0.physicalcpu").parse().unwrap_or(0),
            efficiency_cores: sysctl("hw.perflevel1.physicalcpu").parse().unwrap_or(0),
            ..Mac::default()
        }
    })
    .clone();
    Mac { memory_gb: capped(mac.memory_gb), ..mac }
}

pub fn probe(disk: &Path) -> Mac {
    let memory = sysctl("hw.memsize").parse::<f64>().unwrap_or(0.0);
    let (on_battery, battery) = parse_battery(&run("/usr/bin/pmset", &["-g", "batt"]));
    let low_power = run("/usr/bin/pmset", &["-g"]).lines().any(|l| {
        let mut parts = l.split_whitespace();
        parts.next() == Some("lowpowermode") && parts.next() == Some("1")
    });
    Mac {
        chip: sysctl("machdep.cpu.brand_string"),
        memory_gb: capped((memory / 1_073_741_824.0) as f32),
        performance_cores: sysctl("hw.perflevel0.physicalcpu").parse().unwrap_or_else(|_| sysctl("hw.physicalcpu").parse().unwrap_or(0)),
        efficiency_cores: sysctl("hw.perflevel1.physicalcpu").parse().unwrap_or(0),
        gpu_cores: parse_gpu_cores(&run("/usr/sbin/system_profiler", &["SPDisplaysDataType"])),
        free_disk_gb: parse_free_kb(&run("/bin/df", &["-k", &disk.to_string_lossy()])).map(|kb| kb as f32 / 1_048_576.0).unwrap_or(0.0),
        macos: run("/usr/bin/sw_vers", &["-productVersion"]),
        on_battery,
        battery,
        low_power,
    }
}

fn mark_path(to: &Path) -> PathBuf {
    let mut name = to.as_os_str().to_owned();
    name.push(".etag");
    PathBuf::from(name)
}

pub fn room_for(bytes: u64, free_kb: Option<u64>) -> Result<()> {
    const SPARE: u64 = 512 * 1024 * 1024;
    let Some(free) = free_kb.map(|kb| kb * 1024) else { return Ok(()) };
    if bytes + SPARE > free {
        let gb = |b: u64| b as f64 / 1_073_741_824.0;
        bail!("This download needs {:.1} GB and this Mac has {:.1} GB free. Free up some space and try again.", gb(bytes), gb(free));
    }
    Ok(())
}

pub fn download(url: &str, to: &Path, progress: &dyn Fn(f32)) -> Result<()> {
    let agent = ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(60)).build();
    let mark = mark_path(to);
    let held = std::fs::metadata(to).map(|m| m.len()).unwrap_or(0);
    let tag = std::fs::read_to_string(&mark).ok().filter(|t| !t.is_empty());
    let mut request = agent.get(url);
    if let (true, Some(tag)) = (held > 0, tag.as_deref()) {
        request = request.set("Range", &format!("bytes={held}-")).set("If-Range", tag);
    }
    let response = match request.call() {
        Ok(r) => r,
        Err(ureq::Error::Status(416, _)) => {
            std::fs::remove_file(to).ok();
            std::fs::remove_file(&mark).ok();
            return download(url, to, progress);
        }
        Err(e) => return Err(e).context("Couldn't reach the download"),
    };
    let start = if response.status() == 206 { held } else { 0 };
    let length: Option<u64> = response.header("Content-Length").and_then(|v| v.trim().parse().ok());
    let expected = length.map(|l| l + start);
    if let (Some(l), Some(dir)) = (length, to.parent()) {
        room_for(l, parse_free_kb(&run("/bin/df", &["-k", &dir.to_string_lossy()])))?;
    }
    match response.header("ETag") {
        Some(t) => std::fs::write(&mark, t)?,
        None => {
            std::fs::remove_file(&mark).ok();
        }
    }
    let total = expected.unwrap_or(0) as f32;
    let mut reader = response.into_reader();
    let mut file = if start > 0 { std::fs::OpenOptions::new().append(true).open(to)? } else { std::fs::File::create(to)? };
    let mut received = start;
    let mut buf = vec![0u8; 1 << 16];
    loop {
        let n = match reader.read(&mut buf) {
            Ok(n) => n,
            Err(_) => {
                file.flush().ok();
                bail!("The download stopped early. Try again and it picks up where it stopped.");
            }
        };
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n])?;
        received += n as u64;
        if total > 0.0 {
            progress((received as f32 / total).min(1.0));
        }
    }
    file.flush()?;
    drop(file);
    match expected {
        Some(e) if received < e => bail!("The download stopped early. Try again and it picks up where it stopped."),
        Some(e) if received > e => {
            std::fs::remove_file(to).ok();
            std::fs::remove_file(&mark).ok();
            bail!("The download came back damaged. Try again.");
        }
        _ => {}
    }
    std::fs::remove_file(&mark).ok();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hardware_text_is_parsed() {
        assert_eq!(parse_gpu_cores("Graphics:\n      Chipset Model: Apple M1 Pro\n      Total Number of Cores: 16\n"), Some(16));
        assert_eq!(parse_free_kb("Filesystem 1024-blocks Used Available Capacity\n/dev/disk3s5 971350180 888104144 43902832 96% /\n"), Some(43902832));
        assert_eq!(parse_battery("Now drawing from 'AC Power'\n -InternalBattery-0 (id=1)\t100%; charged; 0:00 remaining"), (false, Some(100)));
        assert_eq!(parse_battery("Now drawing from 'Battery Power'\n -InternalBattery-0 (id=1)\t42%; discharging;"), (true, Some(42)));
        assert_eq!(parse_battery("Now drawing from 'AC Power'\n"), (false, None));
    }

    #[test]
    fn intel_macs_get_a_smaller_memory_budget() {
        let intel = Mac { chip: "Intel(R) Core(TM) i9".into(), memory_gb: 16.0, ..Default::default() };
        assert_eq!(intel.model_memory_gb(), 8.0);
    }

    fn serve(body: &'static [u8], cut: Option<usize>) -> (String, std::thread::JoinHandle<String>) {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/model.gguf", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut seen = Vec::new();
            let mut byte = [0u8; 1];
            while !seen.ends_with(b"\r\n\r\n") {
                stream.read_exact(&mut byte).unwrap();
                seen.push(byte[0]);
            }
            let asked = String::from_utf8_lossy(&seen).to_string();
            let from = asked.lines().find_map(|l| l.strip_prefix("Range: bytes=")).and_then(|r| r.trim_end_matches('-').parse::<usize>().ok());
            let (status, part) = match from {
                Some(f) => ("206 Partial Content", &body[f..]),
                None => ("200 OK", body),
            };
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nETag: \"v1\"\r\nConnection: close\r\n\r\n", part.len());
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&part[..cut.unwrap_or(part.len())]).unwrap();
            asked
        });
        (url, handle)
    }

    #[test]
    fn a_stopped_download_picks_up_where_it_stopped() {
        let dir = std::env::temp_dir().join(format!("slf-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let to = dir.join("model.gguf.part");
        std::fs::remove_file(&to).ok();
        let body: &'static [u8] = b"0123456789abcdefghij";
        let (url, first) = serve(body, Some(8));
        assert!(download(&url, &to, &|_| {}).is_err());
        assert!(!first.join().unwrap().contains("Range:"));
        assert_eq!(std::fs::read(&to).unwrap(), &body[..8]);
        let (url, second) = serve(body, None);
        download(&url, &to, &|_| {}).unwrap();
        let asked = second.join().unwrap();
        assert!(asked.contains("Range: bytes=8-"));
        assert!(asked.contains("If-Range: \"v1\""));
        assert_eq!(std::fs::read(&to).unwrap(), body);
        assert!(!mark_path(&to).exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_download_that_does_not_fit_says_so_plainly() {
        assert!(room_for(1 << 30, Some(8 << 20)).is_ok());
        assert!(room_for(1 << 30, None).is_ok());
        let said = room_for(20 << 30, Some(4 << 20)).unwrap_err().to_string();
        assert_eq!(said, "This download needs 20.0 GB and this Mac has 4.0 GB free. Free up some space and try again.");
    }
}
