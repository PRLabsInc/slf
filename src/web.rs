use std::io::Read;
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Page {
    pub url: String,
    pub title: String,
    pub text: String,
}

const MAX_BYTES: usize = 1_500_000;
const MAX_CHARS: usize = 6000;

pub fn urls_in(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.split_whitespace() {
        let trimmed = raw.trim_start_matches(|c: char| matches!(c, '(' | '[' | '<' | '"' | '\''));
        if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
            continue;
        }
        let clean = trimmed.trim_end_matches(|c: char| matches!(c, '.' | ',' | ';' | ':' | '!' | '?' | ')' | ']' | '>' | '"' | '\''));
        if clean.len() > 10 && !out.iter().any(|u| u == clean) {
            out.push(clean.to_string());
            if out.len() >= 3 {
                break;
            }
        }
    }
    out
}

pub fn host_of(url: &str) -> String {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or(url)
        .split('/')
        .next()
        .unwrap_or(url)
        .trim_start_matches("www.")
        .to_string()
}

fn strip_tag_blocks(html: &str, tag: &str) -> String {
    let open = format!("<{tag}");
    let close = format!("</{tag}>");
    let mut out = String::with_capacity(html.len());
    let mut rest = html;
    loop {
        let low = rest.to_lowercase();
        let Some(start) = low.find(&open) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let after = &rest[start..];
        let after_low = &low[start..];
        if let Some(end) = after_low.find(&close) {
            rest = &after[end + close.len()..];
        } else {
            break;
        }
    }
    out
}

fn extract_title(html: &str) -> String {
    let low = html.to_lowercase();
    let Some(a) = low.find("<title") else { return String::new() };
    let Some(gt) = html[a..].find('>') else { return String::new() };
    let start = a + gt + 1;
    let Some(end) = low[start..].find("</title>") else { return String::new() };
    html[start..start + end].split_whitespace().collect::<Vec<_>>().join(" ")
}

pub fn html_to_clean_text(html: &str) -> (String, String) {
    let title = extract_title(html);
    let cleaned = strip_tag_blocks(&strip_tag_blocks(&strip_tag_blocks(&strip_tag_blocks(html, "script"), "style"), "noscript"), "svg");
    let raw = mail_parser::decoders::html::html_to_text(&cleaned);
    let mut lines = Vec::new();
    for line in raw.lines() {
        let t = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if !t.is_empty() {
            lines.push(t);
        }
    }
    let text = crate::writing::clip(&lines.join("\n"), MAX_CHARS);
    (title, text)
}

pub fn fetch(url: &str) -> Option<Page> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(12))
        .redirects(5)
        .build();
    let resp = agent
        .get(url)
        .set("User-Agent", "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) slf/0.1")
        .set("Accept", "text/html,application/xhtml+xml,text/plain,application/json;q=0.9,*/*;q=0.5")
        .call()
        .ok()?;
    let ctype = resp.header("Content-Type").unwrap_or("").to_lowercase();
    let mut buf = Vec::new();
    resp.into_reader().take(MAX_BYTES as u64).read_to_end(&mut buf).ok()?;
    let body = String::from_utf8_lossy(&buf).into_owned();
    if body.trim().is_empty() {
        return None;
    }
    let is_html = ctype.contains("html") || body.trim_start().starts_with('<');
    let (title, text) = if is_html {
        html_to_clean_text(&body)
    } else {
        (String::new(), crate::writing::clip(body.trim(), MAX_CHARS))
    };
    if text.trim().is_empty() {
        return None;
    }
    let title = if title.is_empty() { host_of(url) } else { title };
    Some(Page { url: url.to_string(), title, text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_clean_urls_and_strips_html_noise() {
        let urls = urls_in("Check https://example.com/docs/page, and also (http://test.org/a?b=1).");
        assert_eq!(urls, vec!["https://example.com/docs/page", "http://test.org/a?b=1"]);

        let html = "<html><head><title>Pricing  Page</title><style>body{color:red}</style><script>alert(1)</script></head><body><h1>Pro Plan</h1><p>Costs $20/month.</p></body></html>";
        let (title, text) = html_to_clean_text(html);
        assert_eq!(title, "Pricing Page");
        assert!(text.contains("Pro Plan"));
        assert!(text.contains("$20/month"));
        assert!(!text.contains("alert(1)"));
        assert!(!text.contains("color:red"));
    }
}
