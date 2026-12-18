use serde_json::json;

pub fn base() -> String {
    std::env::var("SLF_OLLAMA").unwrap_or_else(|_| "http://127.0.0.1:11434".to_string())
}

pub fn unload_body(model: &str) -> serde_json::Value {
    json!({ "model": model, "keep_alive": 0 })
}

pub fn unload_at(base: &str, model: &str) -> bool {
    ureq::post(&format!("{}/api/generate", base.trim_end_matches('/'))).timeout(std::time::Duration::from_secs(20)).send_json(unload_body(model)).is_ok()
}

pub fn unload(model: &str) {
    unload_at(&base(), model);
}

pub fn parse_loaded(body: &serde_json::Value) -> Vec<String> {
    let mut names: Vec<String> = body["models"].as_array().into_iter().flatten().filter_map(|m| m["name"].as_str().or(m["model"].as_str())).map(str::to_string).collect();
    names.dedup();
    names
}

pub fn loaded_at(base: &str) -> Vec<String> {
    ureq::get(&format!("{}/api/ps", base.trim_end_matches('/')))
        .timeout(std::time::Duration::from_secs(3))
        .call()
        .ok()
        .and_then(|r| r.into_json::<serde_json::Value>().ok())
        .map(|v| parse_loaded(&v))
        .unwrap_or_default()
}

pub fn free_memory_at(base: &str, said: &dyn Fn(String)) -> Vec<String> {
    let mut freed = Vec::new();
    for name in loaded_at(base) {
        if unload_at(base, &name) {
            said(format!("Freed memory from {name}"));
            freed.push(name);
        }
    }
    freed
}

pub fn free_memory(said: &dyn Fn(String)) -> Vec<String> {
    free_memory_at(&base(), said)
}

#[cfg(test)]
mod tests {
    #[test]
    fn unloading_asks_ollama_to_drop_the_model_now() {
        assert_eq!(super::unload_body("qwen3:14b"), serde_json::json!({ "model": "qwen3:14b", "keep_alive": 0 }));
        let ps = serde_json::json!({ "models": [{ "name": "qwen3:14b", "model": "qwen3:14b", "size": 9500000000u64 }, { "model": "gemma3:4b" }, { "size": 1 }] });
        assert_eq!(super::parse_loaded(&ps), vec!["qwen3:14b".to_string(), "gemma3:4b".to_string()]);
        assert!(super::parse_loaded(&serde_json::json!({})).is_empty());
    }

    #[test]
    fn freeing_memory_unloads_every_loaded_model_and_says_so() {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let mut seen = Vec::new();
            for _ in 0..3 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                reader.read_line(&mut first).unwrap();
                let mut length = 0usize;
                loop {
                    let mut h = String::new();
                    reader.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    if let Some(v) = h.to_lowercase().strip_prefix("content-length:") {
                        length = v.trim().parse().unwrap();
                    }
                }
                let mut body = vec![0u8; length];
                reader.read_exact(&mut body).unwrap();
                let reply = if first.starts_with("GET /api/ps") { r#"{"models":[{"name":"judge:14b"},{"name":"small:1b"}]}"#.to_string() } else { "{}".to_string() };
                seen.push(format!("{} {}", first.split_whitespace().take(2).collect::<Vec<_>>().join(" "), String::from_utf8(body).unwrap()));
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}", reply.len()).unwrap();
            }
            seen
        });
        let said = std::sync::Mutex::new(Vec::new());
        let freed = super::free_memory_at(&base, &|s| said.lock().unwrap().push(s));
        assert_eq!(freed, vec!["judge:14b".to_string(), "small:1b".to_string()]);
        assert_eq!(*said.lock().unwrap(), vec!["Freed memory from judge:14b".to_string(), "Freed memory from small:1b".to_string()]);
        let seen = server.join().unwrap();
        assert_eq!(seen[0], "GET /api/ps ");
        let bodies: Vec<serde_json::Value> = seen[1..].iter().map(|l| serde_json::from_str(l.trim_start_matches("POST /api/generate ")).unwrap()).collect();
        assert_eq!(bodies, vec![super::unload_body("judge:14b"), super::unload_body("small:1b")]);
    }
}
