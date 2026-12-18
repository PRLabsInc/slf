use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const FILES: &str = "https://trmbl.prlabs.si/slf";
const KEY: &str = include_str!("../packaging/release.pub");
const CONTEXT: &str = "slf-release-v1\n";
const FILE: &str = "release.json";
const OUTCOME: &str = "last-install.json";
const BUNDLE: &str = "si.prlabs.slf";
const APP: &str = "slf.app";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Release {
    pub version: String,
    pub build: u64,
    pub notes: String,
    pub archive: String,
    pub size: u64,
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct Signed {
    release: String,
    signature: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    Off(&'static str),
    Latest,
    Ready(Release),
    Broken(String),
}

pub fn version() -> String {
    format!("{VERSION} (build {})", env!("SLF_BUILD"))
}

pub fn build() -> Option<u64> {
    env!("SLF_BUILD").parse().ok()
}

pub fn commit() -> &'static str {
    env!("SLF_COMMIT")
}

pub fn built() -> &'static str {
    env!("SLF_BUILT")
}

pub fn arch() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "arm64",
        _ => "x86_64",
    }
}

pub fn files() -> String {
    #[cfg(any(debug_assertions, test))]
    if let Ok(home) = std::env::var("SLF_HOME") {
        return home;
    }
    FILES.to_string()
}

fn held() -> PathBuf {
    crate::store::data_dir().join("updates")
}

pub fn feed() -> PathBuf {
    held()
}

pub fn fetch(now: u64) -> Result<bool, String> {
    pull(&format!("{}/updates", files()), &held(), now, &key())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Outcome {
    pub build: u64,
    pub ok: bool,
    pub why: String,
}

pub fn outcome() -> Option<Outcome> {
    serde_json::from_str(&std::fs::read_to_string(held().join(OUTCOME)).ok()?).ok()
}

pub fn forget_outcome() {
    let _ = std::fs::remove_file(held().join(OUTCOME));
}

fn keep_outcome(dir: &Path, outcome: &Outcome) {
    let _ = std::fs::create_dir_all(dir);
    if let Ok(text) = serde_json::to_string(outcome) {
        let _ = std::fs::write(dir.join(OUTCOME), text);
    }
}

fn pull(source: &str, held: &Path, now: u64, key: &[u8]) -> Result<bool, String> {
    let incoming = held.join("incoming");
    let _ = std::fs::remove_dir_all(&incoming);
    std::fs::create_dir_all(&incoming).map_err(|e| e.to_string())?;
    let done = take(source, held, &incoming, now, key);
    let _ = std::fs::remove_dir_all(&incoming);
    done
}

fn is_newer(candidate: u64, current: u64) -> bool {
    let legacy_ts = |b: u64| b >= 200_000_000_000;
    if legacy_ts(candidate) && !legacy_ts(current) {
        return false;
    }
    if !legacy_ts(candidate) && legacy_ts(current) {
        return true;
    }
    candidate > current
}

fn take(source: &str, held: &Path, incoming: &Path, now: u64, key: &[u8]) -> Result<bool, String> {
    get(&format!("{source}/release-{}.json", arch()), &incoming.join(FILE), 30)?;
    let release = read(incoming, key)?;
    let have = read(held, key).map(|r| r.build).unwrap_or(0);
    if !is_newer(release.build, now) || (have > 0 && !is_newer(release.build, have)) {
        return Ok(false);
    }
    let file = incoming.join(&release.archive);
    get(&format!("{source}/{}", release.archive), &file, 900)?;
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    if bytes.len() as u64 != release.size || hex(&sha2::Sha256::digest(&bytes)) != release.sha256 {
        return Err("The update does not match its signature, so slf ignored it.".into());
    }
    for old in std::fs::read_dir(held).map_err(|e| e.to_string())?.filter_map(Result::ok).map(|e| e.path()) {
        if old.extension().is_some_and(|e| e == "zip") {
            let _ = std::fs::remove_file(old);
        }
    }
    std::fs::rename(&file, held.join(&release.archive)).map_err(|e| e.to_string())?;
    std::fs::rename(incoming.join(FILE), held.join(FILE)).map_err(|e| e.to_string())?;
    Ok(true)
}

fn get(from: &str, to: &Path, seconds: u32) -> Result<(), String> {
    let limit = seconds.to_string();
    let proto = if cfg!(any(debug_assertions, test)) { "=https,http,file" } else { "=https,file" };
    let sent = Command::new("/usr/bin/curl")
        .args(["-fsSL", "--proto", proto, "--max-time", &limit, "-o"])
        .arg(to)
        .arg(from)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    match sent {
        Ok(status) if status.success() => Ok(()),
        Ok(status) if status.code() == Some(22) => Err("The prlabs server has no update for this Mac right now. slf asks again later.".into()),
        _ => Err("slf could not reach the prlabs server. Check your internet connection and try again.".into()),
    }
}

pub fn bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let app = exe.parent()?.parent()?.parent()?;
    app.extension().is_some_and(|e| e == "app").then(|| app.to_path_buf())
}

