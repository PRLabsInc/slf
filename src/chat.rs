use std::io::BufRead;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::apple;
use crate::voice;

pub const VERSIONS: usize = 3;
pub const ASK_PLACEHOLDERS: [&str; 2] = ["What did I promise to send this week?", "When is the dentist?"];
pub const BEFORE_TRAINING: &str = "Sounds more like you after training";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Turn {
    pub role: String,
    pub content: String,
}

impl Turn {
    pub fn new(role: &str, content: &str) -> Turn {
        Turn { role: role.into(), content: content.into() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    WriteLikeMe,
    Rewrite,
    ReplyAsMe,
    Ask,
}

pub const CHAT_PLACEHOLDER: &str = "Ask about your life, or tell slf what to write";

pub fn prompt(action: Action, text: &str) -> String {
    let t = text.trim();
    match action {
        Action::WriteLikeMe => format!("{}{t}", voice::ABOUT_MESSAGE),
        Action::Rewrite => format!("{}{t}", voice::REWRITE),
        Action::ReplyAsMe | Action::Ask => t.to_string(),
    }
}

pub fn request(action: Action, text: &str, tone: Option<&str>, files: Option<&str>) -> Vec<Turn> {
    request_in(action, text, tone, files, None)
}

pub fn request_in(action: Action, text: &str, tone: Option<&str>, files: Option<&str>, language: Option<&str>) -> Vec<Turn> {
    request_with_history(action, &[], text, tone, files, language)
}

pub fn request_with_history(action: Action, history: &[Turn], text: &str, tone: Option<&str>, files: Option<&str>, language: Option<&str>) -> Vec<Turn> {
    let lang = language.map(str::to_string).or_else(|| apple::language(text));
    let mut system = match action {
        Action::Ask => format!(
            "You are slf, a fast, direct personal assistant that answers from a person's own messages, mail and files. Address the person as \"you\". Today is {}. Lead with the direct answer in plain, natural language (one or two clear sentences, or a short bulleted list when listing multiple items). When asked for the latest or current item, compare dates inside the passages and pick the most recent. When counting or listing items (cars, policies, companies, IDs), list each distinct item once, give the count, name each one, and note whose name it is in when stated. Never say \"based on the provided passages\", never quote raw passages, and never list file names (the app shows sources separately). For anything about the person's own life, documents, money, mail or messages, use the passages, checked facts and prior conversation only, never invent facts, and if they do not contain the answer reply: I couldn't find that in your files. If the message is a general question, a comment or small talk that is not about the person's own files, ignore the passages, answer helpfully from what you know like a normal assistant, and start that reply with the marker [general]. Write in {}.",
            today(),
            lang.as_deref().and_then(apple::language_name).unwrap_or("the language of the question")
        ),
        _ => voice::system_for(lang.as_deref(), if action == Action::ReplyAsMe { tone } else { None }),
    };
    let mut out = vec![Turn::new("system", &system)];
    let tail = history.len().saturating_sub(6);
    out.extend(history[tail..].iter().cloned());
    if action == Action::Ask
        && let Some(f) = files
    {
        out.push(Turn::new("user", &format!("{f}\n\nQuestion: {}", text.trim())));
        return out;
    }
    if let Some(f) = files {
        system.push_str("\n\nRelevant facts from my files:\n");
        system.push_str(f);
        out[0] = Turn::new("system", &system);
    }
    out.push(Turn::new("user", &prompt(action, text)));
    out
}

fn today() -> String {
    let t = crate::train::now() as libc::time_t;
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut out) };
    let months = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
    format!("{} {} {}", out.tm_mday, months[(out.tm_mon.clamp(0, 11)) as usize], out.tm_year + 1900)
}

const ASKING: [&str; 16] = ["tell me", "what ", "who ", "when ", "where ", "which ", "why ", "how ", "did i", "have i", "do i", "am i", "show me", "list ", "summarize", "summarise"];

const WRITING: [&str; 13] = ["write ", "draft ", "reply ", "respond ", "tell ", "text ", "email ", "message ", "say ", "compose ", "wish ", "thank ", "congratulate "];
const REWRITING: [&str; 5] = ["rewrite", "fix ", "polish ", "shorten ", "clean up "];

