use std::sync::mpsc;
use std::time::Duration;

use block2::RcBlock;
use objc2::msg_send;
use objc2::rc::{Allocated, Retained, autoreleasepool};
use objc2::runtime::{AnyClass, AnyObject, Bool};
use objc2_foundation::{NSArray, NSString};

#[link(name = "EventKit", kind = "framework")]
unsafe extern "C" {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Calendar,
    Reminders,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    NotAsked,
    Blocked,
    Allowed,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Event {
    pub title: String,
    pub start: u64,
    pub end: u64,
    pub all_day: bool,
    pub calendar: String,
    pub place: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reminder {
    pub title: String,
    pub due: Option<u64>,
    pub list: String,
}

struct Store(Retained<AnyObject>);
unsafe impl Send for Store {}
unsafe impl Sync for Store {}

fn store() -> Option<&'static AnyObject> {
    static STORE: std::sync::OnceLock<Option<Store>> = std::sync::OnceLock::new();
    STORE
        .get_or_init(|| unsafe {
            let cls = AnyClass::get(c"EKEventStore")?;
            let alloc: Allocated<AnyObject> = msg_send![cls, alloc];
            let made: Option<Retained<AnyObject>> = msg_send![alloc, init];
            made.map(Store)
        })
        .as_ref()
        .map(|s| &*s.0)
}

fn fake() -> Option<String> {
    std::env::var("SLF_DAYS_FILE").ok().and_then(|p| std::fs::read_to_string(p).ok())
}

pub fn access(kind: Kind) -> Access {
    if fake().is_some() {
        return Access::Allowed;
    }
    let Some(cls) = AnyClass::get(c"EKEventStore") else { return Access::Blocked };
    let status: isize = unsafe { msg_send![cls, authorizationStatusForEntityType: if kind == Kind::Calendar { 0usize } else { 1usize }] };
    match status {
        0 => Access::NotAsked,
        3 => Access::Allowed,
        _ => Access::Blocked,
    }
}

pub fn ask(kind: Kind) -> bool {
    let Some(store) = store() else { return false };
    let (tx, rx) = mpsc::channel();
    let done = RcBlock::new(move |granted: Bool, _error: *mut AnyObject| {
        tx.send(granted.as_bool()).ok();
    });
    unsafe {
        match kind {
            Kind::Calendar => {
                let _: () = msg_send![store, requestFullAccessToEventsWithCompletion: &*done];
            }
            Kind::Reminders => {
                let _: () = msg_send![store, requestFullAccessToRemindersWithCompletion: &*done];
            }
        }
    }
    rx.recv_timeout(Duration::from_secs(300)).unwrap_or(false)
}

fn text(obj: &AnyObject, title: bool) -> String {
    let s: Option<Retained<NSString>> = unsafe { if title { msg_send![obj, title] } else { msg_send![obj, location] } };
    s.map(|s| s.to_string()).unwrap_or_default()
}

fn date(seconds: u64) -> Option<Retained<AnyObject>> {
    let cls = AnyClass::get(c"NSDate")?;
    unsafe { msg_send![cls, dateWithTimeIntervalSince1970: seconds as f64] }
}

fn seconds(date: &AnyObject) -> u64 {
    let t: f64 = unsafe { msg_send![date, timeIntervalSince1970] };
    t.max(0.0) as u64
}

fn calendar_name(item: &AnyObject) -> String {
    let cal: Option<Retained<AnyObject>> = unsafe { msg_send![item, calendar] };
    cal.map(|c| text(&c, true)).unwrap_or_default()
}

fn fake_events() -> Vec<Event> {
    let now = crate::train::now();
    fake()
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut bits = l.split('|');
            (bits.next()? == "event").then_some(())?;
            let hours: u64 = bits.next()?.parse().ok()?;
            Some(Event { title: bits.next()?.to_string(), start: now + hours * 3600, end: now + hours * 3600 + 3600, all_day: false, calendar: bits.next().unwrap_or_default().to_string(), place: bits.next().unwrap_or_default().to_string() })
        })
        .collect()
}

fn fake_reminders() -> Vec<Reminder> {
    let now = crate::train::now() as i64;
    fake()
        .unwrap_or_default()
        .lines()
        .filter_map(|l| {
            let mut bits = l.split('|');
            (bits.next()? == "todo").then_some(())?;
            let hours = bits.next()?.parse::<i64>().ok();
            Some(Reminder { title: bits.next()?.to_string(), due: hours.map(|h| (now + h * 3600).max(0) as u64), list: bits.next().unwrap_or_default().to_string() })
        })
        .collect()
}

