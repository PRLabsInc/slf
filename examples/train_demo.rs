use slf::train::{self, Example, Launch, Settings, Worker};

const SYSTEM: &str = "Route the support ticket to one team. Reply with the team code only: TEAM-PAY, TEAM-CORE, TEAM-ID, TEAM-SHIP or TEAM-PM.";

fn tickets() -> Vec<(String, &'static str)> {
    let groups: [(&str, &[&str]); 5] = [
        ("TEAM-PAY", &["I was charged twice for my {} order", "Please refund the {} I returned", "My card was declined when paying for {}", "The invoice for {} shows the wrong tax", "Can I switch the {} plan to yearly billing"]),
        ("TEAM-CORE", &["The {} page is very slow to load", "I get an error 500 when I open {}", "The {} button does nothing when I click it", "Exporting {} to CSV crashes the app", "Search returns nothing for {}"]),
        ("TEAM-ID", &["I can't log in after resetting my password for {}", "My two-factor code for {} never arrives", "Please change the email on my {} account", "I got locked out of {} after three tries", "How do I add a teammate to {}"]),
        ("TEAM-SHIP", &["My {} package never arrived", "The tracking number for {} does not work", "The {} box came damaged", "I need to change the delivery address for {}", "I was billed for a {} order that got lost in the mail"]),
        ("TEAM-PM", &["It would be great if {} had a dark mode", "Please add a calendar view to {}", "Could {} support exporting to PDF", "I wish {} had keyboard shortcuts", "Will {} ever work offline"]),
    ];
    let things = ["Pro", "Starter", "Team", "desk lamp", "notebook", "dashboard", "reports", "mobile app", "chair", "headphones"];
    let mut out = Vec::new();
    for (team, lines) in groups {
        for (i, line) in lines.iter().enumerate() {
            for (k, thing) in things.iter().enumerate() {
                if (i + k) % 2 == 0 {
                    out.push((line.replace("{}", thing), team));
                }
            }
        }
    }
    out
}

fn score(answers: &[train::Answer]) -> (usize, usize) {
    let right = answers.iter().filter(|a| a.answer.trim().trim_end_matches('.') == a.expected.trim()).count();
    (right, answers.len())
}

fn main() -> anyhow::Result<()> {
    let data = slf::store::data_dir();
    if !train::installed(&data) {
        println!("Installing the training engine");
        train::install(&data, &|s| println!("  {s}"))?;
    }
    let base = train::base("mlx-community/Qwen3.5-4B-4bit").ok_or_else(|| anyhow::anyhow!("Base model missing"))?;
    println!("Base model: {} ({})", base.label(), base.id);
    let root = train::training_root(&data);
    let examples: Vec<Example> = tickets().iter().enumerate().map(|(i, (q, a))| Example::new(&format!("t{i}"), Some(SYSTEM), q, a)).collect();
    println!("Examples: {}", examples.len());
    let launch = Launch::installed(&data)?.with_downloads();
    let mut worker = Worker::start(&launch)?;
    let mut last = -1i32;
    worker.fetch(base, &mut |p| {
        let pct = (p * 100.0) as i32;
        if pct / 10 != last / 10 {
            println!("  download {pct}%");
            last = pct;
        }
    })?;
    let snap = worker.prepare(&train::snapshots_dir(&root, "ticket-routing"), &examples, train::SPLIT_SEED)?;
    println!("Split: {} train, {} check, {} test", snap.train, snap.valid, snap.test);
    let settings = Settings { steps: 200, ..Settings::default() };
    let mut run = train::new_run(&root, "ticket-routing", base, &snap.hash, settings, train::now());
    let base_answers = worker.evaluate(&run, &snap.dir, false, 12, &mut |_, _| {})?;
    let (r0, n0) = score(&base_answers);
    println!("Base model before training: {r0} of {n0} test tickets routed right");
    let started = std::time::Instant::now();
    worker.train(&mut run, &snap.dir, &mut |p| {
        if p.step % 25 == 0 || p.step == p.steps {
            println!("  step {}/{} loss {:?} check loss {:?}", p.step, p.steps, p.loss, p.valid_loss);
        }
    })?;
    println!("Trained in {:.0}s, adapter at {}", started.elapsed().as_secs_f32(), run.adapter.display());
    train::record(&root, &run)?;
    let tuned = worker.evaluate(&run, &snap.dir, true, 12, &mut |_, _| {})?;
    let (r1, n1) = score(&tuned);
    println!("Owned model after training: {r1} of {n1} test tickets routed right");
    for a in tuned.iter().zip(base_answers.iter()).take(6) {
        let q = a.0.messages.iter().rev().find(|m| m.role == "user").map(|m| m.content.clone()).unwrap_or_default();
        println!("  \"{q}\" expected {} | base said {:?} | owned said {:?}", a.0.expected, a.1.answer.trim(), a.0.answer.trim());
    }
    worker.stop()?;
    Ok(())
}
