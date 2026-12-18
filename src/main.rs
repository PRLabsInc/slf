use slf::update;

mod ui;

fn main() {
    match std::env::args().nth(1).unwrap_or_default().as_str() {
        "--finish-update" => update::finish(),
        #[cfg(debug_assertions)]
        "--publish" => update::publish(),
        #[cfg(debug_assertions)]
        "--make-key" => update::make_key(),
        "--version" => println!("slf {}", update::version()),
        "--probe-disk" => std::process::exit(if [slf::messages::access(), slf::mail::access()].contains(&slf::writing::Access::Granted) { 0 } else { 1 }),
        _ => {
            slf::store::move_old_data();
            ui::run();
        }
    }
}
