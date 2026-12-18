use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use rusqlite::{Connection, OpenFlags};
use serde::{Deserialize, Serialize};

use crate::waiting::Incoming;
use crate::writing::{self, Access, Piece, scrub};

pub const APPLE_EPOCH: i64 = 978_307_200;

pub fn db_path() -> PathBuf {
    writing::home().join("Library/Messages/chat.db")
}

pub fn access_at(db: &Path) -> Access {
    writing::access_of(std::fs::File::open(db).map(|_| ()))
}

pub fn access() -> Access {
    access_at(&db_path())
}

#[allow(deprecated)]
pub fn decode_attributed(bytes: &[u8]) -> Option<String> {
    use objc2::rc::autoreleasepool;
    use objc2_foundation::{NSAttributedString, NSData, NSUnarchiver};
    if bytes.is_empty() {
        return None;
    }
    autoreleasepool(|_| {
        let data = NSData::with_bytes(bytes);
        let decoded = objc2::exception::catch(std::panic::AssertUnwindSafe(|| {
            unsafe { NSUnarchiver::unarchiveObjectWithData(&data) }
        }))
        .ok()??;
        let text = decoded.downcast::<NSAttributedString>().ok()?.string().to_string();
        let text = text.replace('\u{fffc}', "").trim().to_string();
        (!text.is_empty()).then_some(text)
    })
}

pub fn unix_time(apple: i64) -> u64 {
    let secs = if apple.abs() > 10_000_000_000 { apple / 1_000_000_000 } else { apple };
    (secs + APPLE_EPOCH).max(0) as u64
}

pub fn normal_handle(handle: &str) -> String {
    let h = handle.trim().to_lowercase();
    if h.contains('@') {
        return h;
    }
    let digits: String = h.chars().filter(|c| c.is_ascii_digit()).collect();
    if digits.len() >= 7 && h.chars().all(|c| c.is_ascii_digit() || " +-().".contains(c)) { format!("{}{digits}", if h.starts_with('+') { "+" } else { "" }) } else { h }
}

pub fn contact_id(handle: &str) -> String {
    format!("c-{}", &writing::fingerprint(&normal_handle(handle))[..12])
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub pieces: Vec<Piece>,
    pub incoming: Vec<Incoming>,
    pub skipped: usize,
    pub last_row: i64,
}

struct Row {
    id: i64,
    chat: i64,
    text: Option<String>,
    body: Option<Vec<u8>>,
    mine: bool,
    when: i64,
    handle: Option<String>,
    chat_name: Option<String>,
    members: usize,
    member_handles: Option<String>,
}

fn copy_db(db: &Path, into: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(into)?;
    let target = into.join("chat.db");
    std::fs::copy(db, &target).context("Couldn't copy the Messages database")?;
    for ext in ["-wal", "-shm"] {
        let side = PathBuf::from(format!("{}{ext}", db.display()));
        if side.is_file() {
            std::fs::copy(&side, into.join(format!("chat.db{ext}"))).ok();
        }
    }
    Ok(target)
}