pub fn check() -> State {
    let Some(now) = build() else { return State::Off("This is a development build, so it does not update itself.") };
    let Some(app) = bundle() else {
        return State::Off("slf is not running from its app, so it does not update itself.");
    };
    if app.to_string_lossy().contains("/AppTranslocation/") {
        return State::Off("Move slf into your Applications folder and open it from there. After that it updates itself.");
    }
    look(&feed(), now, &key())
}

fn key() -> Vec<u8> {
    STANDARD.decode(KEY.trim()).unwrap_or_default()
}

fn look(feed: &Path, now: u64, key: &[u8]) -> State {
    if !feed.join(FILE).exists() {
        return State::Latest;
    }
    match read(feed, key) {
        Ok(r) if is_newer(r.build, now) => State::Ready(r),
        Ok(_) => State::Latest,
        Err(why) => State::Broken(why),
    }
}

fn read(feed: &Path, key: &[u8]) -> Result<Release, String> {
    let text = std::fs::read_to_string(feed.join(FILE)).map_err(|e| e.to_string())?;
    let signed: Signed = serde_json::from_str(&text).map_err(|_| "The update file cannot be read.".to_string())?;
    let signature = STANDARD.decode(&signed.signature).map_err(|_| "The update is not signed.".to_string())?;
    UnparsedPublicKey::new(&ED25519, key)
        .verify(format!("{CONTEXT}{}", signed.release).as_bytes(), &signature)
        .map_err(|_| "The update was not signed by prlabs, so slf ignored it.".to_string())?;
    let release: Release = serde_json::from_str(&signed.release).map_err(|_| "The update file cannot be read.".to_string())?;
    let plain = Path::new(&release.archive).file_name().is_some_and(|f| f == release.archive.as_str());
    match plain {
        true => Ok(release),
        false => Err("The update names a file outside its folder.".into()),
    }
}

pub fn install(feed: &Path, target: &Path, now: u64, quit: u32) -> Result<(), String> {
    let staged = stage(feed, target, now, &key())?;
    hand_over(&staged, target, quit, true)
}

pub fn stage_now(target: &Path, now: u64) -> Result<PathBuf, String> {
    stage(&feed(), target, now, &key())
}

