fn main() {
    let data = slf::store::data_dir();
    let url = std::env::args().nth(1).unwrap_or_default();
    let model = std::env::args().nth(2).unwrap_or_default();
    let all = slf::writing::all_pieces(&data);
    let notes: Vec<slf::writing::Piece> = slf::reader::load(&data).into_iter().filter(|(_, c)| !c.what.is_empty()).map(|(file, c)| slf::writing::Piece { title: std::path::Path::new(&file).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default(), text: format!("{}. {}", c.what, c.lines.join(" ")), file: Some(file), when: Some(c.at), ..Default::default() }).collect();
    let mut index = slf::search::Index::from_pieces(all.iter().map(|(s, p)| (s.kind, p.as_slice())).chain(std::iter::once((slf::writing::Kind::Notes, notes.as_slice()))));
    index.mine = slf::profile::owned(&index, slf::profile::owner_name().as_deref());
    for q in std::env::args().skip(3) {
        if url == "-" {
            for h in index.pick(&q, 6, slf::train::now()) {
                let c = &index.chunks[h.chunk];
                println!("  {:.1} {} | {}", h.score, c.title, c.text.chars().take(110).collect::<String>().replace('\n', " "));
            }
            continue;
        }
        let hits = index.pick(&q, 6, slf::train::now());
        let cards = slf::reader::load(&data);
        let files: Vec<(String, String)> = hits.iter().filter_map(|h| index.chunks[h.chunk].file.clone().map(|f| (f, index.chunks[h.chunk].title.clone()))).collect();
        let context = slf::reader::with_facts(&slf::search::context_block(&index, &hits), &cards, &files);
        let turns = slf::chat::request_in(slf::chat::Action::Ask, &q, None, Some(&context), None);
        let t = std::time::Instant::now();
        let out = slf::chat::stream(&url, &model, &turns, 0, 400, &mut |_| {}).map(|s| slf::chat::clean(&s));
        println!("== {q}\n  from: {}\n{}\n({:.0}s, context {} chars)", hits.iter().map(|h| index.chunks[h.chunk].title.clone()).collect::<Vec<_>>().join(" | "), out.unwrap_or_else(|e| format!("ERR {e}")), t.elapsed().as_secs_f32(), context.len());
    }
}
