use std::io::Read;
use std::path::Path;

use calamine::{Data, Reader, open_workbook_auto};

pub const MAX_PART: u64 = 50 * 1024 * 1024;

fn archive(path: &Path) -> Option<zip::ZipArchive<std::fs::File>> {
    zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()
}

fn part(zip: &mut zip::ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let entry = zip.by_name(name).ok()?;
    if entry.size() > MAX_PART {
        return None;
    }
    let mut out = String::new();
    entry.take(MAX_PART).read_to_string(&mut out).ok()?;
    Some(out)
}

fn number_in(name: &str, prefix: &str) -> Option<u32> {
    name.strip_prefix(prefix)?.strip_suffix(".xml")?.parse().ok()
}

fn drawing_text(xml: &str) -> String {
    let Ok(doc) = roxmltree::Document::parse(xml) else { return String::new() };
    let mut paragraphs = Vec::new();
    for p in doc.descendants().filter(|n| n.tag_name().name() == "p") {
        let line: String = p.descendants().filter(|n| n.is_element() && n.tag_name().name() == "t").filter_map(|n| n.text()).collect();
        if !line.trim().is_empty() {
            paragraphs.push(line.trim().to_string());
        }
    }
    paragraphs.join("\n")
}

const MAX_SLIDES: u32 = 10_000;

pub fn slides(path: &Path) -> Option<Vec<String>> {
    let mut zip = archive(path)?;
    let mut numbered: Vec<(u32, String)> = zip.file_names().filter_map(|n| number_in(n, "ppt/slides/slide").filter(|i| (1..=MAX_SLIDES).contains(i)).map(|i| (i, n.to_string()))).collect();
    numbered.sort();
    let last = numbered.last().map(|(i, _)| *i).unwrap_or(0) as usize;
    let mut out = vec![String::new(); last];
    for (i, name) in numbered {
        if let Some(xml) = part(&mut zip, &name) {
            out[i as usize - 1] = drawing_text(&xml);
        }
    }
    Some(out)
}

pub fn sheets(path: &Path) -> Option<Vec<(String, String)>> {
    let mut book = open_workbook_auto(path).ok()?;
    let names = book.sheet_names().to_vec();
    let mut out = Vec::new();
    for name in names {
        let Ok(range) = book.worksheet_range(&name) else {
            out.push((name, String::new()));
            continue;
        };
        let mut lines = Vec::new();
        for row in range.rows() {
            let cells: Vec<String> = row
                .iter()
                .filter_map(|c| match c {
                    Data::Empty | Data::Error(_) => None,
                    Data::String(s) => Some(s.trim().to_string()),
                    other => Some(other.to_string()),
                })
                .filter(|s| !s.is_empty())
                .collect();
            if !cells.is_empty() {
                lines.push(cells.join("\t"));
            }
        }
        out.push((name, lines.join("\n")));
    }
    Some(out)
}

