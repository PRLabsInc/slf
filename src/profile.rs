use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use anyhow::Result;
use serde::{Deserialize, Serialize};

use crate::chat::Turn;
use crate::search::Index;
use crate::writing::clip;

pub struct Section {
    pub id: &'static str,
    pub title: &'static str,
    pub look_for: &'static str,
    pub queries: &'static [&'static str],
}

pub struct Category {
    pub id: &'static str,
    pub title: &'static str,
    pub sections: &'static [Section],
}

pub const CATEGORIES: [Category; 11] = [
    Category { id: "family", title: "Family and people", sections: &[
        Section { id: "people", title: "People in your family", look_for: "who is in my family: each person's name, how they are related to me, and their date of birth", queries: &["wife husband spouse mother father parents relationship", "family members name date of birth relation insured"] },
        Section { id: "children", title: "Children", look_for: "my children: names, dates and places of birth, schools", queries: &["son daughter child birth certificate born", "children kids school admission"] },
        Section { id: "events", title: "Family events", look_for: "weddings, anniversaries, birthdays and other family events with their dates and places", queries: &["wedding marriage anniversary ceremony", "birthday celebration invitation family function"] },
        Section { id: "nominees", title: "Nominees and emergency contacts", look_for: "who I named as nominee, beneficiary, dependent or emergency contact, and on which document", queries: &["nominee beneficiary dependent", "emergency contact next of kin"] },
    ] },
    Category { id: "money", title: "Money", sections: &[
        Section { id: "income", title: "Income and salary", look_for: "what I earn: salary, its parts, other income, by year, and who pays it", queries: &["salary income gross basic allowance", "payslip pay rate per year compensation"] },
        Section { id: "taxes", title: "Taxes", look_for: "my taxes: returns filed, assessment years, taxable income, tax paid and refunds", queries: &["income tax return assessment year tax payable", "advance tax refund TDS form 16"] },
        Section { id: "accounts", title: "Bank accounts and balances", look_for: "my bank accounts: bank, type of account, balances with dates. Say whether the account is mine or a company's. Never write full account numbers", queries: &["bank statement closing balance account", "current account savings account opening balance"] },
        Section { id: "debts", title: "Loans and credit cards", look_for: "my loans and credit cards: lender, amount, interest rate, tenure, outstanding balance", queries: &["loan EMI interest rate tenure outstanding", "credit card statement total due minimum due"] },
        Section { id: "assets", title: "Investments and assets", look_for: "what I own: shares, funds, deposits, property and other assets with amounts", queries: &["investment shares mutual fund portfolio", "fixed deposit assets property value"] },
    ] },
    Category { id: "health", title: "Health", sections: &[
        Section { id: "visits", title: "Doctors and visits", look_for: "doctor and hospital visits: who, where, when and for what", queries: &["doctor consultation hospital clinic appointment", "discharge summary admitted diagnosis"] },
        Section { id: "tests", title: "Tests and results", look_for: "medical tests and their results with dates", queries: &["blood test lab report results", "scan ultrasound x-ray pathology report"] },
        Section { id: "medicine", title: "Medication and vaccines", look_for: "medication, prescriptions and vaccinations with dates", queries: &["prescription medication dosage tablet", "vaccine vaccination dose certificate"] },
        Section { id: "cover", title: "Health cover", look_for: "my health insurance: insurer, who is covered, sum insured, premium and policy period", queries: &["health insurance policy sum insured members covered", "mediclaim premium policy period hospitalization"] },
    ] },
    Category { id: "work", title: "Work and companies", sections: &[
        Section { id: "jobs", title: "Jobs and roles", look_for: "every job I held: employer, title, start and end dates", queries: &["resume experience software engineer", "employment offer letter job title start date"] },
        Section { id: "owned", title: "Companies you own or direct", look_for: "companies I founded, own shares in or am a director of: name, my role, share, incorporation date", queries: &["director shareholder incorporation company", "founder shares board directors resolution"] },
        Section { id: "pay", title: "Pay and offers", look_for: "pay in my job offers and agreements: salary, bonus, equity, with the employer and date", queries: &["offer salary per year bonus equity", "stock options vesting compensation"] },
        Section { id: "skills", title: "Skills", look_for: "the skills, tools and languages my resume and profiles list", queries: &["skills technologies programming languages", "resume summary expertise years of experience"] },
    ] },
    Category { id: "legal", title: "Legal and identity", sections: &[
        Section { id: "travel_papers", title: "Passports and visas", look_for: "my passports, visas and immigration papers: country, type, issue and expiry dates. Never write full document numbers", queries: &["passport visa immigration", "visa application residence permit cover letter"] },
        Section { id: "registrations", title: "Tax and government registrations", look_for: "my tax and government registrations: what is registered, with whom, and when. Never write full ID numbers", queries: &["GST registration certificate", "PAN TAN tax identification W-8BEN"] },
        Section { id: "signed", title: "Agreements you signed", look_for: "agreements I signed that are not client work: the other party, what it covers, and the date", queries: &["agreement signed undersigned hereby", "declaration undertaking affidavit"] },
        Section { id: "certificates", title: "Certificates and licenses", look_for: "certificates and licenses in my name: what, who issued it, and when", queries: &["certificate issued license", "certificate of incorporation registration number"] },
    ] },
    Category { id: "insurance", title: "Insurance and vehicles", sections: &[
        Section { id: "life", title: "Life insurance", look_for: "my life insurance: insurer, plan, sum assured, premium, policy term and nominee", queries: &["life insurance sum assured premium", "policy term maturity nominee insurer"] },
        Section { id: "vehicle", title: "Cars and vehicle insurance", look_for: "my vehicles and their insurance: make, model, insurer, premium and policy period", queries: &["car insurance vehicle make model", "motor policy registration premium period"] },
        Section { id: "other", title: "Other policies", look_for: "any other insurance policies: what is covered, insurer, premium, period", queries: &["insurance policy liability cover premium", "policy schedule insured period renewal"] },
    ] },
    Category { id: "clients", title: "Clients and contracts", sections: &[
        Section { id: "who", title: "Clients and what you did", look_for: "each client I worked for: who, through which agency, what I agreed to do", queries: &["consulting agreement contractor services client", "statement of work deliverables developer"] },
        Section { id: "rates", title: "Rates and fees", look_for: "what I was paid on each contract: rate per hour, day or month, currency, payment terms", queries: &["rate per hour per day fee invoice", "payment terms within days compensation contractor"] },
        Section { id: "terms", title: "Dates and notice", look_for: "when each contract started and ended, and its notice period", queries: &["effective date commencement termination notice period", "term of agreement expires renewal"] },
        Section { id: "ndas", title: "NDAs", look_for: "non-disclosure agreements: the other party, date and how long it lasts", queries: &["non-disclosure agreement confidential information", "mutual NDA parties effective date"] },
    ] },
    Category { id: "home", title: "Home", sections: &[
        Section { id: "where", title: "Where you live", look_for: "addresses I live or lived at, with dates", queries: &["address flat tower residence", "residential address permanent address"] },
        Section { id: "rent", title: "Rent and ownership", look_for: "my rent or home purchase: landlord or seller, amount, dates", queries: &["rent agreement landlord tenant lease", "property purchase sale deed possession"] },
        Section { id: "bills", title: "Bills and upkeep", look_for: "home bills: maintenance, electricity, internet, society charges, with amounts and dates", queries: &["maintenance receipt residents welfare association", "electricity bill internet broadband utility"] },
    ] },
    Category { id: "travel", title: "Travel", sections: &[
        Section { id: "trips", title: "Trips", look_for: "trips I took or planned: where, when and with whom", queries: &["trip travel itinerary destination", "travel dates visit journey"] },
        Section { id: "flights", title: "Flights", look_for: "my flights: airline, route, date, booking", queries: &["flight booking boarding pass airline", "ticket departure arrival passenger"] },
        Section { id: "stays", title: "Hotels and stays", look_for: "hotels and stays: place, dates, cost", queries: &["hotel reservation check-in check-out", "booking confirmation nights stay"] },
    ] },
    Category { id: "education", title: "Education", sections: &[
        Section { id: "degrees", title: "Degrees and schools", look_for: "my degrees and schools: institution, degree, years", queries: &["university degree bachelor master education", "college school graduation year"] },
        Section { id: "courses", title: "Courses and certificates", look_for: "courses I took and certificates I earned: what, from whom, when", queries: &["course certificate completion training", "certification exam credential"] },
        Section { id: "grades", title: "Grades", look_for: "my grades, marks and results", queries: &["marks grade transcript result", "semester CGPA percentage marksheet"] },
    ] },
    Category { id: "projects", title: "Projects and plans", sections: &[
        Section { id: "building", title: "What you are building", look_for: "products and projects I am building: name, what it does, who is involved", queries: &["product vision what we are building", "project overview goals users"] },
        Section { id: "plans", title: "Plans and deadlines", look_for: "my plans, milestones and deadlines with dates", queries: &["roadmap milestones deadline launch", "plan next steps timeline"] },
        Section { id: "pitches", title: "Pitches and investors", look_for: "pitches, fundraising and investors: amount, terms, who", queries: &["pitch deck investors raise seed", "term sheet valuation funding round"] },
    ] },
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Origin {
    pub title: String,
    pub file: Option<String>,
    pub page: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub text: String,
    pub from: Vec<Origin>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub id: String,
    pub title: String,
    pub facts: Vec<Fact>,
    pub passages: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Study {
    pub id: String,
    #[serde(default)]
    pub parts: Vec<Part>,
    #[serde(default)]
    pub done: bool,
    pub at: u64,
}

impl Study {
    pub fn facts(&self) -> usize {
        self.parts.iter().map(|p| p.facts.len()).sum()
    }
}

const PER_QUERY: usize = 30;
const PER_FILE: usize = 2;
const PASSAGES: usize = 12;
const FACTS: usize = 12;
const BATCH: usize = 4;
const CODE: [&str; 30] = ["rs", "go", "py", "js", "ts", "tsx", "jsx", "json", "yaml", "yml", "toml", "sh", "c", "h", "cpp", "java", "kt", "swift", "rb", "php", "css", "scss", "html", "htm", "sql", "lock", "xml", "ipynb", "sol", "log"];

fn personal(file: Option<&str>) -> bool {
    let Some(file) = file else { return true };
    let path = Path::new(file);
    let ext = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if CODE.contains(&ext.as_str()) {
        return false;
    }
    let mut dir = path.parent();
    while let Some(d) = dir {
        if d.join(".git").exists() {
            return false;
        }
        dir = d.parent();
    }
    true
}

pub fn owned(index: &Index, me: Option<&str>) -> BTreeSet<String> {
    let Some(last) = me.and_then(|n| n.split_whitespace().last()).map(str::to_lowercase).filter(|l| l.chars().count() >= 4) else {
        return BTreeSet::new();
    };
    let home = std::env::var("HOME").unwrap_or_default();
    let mut out = BTreeSet::new();
    for c in &index.chunks {
        if let Some(f) = &c.file {
            if !out.contains(f) && (f.strip_prefix(&home).unwrap_or(f).to_lowercase().contains(&last) || c.text.to_lowercase().contains(&last)) {
                out.insert(f.clone());
            }
        }
    }
    out
}

pub fn gather(index: &Index, queries: &[&str], owned: &BTreeSet<String>) -> Vec<usize> {
    let mut score: BTreeMap<usize, f32> = BTreeMap::new();
    let mut ok: BTreeMap<String, bool> = BTreeMap::new();
    for q in queries {
        let mut rank = 0.0;
        let mut top: Option<f32> = None;
        for h in index.search(q, PER_QUERY * 6) {
            let c = &index.chunks[h.chunk];
            let key = c.file.clone().unwrap_or_default();
            if !*ok.entry(key).or_insert_with(|| personal(c.file.as_deref())) {
                continue;
            }
            let best = *top.get_or_insert(h.score);
            let mine = c.file.as_ref().is_none_or(|f| owned.is_empty() || owned.contains(f));
            if h.score < best * if mine { 0.45 } else { 0.8 } {
                continue;
            }
            rank += 1.0;
            *score.entry(h.chunk).or_insert(0.0) += if mine { 3.0 } else { 1.0 } / (10.0 + rank);
            if rank as usize >= PER_QUERY {
                break;
            }
        }
    }
    let mut ranked: Vec<(usize, f32)> = score.into_iter().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let is_mine = |chunk: usize| index.chunks[chunk].file.as_ref().is_none_or(|f| owned.contains(f));
    let only_mine = !owned.is_empty() && ranked.iter().filter(|(c, _)| is_mine(*c)).count() >= 3;
    let mut per: BTreeMap<String, usize> = BTreeMap::new();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = Vec::new();
    for (chunk, _) in ranked {
        if only_mine && !is_mine(chunk) {
            continue;
        }
        let c = &index.chunks[chunk];
        if !seen.insert(crate::writing::flat(clip(&c.text, 300).as_str())) {
            continue;
        }
        let key = c.file.clone().unwrap_or_else(|| format!("{:?}{}", c.kind, c.title));
        let n = per.entry(key).or_insert(0);
        if *n < PER_FILE {
            *n += 1;
            out.push(chunk);
        }
        if out.len() >= PASSAGES {
            break;
        }
    }
    out
}

fn cited(inside: &str, round: bool) -> Option<Vec<usize>> {
    let low = inside.to_lowercase();
    if round && !low.contains("passage") {
        return None;
    }
    let rest = low.replace("passages", "").replace("passage", "").replace("and", "");
    if !rest.chars().all(|c| c.is_ascii_digit() || c.is_whitespace() || matches!(c, ',' | '&' | '-' | ';')) {
        return None;
    }
    let found: Vec<usize> = rest.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
    (!found.is_empty()).then_some(found)
}

fn numbers(line: &str) -> (String, Vec<usize>) {
    let mut ids = Vec::new();
    let mut text = String::new();
    let mut rest = line;
    while let Some(open) = rest.find(['[', '(']) {
        let round = rest[open..].starts_with('(');
        text.push_str(&rest[..open]);
        let Some(close) = rest[open..].find(if round { ')' } else { ']' }) else {
            text.push_str(&rest[open..]);
            rest = "";
            break;
        };
        match cited(&rest[open + 1..open + close], round) {
            Some(found) => ids.extend(found),
            None => text.push_str(&rest[open..open + close + 1]),
        }
        rest = &rest[open + close + 1..];
    }
    text.push_str(rest);
    let text = text.split_whitespace().collect::<Vec<_>>().join(" ").replace(" .", ".").replace(" ,", ",");
    (text.trim().trim_start_matches(['-', '*', '•']).trim().trim_end_matches([',', ';']).trim().to_string(), ids)
}

const ABSENT: [&str; 9] = ["not stated", "not mentioned", "no other", "does not", "do not", "none of", "not provided", "not specified", "no information"];

pub fn grounded(fact: &str, source: &str) -> bool {
    let low = fact.to_lowercase();
    if ABSENT.iter().any(|a| low.contains(a)) {
        return false;
    }
    let plain = |t: &str| t.to_lowercase().replace(',', "");
    let source = plain(source);
    let body = fact.split_once(": ").map(|(_, b)| b).unwrap_or(fact);
    for (n, word) in body.split_whitespace().enumerate() {
        let w = word.trim_matches(|c: char| !c.is_alphanumeric());
        if w.is_empty() {
            continue;
        }
        let number = w.chars().any(|c| c.is_ascii_digit());
        let name = n > 0 && w.chars().count() >= 3 && w.chars().next().is_some_and(char::is_uppercase);
        if (number || name) && !source.contains(&plain(w)) {
            return false;
        }
    }
    true
}

fn lines(answer: &str) -> Vec<(String, Vec<usize>)> {
    answer.lines().map(str::trim).filter(|l| l.starts_with(['-', '*', '•'])).map(numbers).filter(|(t, ids)| t.chars().count() > 8 && !ids.is_empty()).collect()
}

pub fn owner_name() -> Option<String> {
    if let Some(name) = std::env::var("SLF_OWNER").ok().filter(|n| !n.trim().is_empty()) {
        return Some(name);
    }
    let run = |cmd: &str, args: &[&str]| std::process::Command::new(cmd).args(args).output().ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|n| !n.is_empty());
    let login = run("/usr/bin/id", &["-un"]).unwrap_or_default();
    let real = |n: &String| real_name(n, &login);
    run("/usr/bin/id", &["-F"]).filter(real).or_else(|| run("/usr/bin/git", &["config", "--global", "user.name"]).filter(real))
}

pub fn real_name(name: &str, login: &str) -> bool {
    let n = name.trim();
    !n.is_empty() && !n.eq_ignore_ascii_case(login) && !n.chars().any(|c| c.is_ascii_digit() || c == '@' || c == '_') && n.chars().next().is_some_and(|c| c.is_uppercase())
}

pub fn study(index: &Index, category: &Category, me: Option<&str>, owned: &BTreeSet<String>, now: u64, ask: &dyn Fn(Vec<Turn>, u32) -> Result<String>, say: &dyn Fn(String), each: &dyn Fn(&Study)) -> Result<Study> {
    let mut study = Study { id: category.id.into(), at: now, ..Default::default() };
    let who = me.map(|n| format!(" The files belong to {n}.")).unwrap_or_default();
    let skip = me.map(|n| format!(" Skip passages about people or businesses that have nothing to do with {n}.")).unwrap_or_default();
    for section in category.sections {
        say(format!("{}: {}", category.title, section.title));
        let picked = gather(index, section.queries, owned);
        let mut facts: Vec<Fact> = Vec::new();
        for (b, batch) in picked.chunks(BATCH).enumerate() {
            let mut block = String::new();
            for (i, chunk) in batch.iter().enumerate() {
                let c = &index.chunks[*chunk];
                let when = c.when.map(|w| format!(", {}", crate::apple::local_day(w))).unwrap_or_default();
                block.push_str(&format!("[{}] {}{}\n{}\n\n", b * BATCH + i + 1, if c.title.trim().is_empty() { "Untitled" } else { c.title.trim() }, when, clip(c.text.trim(), 1100)));
            }
            let system = format!("You pull facts out of passages taken from one person's own files, mail and messages.{who} For the topic you are given, list what the passages literally state. Copy names, amounts, dates and places exactly as they are written. Name people exactly as the passage names them. Never work out who is related to whom beyond what is written, never guess, never add outside knowledge, and never say what a passage leaves out. Start each fact with the title of the passage it comes from and a colon. Write one short sentence per line, starting with \"- \" and ending with the passage number in square brackets, like [3]. A blank field in a form is not a fact.{skip} Skip templates, ads, code lists and horoscopes. If no passage states anything on the topic, write NONE.");
            let user = format!("{block}Topic: {}.\nList what the passages above state about: {}.\nFormat: - Title of passage: the fact, exactly as written. [{}]", section.title, section.look_for.replace("my ", "the person's ").replace(" I ", " the person "), b * BATCH + 1);
            let answer = ask(vec![Turn::new("system", &system), Turn::new("user", &user)], 600)?;
            for (text, ids) in lines(&answer) {
                let real: Vec<usize> = ids.into_iter().filter(|n| *n >= 1 && *n <= picked.len()).collect();
                let mut source = String::new();
                let mut from: Vec<Origin> = Vec::new();
                for n in &real {
                    let c = &index.chunks[picked[n - 1]];
                    source.push_str(&c.title);
                    source.push(' ');
                    source.push_str(&c.text);
                    source.push(' ');
                    let origin = Origin { title: c.title.clone(), file: c.file.clone(), page: c.page };
                    if !from.contains(&origin) {
                        from.push(origin);
                    }
                }
                let text = text.replace("**", "");
                if !from.is_empty() && grounded(&text, &source) {
                    facts.push(Fact { text, from });
                }
            }
        }
        let facts = merged_facts(facts.into_iter().map(|f| Fact { text: bare(&f.text, &f.from), from: f.from }).collect());
        let mut facts = facts;
        facts.truncate(FACTS);
        study.parts.push(Part { id: section.id.into(), title: section.title.into(), facts, passages: picked.len() });
        each(&study);
    }
    study.done = true;
    Ok(study)
}

fn bare(text: &str, from: &[Origin]) -> String {
    let Some((head, body)) = text.split_once(": ") else {
        return text.to_string();
    };
    let h = head.trim().to_lowercase();
    let label = h.starts_with("passage") || h.starts_with("document") || from.iter().any(|o| {
        let t = o.title.trim().to_lowercase();
        !t.is_empty() && (t.starts_with(&h) || h.starts_with(&t))
    });
    if label && body.trim().chars().count() > 8 { body.trim().to_string() } else { text.to_string() }
}

fn merged_facts(facts: Vec<Fact>) -> Vec<Fact> {
    let mut out: Vec<Fact> = Vec::new();
    for f in facts {
        let key = crate::writing::flat(&f.text);
        match out.iter_mut().find(|o| crate::writing::flat(&o.text) == key) {
            Some(same) => {
                for o in f.from {
                    if !same.from.contains(&o) {
                        same.from.push(o);
                    }
                }
            }
            None => out.push(f),
        }
    }
    out
}

fn year_of(unix: u64) -> i32 {
    let t = unix as libc::time_t;
    let mut out: libc::tm = unsafe { std::mem::zeroed() };
    unsafe { libc::localtime_r(&t, &mut out) };
    out.tm_year + 1900
}

pub fn by_year(index: &Index, category: &Category) -> Vec<(i32, usize)> {
    let mut seen: BTreeMap<String, Option<i32>> = BTreeMap::new();
    for q in category.sections.iter().flat_map(|s| s.queries.iter()) {
        for h in index.search(q, 500) {
            let c = &index.chunks[h.chunk];
            let Some(file) = c.file.as_deref() else { continue };
            if seen.contains_key(file) {
                continue;
            }
            let year = personal(Some(file)).then(|| c.when.or_else(|| std::fs::metadata(file).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_secs())).map(year_of)).flatten();
            seen.insert(file.to_string(), year.filter(|y| *y >= 2000));
        }
    }
    let mut count: BTreeMap<i32, usize> = BTreeMap::new();
    for y in seen.values().flatten() {
        *count.entry(*y).or_insert(0) += 1;
    }
    match (count.keys().next().copied(), count.keys().last().copied()) {
        (Some(first), Some(last)) => (first..=last).map(|y| (y, count.get(&y).copied().unwrap_or(0))).collect(),
        _ => Vec::new(),
    }
}

