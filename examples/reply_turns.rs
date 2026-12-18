use slf::writing::Piece;

fn main() {
    let path = std::env::args().nth(1).expect("messages.json");
    let mut pieces: Vec<Piece> = serde_json::from_str(&std::fs::read_to_string(path).expect("read")).expect("parse");
    pieces.sort_by_key(|p| p.when.unwrap_or(0));
    let cases: Vec<Piece> = pieces.iter().filter(|p| p.context.is_some()).cloned().collect();
    for c in cases.iter().rev().take(14).rev() {
        let pool: Vec<Piece> = pieces.iter().filter(|p| p.when.unwrap_or(0) < c.when.unwrap_or(0)).cloned().collect();
        let incoming = c.context.clone().unwrap_or_default();
        let who = c.to.clone().unwrap_or_else(|| "Someone".into());
        let facts = slf::reply::facts(&pool, &incoming);
        let row = serde_json::json!({
            "to": who,
            "them": incoming,
            "you": c.text,
            "facts": facts,
            "needs_you": slf::reply::needs_you(&incoming, &facts),
            "turns": slf::reply::turns(&pool, c.to.as_deref(), &who, &incoming, None),
            "turns_gist": slf::reply::turns(&pool, c.to.as_deref(), &who, &incoming, Some(&slf::writing::clip(&c.text.replace('\n', " "), 80))),
        });
        println!("{row}");
    }
}