pub fn writes(text: &str) -> Option<Action> {
    let t = text.trim().to_lowercase();
    if asks(text) || t.ends_with('?') {
        return None;
    }
    if t.lines().count() > 1 || REWRITING.iter().any(|w| t.starts_with(w)) {
        return Some(Action::Rewrite);
    }
    WRITING.iter().any(|w| t.starts_with(w)).then_some(Action::WriteLikeMe)
}

pub fn asks(text: &str) -> bool {
    let t = text.trim().to_lowercase();
    t.lines().count() == 1 && (t.ends_with('?') || ASKING.iter().any(|a| t.starts_with(a)))
}

pub fn window_days(question: &str) -> Option<u64> {
    let q = question.to_lowercase();
    let words: Vec<&str> = q.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let mine = words.iter().any(|w| {
        matches!(
            *w,
            "write" | "wrote" | "written" | "writing" | "send" | "sent" | "say" | "said" | "talk" | "talked" | "talking" | "text" | "texted" | "texts" | "email" | "emailed" | "emails" | "message" | "messaged" | "messages" | "mail" | "reply" | "replied" | "replies" | "chat" | "chatted" | "chats" | "worked" | "working" | "busy" | "doing" | "discuss" | "discussed"
        )
    });
    let did = ["did i do", "have i done", "was i doing", "i been up to", "was i up to", "have i been doing"].iter().any(|k| q.contains(k));
    if !mine && !did {
        return None;
    }
    for (i, w) in words.iter().enumerate() {
        if !matches!(*w, "past" | "last" | "previous" | "this" | "recent") {
            continue;
        }
        let (n, unit) = match (words.get(i + 1), words.get(i + 2)) {
            (Some(a), Some(b)) if a.parse::<u64>().is_ok() => (a.parse::<u64>().unwrap_or(1), *b),
            (Some(a), _) => (1, *a),
            _ => continue,
        };
        let per = match unit.trim_end_matches('s') {
            "day" => 1,
            "week" => 7,
            "month" => 30,
            "year" => 365,
            _ => continue,
        };
        return Some((n * per).clamp(1, 3650));
    }
    if words.contains(&"today") {
        return Some(1);
    }
    if words.contains(&"yesterday") {
        return Some(2);
    }
    if words.contains(&"recently") || words.contains(&"lately") {
        return Some(14);
    }
    None
}

pub fn temperature(version: usize) -> f32 {
    (0.3 + 0.2 * (version % 3) as f32 + 0.15 * (version / 3) as f32).min(0.9)
}

pub fn body(model: &str, turns: &[Turn], version: usize, max_tokens: u32, stream: bool) -> Value {
    json!({
        "model": model,
        "messages": turns,
        "stream": stream,
        "temperature": temperature(version),
        "seed": version as u64 + 1,
        "max_tokens": max_tokens,
    })
}

pub fn batch_body(model: &str, turns: &[Turn], max_tokens: u32) -> Value {
    json!({
        "model": model,
        "messages": turns,
        "stream": false,
        "temperature": 0.0,
        "max_tokens": max_tokens,
    })
}

fn piece_of(v: &Value) -> Option<String> {
    let c = &v["choices"][0];
    c["delta"]["content"].as_str().or(c["message"]["content"].as_str()).or(c["text"].as_str()).map(str::to_string)
}

pub fn read_stream(reader: impl BufRead, on_piece: &mut dyn FnMut(&str)) -> Result<String> {
    let mut out = String::new();
    let mut raw = String::new();
    let mut streamed = false;
    for line in reader.lines() {
        let line = line.context("The model stopped answering")?;
        let t = line.trim();
        if let Some(data) = t.strip_prefix("data:") {
            streamed = true;
            let data = data.trim();
            if data == "[DONE]" {
                break;
            }
            if let Ok(v) = serde_json::from_str::<Value>(data) {
                if let Some(e) = v["error"]["message"].as_str().or(v["error"].as_str()) {
                    bail!("{e}");
                }
                if let Some(p) = piece_of(&v).filter(|p| !p.is_empty()) {
                    on_piece(&p);
                    out.push_str(&p);
                }
            }
        } else if !streamed && !t.is_empty() {
            raw.push_str(&line);
            raw.push('\n');
        }
    }
    if !streamed && !raw.trim().is_empty() {
        let v: Value = serde_json::from_str(raw.trim()).context("The model's answer wasn't readable")?;
        if let Some(e) = v["error"]["message"].as_str().or(v["error"].as_str()) {
            bail!("{e}");
        }
        let p = piece_of(&v).unwrap_or_default();
        on_piece(&p);
        out = p;
    }
    Ok(clean(&out))
}