pub fn events(from: u64, to: u64) -> Vec<Event> {
    if fake().is_some() {
        return fake_events();
    }
    let Some(store) = store() else { return Vec::new() };
    autoreleasepool(|_| unsafe {
        let (Some(a), Some(b)) = (date(from), date(to)) else { return Vec::new() };
        let none: *const AnyObject = std::ptr::null();
        let wanted: Option<Retained<AnyObject>> = msg_send![store, predicateForEventsWithStartDate: &*a, endDate: &*b, calendars: none];
        let Some(wanted) = wanted else { return Vec::new() };
        let found: Option<Retained<NSArray<AnyObject>>> = msg_send![store, eventsMatchingPredicate: &*wanted];
        let mut out: Vec<Event> = found
            .map(|list| {
                list.iter()
                    .filter_map(|e| {
                        let start: Option<Retained<AnyObject>> = msg_send![&*e, startDate];
                        let end: Option<Retained<AnyObject>> = msg_send![&*e, endDate];
                        let all_day: Bool = msg_send![&*e, isAllDay];
                        let start = seconds(&*start?);
                        Some(Event { title: text(&e, true), start, end: end.map(|d| seconds(&d)).unwrap_or(start), all_day: all_day.as_bool(), calendar: calendar_name(&e), place: text(&e, false) })
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by(|x, y| x.start.cmp(&y.start).then(x.title.cmp(&y.title)));
        out
    })
}

pub fn reminders() -> Vec<Reminder> {
    if fake().is_some() {
        let mut out = fake_reminders();
        out.sort_by_key(|r| (r.due.is_none(), r.due));
        return out;
    }
    let Some(store) = store() else { return Vec::new() };
    let (tx, rx) = mpsc::channel::<Vec<Reminder>>();
    unsafe {
        let none: *const AnyObject = std::ptr::null();
        let wanted: Option<Retained<AnyObject>> = msg_send![store, predicateForIncompleteRemindersWithDueDateStarting: none, ending: none, calendars: none];
        let Some(wanted) = wanted else { return Vec::new() };
        let done = RcBlock::new(move |list: *mut NSArray<AnyObject>| {
            let mut out = Vec::new();
            if let Some(list) = list.as_ref() {
                let cal: Option<Retained<AnyObject>> = AnyClass::get(c"NSCalendar").and_then(|c| msg_send![c, currentCalendar]);
                for r in list.iter() {
                    let parts: Option<Retained<AnyObject>> = msg_send![&*r, dueDateComponents];
                    let due = match (&cal, parts) {
                        (Some(cal), Some(parts)) => {
                            let when: Option<Retained<AnyObject>> = msg_send![&**cal, dateFromComponents: &*parts];
                            when.map(|d| seconds(&d))
                        }
                        _ => None,
                    };
                    out.push(Reminder { title: text(&r, true), due, list: calendar_name(&r) });
                }
            }
            tx.send(out).ok();
        });
        let _: Option<Retained<AnyObject>> = msg_send![store, fetchRemindersMatchingPredicate: &*wanted, completion: &*done];
    }
    let mut out = rx.recv_timeout(Duration::from_secs(30)).unwrap_or_default();
    out.sort_by(|a, b| (a.due.is_none(), a.due).cmp(&(b.due.is_none(), b.due)).then(a.title.cmp(&b.title)));
    out
}

pub fn local(unix: u64) -> libc::tm {
    let t = unix as libc::time_t;
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut out) };
    out
}

pub fn day_key(unix: u64) -> (i32, u32, u32) {
    let t = local(unix);
    (t.tm_year + 1900, t.tm_mon as u32 + 1, t.tm_mday as u32)
}

pub fn clock(unix: u64) -> String {
    let t = local(unix);
    let hour = match t.tm_hour % 12 {
        0 => 12,
        h => h,
    };
    format!("{hour}:{:02} {}", t.tm_min, if t.tm_hour < 12 { "AM" } else { "PM" })
}

pub fn settings_link(kind: Kind) -> &'static str {
    match kind {
        Kind::Calendar => "x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars",
        Kind::Reminders => "x-apple.systempreferences:com.apple.preference.security?Privacy_Reminders",
    }
}

pub const CALENDAR_APP: &str = "/System/Applications/Calendar.app";

const WEEKDAYS: [&str; 7] = ["sunday", "monday", "tuesday", "wednesday", "thursday", "friday", "saturday"];
const SHORT_DAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
const SHORT_MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
const ABOUT: [&str; 14] = ["calendar", "schedule", "schedules", "scheduled", "meeting", "meetings", "appointment", "appointments", "event", "events", "agenda", "booked", "plans", "planned"];
const ASKING_PLANS: [&str; 10] = ["am i free", "am i busy", "how busy", "what's on", "whats on", "what is on", "do i have anything", "anything on", "what am i doing", "where do i need to be"];
const WHEN: [&str; 7] = ["when is", "when's", "whens", "when am i", "when do i", "what time is", "when was"];
const SKIP: [&str; 28] = ["when", "whens", "what", "time", "is", "was", "the", "my", "am", "do", "i", "have", "a", "an", "next", "last", "with", "to", "for", "of", "at", "on", "in", "s", "and", "going", "meeting", "appointment"];

fn words(q: &str) -> Vec<String> {
    q.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).map(|w| w.trim_matches('\'').to_string()).collect()
}

