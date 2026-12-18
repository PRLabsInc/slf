use std::path::PathBuf;

use slf::sources::Pick;
use slf::writing::{self, Access, Kind, Source};

use super::data::{NOTES_PATH, SCREENSHOTS, is_folder};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Spot {
    Mail,
    OtherMail,
    Messages,
    Notes,
    Folders,
    Obsidian,
    ChatGpt,
    Claude,
    VoiceMemos,
    Screenshots,
}

impl Spot {
    pub const ALL: [Spot; 10] = [Spot::Mail, Spot::OtherMail, Spot::Messages, Spot::Notes, Spot::Obsidian, Spot::Folders, Spot::ChatGpt, Spot::Claude, Spot::VoiceMemos, Spot::Screenshots];

    pub fn name(self) -> &'static str {
        match self {
            Spot::Mail => "Mail",
            Spot::OtherMail => "Another mail app",
            Spot::Messages => "Messages",
            Spot::Notes => "Notes",
            Spot::Folders => "Folders",
            Spot::Obsidian => "Obsidian",
            Spot::ChatGpt => "ChatGPT export",
            Spot::Claude => "Claude export",
            Spot::VoiceMemos => "Voice Memos",
            Spot::Screenshots => "Screenshots",
        }
    }

    pub fn intro(self) -> &'static str {
        match self {
            Spot::Mail => "Emails you sent",
            Spot::OtherMail => "Emails you sent",
            Spot::Messages => "Messages you sent",
            Spot::Notes => "Your Apple Notes",
            Spot::Folders => "Documents, PDFs, scans",
            Spot::Obsidian => "Every note in your vaults",
            Spot::ChatGpt | Spot::Claude => "What you asked and wrote",
            Spot::VoiceMemos => "Transcribed on this Mac",
            Spot::Screenshots => "Text read from images",
        }
    }

    pub fn logo(self) -> super::logos::Logo {
        use super::logos::{self, Logo};
        match self {
            Spot::Mail => logos::MAIL,
            Spot::OtherMail => Logo::Folder,
            Spot::Messages => logos::MESSAGES,
            Spot::Notes => logos::NOTES,
            Spot::Folders => Logo::Folder,
            Spot::Obsidian => if std::path::Path::new(logos::OBSIDIAN_APP).exists() { Logo::App(logos::OBSIDIAN_APP) } else { Logo::Folder },
            Spot::ChatGpt => Logo::OpenAi,
            Spot::Claude => Logo::Claude,
            Spot::VoiceMemos => logos::VOICE_MEMOS,
            Spot::Screenshots => logos::SCREENSHOTS,
        }
    }

    pub fn owns(self, s: &Source) -> bool {
        match self {
            Spot::Mail => s.kind == Kind::Mail && matches!(s.path.as_str(), "mail" | ""),
            Spot::OtherMail => s.kind == Kind::Mail && !matches!(s.path.as_str(), "mail" | ""),
            Spot::Messages => s.kind == Kind::Messages,
            Spot::Notes => s.kind == Kind::Notes && s.path == NOTES_PATH,
            Spot::Folders => is_folder(s) && !slf::obsidian::is_vault(std::path::Path::new(&s.path)),
            Spot::Obsidian => is_folder(s) && slf::obsidian::is_vault(std::path::Path::new(&s.path)),
            Spot::ChatGpt => s.kind == Kind::ChatGpt,
            Spot::Claude => s.kind == Kind::Claude,
            Spot::VoiceMemos => s.kind == Kind::Notes && s.name == super::data::VOICE_MEMOS,
            Spot::Screenshots => s.kind == Kind::Notes && s.name == SCREENSHOTS,
        }
    }

    pub fn on(self, sources: &[Source]) -> bool {
        sources.iter().any(|s| self.owns(s))
    }

    pub fn ids(self, sources: &[Source]) -> Vec<String> {
        sources.iter().filter(|s| self.owns(s)).map(|s| s.id.clone()).collect()
    }

    pub fn available(self) -> bool {
        self != Spot::Obsidian || !slf::obsidian::vaults().is_empty() || std::path::Path::new(super::logos::OBSIDIAN_APP).exists()
    }

    pub fn needs_disk(self) -> bool {
        matches!(self, Spot::Mail | Spot::Messages | Spot::VoiceMemos)
    }

    pub fn note(self, sources: &[Source]) -> String {
        if !self.available() {
            return "Not in this version of slf yet".into();
        }
        let mine: Vec<&Source> = sources.iter().filter(|s| self.owns(s)).collect();
        if mine.is_empty() {
            return match self {
                Spot::Folders => "Choose a folder of your documents".into(),
                Spot::Obsidian if slf::obsidian::vaults().is_empty() => "Choose your vault folder".into(),
                Spot::ChatGpt | Spot::Claude => "Choose your export file".into(),
                Spot::OtherMail => "Choose your mail app".into(),
                Spot::Screenshots => "Text read from your screenshots".into(),
                other => other.intro().into(),
            };
        }
        match self {
            Spot::Folders => mine.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", "),
            Spot::OtherMail => format!("{} from {}", Kind::Mail.found(mine.iter().map(|s| s.count).sum()), mine.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")),
            Spot::Notes => notes_count(mine.iter().map(|s| s.count).sum()),
            Spot::Obsidian => format!("{} from {}", notes_count(mine.iter().map(|s| s.count).sum()), mine.iter().map(|s| s.name.as_str()).collect::<Vec<_>>().join(", ")),
            Spot::VoiceMemos => {
                let n: usize = mine.iter().map(|s| s.count).sum();
                format!("{} {} transcribed", writing::count(n as u64), if n == 1 { "memo" } else { "memos" })
            }
            Spot::Screenshots => {
                let n: usize = mine.iter().map(|s| s.count).sum();
                format!("Text from {} {}", writing::count(n as u64), if n == 1 { "screenshot" } else { "screenshots" })
            }
            _ => mine[0].kind.found(mine.iter().map(|s| s.count).sum()),
        }
    }

    pub fn reading(self) -> &'static str {
        match self {
            Spot::Mail => "Reading Mail",
            Spot::OtherMail => "Reading that mail",
            Spot::Messages => "Reading Messages",
            Spot::Notes => "Reading Notes",
            Spot::Folders => "Reading your folder",
            Spot::Obsidian => "Reading your Obsidian notes",
            Spot::ChatGpt | Spot::Claude => "Reading your export",
            Spot::VoiceMemos => "Reading Voice Memos",
            Spot::Screenshots => "Reading your screenshots",
        }
    }
}

