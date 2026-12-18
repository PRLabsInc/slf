use std::collections::BTreeMap;

use crate::catalog::{AREAS, Catalog};
use crate::reader::Cards;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Currency {
    Inr,
    Usd,
    Eur,
    Gbp,
}

impl Currency {
    pub fn code(self) -> &'static str {
        match self {
            Currency::Inr => "INR",
            Currency::Usd => "USD",
            Currency::Eur => "EUR",
            Currency::Gbp => "GBP",
        }
    }

    pub fn symbol(self) -> &'static str {
        match self {
            Currency::Inr => "₹",
            Currency::Usd => "$",
            Currency::Eur => "€",
            Currency::Gbp => "£",
        }
    }

    pub fn format(self, amount: f64) -> String {
        let rounded = amount.round() as i64;
        let sym = self.symbol();
        if self == Currency::Inr {
            format!("{sym}{}", indian_commas(rounded))
        } else {
            format!("{sym}{}", western_commas(rounded))
        }
    }

    pub fn compact(self, amount: f64) -> String {
        let sym = self.symbol();
        if self == Currency::Inr {
            if amount >= 10_000_000.0 {
                format!("{sym}{:.1}Cr", amount / 10_000_000.0)
            } else if amount >= 100_000.0 {
                format!("{sym}{:.1}L", amount / 100_000.0)
            } else if amount >= 1_000.0 {
                format!("{sym}{:.1}K", amount / 1_000.0)
            } else {
                self.format(amount)
            }
        } else if amount >= 1_000_000.0 {
            format!("{sym}{:.1}M", amount / 1_000_000.0)
        } else if amount >= 10_000.0 {
            format!("{sym}{:.1}K", amount / 1_000.0)
        } else {
            self.format(amount)
        }
    }
}

fn western_commas(n: i64) -> String {
    let neg = n < 0;
    let s = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, ch) in s.chars().enumerate() {
        let left = s.len() - i;
        if i > 0 && left % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if neg { format!("-{out}") } else { out }
}

