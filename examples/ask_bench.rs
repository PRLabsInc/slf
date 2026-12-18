fn main() {
    let data = slf::store::data_dir();
    let q = std::env::args().nth(1).unwrap_or_default();
    let t = std::time::Instant::now();
    let all = slf::writing::all_pieces(&data);
    println!("load {:.1}s, {} pieces", t.elapsed().as_secs_f32(), all.iter().map(|(_, p)| p.len()).sum::<usize>());
    let t = std::time::Instant::now();
    let chunks: Vec<slf::search::Chunk> = all.iter().flat_map(|(s, p)| p.iter().flat_map(|x| slf::search::chunks_of(s.kind, x))).collect();
    println!("chunking {:.1}s, {} MB text", t.elapsed().as_secs_f32(), chunks.iter().map(|c| c.text.len()).sum::<usize>() / 1_000_000);
    let index = slf::search::Index::from_pieces(all.iter().map(|(s, p)| (s.kind, p.as_slice())));
    println!("index {:.1}s, {} chunks", t.elapsed().as_secs_f32(), index.len());
    let t = std::time::Instant::now();
    let hits = index.search(&q, 6);
    println!("search {:.2}s", t.elapsed().as_secs_f32());
    println!("{}", slf::search::context_block(&index, &hits));
}
