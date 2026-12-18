use std::collections::HashMap;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OpenFlags};

#[derive(Default, Debug)]
pub struct Contacts {
    phones: HashMap<String, String>,
    emails: HashMap<String, String>,
}

fn tail(phone: &str) -> Option<String> {
    let digits: String = phone.chars().filter(|c| c.is_ascii_digit()).collect();
    (digits.len() >= 7).then(|| digits[digits.len().saturating_sub(9)..].to_string())
}

fn full_name(first: Option<String>, last: Option<String>, nick: Option<String>, org: Option<String>) -> Option<String> {
    let clean = |s: Option<String>| s.map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    let joined = [clean(first), clean(last)].into_iter().flatten().collect::<Vec<_>>().join(" ");
    if !joined.is_empty() {
        return Some(joined);
    }
    clean(nick).or_else(|| clean(org))
}

pub fn databases(home: &Path) -> Vec<PathBuf> {
    let root = home.join("Library/Application Support/AddressBook");
    let mut out = vec![root.join("AddressBook-v22.abcddb")];
    if let Ok(dir) = std::fs::read_dir(root.join("Sources")) {
        out.extend(dir.flatten().map(|e| e.path().join("AddressBook-v22.abcddb")));
    }
    out.into_iter().filter(|p| p.is_file()).collect()
}

impl Contacts {
    pub fn load() -> Self {
        Self::from_files(&databases(&crate::writing::home()))
    }

    pub fn from_files(files: &[PathBuf]) -> Self {
        let mut out = Contacts::default();
        for file in files {
            out.read(file).ok();
        }
        out
    }

    fn read(&mut self, file: &Path) -> rusqlite::Result<()> {
        let uri = format!("file:{}?immutable=1", file.display());
        let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
        let mut names: HashMap<i64, String> = HashMap::new();
        let mut stmt = conn.prepare("SELECT Z_PK, ZFIRSTNAME, ZLASTNAME, ZNICKNAME, ZORGANIZATION FROM ZABCDRECORD")?;
        for row in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?.flatten() {
            if let Some(name) = full_name(row.1, row.2, row.3, row.4) {
                names.insert(row.0, name);
            }
        }
        let mut stmt = conn.prepare("SELECT ZOWNER, ZFULLNUMBER FROM ZABCDPHONENUMBER")?;
        for (owner, number) in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))?.flatten() {
            if let (Some(name), Some(key)) = (names.get(&owner), number.as_deref().and_then(tail)) {
                self.phones.entry(key).or_insert_with(|| name.clone());
            }
        }
        let mut stmt = conn.prepare("SELECT ZOWNER, ZADDRESS FROM ZABCDEMAILADDRESS")?;
        for (owner, address) in stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, Option<String>>(1)?)))?.flatten() {
            if let (Some(name), Some(address)) = (names.get(&owner), address) {
                self.emails.entry(address.trim().to_lowercase()).or_insert_with(|| name.clone());
            }
        }
        Ok(())
    }

    pub fn name(&self, handle: &str) -> Option<String> {
        let h = handle.trim();
        if h.contains('@') {
            return self.emails.get(&h.to_lowercase()).cloned();
        }
        tail(h).and_then(|k| self.phones.get(&k).cloned())
    }

    pub fn label(&self, handle: &str) -> Option<String> {
        let h = handle.trim();
        if h.is_empty() {
            return None;
        }
        Some(self.name(h).unwrap_or_else(|| h.to_string()))
    }
}