fn indian_commas(n: i64) -> String {
    let neg = n < 0;
    let s = n.unsigned_abs().to_string();
    if s.len() <= 3 {
        return if neg { format!("-{s}") } else { s };
    }
    let (head, tail) = s.split_at(s.len() - 3);
    let mut out = String::with_capacity(s.len() + s.len() / 2);
    for (i, ch) in head.chars().enumerate() {
        let left = head.len() - i;
        if i > 0 && left % 2 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    out.push(',');
    out.push_str(tail);
    if neg { format!("-{out}") } else { out }
}

#[derive(Clone, Debug)]
pub struct SpendItem {
    pub file: String,
    pub title: String,
    pub area: String,
    pub year: i32,
    pub month: Option<u32>,
    pub currency: Currency,
    pub amount: f64,
    pub line: String,
}

#[derive(Clone, Debug)]
pub struct CurrencySummary {
    pub currency: Currency,
    pub total: f64,
    pub doc_count: usize,
    pub deduped: usize,
    pub by_year: Vec<(i32, f64)>,
    pub by_month: Vec<(i32, u32, f64)>,
    pub by_category: Vec<(String, f64, usize)>,
    pub top_items: Vec<SpendItem>,
}

const SKIP_DOC: [&str; 26] = [
    "loan",
    "promissory",
    "borrower",
    "lender",
    "balance sheet",
    "profit and loss",
    "profit & loss",
    "trial balance",
    "income tax return",
    "form 16",
    "form 26as",
    "salary slip",
    "payslip",
    "offer letter",
    "shareholder",
    "share subscription",
    "convertible note",
    "term sheet",
    "cap table",
    "incorporation",
    "fixed deposit",
    "security deposit",
    "mutual fund",
    "bank statement",
    "account statement",
    "valuation report",
];

const SKIP_LINE: [&str; 24] = [
    "sum insured",
    "coverage",
    "idv",
    "insured value",
    "credit limit",
    "authorized capital",
    "share capital",
    "paid-up capital",
    "valuation",
    "closing balance",
    "opening balance",
    "available balance",
    "salary",
    "ctc",
    "claim limit",
    "deductible",
    "loan amount",
    "principal amount",
    "director loan",
    "credit facility",
    "sanctioned amount",
    "security deposit",
    "fixed deposit",
    "net worth",
];

const TOTAL_WORDS: [&str; 8] = ["grand total", "net payable", "total amount", "total paid", "amount paid", "total due", "total:", "invoice total"];

const SPEND_WORDS: [&str; 22] = [
    "total",
    "paid",
    "amount",
    "premium",
    "invoice",
    "bill",
    "rent",
    "fee",
    "dues",
    "payable",
    "spent",
    "cost",
    "price",
    "charge",
    "tax",
    "subscription",
    "retainer",
    "emi",
    "installment",
    "tuition",
    "fare",
    "ticket",
];

fn area_label(id: &str) -> String {
    AREAS.iter().find(|(k, _)| *k == id).map(|(_, v)| (*v).to_string()).unwrap_or_else(|| "Other".into())
}

fn parse_number(raw: &str) -> Option<f64> {
    let raw = raw.trim_matches(|c: char| c == '.' || c == ',');
    if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit() || c == ',' || c == '.') {
        return None;
    }
    let last_comma = raw.rfind(',');
    let last_dot = raw.rfind('.');
    let normalized = match (last_comma, last_dot) {
        (Some(ci), _) if last_dot.is_none_or(|di| ci > di) && matches!(raw.len() - ci - 1, 1 | 2) => {
            let int_part: String = raw[..ci].chars().filter(|c| c.is_ascii_digit()).collect();
            let frac_part = &raw[ci + 1..];
            format!("{int_part}.{frac_part}")
        }
        (_, Some(di)) if last_comma.is_none_or(|ci| di > ci) && matches!(raw.len() - di - 1, 1 | 2) => {
            let int_part: String = raw[..di].chars().filter(|c| c.is_ascii_digit()).collect();
            let frac_part = &raw[di + 1..];
            format!("{int_part}.{frac_part}")
        }
        (None, Some(di)) if raw.len() - di - 1 == 3 => raw.chars().filter(|c| c.is_ascii_digit()).collect(),
        (Some(ci), None) if raw.len() - ci - 1 == 3 => raw.chars().filter(|c| c.is_ascii_digit()).collect(),
        (None, None) => raw.to_string(),
        _ => return None,
    };
    let val = normalized.parse::<f64>().ok()?;
    (val >= 1.0 && val <= 50_000_000.0).then_some(val)
}

fn parse_amounts_in(line: &str) -> Vec<(Currency, f64)> {
    let mut out = Vec::new();
    let chars: Vec<(usize, char)> = line.char_indices().collect();
    let mut i = 0;
    while i < chars.len() {
        let (byte_idx, ch) = chars[i];
        let rest = &line[byte_idx..];
        let (currency, advance_bytes) = if ch == '₹' {
            (Some(Currency::Inr), ch.len_utf8())
        } else if ch == '$' {
            (Some(Currency::Usd), 1)
        } else if ch == '€' {
            (Some(Currency::Eur), ch.len_utf8())
        } else if ch == '£' {
            (Some(Currency::Gbp), ch.len_utf8())
        } else {
            let prev_ok = i == 0 || !chars[i - 1].1.is_ascii_alphanumeric();
            if prev_ok {
                let up: String = rest.chars().take(4).collect::<String>().to_ascii_uppercase();
                if up.starts_with("INR") && !rest[3..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                    (Some(Currency::Inr), 3)
                } else if up.starts_with("RS.") {
                    (Some(Currency::Inr), 3)
                } else if up.starts_with("RS ") {
                    (Some(Currency::Inr), 2)
                } else if up.starts_with("USD") && !rest[3..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                    (Some(Currency::Usd), 3)
                } else if up.starts_with("EUR") && !rest[3..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                    (Some(Currency::Eur), 3)
                } else if up.starts_with("GBP") && !rest[3..].starts_with(|c: char| c.is_ascii_alphabetic()) {
                    (Some(Currency::Gbp), 3)
                } else {
                    (None, 0)
                }
            } else {
                (None, 0)
            }
        };

        if let Some(cur) = currency {
            let after = rest[advance_bytes..].trim_start_matches([' ', ':', '\u{00a0}']);
            let raw_num: String = after.chars().take_while(|c| c.is_ascii_digit() || *c == ',' || *c == '.').collect();
            if let Some(val) = parse_number(&raw_num) {
                out.push((cur, val));
            }
        }
        i += 1;
    }
    out
}