pub fn day_start(unix: u64) -> u64 {
    let mut t = local(unix);
    t.tm_hour = 0;
    t.tm_min = 0;
    t.tm_sec = 0;
    t.tm_isdst = -1;
    (unsafe { libc::mktime(&mut t) }).max(0) as u64
}

fn days_after(unix: u64, n: u64) -> u64 {
    day_start(day_start(unix) + n * 86_400 + 3 * 3600)
}

pub fn range(q: &str, now: u64) -> Option<(u64, u64)> {
    let q = q.to_lowercase();
    let w = words(&q);
    let has = |s: &str| w.iter().any(|x| x == s);
    let today = day_start(now);
    let wday = local(now).tm_wday as u64;
    let to_monday = (8 - wday) % 7;
    let to_monday = if to_monday == 0 { 7 } else { to_monday };
    if q.contains("next week") {
        return Some((days_after(now, to_monday), days_after(now, to_monday + 7)));
    }
    if q.contains("this week") || q.contains("rest of the week") {
        return Some((now, days_after(now, to_monday)));
    }
    if has("weekend") {
        let (start, len) = if wday == 0 { (today, 1) } else { (days_after(now, 6 - wday), 2) };
        return Some((start, days_after(start, len)));
    }
    for (i, n) in w.iter().enumerate() {
        if matches!(n.as_str(), "next" | "coming") {
            if let (Some(a), Some(b)) = (w.get(i + 1), w.get(i + 2))
                && let Ok(k) = a.parse::<u64>()
                && b.trim_end_matches('s') == "day"
            {
                return Some((now, days_after(now, k.clamp(1, 90))));
            }
            if w.get(i + 1).is_some_and(|x| x == "month") {
                return Some((now, days_after(now, 31)));
            }
        }
    }
    if q.contains("this month") {
        return Some((now, days_after(now, 31)));
    }
    if has("tomorrow") {
        return Some((days_after(now, 1), days_after(now, 2)));
    }
    if has("today") || has("tonight") {
        return Some((today, days_after(now, 1)));
    }
    if let Some(d) = WEEKDAYS.iter().position(|d| has(d) || has(&d[..3])) {
        let ahead = (d as u64 + 7 - wday) % 7;
        let ahead = if ahead == 0 && q.contains("next") { 7 } else { ahead };
        let start = days_after(now, ahead);
        return Some((start, days_after(now, ahead + 1)));
    }
    if has("upcoming") || has("soon") {
        return Some((now, days_after(now, 14)));
    }
    None
}

pub fn about_calendar(q: &str) -> bool {
    let q = q.to_lowercase();
    let w = words(&q);
    w.iter().any(|x| ABOUT.contains(&x.as_str())) || ASKING_PLANS.iter().any(|p| q.contains(p))
}

fn looking_for(q: &str) -> Vec<String> {
    let q = q.to_lowercase();
    if !WHEN.iter().any(|p| q.contains(p)) {
        return Vec::new();
    }
    words(&q).into_iter().filter(|w| w.len() >= 3 && !SKIP.contains(&w.as_str()) && !WEEKDAYS.contains(&w.as_str())).collect()
}

fn when_text(unix: u64) -> String {
    let t = local(unix);
    format!("{} {} {} {}", SHORT_DAYS[t.tm_wday.clamp(0, 6) as usize], t.tm_mday, SHORT_MONTHS[t.tm_mon.clamp(0, 11) as usize], t.tm_year + 1900)
}

fn line(e: &Event) -> String {
    let title = if e.title.trim().is_empty() { "Busy" } else { e.title.trim() };
    let time = if e.all_day { "all day".to_string() } else { format!("{} to {}", clock(e.start), clock(e.end)) };
    let mut out = format!("- {}, {time}: {title}", when_text(e.start));
    if !e.calendar.is_empty() {
        out.push_str(&format!(" (calendar: {})", e.calendar));
    }
    if let Some(place) = e.place.lines().map(str::trim).find(|l| !l.is_empty()) {
        out.push_str(&format!(", at {place}"));
    }
    out.push('\n');
    out
}

