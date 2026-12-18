use std::path::PathBuf;
use std::time::Instant;

fn main() {
    let root = std::env::temp_dir().join("slf-speed");
    let notes = root.join("notes");
    let count: usize = std::env::args().nth(1).and_then(|a| a.parse().ok()).unwrap_or(5000);
    if !notes.join(format!("n{}.md", count - 1)).exists() {
        std::fs::create_dir_all(&notes).unwrap();
        let words = ["garden", "ferry", "invoice", "kitchen", "Tuesday", "meeting", "budget", "holiday", "dentist", "lantern", "harbor", "bicycle", "recipe", "museum", "letter"];
        for i in 0..count {
            let body: Vec<String> = (0..60).map(|j| words[(i * 7 + j * 3) % words.len()].to_string()).collect();
            std::fs::write(notes.join(format!("n{i}.md")), format!("# Note {i}\n\nOn day {i} I wrote about the {}. {}.\n\nThe code for locker {i} is {}.", words[i % words.len()], body.join(" "), 1000 + i)).unwrap();
        }
    }
    let t = Instant::now();
    let read = slf::writing::read_notes(&notes, &|_| {}).unwrap();
    let read_ms = t.elapsed().as_millis();
    let t = Instant::now();
    let index = slf::search::Index::from_pieces([(slf::writing::Kind::Notes, read.pieces.as_slice())]);
    let index_ms = t.elapsed().as_millis();
    let queries = ["what is the code for locker 4021", "dentist on Tuesday", "harbor museum", "where did I put the lantern", "budget for the holiday"];
    let t = Instant::now();
    let mut hits = 0;
    for q in queries {
        hits += index.search(q, 5).len();
    }
    let search_ms = t.elapsed().as_secs_f64() * 1000.0 / queries.len() as f64;
    let t = Instant::now();
    let q = queries[0];
    let found = index.search(q, 5);
    let cited = slf::search::cite(&index, &found, q, &slf::search::source_text);
    let cite_ms = t.elapsed().as_millis();
    println!("files {count}: read {read_ms} ms, index {index_ms} ms ({} chunks), search {search_ms:.1} ms avg ({hits} hits), search+cite {cite_ms} ms ({} cited)", index.len(), cited.len());
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr");
    let data = root.join("data");
    let en = slf::ocr::plan_for(&data, &["en".to_string()]);
    let is = slf::ocr::plan_for(&data, &["is".to_string(), "kl".to_string()]);
    for (name, plan) in [("vision", &en), ("tesseract", &is)] {
        let t = Instant::now();
        let r = slf::ocr::read_image(&data, &fixtures.join("is.png"), plan);
        println!("ocr {name}: {} ms ({:?})", t.elapsed().as_millis(), r.map(|(_, e)| e));
    }
    let t = Instant::now();
    let plan = slf::ocr::plan(&data);
    println!("ocr plan: {} ms ({:?})", t.elapsed().as_millis(), plan.models);
}