fn normalize_title(s: &str) -> String {
    let mut t = s.to_lowercase();
    for suffix in [" (1)", " (2)", " (3)", " copy", "_copy", "-copy", "_signed", "-signed", " signed", "_final", "-final", " final"] {
        if let Some(stripped) = t.strip_suffix(suffix) {
            t = stripped.to_string();
        }
    }
    t.chars().filter(|c| c.is_alphanumeric()).collect()
}

fn normalize_what(s: &str) -> String {
    s.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace())
        .collect::<String>()
        .split_whitespace()
        .take(6)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn build(catalog: &Catalog, cards: &Cards) -> Vec<CurrencySummary> {
    struct Candidate {
        item: SpendItem,
        print: String,
        norm_title: String,
        norm_what: String,
        has_month: bool,
        named_date: bool,
    }

    let mut raw: Vec<Candidate> = Vec::new();
    for doc in &catalog.docs {
        if doc.private || doc.year < 1995 || doc.year > 2100 {
            continue;
        }
        let Some(card) = cards.get(&doc.file) else {
            continue;
        };
        let doc_low = format!("{} {}", doc.title.to_lowercase(), card.what.to_lowercase());
        if SKIP_DOC.iter().any(|w| doc_low.contains(w)) {
            continue;
        }
        let spend_area = matches!(doc.area.as_str(), "money" | "insurance" | "home" | "health");
        let mut best: Option<(u8, f64, Currency, String)> = None;
        for line in &card.lines {
            let low = line.to_lowercase();
            if SKIP_LINE.iter().any(|w| low.contains(w)) {
                continue;
            }
            let is_total = TOTAL_WORDS.iter().any(|w| low.contains(w));
            let is_spend = is_total || SPEND_WORDS.iter().any(|w| low.contains(w));
            if !is_spend && !spend_area {
                continue;
            }
            let tier = if is_total { 2 } else if is_spend { 1 } else { 0 };
            for (cur, val) in parse_amounts_in(line) {
                let better = match &best {
                    None => true,
                    Some((bt, bv, _, _)) => tier > *bt || (tier == *bt && val > *bv),
                };
                if better {
                    best = Some((tier, val, cur, line.clone()));
                }
            }
        }
        if let Some((_, amount, currency, line)) = best {
            raw.push(Candidate {
                item: SpendItem {
                    file: doc.file.clone(),
                    title: doc.title.clone(),
                    area: area_label(&doc.area),
                    year: doc.year,
                    month: doc.month,
                    currency,
                    amount,
                    line,
                },
                print: card.print.clone(),
                norm_title: normalize_title(&doc.title),
                norm_what: normalize_what(&card.what),
                has_month: doc.month.is_some(),
                named_date: doc.dated != crate::catalog::Dated::Added,
            });
        }
    }

    raw.sort_by_key(|c| (std::cmp::Reverse(c.named_date), std::cmp::Reverse(c.has_month), c.item.file.len()));

    let mut seen_prints: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut seen_title_amt: std::collections::HashSet<(Currency, i64, String)> = std::collections::HashSet::new();
    let mut seen_month_amt: std::collections::HashSet<(Currency, i64, i32, u32)> = std::collections::HashSet::new();
    let mut seen_year_what_amt: std::collections::HashSet<(Currency, i64, i32, String)> = std::collections::HashSet::new();
    let mut seen_year_nonround_amt: std::collections::HashSet<(Currency, i64, i32)> = std::collections::HashSet::new();

    let mut grouped: BTreeMap<Currency, (Vec<SpendItem>, usize)> = BTreeMap::new();
    for c in raw {
        let cur = c.item.currency;
        let amt_key = c.item.amount.round() as i64;
        let entry = grouped.entry(cur).or_insert_with(|| (Vec::new(), 0));

        if !c.print.is_empty() && !seen_prints.insert(c.print.clone()) {
            entry.1 += 1;
            continue;
        }
        if !c.norm_title.is_empty() && !seen_title_amt.insert((cur, amt_key, c.norm_title.clone())) {
            entry.1 += 1;
            continue;
        }
        if let Some(m) = c.item.month {
            if !seen_month_amt.insert((cur, amt_key, c.item.year, m)) {
                entry.1 += 1;
                continue;
            }
        } else {
            if !c.norm_what.is_empty() && !seen_year_what_amt.insert((cur, amt_key, c.item.year, c.norm_what.clone())) {
                entry.1 += 1;
                continue;
            }
            let is_small_round = amt_key <= 1000 && (amt_key % 5 == 0);
            if !is_small_round && !seen_year_nonround_amt.insert((cur, amt_key, c.item.year)) {
                entry.1 += 1;
                continue;
            }
        }

        entry.0.push(c.item);
    }

    let mut summaries: Vec<CurrencySummary> = grouped
        .into_iter()
        .map(|(currency, (mut list, deduped))| {
            let total: f64 = list.iter().map(|i| i.amount).sum();
            let doc_count = list.len();

            let mut year_map: BTreeMap<i32, f64> = BTreeMap::new();
            let mut month_map: BTreeMap<(i32, u32), f64> = BTreeMap::new();
            let mut cat_map: BTreeMap<String, (f64, usize)> = BTreeMap::new();

            for i in &list {
                *year_map.entry(i.year).or_insert(0.0) += i.amount;
                if let Some(m) = i.month
                    && (1..=12).contains(&m)
                {
                    *month_map.entry((i.year, m)).or_insert(0.0) += i.amount;
                }
                let e = cat_map.entry(i.area.clone()).or_insert((0.0, 0));
                e.0 += i.amount;
                e.1 += 1;
            }

            let by_year: Vec<(i32, f64)> = if let (Some(&first), Some(&last)) = (year_map.keys().next(), year_map.keys().next_back())
                && last - first <= 12
            {
                (first..=last).map(|y| (y, year_map.get(&y).copied().unwrap_or(0.0))).collect()
            } else {
                year_map.into_iter().collect()
            };

            let mut by_month: Vec<(i32, u32, f64)> = month_map.into_iter().map(|((y, m), v)| (y, m, v)).collect();
            if by_month.len() > 24 {
                by_month = by_month.split_off(by_month.len() - 24);
            }

            let mut by_category: Vec<(String, f64, usize)> = cat_map.into_iter().map(|(k, (v, n))| (k, v, n)).collect();
            by_category.sort_by(|a, b| b.1.total_cmp(&a.1));

            list.sort_by(|a, b| b.amount.total_cmp(&a.amount));
            list.truncate(12);

            CurrencySummary { currency, total, doc_count, deduped, by_year, by_month, by_category, top_items: list }
        })
        .collect();

    summaries.sort_by(|a, b| b.doc_count.cmp(&a.doc_count));
    summaries
}