fn resolve(base: &str, href: &str) -> String {
    let href = href.split('#').next().unwrap_or(href);
    let mut parts: Vec<&str> = base.rsplit_once('/').map(|(dir, _)| dir.split('/').collect()).unwrap_or_default();
    for piece in href.split('/') {
        match piece {
            "." | "" => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn decode_href(href: &str) -> String {
    let bytes = href.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = ((bytes[i + 1] as char).to_digit(16), (bytes[i + 2] as char).to_digit(16))
        {
            out.push((hi * 16 + lo) as u8);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| href.to_string())
}

pub fn chapters(path: &Path) -> Option<Vec<(String, String)>> {
    let mut zip = archive(path)?;
    let container = part(&mut zip, "META-INF/container.xml")?;
    let container = roxmltree::Document::parse(&container).ok()?;
    let opf_path = container.descendants().find(|n| n.tag_name().name() == "rootfile")?.attribute("full-path")?.to_string();
    let opf = part(&mut zip, &opf_path)?;
    let opf = roxmltree::Document::parse(&opf).ok()?;
    let items: Vec<(String, String, String)> = opf
        .descendants()
        .filter(|n| n.tag_name().name() == "item")
        .filter_map(|n| Some((n.attribute("id")?.to_string(), n.attribute("href")?.to_string(), n.attribute("media-type").unwrap_or_default().to_string())))
        .collect();
    let mut out = Vec::new();
    for idref in opf.descendants().filter(|n| n.tag_name().name() == "itemref").filter_map(|n| n.attribute("idref")) {
        let Some((_, href, kind)) = items.iter().find(|(id, _, _)| id == idref) else { continue };
        if !kind.contains("html") {
            continue;
        }
        let name = resolve(&opf_path, &decode_href(href));
        let Some(html) = part(&mut zip, &name) else { continue };
        let title = roxmltree::Document::parse(&html)
            .ok()
            .and_then(|d| d.descendants().find(|n| matches!(n.tag_name().name(), "h1" | "h2" | "title")).map(|n| n.descendants().filter(|t| t.is_text()).filter_map(|t| t.text()).collect::<String>()))
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default();
        let text = mail_parser::decoders::html::html_to_text(&html);
        out.push((title, text.trim().to_string()));
    }
    Some(out)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    pub fn zipped(path: &Path, parts: &[(&str, &str)]) {
        let mut w = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (name, body) in parts {
            w.start_file(*name, opts).unwrap();
            w.write_all(body.as_bytes()).unwrap();
        }
        w.finish().unwrap();
    }

    pub fn pptx(path: &Path, slides: &[&str]) {
        let bodies: Vec<(String, String)> = slides
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let paras: String = t.split('\n').map(|l| format!("<a:p><a:r><a:t>{l}</a:t></a:r></a:p>")).collect();
                (format!("ppt/slides/slide{}.xml", i + 1), format!(r#"<?xml version="1.0"?><p:sld xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main"><p:cSld><p:spTree><p:sp><p:txBody>{paras}</p:txBody></p:sp></p:spTree></p:cSld></p:sld>"#))
            })
            .collect();
        let parts: Vec<(&str, &str)> = bodies.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        zipped(path, &parts);
    }

    pub fn xlsx(path: &Path, rows: &[(&str, &str)]) {
        let shared: String = rows.iter().flat_map(|(a, b)| [a, b]).map(|s| format!("<si><t>{s}</t></si>")).collect();
        let cells: String = rows.iter().enumerate().map(|(i, _)| format!(r#"<row r="{r}"><c r="A{r}" t="s"><v>{a}</v></c><c r="B{r}" t="s"><v>{b}</v></c></row>"#, r = i + 1, a = i * 2, b = i * 2 + 1)).collect();
        zipped(path, &[
            ("[Content_Types].xml", r#"<?xml version="1.0"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/></Types>"#),
            ("_rels/.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#),
            ("xl/workbook.xml", r#"<?xml version="1.0"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets><sheet name="Budget" sheetId="1" r:id="rId1"/></sheets></workbook>"#),
            ("xl/_rels/workbook.xml.rels", r#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/></Relationships>"#),
            ("xl/sharedStrings.xml", &format!(r#"<?xml version="1.0"?><sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{shared}</sst>"#)),
            ("xl/worksheets/sheet1.xml", &format!(r#"<?xml version="1.0"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData>{cells}</sheetData></worksheet>"#)),
        ]);
    }

    pub fn epub(path: &Path, chapters: &[(&str, &str)]) {
        let manifest: String = (0..chapters.len()).map(|i| format!(r#"<item id="c{i}" href="text/ch%20{i}.xhtml" media-type="application/xhtml+xml"/>"#)).collect();
        let spine: String = (0..chapters.len()).map(|i| format!(r#"<itemref idref="c{i}"/>"#)).collect();
        let mut parts: Vec<(String, String)> = vec![
            ("mimetype".into(), "application/epub+zip".into()),
            ("META-INF/container.xml".into(), r#"<?xml version="1.0"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.into()),
            ("OEBPS/content.opf".into(), format!(r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><manifest>{manifest}<item id="css" href="style.css" media-type="text/css"/></manifest><spine>{spine}</spine></package>"#)),
        ];
        for (i, (title, body)) in chapters.iter().enumerate() {
            parts.push((format!("OEBPS/text/ch {i}.xhtml"), format!(r#"<?xml version="1.0"?><html xmlns="http://www.w3.org/1999/xhtml"><head><title>{title}</title></head><body><h1>{title}</h1><p>{body}</p></body></html>"#)));
        }
        let refs: Vec<(&str, &str)> = parts.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        zipped(path, &refs);
    }

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("slf-office-{name}-{}", std::process::id()));
        std::fs::remove_dir_all(&dir).ok();
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn slides_sheets_and_chapters_are_read_in_order() {
        let dir = scratch("read");
        let deck = dir.join("plan.pptx");
        pptx(&deck, &["Launch plan\nShip in spring", "Budget is tight"]);
        assert_eq!(slides(&deck).unwrap(), vec!["Launch plan\nShip in spring".to_string(), "Budget is tight".to_string()]);
        let book = dir.join("costs.xlsx");
        xlsx(&book, &[("Rent", "1200"), ("Groceries", "350")]);
        assert_eq!(sheets(&book).unwrap(), vec![("Budget".to_string(), "Rent\t1200\nGroceries\t350".to_string())]);
        let novel = dir.join("story.epub");
        epub(&novel, &[("The Harbor", "The boats came in at dawn."), ("The Hill", "We climbed until noon.")]);
        let ch = chapters(&novel).unwrap();
        assert_eq!(ch.len(), 2);
        assert_eq!(ch[0].0, "The Harbor");
        assert!(ch[1].1.contains("We climbed until noon."), "{}", ch[1].1);
        std::fs::write(dir.join("bad.pptx"), "not a zip").unwrap();
        assert!(slides(&dir.join("bad.pptx")).is_none());
        assert!(chapters(&deck).is_none());
        std::fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn epub_paths_resolve_against_the_package_folder() {
        assert_eq!(resolve("OEBPS/content.opf", "text/ch1.xhtml#top"), "OEBPS/text/ch1.xhtml");
        assert_eq!(resolve("OEBPS/content.opf", "../ch1.xhtml"), "ch1.xhtml");
        assert_eq!(resolve("content.opf", "./a.xhtml"), "a.xhtml");
        assert_eq!(decode_href("ch%20one.xhtml"), "ch one.xhtml");
    }
}