pub fn hand_over(staged: &Path, target: &Path, quit: u32, reopen: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    use std::os::unix::process::CommandExt;
    Command::new(exe)
        .arg("--finish-update")
        .arg(quit.to_string())
        .arg(staged)
        .arg(target)
        .arg(if reopen { "reopen" } else { "quiet" })
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

fn stage(feed: &Path, target: &Path, now: u64, key: &[u8]) -> Result<PathBuf, String> {
    let release = read(feed, key)?;
    if !is_newer(release.build, now) {
        return Err("That version is not newer than this one.".into());
    }
    let parent = target.parent().ok_or("slf is not in a folder it can update.")?;
    let room = parent.join(format!(".slf-update-{}", release.build));
    let _ = std::fs::remove_dir_all(&room);
    std::fs::create_dir(&room).map_err(|e| format!("slf cannot write next to itself. {e}"))?;
    let done = unpack(feed, &release, &room);
    if done.is_err() {
        let _ = std::fs::remove_dir_all(&room);
    }
    done
}

fn unpack(feed: &Path, release: &Release, room: &Path) -> Result<PathBuf, String> {
    let archive = room.join("update.zip");
    std::fs::copy(feed.join(&release.archive), &archive).map_err(|e| format!("The update could not be copied. {e}"))?;
    let bytes = std::fs::read(&archive).map_err(|e| e.to_string())?;
    if bytes.len() as u64 != release.size || hex(&sha2::Sha256::digest(&bytes)) != release.sha256 {
        return Err("The update does not match its signature, so slf ignored it.".into());
    }
    run("/usr/bin/ditto", &[s("-x"), s("-k"), archive.as_os_str().into(), room.as_os_str().into()])?;
    let app = room.join(APP);
    run("/usr/bin/codesign", &[s("--verify"), s("--deep"), s("--strict"), app.as_os_str().into()])?;
    let plist = app.join("Contents/Info.plist");
    let value = |name: &str| run("/usr/bin/plutil", &[s("-extract"), s(name), s("raw"), plist.as_os_str().into()]);
    if value("CFBundleIdentifier")? != BUNDLE || value("CFBundleVersion")? != release.build.to_string() {
        return Err("The update is not the app it says it is.".into());
    }
    Ok(app)
}

fn s(text: &str) -> std::ffi::OsString {
    text.into()
}

fn run(program: &str, args: &[std::ffi::OsString]) -> Result<String, String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    match out.status.success() {
        true => Ok(String::from_utf8_lossy(&out.stdout).trim().to_string()),
        false => Err(String::from_utf8_lossy(&out.stderr).trim().to_string()),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn finish() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 5 {
        std::process::exit(2);
    }
    let (pid, staged, target) = (&args[2], &args[3], &args[4]);
    let reopen = args.get(5).is_none_or(|a| a != "quiet");
    let Ok(pid) = pid.parse::<i32>() else { std::process::exit(2) };
    let (staged, target) = (PathBuf::from(staged), PathBuf::from(target));
    let gone = (0..300).any(|_| {
        std::thread::sleep(std::time::Duration::from_millis(100));
        unsafe { libc::kill(pid, 0) != 0 }
    });
    keep_outcome(&held(), &settle(&staged, &target, gone));
    if gone && reopen {
        let mut open = Command::new("/usr/bin/open");
        if let Some(dir) = std::env::var_os("SLF_DATA") {
            open.arg("-g").arg("--env").arg(format!("SLF_DATA={}", dir.to_string_lossy()));
        }
        let _ = open.arg(&target).status();
    }
    if let Some(room) = staged.parent() {
        let _ = std::fs::remove_dir_all(room);
    }
}

fn settle(staged: &Path, target: &Path, gone: bool) -> Outcome {
    let plist = staged.join("Contents/Info.plist");
    let build = run("/usr/bin/plutil", &[s("-extract"), s("CFBundleVersion"), s("raw"), plist.as_os_str().into()]).ok().and_then(|b| b.parse().ok()).unwrap_or(0);
    let done = match gone {
        true => swap(staged, target),
        false => Err("slf did not close, so the new version was not put in place.".to_string()),
    };
    match done {
        Ok(()) => Outcome { build, ok: true, why: String::new() },
        Err(e) => Outcome { build, ok: false, why: format!("macOS did not let slf replace the old version ({e}). Download slf again from where you got it.") },
    }
}

fn swap(staged: &Path, target: &Path) -> Result<(), String> {
    let old = staged.with_file_name("previous.app");
    std::fs::rename(target, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(staged, target) {
        let _ = std::fs::rename(&old, target);
        return Err(e.to_string());
    }
    Ok(())
}

pub fn report() -> String {
    let mac = run("/usr/bin/sw_vers", &[s("-productVersion")]).unwrap_or_default();
    format!("slf {}\nCommit {}\nBuilt {}\nmacOS {mac}, {}", version(), commit(), built(), chip())
}

pub fn chip() -> &'static str {
    match std::env::consts::ARCH {
        "aarch64" => "Apple silicon",
        _ => "Intel",
    }
}

#[cfg(debug_assertions)]
pub fn publish() {
    let args: Vec<String> = std::env::args().collect();
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let (Some(app), Some(feed), Some(key), Some(notes)) = (value("--app"), value("--feed"), value("--key"), value("--notes")) else {
        eprintln!("slf --publish --app <slf.app> --feed <folder> --key <file> --notes <text>");
        std::process::exit(2);
    };
    match add(Path::new(&app), Path::new(&feed), Path::new(&key), &notes) {
        Ok(r) => println!("published slf {} (build {})", r.version, r.build),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

#[cfg(debug_assertions)]
pub fn make_key() {
    let Some(file) = std::env::args().nth(2) else { std::process::exit(2) };
    match new_key(Path::new(&file)) {
        Ok(public) => println!("{public}"),
        Err(e) => {
            eprintln!("{e}");
            std::process::exit(1);
        }
    }
}

#[cfg(any(debug_assertions, test))]
fn new_key(file: &Path) -> Result<String, String> {
    use ring::signature::KeyPair;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    let pair = ring::signature::Ed25519KeyPair::generate_pkcs8(&ring::rand::SystemRandom::new()).map_err(|e| e.to_string())?;
    let mut out = std::fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(file).map_err(|e| e.to_string())?;
    out.write_all(STANDARD.encode(pair.as_ref()).as_bytes()).map_err(|e| e.to_string())?;
    let held = ring::signature::Ed25519KeyPair::from_pkcs8(pair.as_ref()).map_err(|e| e.to_string())?;
    Ok(STANDARD.encode(held.public_key().as_ref()))
}

#[cfg(any(debug_assertions, test))]
fn add(app: &Path, feed: &Path, key: &Path, notes: &str) -> Result<Release, String> {
    let plist = app.join("Contents/Info.plist");
    let value = |name: &str| run("/usr/bin/plutil", &[s("-extract"), s(name), s("raw"), plist.as_os_str().into()]);
    let (version, build) = (value("CFBundleShortVersionString")?, value("CFBundleVersion")?.parse::<u64>().map_err(|e| e.to_string())?);
    std::fs::create_dir_all(feed).map_err(|e| e.to_string())?;
    let exe = value("CFBundleExecutable")?;
    let made_for = run("/usr/bin/lipo", &[s("-archs"), app.join("Contents/MacOS").join(exe).into_os_string()])?;
    if made_for != "arm64" && made_for != "x86_64" {
        return Err(format!("This app is built for {made_for}, and updates are published per chip."));
    }
    let archive = format!("slf-{version}-{build}-{made_for}.zip");
    let path = feed.join(&archive);
    let _ = std::fs::remove_file(&path);
    run("/usr/bin/ditto", &[s("-c"), s("-k"), s("--keepParent"), app.as_os_str().into(), path.as_os_str().into()])?;
    let bytes = std::fs::read(&path).map_err(|e| e.to_string())?;
    let release = Release { version, build, notes: notes.into(), archive, size: bytes.len() as u64, sha256: hex(&sha2::Sha256::digest(&bytes)) };
    let secret = std::fs::read_to_string(key).map_err(|e| e.to_string())?;
    let pair = ring::signature::Ed25519KeyPair::from_pkcs8(&STANDARD.decode(secret.trim()).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let text = serde_json::to_string(&release).map_err(|e| e.to_string())?;
    let signature = STANDARD.encode(pair.sign(format!("{CONTEXT}{text}").as_bytes()).as_ref());
    let whole = serde_json::to_string_pretty(&Signed { release: text, signature }).map_err(|e| e.to_string())?;
    std::fs::write(feed.join(FILE), &whole).map_err(|e| e.to_string())?;
    std::fs::write(feed.join(format!("release-{made_for}.json")), whole).map_err(|e| e.to_string())?;
    Ok(release)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::sync::atomic::{AtomicU64, Ordering};

    static ROOMS: AtomicU64 = AtomicU64::new(0);

    struct Room(PathBuf);

    impl Drop for Room {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn room() -> Room {
        let dir = std::env::temp_dir().join(format!("slf-update-{}-{}", std::process::id(), ROOMS.fetch_add(1, Ordering::SeqCst)));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Applications")).unwrap();
        Room(dir)
    }

    fn app(at: &Path, build: u64, id: &str) {
        std::fs::create_dir_all(at.join("Contents/MacOS")).unwrap();
        std::fs::copy(std::env::current_exe().unwrap(), at.join("Contents/MacOS/slf")).unwrap();
        std::fs::write(
            at.join("Contents/Info.plist"),
            format!("<plist version=\"1.0\"><dict><key>CFBundleIdentifier</key><string>{id}</string><key>CFBundleExecutable</key><string>slf</string><key>CFBundleShortVersionString</key><string>9.9.9</string><key>CFBundleVersion</key><string>{build}</string></dict></plist>"),
        )
        .unwrap();
        run("/usr/bin/codesign", &[s("--force"), s("--sign"), s("-"), at.as_os_str().into()]).unwrap();
    }

    fn published(r: &Room, build: u64, id: &str) -> (PathBuf, Vec<u8>) {
        let key = r.0.join("key");
        let public = new_key(&key).unwrap();
        let made = r.0.join("made").join(APP);
        app(&made, build, id);
        let feed = r.0.join("feed");
        add(&made, &feed, &key, "Better").unwrap();
        (feed, STANDARD.decode(public).unwrap())
    }

    fn plist_build(app: &Path) -> String {
        run("/usr/bin/plutil", &[s("-extract"), s("CFBundleVersion"), s("raw"), app.join("Contents/Info.plist").into()]).unwrap()
    }

    #[test]
    fn a_newer_signed_build_is_offered_and_put_in_place() {
        let r = room();
        let (feed, key) = published(&r, 12, BUNDLE);
        let target = r.0.join("Applications").join(APP);
        app(&target, 11, BUNDLE);
        assert!(matches!(look(&feed, 11, &key), State::Ready(x) if x.build == 12 && x.notes == "Better"));
        assert_eq!(look(&feed, 12, &key), State::Latest);
        assert_eq!(look(&r.0.join("nothing"), 1, &key), State::Latest);
        let staged = stage(&feed, &target, 11, &key).unwrap();
        assert_eq!(staged, r.0.join("Applications/.slf-update-12").join(APP));
        swap(&staged, &target).unwrap();
        assert_eq!(plist_build(&target), "12");
        assert!(stage(&feed, &target, 12, &key).is_err());
    }

    #[test]
    fn an_older_or_same_build_is_ignored() {
        let r = room();
        let (feed, key) = published(&r, 12, BUNDLE);
        assert_eq!(look(&feed, 13, &key), State::Latest);
        assert_eq!(look(&feed, 12, &key), State::Latest);
        let target = r.0.join("Applications").join(APP);
        assert!(stage(&feed, &target, 13, &key).unwrap_err().contains("not newer"));
        assert!(!r.0.join("Applications/.slf-update-12").exists());
    }

    #[test]
    fn anything_not_signed_by_the_key_or_changed_after_is_refused() {
        let r = room();
        let (feed, key) = published(&r, 12, BUNDLE);
        let target = r.0.join("Applications").join(APP);
        assert!(matches!(look(&feed, 1, &[7; 32]), State::Broken(_)));
        let archive = feed.join(format!("slf-9.9.9-12-{}.zip", arch()));
        let mut bytes = std::fs::read(&archive).unwrap();
        let end = bytes.len() - 1;
        bytes[end] ^= 1;
        std::fs::write(&archive, bytes).unwrap();
        assert!(stage(&feed, &target, 1, &key).unwrap_err().contains("signature"));
        assert!(!r.0.join("Applications/.slf-update-12").exists());
        let text = std::fs::read_to_string(feed.join(FILE)).unwrap().replace("\\\"build\\\":12", "\\\"build\\\":99");
        std::fs::write(feed.join(FILE), text).unwrap();
        assert!(matches!(look(&feed, 1, &key), State::Broken(_)));
    }

    #[test]
    fn a_release_signed_for_another_product_is_refused() {
        let r = room();
        let (feed, key) = published(&r, 12, BUNDLE);
        let text = std::fs::read_to_string(feed.join(FILE)).unwrap();
        let mut signed: Signed = serde_json::from_str(&text).unwrap();
        let secret = std::fs::read_to_string(r.0.join("key")).unwrap();
        let pair = ring::signature::Ed25519KeyPair::from_pkcs8(&STANDARD.decode(secret.trim()).unwrap()).unwrap();
        signed.signature = STANDARD.encode(pair.sign(format!("trmbl-release-v1\n{}", signed.release).as_bytes()).as_ref());
        std::fs::write(feed.join(FILE), serde_json::to_string(&signed).unwrap()).unwrap();
        assert!(matches!(look(&feed, 1, &key), State::Broken(why) if why.contains("not signed by prlabs")));
    }

    #[test]
    fn a_release_naming_a_file_outside_its_folder_is_refused() {
        let r = room();
        let key = r.0.join("key");
        let public = STANDARD.decode(new_key(&key).unwrap()).unwrap();
        let release = Release { version: "9.9.9".into(), build: 12, notes: String::new(), archive: "../x.zip".into(), size: 1, sha256: String::new() };
        let secret = std::fs::read_to_string(&key).unwrap();
        let pair = ring::signature::Ed25519KeyPair::from_pkcs8(&STANDARD.decode(secret.trim()).unwrap()).unwrap();
        let text = serde_json::to_string(&release).unwrap();
        let signature = STANDARD.encode(pair.sign(format!("{CONTEXT}{text}").as_bytes()).as_ref());
        let feed = r.0.join("feed");
        std::fs::create_dir_all(&feed).unwrap();
        std::fs::write(feed.join(FILE), serde_json::to_string(&Signed { release: text, signature }).unwrap()).unwrap();
        assert!(matches!(look(&feed, 1, &public), State::Broken(why) if why.contains("outside its folder")));
    }

    #[test]
    fn a_published_build_is_pulled_once_and_a_changed_one_is_refused() {
        let r = room();
        let (feed, key) = published(&r, 12, BUNDLE);
        let source = format!("file://{}", feed.display());
        let held = r.0.join("held");
        assert!(pull(&source, &held, 12, &key).is_ok_and(|got| !got));
        assert!(pull(&source, &held, 11, &key).unwrap());
        assert!(matches!(look(&held, 11, &key), State::Ready(x) if x.build == 12));
        assert!(!pull(&source, &held, 11, &key).unwrap());
        assert!(!held.join("incoming").exists());
        let other = r.0.join("other");
        assert!(pull(&source, &other, 11, &[7; 32]).is_err());
        let archive = feed.join(format!("slf-9.9.9-12-{}.zip", arch()));
        std::fs::write(&archive, b"changed").unwrap();
        assert!(pull(&source, &other, 11, &key).unwrap_err().contains("signature"));
        assert!(!other.join(FILE).exists());
        assert!(pull("file:///nowhere", &other, 11, &key).unwrap_err().contains("could not reach"));
    }

    #[test]
    fn a_server_without_an_update_is_reported_plainly() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let source = format!("http://{}/slf/updates", listener.local_addr().unwrap());
        let asked = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap();
            write!(s, "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").unwrap();
            String::from_utf8_lossy(&buf[..n]).to_string()
        });
        let r = room();
        let why = pull(&source, &r.0.join("held"), 1, &key()).unwrap_err();
        let request = asked.join().unwrap();
        assert!(why.contains("no update for this Mac"));
        assert!(request.starts_with(&format!("GET /slf/updates/release-{}.json ", arch())));
        assert!(!request.to_ascii_lowercase().contains("authorization"));
    }

    #[test]
    fn the_last_install_is_remembered_with_its_reason() {
        let r = room();
        let (feed, key) = published(&r, 12, BUNDLE);
        let target = r.0.join("Applications").join(APP);
        app(&target, 11, BUNDLE);
        let staged = stage(&feed, &target, 11, &key).unwrap();
        assert_eq!(settle(&staged, &target, true), Outcome { build: 12, ok: true, why: String::new() });
        let again = stage(&feed, &r.0.join("Applications/missing.app"), 11, &key).unwrap();
        let failed = settle(&again, &r.0.join("Applications/missing.app"), true);
        assert!(!failed.ok && failed.build == 12 && failed.why.contains("Download slf again"));
        assert!(!settle(&again, &target, false).ok);
        keep_outcome(&r.0.join("held"), &failed);
        let text = std::fs::read_to_string(r.0.join("held").join(OUTCOME)).unwrap();
        assert_eq!(serde_json::from_str::<Outcome>(&text).unwrap(), failed);
    }

    #[test]
    fn another_app_under_the_same_name_is_refused() {
        let r = room();
        let (feed, key) = published(&r, 12, "com.sample.other");
        let target = r.0.join("Applications").join(APP);
        assert!(stage(&feed, &target, 1, &key).unwrap_err().contains("not the app"));
    }

    #[test]
    fn a_build_that_does_not_match_its_release_is_refused() {
        let r = room();
        let (feed, key) = published(&r, 12, BUNDLE);
        let text = std::fs::read_to_string(feed.join(FILE)).unwrap();
        let signed: Signed = serde_json::from_str(&text).unwrap();
        let mut release: Release = serde_json::from_str(&signed.release).unwrap();
        release.build = 13;
        let secret = std::fs::read_to_string(r.0.join("key")).unwrap();
        let pair = ring::signature::Ed25519KeyPair::from_pkcs8(&STANDARD.decode(secret.trim()).unwrap()).unwrap();
        let body = serde_json::to_string(&release).unwrap();
        let signature = STANDARD.encode(pair.sign(format!("{CONTEXT}{body}").as_bytes()).as_ref());
        std::fs::write(feed.join(FILE), serde_json::to_string(&Signed { release: body, signature }).unwrap()).unwrap();
        let target = r.0.join("Applications").join(APP);
        assert!(stage(&feed, &target, 1, &key).unwrap_err().contains("not the app"));
        assert!(!r.0.join("Applications/.slf-update-13").exists());
    }

    #[test]
    fn a_key_is_never_overwritten() {
        let r = room();
        new_key(&r.0.join("key")).unwrap();
        assert!(new_key(&r.0.join("key")).is_err());
    }

    #[test]
    fn a_development_build_does_not_update_itself() {
        if build().is_none() {
            assert_eq!(check(), State::Off("This is a development build, so it does not update itself."));
        }
        assert_eq!(files(), std::env::var("SLF_HOME").unwrap_or_else(|_| FILES.to_string()));
    }

    #[test]
    fn the_report_names_the_build() {
        assert!(report().starts_with(&format!("slf {}", version())));
        assert!(version().starts_with(&format!("{VERSION} (build ")));
        assert_eq!(key().len(), 32);
    }
}