pub fn for_question(summaries: &[CurrencySummary], q: &str) -> Option<String> {
    if summaries.is_empty() {
        return None;
    }
    let low = q.to_lowercase();
    const ASK_WORDS: [&str; 12] = ["spend", "spent", "spending", "expenditure", "expense", "expenses", "cost", "costs", "paid", "how much", "total", "budget"];
    if !ASK_WORDS.iter().any(|w| low.contains(w)) {
        return None;
    }
    let mut lines = vec!["Structured spend summary from your dated documents (grouped by currency):".to_string()];
    for s in summaries.iter().take(3) {
        let years: Vec<String> = s.by_year.iter().filter(|(_, v)| *v > 0.0).map(|(y, v)| format!("{y}: {}", s.currency.format(*v))).collect();
        let cats: Vec<String> = s.by_category.iter().take(5).map(|(c, v, n)| format!("{c}: {} ({n} docs)", s.currency.format(*v))).collect();
        lines.push(format!("- {} total across {} docs: {}", s.currency.code(), s.doc_count, s.currency.format(s.total)));
        if !years.is_empty() {
            lines.push(format!("  By year: {}", years.join(", ")));
        }
        if !cats.is_empty() {
            lines.push(format!("  By category: {}", cats.join(", ")));
        }
    }
    Some(lines.join("\n"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::{Dated, Doc};
    use crate::reader::Card;

    fn doc(file: &str, area: &str, year: i32, month: Option<u32>) -> Doc {
        Doc {
            file: file.into(),
            title: file.into(),
            top: String::new(),
            trail: Vec::new(),
            area: area.into(),
            year,
            month,
            day: None,
            period: None,
            party: None,
            what: None,
            dated: Dated::Name,
            private: false,
            series: None,
            pieces: 1,
        }
    }

    #[test]
    fn parses_currencies_skips_coverage_and_formats_cleanly() {
        let mut cat = Catalog::default();
        cat.docs.push(doc("ins.pdf", "insurance", 2026, Some(1)));
        cat.docs.push(doc("inv.pdf", "money", 2026, Some(2)));
        cat.docs.push(doc("us.pdf", "money", 2026, Some(3)));

        let mut cards = Cards::new();
        cards.insert(
            "ins.pdf".into(),
            Card { what: "Health policy".into(), lines: vec!["Sum insured: ₹10,00,000".into(), "Annual premium: ₹24,500".into()], print: "1".into(), at: 1 },
        );
        cards.insert(
            "inv.pdf".into(),
            Card { what: "Invoice".into(), lines: vec!["Grand total: Rs. 1,25,000".into()], print: "2".into(), at: 2 },
        );
        cards.insert(
            "us.pdf".into(),
            Card { what: "Cloud bill".into(), lines: vec!["Total paid: $1,200.50".into()], print: "3".into(), at: 3 },
        );

        let report = build(&cat, &cards);
        assert_eq!(report.len(), 2);
        assert_eq!(report[0].currency, Currency::Inr);
        assert_eq!(report[0].doc_count, 2);
        assert!((report[0].total - 149_500.0).abs() < 1.0);
        assert_eq!(Currency::Inr.format(149_500.0), "₹1,49,500");
        assert_eq!(Currency::Usd.format(1200.50), "$1,201");
    }

    #[test]
    fn dedupes_copies_and_same_month_receipts_but_keeps_recurring_months() {
        let mut cat = Catalog::default();
        cat.docs.push(doc("Invoice-2026-01.pdf", "money", 2026, Some(1)));
        cat.docs.push(doc("Invoice-2026-01 (1).pdf", "money", 2026, Some(1)));
        cat.docs.push(doc("Receipt-2026-01.pdf", "money", 2026, Some(1)));
        cat.docs.push(doc("Invoice-2026-02.pdf", "money", 2026, Some(2)));

        let mut cards = Cards::new();
        for (i, f) in ["Invoice-2026-01.pdf", "Invoice-2026-01 (1).pdf", "Receipt-2026-01.pdf", "Invoice-2026-02.pdf"].iter().enumerate() {
            cards.insert((*f).into(), Card { what: "Acme invoice".into(), lines: vec!["Total paid: $500".into()], print: format!("p{i}"), at: i as u64 });
        }

        let report = build(&cat, &cards);
        assert_eq!(report.len(), 1);
        assert_eq!(report[0].doc_count, 2);
        assert_eq!(report[0].deduped, 2);
        assert!((report[0].total - 1000.0).abs() < 1.0);
    }

    #[test]
    fn parses_european_and_ocr_decimal_commas_and_skips_loans() {
        assert_eq!(parse_number("6.500,00"), Some(6500.0));
        assert_eq!(parse_number("700,00"), Some(700.0));
        assert_eq!(parse_number("24,00"), Some(24.0));
        assert_eq!(parse_number("14,25"), Some(14.25));
        assert_eq!(parse_number("1,25,000.00"), Some(125_000.0));
        assert_eq!(parse_number("6.500"), Some(6500.0));

        let mut cat = Catalog::default();
        cat.docs.push(doc("Director-Loan-Agreement-2026.pdf", "contracts", 2026, Some(3)));
        cat.docs.push(doc("Euro-Invoice-2026-03.pdf", "money", 2026, Some(3)));

        let mut cards = Cards::new();
        cards.insert("Director-Loan-Agreement-2026.pdf".into(), Card { what: "Director loan agreement".into(), lines: vec!["Total amount: €50.000,00".into()], print: "l1".into(), at: 1 });
        cards.insert("Euro-Invoice-2026-03.pdf".into(), Card { what: "Design invoice".into(), lines: vec!["Total paid: €700,00".into()], print: "e1".into(), at: 2 });

        let report = build(&cat, &cards);
        assert_eq!(report.len(), 1);
        assert_eq!(report[0].currency, Currency::Eur);
        assert_eq!(report[0].doc_count, 1);
        assert!((report[0].total - 700.0).abs() < 0.01);
    }
}