fn rows(conn: &Connection, after: i64, since: i64) -> Result<Vec<Row>> {
    let mut stmt = conn.prepare(
        "SELECT m.ROWID, cmj.chat_id, m.text, m.attributedBody, m.is_from_me, m.date, h.id, c.display_name,
                (SELECT COUNT(*) FROM chat_handle_join chj WHERE chj.chat_id = cmj.chat_id),
                (SELECT GROUP_CONCAT(h2.id, char(31)) FROM chat_handle_join chj2 JOIN handle h2 ON h2.ROWID = chj2.handle_id WHERE chj2.chat_id = cmj.chat_id)
         FROM message m
         JOIN chat_message_join cmj ON cmj.message_id = m.ROWID
         LEFT JOIN handle h ON h.ROWID = m.handle_id
         LEFT JOIN chat c ON c.ROWID = cmj.chat_id
         WHERE COALESCE(m.associated_message_type, 0) = 0 AND (m.ROWID > ?1 OR m.date >= ?2)
         ORDER BY cmj.chat_id, m.date, m.ROWID",
    )?;
    let out = stmt
        .query_map(rusqlite::params![after, since], |r| {
            Ok(Row {
                id: r.get(0)?,
                chat: r.get(1)?,
                text: r.get(2)?,
                body: r.get(3)?,
                mine: r.get::<_, i64>(4)? == 1,
                when: r.get::<_, Option<i64>>(5)?.unwrap_or(0),
                handle: r.get(6)?,
                chat_name: r.get(7)?,
                members: r.get::<_, i64>(8)? as usize,
                member_handles: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(out)
}

pub fn read_db(db: &Path, scratch: &Path, say: &dyn Fn(String)) -> Result<Found> {
    read_db_after(db, scratch, 0, 0, say)
}

fn apple_ns(unix: u64) -> i64 {
    (unix.saturating_sub(978_307_200) as i64).saturating_mul(1_000_000_000)
}

pub fn read_db_after(db: &Path, scratch: &Path, after: i64, since_unix: u64, say: &dyn Fn(String)) -> Result<Found> {
    match access_at(db) {
        Access::Missing => bail!("slf needs Full Disk Access to read your messages"),
        Access::Absent => return Ok(Found::default()),
        Access::Granted => {}
    }
    say("Copying your messages to read them safely".into());
    let result = (|| -> Result<Found> {
        let copy = copy_db(db, scratch)?;
        let conn = Connection::open_with_flags(&copy, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        say("Reading the messages you sent".into());
        let since = if after > 0 { apple_ns(since_unix) } else { 0 };
        let people = crate::contacts::Contacts::load();
        Ok(collect(rows(&conn, after, since)?, after, &people))
    })();
    std::fs::remove_dir_all(scratch).ok();
    result
}

fn group_name(handles: Option<&str>, people: &crate::contacts::Contacts) -> Option<String> {
    let names: Vec<String> = handles.unwrap_or_default().split('\u{1f}').filter(|h| !h.trim().is_empty()).filter_map(|h| people.label(h)).map(|n| if n.chars().any(|c| c.is_alphabetic()) && !n.contains('@') { n.split_whitespace().next().unwrap_or(&n).to_string() } else { n }).collect();
    match names.len() {
        0 => None,
        1 => Some(names[0].clone()),
        2 => Some(format!("{} and {}", names[0], names[1])),
        3 => Some(format!("{}, {} and {}", names[0], names[1], names[2])),
        n => Some(format!("{}, {} and {} more", names[0], names[1], n - 2)),
    }
}

const BURST_SECS: u64 = 600;
const HEARD_BUBBLES: usize = 4;

fn collect(rows: Vec<Row>, after: i64, people: &crate::contacts::Contacts) -> Found {
    let mut found = Found::default();
    found.last_row = rows.iter().map(|r| r.id).max().unwrap_or(after).max(after);
    let mut heard: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    let mut burst: BTreeMap<i64, (usize, u64)> = BTreeMap::new();
    let mut contact_of: BTreeMap<i64, String> = BTreeMap::new();
    let mut handle_of: BTreeMap<i64, String> = BTreeMap::new();
    let mut pending: BTreeMap<i64, Incoming> = BTreeMap::new();
    for row in rows {
        let text = match row.text.as_deref().map(str::trim).filter(|t| !t.is_empty() && *t != "\u{fffc}") {
            Some(t) => Some(t.to_string()),
            None => row.body.as_deref().and_then(decode_attributed),
        };
        let Some(text) = text else {
            if row.body.is_some() {
                found.skipped += 1;
            }
            continue;
        };
        let text = scrub(&text);
        if let Some(h) = row.handle.as_deref().filter(|h| !h.is_empty()) {
            contact_of.entry(row.chat).or_insert_with(|| contact_id(h));
            handle_of.entry(row.chat).or_insert_with(|| h.to_string());
        }
        let contact = if row.members <= 1 { contact_of.get(&row.chat).cloned() } else { Some(format!("g-{}", row.chat)) };
        if row.mine && row.id <= after {
            heard.remove(&row.chat);
            burst.remove(&row.chat);
            pending.remove(&row.chat);
        } else if row.mine {
            let at = unix_time(row.when);
            match burst.get(&row.chat).copied().filter(|(_, last)| at.saturating_sub(*last) <= BURST_SECS) {
                Some((i, _)) => {
                    let p = &mut found.pieces[i];
                    p.text.push('\n');
                    p.text.push_str(&text);
                    burst.insert(row.chat, (i, at));
                }
                None => {
                    let said = heard.remove(&row.chat).filter(|v| !v.is_empty()).map(|v| v.join("\n"));
                    let to = row.chat_name.clone().filter(|n| !n.trim().is_empty()).or_else(|| if row.members <= 1 { handle_of.get(&row.chat).and_then(|h| people.name(h)) } else { group_name(row.member_handles.as_deref(), people) });
                    found.pieces.push(Piece { context: said, text, title: "Messages".into(), when: Some(at), contact: contact.clone(), to, ..Default::default() });
                    burst.insert(row.chat, (found.pieces.len() - 1, at));
                }
            }
            pending.remove(&row.chat);
        } else {
            burst.remove(&row.chat);
            let said = heard.entry(row.chat).or_default();
            said.push(text.clone());
            if said.len() > HEARD_BUBBLES {
                said.remove(0);
            }
            let sender = row.handle.clone().unwrap_or_default();
            if crate::waiting::is_short_code(&sender) || (crate::waiting::is_ack(&text) && pending.contains_key(&row.chat)) {
                continue;
            }
            pending.insert(row.chat, Incoming {
                source: writing::Kind::Messages,
                contact: contact.unwrap_or_else(|| format!("g-{}", row.chat)),
                name: row.chat_name.clone().filter(|n| !n.trim().is_empty()).or_else(|| if row.members <= 1 { people.label(&sender) } else { group_name(row.member_handles.as_deref(), people) }),
                sender_hint: if sender.to_lowercase().contains("noreply") || sender.to_lowercase().contains("no-reply") { "noreply".into() } else { String::new() },
                text,
                when: unix_time(row.when),
                people: row.members.max(1),
                newsletter: false,
            });
        }
    }
    found.incoming = pending.into_values().collect();
    found
}

#[cfg(test)]
pub mod tests {
    use super::*;
    #[allow(deprecated)]
    use objc2_foundation::{NSArchiver, NSAttributedString, NSString};

    #[allow(deprecated)]
    pub fn archived(text: &str) -> Vec<u8> {
        objc2::rc::autoreleasepool(|_| {
            let s = NSAttributedString::from_nsstring(&NSString::from_str(text));
            let data = unsafe { NSArchiver::archivedDataWithRootObject(&s) };
            data.to_vec()
        })
    }

    pub fn fixture(path: &Path) {
        let conn = Connection::open(path).unwrap();
        conn.execute_batch(
            "PRAGMA journal_mode=WAL;
             CREATE TABLE handle (ROWID INTEGER PRIMARY KEY, id TEXT);
             CREATE TABLE chat (ROWID INTEGER PRIMARY KEY, display_name TEXT, chat_identifier TEXT);
             CREATE TABLE message (ROWID INTEGER PRIMARY KEY, text TEXT, attributedBody BLOB, is_from_me INTEGER, date INTEGER, handle_id INTEGER, associated_message_type INTEGER DEFAULT 0);
             CREATE TABLE chat_message_join (chat_id INTEGER, message_id INTEGER);
             CREATE TABLE chat_handle_join (chat_id INTEGER, handle_id INTEGER);
             INSERT INTO handle VALUES (1, '+15551234567'), (2, 'friend@example.com'), (3, 'noreply@example.com');
             INSERT INTO chat VALUES (1, '', '+15551234567'), (2, 'Book club', 'chat1'), (3, '', 'noreply@example.com');
             INSERT INTO chat_handle_join VALUES (1, 1), (2, 1), (2, 2), (3, 3);",
        )
        .unwrap();
        let ns = 1_000_000_000i64;
        let add = |id: i64, chat: i64, text: Option<&str>, body: Option<Vec<u8>>, mine: i64, date: i64, handle: i64, assoc: i64| {
            conn.execute("INSERT INTO message VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)", rusqlite::params![id, text, body, mine, date * ns, handle, assoc]).unwrap();
            conn.execute("INSERT INTO chat_message_join VALUES (?1, ?2)", rusqlite::params![chat, id]).unwrap();
        };
        add(1, 1, Some("Are we still on for dinner tonight?"), None, 0, 100, 1, 0);
        add(2, 1, None, Some(archived("Yes! Text me at +15551234567 when you leave.")), 1, 200, 0, 0);
        add(3, 1, Some("Loved \u{201c}Yes!\u{201d}"), None, 0, 250, 1, 2000);
        add(4, 1, None, Some(vec![1, 2, 3]), 1, 260, 0, 0);
        add(5, 2, Some("Who picks the next book?"), None, 0, 300, 2, 0);
        add(6, 3, Some("Your code is 1234"), None, 0, 400, 3, 0);
        add(7, 1, Some("Can you grab milk on the way?"), None, 0, 500, 1, 0);
    }

    #[test]
    fn apples_own_decoder_reads_attributed_bodies_and_bad_blobs_are_skipped() {
        assert_eq!(decode_attributed(&archived("See you at the park \u{fffc}")).as_deref(), Some("See you at the park"));
        assert_eq!(decode_attributed(&[0, 1, 2, 3, 4]), None);
        assert_eq!(decode_attributed(b"streamtyped garbage"), None);
        assert_eq!(decode_attributed(&[]), None);
    }

    #[test]
    fn only_my_messages_are_kept_paired_with_the_last_message_to_me() {
        let dir = std::env::temp_dir().join(format!("slf-msgs-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("chat.db");
        fixture(&db);
        let found = read_db(&db, &dir.join("copy"), &|_| {}).unwrap();
        assert!(!dir.join("copy").exists());
        assert_eq!(found.pieces.len(), 1);
        let p = &found.pieces[0];
        assert_eq!(p.text, "Yes! Text me at them when you leave.");
        assert_eq!(p.context.as_deref(), Some("Are we still on for dinner tonight?"));
        assert_eq!(p.when, Some(unix_time(200 * 1_000_000_000)));
        assert_eq!(p.contact.as_deref(), Some(contact_id("+15551234567").as_str()));
        assert!(!serde_json::to_string(&found).unwrap().contains("5551234567"));
        assert_eq!(found.skipped, 1);
        let waiting: Vec<_> = found.incoming.iter().map(|i| i.text.as_str()).collect();
        assert_eq!(waiting, vec!["Can you grab milk on the way?", "Who picks the next book?", "Your code is 1234"]);
        assert_eq!(found.incoming[1].name.as_deref(), Some("Book club"));
        assert_eq!(found.incoming[1].people, 2);
        assert_eq!(found.incoming[2].sender_hint, "noreply");
        assert!(read_db(&dir.join("none.db"), &dir.join("c2"), &|_| {}).unwrap().pieces.is_empty());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn apple_dates_become_unix_seconds() {
        assert_eq!(unix_time(0), 978_307_200);
        assert_eq!(unix_time(700_000_000), 1_678_307_200);
        assert_eq!(unix_time(700_000_000_000_000_000), 1_678_307_200);
        assert_ne!(contact_id("a@b.co"), "a@b.co");
        assert_eq!(contact_id(" A@B.co"), contact_id("a@b.co"));
    }
}