pub fn clean(text: &str) -> String {
    let mut t = text.to_string();
    while let (Some(a), Some(b)) = (t.find("<think>"), t.find("</think>")) {
        if b < a {
            break;
        }
        t.replace_range(a..b + "</think>".len(), "");
    }
    t.trim().to_string()
}

static TOKENS: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

fn base(url: &str) -> &str {
    url.trim_end_matches('/')
}

pub fn remember_token(url: &str, token: Option<&str>) {
    if let Ok(mut tokens) = TOKENS.lock() {
        tokens.retain(|(u, _)| u != base(url));
        if let Some(t) = token.filter(|t| !t.is_empty()) {
            tokens.push((base(url).to_string(), t.to_string()));
        }
    }
}

fn token_for(url: &str) -> Option<String> {
    TOKENS.lock().ok()?.iter().find(|(u, _)| u == base(url)).map(|(_, t)| t.clone())
}

pub fn stream(url: &str, model: &str, turns: &[Turn], version: usize, max_tokens: u32, on_piece: &mut dyn FnMut(&str)) -> Result<String> {
    let endpoint = format!("{}/chat/completions", base(url));
    let mut request = ureq::post(&endpoint).timeout(std::time::Duration::from_secs(300));
    if let Some(token) = token_for(url) {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let mut asked = body(model, turns, version, max_tokens, true);
    if url.contains("127.0.0.1") {
        asked["repetition_penalty"] = json!(1.15);
        asked["top_p"] = json!(0.9);
        asked["chat_template_kwargs"] = json!({ "enable_thinking": false });
        if version == 0
            && let Some(obj) = asked.as_object_mut()
        {
            obj.remove("seed");
        }
    }
    let response = request.send_json(asked);
    let response = match response {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            bail!("{}", refused(url, code, &text));
        }
        Err(e) => return Err(anyhow::anyhow!(e)).context("Couldn't reach your model on this Mac"),
    };
    read_stream(std::io::BufReader::new(response.into_reader()), on_piece)
}

fn refused(url: &str, code: u16, text: &str) -> String {
    if url.contains("127.0.0.1") || url.contains("localhost") {
        return "Your model stopped before it could answer. Try again.".to_string();
    }
    match code {
        401 | 403 => "That service turned down your key. Check it in Settings.".to_string(),
        429 => "That service says you've hit its limit for now. Try again in a bit.".to_string(),
        _ => format!("That service couldn't answer ({code}): {}", text.chars().take(120).collect::<String>()),
    }
}

