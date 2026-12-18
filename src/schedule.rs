pub const MIN_NEW: usize = 25;
pub const MIN_IDLE_SECS: u64 = 15 * 60;
pub const RETRY_SECS: u64 = 6 * 3600;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Conditions {
    pub enabled: bool,
    pub new_examples: usize,
    pub on_power: bool,
    pub idle_secs: u64,
    pub free_gb: f32,
    pub needed_gb: f32,
    pub busy: bool,
    pub trained_before: bool,
    pub last_try: u64,
    pub now: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Train,
    Off,
    NothingNew,
    NeverTrained,
    Busy,
    OnBattery,
    InUse,
    LowMemory,
    TriedRecently,
}

pub fn decide(c: &Conditions) -> Decision {
    if !c.enabled {
        Decision::Off
    } else if !c.trained_before {
        Decision::NeverTrained
    } else if c.new_examples < MIN_NEW {
        Decision::NothingNew
    } else if c.busy {
        Decision::Busy
    } else if !c.on_power {
        Decision::OnBattery
    } else if c.idle_secs < MIN_IDLE_SECS {
        Decision::InUse
    } else if c.free_gb < c.needed_gb {
        Decision::LowMemory
    } else if c.last_try + RETRY_SECS > c.now {
        Decision::TriedRecently
    } else {
        Decision::Train
    }
}

pub fn parse_idle(ioreg: &str) -> Option<u64> {
    ioreg.lines().find_map(|l| {
        let (_, rest) = l.split_once("\"HIDIdleTime\" = ")?;
        rest.trim().parse::<u64>().ok().map(|ns| ns / 1_000_000_000)
    })
}

pub fn idle_secs() -> u64 {
    let out = std::process::Command::new("/usr/sbin/ioreg").args(["-c", "IOHIDSystem", "-d", "4"]).output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    parse_idle(&out).unwrap_or(0)
}

pub fn parse_free_gb(vm_stat: &str) -> Option<f32> {
    let page: f32 = vm_stat.lines().next()?.split("page size of ").nth(1)?.split_whitespace().next()?.parse().ok()?;
    let pages = |name: &str| -> f32 {
        vm_stat.lines().find(|l| l.starts_with(name)).and_then(|l| l.split(':').nth(1)).and_then(|v| v.trim().trim_end_matches('.').parse::<f32>().ok()).unwrap_or(0.0)
    };
    let free = pages("Pages free") + pages("Pages inactive") + pages("Pages speculative") + pages("Pages purgeable");
    Some(free * page / 1_073_741_824.0)
}

pub fn free_gb() -> f32 {
    let out = std::process::Command::new("/usr/bin/vm_stat").output().map(|o| String::from_utf8_lossy(&o.stdout).to_string()).unwrap_or_default();
    parse_free_gb(&out).unwrap_or(0.0)
}

pub fn overnight_line(n: usize) -> Option<String> {
    match n {
        0 => None,
        1 => Some("Learned 1 new thing overnight".into()),
        n => Some(format!("Learned {} new things overnight", crate::writing::count(n as u64))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready() -> Conditions {
        Conditions { enabled: true, new_examples: 31, on_power: true, idle_secs: 3600, free_gb: 12.0, needed_gb: 4.0, busy: false, trained_before: true, last_try: 0, now: 100_000 }
    }

    #[test]
    fn retraining_waits_for_power_idle_memory_and_enough_new_examples() {
        assert_eq!(decide(&ready()), Decision::Train);
        assert_eq!(decide(&Conditions { enabled: false, ..ready() }), Decision::Off);
        assert_eq!(decide(&Conditions { trained_before: false, ..ready() }), Decision::NeverTrained);
        assert_eq!(decide(&Conditions { new_examples: 24, ..ready() }), Decision::NothingNew);
        assert_eq!(decide(&Conditions { new_examples: 25, ..ready() }), Decision::Train);
        assert_eq!(decide(&Conditions { busy: true, ..ready() }), Decision::Busy);
        assert_eq!(decide(&Conditions { on_power: false, ..ready() }), Decision::OnBattery);
        assert_eq!(decide(&Conditions { idle_secs: 60, ..ready() }), Decision::InUse);
        assert_eq!(decide(&Conditions { free_gb: 3.0, ..ready() }), Decision::LowMemory);
        assert_eq!(decide(&Conditions { last_try: 99_000, ..ready() }), Decision::TriedRecently);
    }

    #[test]
    fn idle_time_and_free_memory_are_read_from_the_system_tools() {
        assert_eq!(parse_idle("  | |   \"HIDIdleTime\" = 125000000000\n"), Some(125));
        assert_eq!(parse_idle("nothing"), None);
        let vm = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free:                               65536.\nPages active:                             1.\nPages inactive:                           65536.\n";
        assert_eq!(parse_free_gb(vm), Some(2.0));
        assert_eq!(parse_free_gb(""), None);
        assert_eq!(overnight_line(31).as_deref(), Some("Learned 31 new things overnight"));
        assert_eq!(overnight_line(0), None);
    }
}