pub type Years = BTreeMap<String, Vec<(i32, usize)>>;

pub fn all_years(index: &Index) -> Years {
    CATEGORIES.iter().map(|c| (c.id.to_string(), by_year(index, c))).collect()
}

pub fn save_years(data: &Path, years: &Years) -> Result<()> {
    std::fs::create_dir_all(dir(data))?;
    std::fs::write(dir(data).join("years.json"), serde_json::to_vec(years)?)?;
    Ok(())
}

pub fn load_years(data: &Path) -> Years {
    std::fs::read(dir(data).join("years.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn dir(data: &Path) -> PathBuf {
    data.join("profile")
}

pub fn save(data: &Path, study: &Study) -> Result<()> {
    std::fs::create_dir_all(dir(data))?;
    let path = dir(data).join(format!("{}.json", study.id));
    let staging = path.with_extension("new");
    std::fs::write(&staging, serde_json::to_vec_pretty(study)?)?;
    std::fs::rename(staging, path)?;
    Ok(())
}

pub fn load(data: &Path) -> Vec<Study> {
    CATEGORIES.iter().filter_map(|c| std::fs::read(dir(data).join(format!("{}.json", c.id))).ok().and_then(|b| serde_json::from_slice::<Study>(&b).ok())).filter(|s| !s.parts.is_empty()).collect()
}
