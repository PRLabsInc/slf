use std::time::Instant;
fn main() {
    let text = "On day 12 I wrote about the garden. ferry invoice kitchen Tuesday meeting budget holiday dentist lantern harbor bicycle recipe museum letter.";
    let t = Instant::now();
    for _ in 0..500 { slf::apple::language(text); }
    println!("language: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 500.0);
    let t = Instant::now();
    for _ in 0..500 { slf::apple::words(text); }
    println!("words: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 500.0);
    let t = Instant::now();
    for _ in 0..500 { slf::apple::strip_marks("kitchen"); }
    println!("strip_marks: {:.3} ms", t.elapsed().as_secs_f64() * 1000.0 / 500.0);
    let t = Instant::now();
    for _ in 0..500 { slf::writing::scrub(text); }
    println!("scrub: {:.3} ms", t.elapsed().as_secs_f64() * 1000.0 / 500.0);
    let p = std::env::temp_dir().join("slf-speed/notes/n1.md");
    let t = Instant::now();
    for _ in 0..500 { slf::files::read_file(&p, &Default::default()); }
    println!("read_file: {:.2} ms", t.elapsed().as_secs_f64() * 1000.0 / 500.0);
}