pub fn block_for(question: &str, earlier: Option<&str>, now: u64, fetch: impl Fn(u64, u64) -> Vec<Event>) -> Option<(String, String)> {
    let own = range(question, now);
    let about = about_calendar(question) || (own.is_some() && earlier.is_some_and(about_calendar));
    let keys = looking_for(question);
    let head = "From your Calendar on this Mac, read just now. Times are local.\n";
    if about {
        let (from, to) = own.unwrap_or((now, days_after(now, 14)));
        let mut events: Vec<Event> = fetch(from, to).into_iter().filter(|e| e.end > from || e.start >= from).collect();
        events.truncate(40);
        let last_day = to.saturating_sub(1).max(from);
        let span = if day_start(from) == day_start(last_day) { format!("on {}", when_text(from)) } else { format!("from {} to {}", when_text(from), when_text(last_day)) };
        let label = if day_start(from) == day_start(last_day) { when_text(from) } else { format!("{} to {}", when_text(from), when_text(last_day)) };
        if events.is_empty() {
            return Some((format!("{head}The calendar has no events {span}.\n"), label));
        }
        let mut out = format!("{head}Every event {span}:\n");
        for e in &events {
            out.push_str(&line(e));
        }
        out.push_str("Anything not listed here is not on the calendar for those days.\n");
        return Some((out, label));
    }
    if keys.is_empty() {
        return None;
    }
    let mut found: Vec<Event> = fetch(now.saturating_sub(60 * 86_400), days_after(now, 180))
        .into_iter()
        .filter(|e| {
            let t = e.title.to_lowercase();
            keys.iter().any(|k| words(&t).iter().any(|w| w == k || (k.len() >= 5 && w.starts_with(k.as_str()))))
        })
        .collect();
    if found.is_empty() {
        return None;
    }
    found.sort_by_key(|e| (e.end < now, if e.end < now { u64::MAX - e.start } else { e.start }));
    found.truncate(8);
    let mut out = format!("{head}Calendar events that match, upcoming first, then past:\n");
    for e in &found {
        out.push_str(&line(e));
    }
    Some((out, "Matching events".to_string()))
}

pub fn for_question(question: &str, earlier: Option<&str>) -> Option<(String, String)> {
    if access(Kind::Calendar) != Access::Allowed {
        return None;
    }
    block_for(question, earlier, crate::train::now(), events)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: u64, hour: u64, title: &str) -> Event {
        Event { title: title.into(), start: day + hour * 3600, end: day + hour * 3600 + 1800, all_day: false, calendar: "Home".into(), place: String::new() }
    }

    fn noon() -> u64 {
        day_start(1_765_000_000) + 12 * 3600
    }

    #[test]
    fn tomorrow_and_weekdays_name_one_day() {
        let now = noon();
        let (a, b) = range("what's on tomorrow?", now).unwrap();
        assert_eq!(a, days_after(now, 1));
        assert_eq!(b, days_after(now, 2));
        let (a, b) = range("am I free on friday", now).unwrap();
        assert_eq!(local(a).tm_wday, 5);
        assert_eq!(day_start(b - 1), a);
        assert!(range("what did I promise to send", now).is_none());
    }

    #[test]
    fn next_week_starts_on_monday() {
        let now = noon();
        let (a, b) = range("meetings next week", now).unwrap();
        assert_eq!(local(a).tm_wday, 1);
        assert_eq!(local(b).tm_wday, 1);
        assert!(a > now);
    }

    #[test]
    fn calendar_questions_list_the_days_asked_for() {
        let now = noon();
        let tomorrow = days_after(now, 1);
        let fetch = |from: u64, to: u64| vec![at(tomorrow, 9, "Standup"), at(days_after(now, 3), 9, "Dentist")].into_iter().filter(|e| e.start >= from && e.start < to).collect();
        let (text, _) = block_for("what meetings do I have tomorrow?", None, now, fetch).unwrap();
        assert!(text.contains("Standup"));
        assert!(!text.contains("Dentist"));
        let (text, _) = block_for("anything on my calendar tomorrow", None, now, |_, _| Vec::new()).unwrap();
        assert!(text.contains("no events"));
        assert!(block_for("what did I promise to send this week?", None, now, |_, _| vec![at(tomorrow, 9, "Standup")]).is_none());
    }

    #[test]
    fn follow_ups_and_when_questions_reach_the_calendar() {
        let now = noon();
        let dentist = at(days_after(now, 5), 9, "Dentist checkup");
        let one = dentist.clone();
        assert!(block_for("and friday?", Some("what meetings do I have tomorrow?"), now, move |_, _| vec![one.clone()]).is_some());
        let (text, label) = block_for("When is the dentist?", None, now, move |_, _| vec![dentist.clone(), at(days_after(now, 2), 10, "Lunch")]).unwrap();
        assert!(text.contains("Dentist checkup"));
        assert!(!text.contains("Lunch"));
        assert_eq!(label, "Matching events");
        assert!(block_for("When is the dentist?", None, now, |_, _| Vec::new()).is_none());
    }
}
