use std::path::Path;

use crate::apple;
use crate::writing::{Piece, note};

pub const TEXT: [&str; 4] = ["md", "markdown", "txt", "csv"];
pub const PDF: [&str; 1] = ["pdf"];
pub const DOCUMENTS: [&str; 5] = ["docx", "doc", "rtf", "odt", "rtfd"];
pub const WEB: [&str; 2] = ["html", "htm"];
pub const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "heic", "tiff", "tif"];
pub const SLIDES: [&str; 1] = ["pptx"];
pub const SHEETS: [&str; 4] = ["xlsx", "xlsm", "xls", "ods"];
pub const BOOKS: [&str; 1] = ["epub"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Type {
    Text,
    Pdf,
    Document,
    Web,
    Image,
    Slides,
    Sheet,
    Book,
}

pub fn type_of(path: &Path) -> Option<Type> {
    let ext = path.extension()?.to_string_lossy().to_lowercase();
    let e = ext.as_str();
    if TEXT.contains(&e) {
        Some(Type::Text)
    } else if PDF.contains(&e) {
        Some(Type::Pdf)
    } else if DOCUMENTS.contains(&e) {
        Some(Type::Document)
    } else if WEB.contains(&e) {
        Some(Type::Web)
    } else if IMAGES.contains(&e) {
        Some(Type::Image)
    } else if SLIDES.contains(&e) {
        Some(Type::Slides)
    } else if SHEETS.contains(&e) {
        Some(Type::Sheet)
    } else if BOOKS.contains(&e) {
        Some(Type::Book)
    } else {
        None
    }
}

pub fn max_bytes(kind: Type) -> u64 {
    const MB: u64 = 1024 * 1024;
    match kind {
        Type::Text => 10 * MB,
        Type::Web => 20 * MB,
        Type::Pdf => 1024 * MB,
        Type::Document => 200 * MB,
        Type::Image => 100 * MB,
        Type::Slides => 500 * MB,
        Type::Sheet => 100 * MB,
        Type::Book => 200 * MB,
    }
}

pub fn kind_name(kind: Type) -> &'static str {
    match kind {
        Type::Text => "text files",
        Type::Web => "web pages",
        Type::Pdf => "PDFs",
        Type::Document => "documents",
        Type::Image => "images",
        Type::Slides => "presentations",
        Type::Sheet => "spreadsheets",
        Type::Book => "ebooks",
    }
}

fn markdown(path: &Path, text: String) -> String {
    let md = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("md") || e.eq_ignore_ascii_case("markdown"));
    if md { crate::obsidian::clean(&text) } else { text }
}