pub fn complete_batch(url: &str, model: &str, turns: &[Turn], max_tokens: u32) -> Result<String> {
    let endpoint = format!("{}/chat/completions", base(url));
    let mut request = ureq::post(&endpoint).timeout(std::time::Duration::from_secs(300));
    if let Some(token) = token_for(url) {
        request = request.set("Authorization", &format!("Bearer {token}"));
    }
    let mut asked = batch_body(model, turns, max_tokens);
    if url.contains("127.0.0.1") {
        asked["repetition_penalty"] = json!(1.15);
        asked["top_p"] = json!(1.0);
        asked["chat_template_kwargs"] = json!({ "enable_thinking": false });
    }
    let response = request.send_json(asked);
    let response = match response {
        Ok(r) => r,
        Err(ureq::Error::Status(code, r)) => {
            let text = r.into_string().unwrap_or_default();
            bail!("{}", refused(url, code, &text));
        }
        Err(e) => return Err(anyhow::anyhow!(e)).context("Couldn't reach your model on this Mac"),
    };
    read_stream(std::io::BufReader::new(response.into_reader()), &mut |_| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Read, Write};

    #[test]
    fn streamed_pieces_arrive_in_order() {
        let sse = "data: {\"choices\":[{\"delta\":{\"role\":\"assistant\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"Hel\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"lo!\"}}]}\n\ndata: [DONE]\n\ndata: {\"choices\":[{\"delta\":{\"content\":\"late\"}}]}\n";
        let mut seen = Vec::new();
        let text = read_stream(sse.as_bytes(), &mut |p| seen.push(p.to_string())).unwrap();
        assert_eq!(text, "Hello!");
        assert_eq!(seen, vec!["Hel", "lo!"]);
    }

    #[test]
    fn a_plain_answer_and_errors_are_read_too() {
        let plain = "{\"choices\":[{\"message\":{\"content\":\"<think>hmm</think> Fine, see you then.\"}}]}";
        assert_eq!(read_stream(plain.as_bytes(), &mut |_| {}).unwrap(), "Fine, see you then.");
        assert!(read_stream("data: {\"error\":{\"message\":\"boom\"}}\n".as_bytes(), &mut |_| {}).unwrap_err().to_string().contains("boom"));
        assert!(read_stream("not json".as_bytes(), &mut |_| {}).is_err());
        assert_eq!(clean("a <think>x</think>b"), "a b");
    }

    #[test]
    fn requests_carry_the_voice_language_and_tone() {
        let r = request(Action::ReplyAsMe, "Kannst du morgen um neun Uhr ins Büro kommen?", Some("Be brief."), None);
        assert_eq!(r[0].content, "Write as me, in my own voice. Write in German. Be brief.");
        assert_eq!(r[1].content, "Kannst du morgen um neun Uhr ins Büro kommen?");
        let w = request(Action::WriteLikeMe, "thanks for the birthday gift", None, Some("FILES"));
        assert!(w[1].content.starts_with("Write a message in my voice about: "));
        assert!(w[0].content.ends_with("FILES"));
        assert!(request(Action::Rewrite, "pls send it", None, None)[1].content.starts_with("Rewrite this in my voice:"));
        assert!(request(Action::Ask, "When is the dentist appointment this month?", None, None)[0].content.starts_with("Answer my question briefly."));
        let b = body("m", &r, 2, 100, true);
        assert_eq!((b["seed"].as_u64(), b["stream"].as_bool()), (Some(3), Some(true)));
        assert_ne!(temperature(0), temperature(1));
        let bb = batch_body("m", &r, 200);
        assert!(bb.get("seed").is_none());
        assert_eq!((bb["stream"].as_bool(), bb["temperature"].as_f64(), bb["max_tokens"].as_u64()), (Some(false), Some(0.0), Some(200)));
    }

    #[test]
    fn stream_talks_to_an_openai_style_server() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            let mut reader = BufReader::new(s.try_clone().unwrap());
            let mut first = String::new();
            reader.read_line(&mut first).unwrap();
            let mut len = 0;
            loop {
                let mut h = String::new();
                reader.read_line(&mut h).unwrap();
                if h.trim().is_empty() {
                    break;
                }
                if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                    len = v.trim().parse().unwrap();
                }
            }
            let mut body = vec![0; len];
            reader.read_exact(&mut body).unwrap();
            let sse = "data: {\"choices\":[{\"delta\":{\"content\":\"Sure\"}}]}\n\ndata: {\"choices\":[{\"delta\":{\"content\":\", noon.\"}}]}\n\ndata: [DONE]\n\n";
            write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}", sse.len()).unwrap();
            (first, String::from_utf8(body).unwrap())
        });
        let mut pieces = 0;
        let text = stream(&url, "default_model", &[Turn::new("user", "lunch?")], 0, 64, &mut |_| pieces += 1).unwrap();
        assert_eq!(text, "Sure, noon.");
        assert_eq!(pieces, 2);
        let (first, body) = server.join().unwrap();
        assert!(first.starts_with("POST /v1/chat/completions"));
        assert!(body.contains("\"stream\":true"));
    }
}

fn plain_words(s: &str) -> String {
    s.to_lowercase().chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn copies(reply: &str, theirs: &str) -> bool {
    let (r, t) = (plain_words(reply), plain_words(theirs));
    if r.len() >= 8 && t.contains(&r) {
        return true;
    }
    let known: std::collections::HashSet<&str> = t.split(' ').collect();
    let words: Vec<&str> = r.split(' ').filter(|w| !w.is_empty()).collect();
    words.len() >= 4 && words.iter().filter(|w| known.contains(*w)).count() * 5 >= words.len() * 4
}