pub fn mail_app(pick: &Pick) -> Option<&'static str> {
    match pick {
        Pick::Spark => Some("Spark"),
        Pick::MailFile(path) if slf::mail::thunderbird().is_some_and(|t| path.starts_with(&t)) => Some("Thunderbird"),
        _ => None,
    }
}

pub fn label(spot: Spot, pick: &Pick) -> String {
    match mail_app(pick) {
        Some("Spark") => "Reading your Spark mail".into(),
        Some(app) => format!("Reading {app}"),
        None => spot.reading().into(),
    }
}

pub fn shown(line: &str) -> String {
    match line.split_once(". ") {
        Some((_, step)) if step.starts_with("Reading") => step.to_string(),
        _ => line.to_string(),
    }
}

fn notes_count(n: usize) -> String {
    format!("{} {}", writing::count(n as u64), if n == 1 { "note" } else { "notes" })
}

pub fn access(spot: Spot) -> Access {
    match spot {
        Spot::Mail => slf::mail::access(),
        Spot::Messages => slf::messages::access(),
        Spot::VoiceMemos => slf::memos::access_at(&slf::memos::dir()),
        _ => Access::Granted,
    }
}

pub fn pick(spot: Spot, path: Option<PathBuf>) -> Option<Pick> {
    match (spot, path) {
        (Spot::Mail, _) => Some(Pick::Mail),
        (Spot::Messages, _) => Some(Pick::Messages),
        (Spot::Notes, _) => Some(Pick::AppleNotes),
        (Spot::Screenshots, _) => Some(Pick::Screenshots),
        (Spot::VoiceMemos, _) => Some(Pick::VoiceMemos),
        (Spot::Folders | Spot::Obsidian, Some(p)) => Some(Pick::Folder(p)),
        (Spot::ChatGpt | Spot::Claude, Some(p)) => Some(Pick::Export(p)),
        (Spot::OtherMail, Some(p)) => Some(Pick::MailFile(p)),
        _ => None,
    }
}

pub enum Read {
    Say(String),
    Done(Result<String, String>),
}

pub fn start(data: PathBuf, spot: Spot, pick: Pick) -> smol::channel::Receiver<Read> {
    let (tx, rx) = smol::channel::unbounded();
    std::thread::spawn(move || {
        let say = |s: String| {
            tx.try_send(Read::Say(s)).ok();
        };
        let now = slf::train::now();
        let done = slf::sources::read(&data, &pick, now, &say).map(|s| format!("{}. {} so far.", label(spot, &pick), s.found())).map_err(|e| e.to_string());
        tx.try_send(Read::Done(done)).ok();
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spark_reads_say_spark_once() {
        assert_eq!(label(Spot::OtherMail, &Pick::Spark), "Reading your Spark mail");
        assert_eq!(label(Spot::OtherMail, &Pick::MailFile(PathBuf::from("/tmp/box.mbox"))), "Reading that mail");
        assert_eq!(mail_app(&Pick::Spark), Some("Spark"));
        assert_eq!(shown("Reading your Spark mail. Reading your Spark mail, 200 of 1,206"), "Reading your Spark mail, 200 of 1,206");
        assert_eq!(shown("Reading your Spark mail. Asking Spark for your mail"), "Reading your Spark mail. Asking Spark for your mail");
        assert_eq!(shown("Reading Mail."), "Reading Mail.");
    }

    fn src(kind: Kind, name: &str, path: &str, count: usize) -> Source {
        Source { id: format!("{name}-{path}"), kind, name: name.into(), path: path.into(), count, added: 0, skipped: Vec::new(), left_out: 0 }
    }

    #[test]
    fn each_source_belongs_to_one_switch() {
        let all = vec![src(Kind::Mail, "Mail", "mail", 3), src(Kind::Notes, "Notes", NOTES_PATH, 2), src(Kind::Notes, "Work", "/w", 5), src(Kind::Notes, SCREENSHOTS, "/d", 1)];
        for s in &all {
            assert_eq!(Spot::ALL.iter().filter(|spot| spot.owns(s)).count(), 1, "{}", s.name);
        }
        assert_eq!(Spot::Folders.note(&all), "Work");
        assert_eq!(Spot::Notes.note(&all), "2 notes");
        assert_eq!(Spot::Screenshots.note(&all), "Text from 1 screenshot");
        assert!(!Spot::Messages.on(&all));
        assert_eq!(Spot::ChatGpt.note(&all), "Choose your export file");
        assert!(pick(Spot::Folders, None).is_none());
        assert_eq!(pick(Spot::Mail, None), Some(Pick::Mail));
    }
}