pub fn read_text(path: &Path) -> Option<String> {
    match type_of(path)? {
        Type::Text => std::fs::read_to_string(path).ok().map(|t| markdown(path, t)),
        Type::Pdf => apple::pdf_pages(path).map(|p| p.join("\n\n")),
        Type::Document => apple::document_text(path),
        Type::Web => std::fs::read_to_string(path).ok().map(|h| mail_parser::decoders::html::html_to_text(&h)),
        Type::Image => crate::ocr::read_image(&crate::store::data_dir(), path, &crate::ocr::plan(&crate::store::data_dir())).map(|(t, _)| t),
        Type::Slides => crate::office::slides(path).map(|s| s.join("\n\n")),
        Type::Sheet => crate::office::sheets(path).map(|s| s.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n\n")),
        Type::Book => crate::office::chapters(path).map(|c| c.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n\n")),
    }
}

pub fn page_text(path: &Path, page: u32) -> Option<String> {
    let i = page.checked_sub(1)? as usize;
    match type_of(path)? {
        Type::Pdf => {
            let text = apple::pdf_pages(path)?.get(i).cloned()?;
            if text.trim().is_empty() { crate::ocr::read_pdf_page(&crate::store::data_dir(), path, i, &crate::ocr::plan(&crate::store::data_dir())).map(|(t, _)| t) } else { Some(text) }
        }
        Type::Slides => crate::office::slides(path)?.get(i).cloned(),
        Type::Sheet => crate::office::sheets(path)?.get(i).map(|(_, t)| t.clone()),
        Type::Book => crate::office::chapters(path)?.get(i).map(|(_, t)| t.clone()),
        _ => None,
    }
}

fn paged(path: &Path, stem: &str, parts: Vec<(String, String)>) -> Vec<Piece> {
    parts
        .into_iter()
        .enumerate()
        .filter(|(_, (_, t))| !t.trim().is_empty())
        .map(|(i, (title, t))| Piece { text: t.trim().to_string(), title: if title.trim().is_empty() { stem.to_string() } else { title }, file: Some(path.to_string_lossy().to_string()), page: Some(i as u32 + 1), language: apple::language(&t), ..Default::default() })
        .collect()
}


fn titled(path: &Path, text: &str) -> Option<Piece> {
    let mut p = note(path, text)?;
    p.language = apple::language(&p.text);
    Some(p)
}

pub fn read_file(path: &Path, plan: &crate::ocr::Plan) -> Vec<Piece> {
    let Some(kind) = type_of(path) else { return Vec::new() };
    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    match kind {
        Type::Pdf => apple::pdf_pages(path)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .filter_map(|(i, t)| {
                let t = if t.trim().is_empty() { crate::ocr::read_pdf_page(&crate::store::data_dir(), path, i, plan).map(|(t, _)| t)? } else { t };
                Some((i, t))
            })
            .filter(|(_, t)| !t.trim().is_empty())
            .map(|(i, t)| Piece { text: t.trim().to_string(), title: stem.clone(), file: Some(path.to_string_lossy().to_string()), page: Some(i as u32 + 1), language: apple::language(&t), ..Default::default() })
            .collect(),
        Type::Image => crate::ocr::read_image(&crate::store::data_dir(), path, plan).and_then(|(t, _)| titled(path, &t)).into_iter().collect(),
        Type::Text => std::fs::read_to_string(path).ok().map(|t| markdown(path, t)).and_then(|t| titled(path, &t)).into_iter().collect(),
        Type::Slides => paged(path, &stem, crate::office::slides(path).unwrap_or_default().into_iter().map(|t| (String::new(), t)).collect()),
        Type::Sheet => paged(path, &stem, crate::office::sheets(path).unwrap_or_default().into_iter().map(|(n, t)| (format!("{stem}, {n}"), t)).collect()),
        Type::Book => paged(path, &stem, crate::office::chapters(path).unwrap_or_default()),
        _ => read_text(path).and_then(|t| titled(path, &t)).into_iter().collect(),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn tiny_pdf(pages: &[&str]) -> Vec<u8> {
        let mut objects: Vec<String> = Vec::new();
        let n = pages.len();
        let kids: Vec<String> = (0..n).map(|i| format!("{} 0 R", 4 + i * 2)).collect();
        objects.push("<< /Type /Catalog /Pages 2 0 R >>".into());
        objects.push(format!("<< /Type /Pages /Kids [{}] /Count {n} >>", kids.join(" ")));
        objects.push("<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into());
        for (i, text) in pages.iter().enumerate() {
            let content = 5 + i * 2;
            objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {content} 0 R >>"));
            let stream = format!("1 1 1 rg 0 0 612 792 re f 0 0 0 rg BT /F1 24 Tf 72 700 Td ({}) Tj ET", text.replace('(', "\\(").replace(')', "\\)"));
            objects.push(format!("<< /Length {} >>\nstream\n{stream}\nendstream", stream.len()));
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{o}\nendobj\n", i + 1).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes());
        for off in offsets {
            out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(format!("trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n", objects.len() + 1).as_bytes());
        out
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("slf-files-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn types_follow_the_extension() {
        assert_eq!(type_of(Path::new("a.MD")), Some(Type::Text));
        assert_eq!(type_of(Path::new("a.pdf")), Some(Type::Pdf));
        assert_eq!(type_of(Path::new("a.docx")), Some(Type::Document));
        assert_eq!(type_of(Path::new("a.HEIC")), Some(Type::Image));
        assert_eq!(type_of(Path::new("a.pptx")), Some(Type::Slides));
        assert_eq!(type_of(Path::new("a.XLSX")), Some(Type::Sheet));
        assert_eq!(type_of(Path::new("a.epub")), Some(Type::Book));
        assert_eq!(type_of(Path::new("a.key")), None);
        assert_eq!(type_of(Path::new("noext")), None);
    }

    #[test]
    fn pdf_pages_keep_their_page_numbers() {
        let dir = scratch("pdf");
        let path = dir.join("lease.pdf");
        std::fs::write(&path, tiny_pdf(&["The rent is due on the first.", "Pets are allowed with a deposit."])).unwrap();
        let pieces = read_file(&path, &Default::default());
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[1].page, Some(2));
        assert!(pieces[1].text.contains("Pets are allowed"), "{}", pieces[1].text);
        assert_eq!(pieces[0].title, "lease");
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn rtf_docx_and_html_are_read_with_the_system_readers() {
        let dir = scratch("docs");
        let rtf = dir.join("letter.rtf");
        std::fs::write(&rtf, r"{\rtf1\ansi{\fonttbl\f0 Helvetica;}\f0 The boat leaves at seven.}").unwrap();
        assert!(read_file(&rtf, &Default::default())[0].text.contains("The boat leaves at seven."));
        let txt = dir.join("plan.txt");
        std::fs::write(&txt, "Bring the blue tent and two lanterns.").unwrap();
        let docx = dir.join("plan.docx");
        let made = std::process::Command::new("/usr/bin/textutil").args(["-convert", "docx", "-output"]).arg(&docx).arg(&txt).status().unwrap();
        assert!(made.success());
        assert!(read_file(&docx, &Default::default())[0].text.contains("Bring the blue tent"));
        let html = dir.join("page.html");
        std::fs::write(&html, "<html><body><h1>Recipe</h1><p>Bake for <b>twenty</b> minutes.</p></body></html>").unwrap();
        assert!(read_text(&html).unwrap().contains("Bake for twenty minutes."));
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn slides_sheets_and_ebooks_become_numbered_pieces_that_can_be_cited() {
        let dir = scratch("office");
        let deck = dir.join("pitch.pptx");
        crate::office::tests::pptx(&deck, &["Our plan", "", "The ferry leaves at six."]);
        let pieces = read_file(&deck, &Default::default());
        assert_eq!(pieces.iter().map(|p| (p.page, p.title.as_str())).collect::<Vec<_>>(), vec![(Some(1), "pitch"), (Some(3), "pitch")]);
        assert_eq!(page_text(&deck, 3).as_deref(), Some("The ferry leaves at six."));
        let sheet = dir.join("money.xlsx");
        crate::office::tests::xlsx(&sheet, &[("Rent", "1200")]);
        let pieces = read_file(&sheet, &Default::default());
        assert_eq!((pieces[0].title.as_str(), pieces[0].page), ("money, Budget", Some(1)));
        let book = dir.join("tale.epub");
        crate::office::tests::epub(&book, &[("Morning", "The ferry leaves at six.")]);
        let pieces = read_file(&book, &Default::default());
        assert_eq!(pieces[0].title, "Morning");
        let index = crate::search::Index::from_pieces([(crate::writing::Kind::Notes, read_file(&deck, &Default::default()).as_slice())]);
        let cited = crate::search::cite(&index, &index.search("ferry", 2), "ferry", &crate::search::source_text);
        assert_eq!(cited.iter().map(|c| c.page).collect::<Vec<_>>(), vec![Some(3)]);
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn images_are_read_with_on_device_text_recognition() {
        let dir = scratch("ocr");
        let pdf = dir.join("sign.pdf");
        std::fs::write(&pdf, tiny_pdf(&["PARKING CLOSED ON SUNDAY"])).unwrap();
        let png = dir.join("sign.png");
        let ok = std::process::Command::new("/usr/bin/sips").args(["-s", "format", "png"]).arg(&pdf).arg("--out").arg(&png).output().unwrap();
        assert!(ok.status.success());
        let text = read_text(&png).unwrap_or_default().to_uppercase();
        assert!(text.contains("PARKING CLOSED"), "{text}");
        std::fs::remove_dir_all(dir).ok();
    }
}
