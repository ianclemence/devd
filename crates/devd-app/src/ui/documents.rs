//! Word, OpenDocument, PowerPoint, Excel and EPUB text, without a renderer.
//!
//! A `.docx` or `.epub` is a zip of XML or XHTML. This reads the text a person
//! wants to read first — paragraphs, headings, slide text, shared strings — and
//! leaves the layout to the format. It is deliberately a preview: the file still
//! opens in its own program, and nothing here writes to it.
//!
//! PDF is not here. There is no PDF layout engine in the window, so a PDF is
//! named as a binary file with the system-viewer action instead.

use std::io::Read;
use std::path::Path;

use zip::ZipArchive;

/// The most text one preview will show. A preview is a look, not an export.
const MAX_CHARS: usize = 200_000;
/// The most one archive entry may contribute, so a hostile or huge document
/// cannot be read into memory just because a person clicked it.
const MAX_ENTRY_BYTES: u64 = 4 * 1024 * 1024;
/// The most entries a multi-file format (EPUB, slides) may read.
const MAX_ENTRIES: usize = 24;

/// A document reduced to its text, and what kind of document it was.
pub struct Preview {
    pub kind: &'static str,
    pub text: String,
    pub truncated: bool,
}

/// The document kinds this preview understands, by extension.
fn kind(rel: &str) -> Option<&'static str> {
    let ext = Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    match ext.as_str() {
        "docx" => Some("Word document"),
        "odt" => Some("OpenDocument text"),
        "epub" => Some("EPUB"),
        "pptx" => Some("PowerPoint presentation"),
        "xlsx" => Some("Excel workbook"),
        _ => None,
    }
}

/// Read a document's text, or nothing when it is not one of the kinds above or
/// cannot be opened. A corrupt archive is not a crash: the caller falls back to
/// the binary view.
pub fn preview(abs: &str, rel: &str) -> Option<Preview> {
    let kind = kind(rel)?;
    let file = std::fs::File::open(abs).ok()?;
    let mut zip = ZipArchive::new(file).ok()?;
    let mut truncated = false;
    let text = match Path::new(rel)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "docx" => extract_entry(&mut zip, "word/document.xml", Some(&["w:t"]), &["w:p", "w:br"], &[]),
        "odt" => extract_entry(&mut zip, "content.xml", None, &["text:p", "text:h"], &[]),
        "pptx" => slides(&mut zip),
        "xlsx" => xlsx(&mut zip),
        "epub" => epub(&mut zip),
        _ => None,
    }?;
    let text = tidy(&text);
    let (text, cut) = cap(&text, MAX_CHARS);
    truncated |= cut;
    Some(Preview {
        kind,
        text,
        truncated,
    })
}

fn entry(zip: &mut ZipArchive<std::fs::File>, name: &str) -> Option<String> {
    let file = zip.by_name(name).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_ENTRY_BYTES).read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

fn extract_entry(
    zip: &mut ZipArchive<std::fs::File>,
    name: &str,
    text_tags: Option<&[&str]>,
    break_tags: &[&str],
    skip_tags: &[&str],
) -> Option<String> {
    let xml = entry(zip, name)?;
    Some(extract(&xml, text_tags, break_tags, skip_tags))
}

fn slides(zip: &mut ZipArchive<std::fs::File>) -> Option<String> {
    let mut names: Vec<String> = zip
        .file_names()
        .filter(|name| {
            name.starts_with("ppt/slides/slide")
                && name.ends_with(".xml")
                && !name.contains("_rels")
        })
        .map(str::to_string)
        .collect();
    names.sort();
    read_entries(zip, &names, Some(&["a:t"]), &["a:p"], &[])
}

fn xlsx(zip: &mut ZipArchive<std::fs::File>) -> Option<String> {
    let mut names: Vec<String> = zip
        .file_names()
        .filter(|name| *name == "xl/sharedStrings.xml")
        .map(str::to_string)
        .collect();
    if names.is_empty() {
        names = zip
            .file_names()
            .filter(|name| name.starts_with("xl/worksheets/sheet") && name.ends_with(".xml"))
            .take(3)
            .map(str::to_string)
            .collect();
    }
    read_entries(zip, &names, Some(&["t"]), &["row"], &[])
}

fn epub(zip: &mut ZipArchive<std::fs::File>) -> Option<String> {
    let mut names: Vec<String> = zip
        .file_names()
        .filter(|name| {
            let lower = name.to_ascii_lowercase();
            (lower.ends_with(".xhtml") || lower.ends_with(".html") || lower.ends_with(".htm"))
                && !lower.contains("nav")
                && !lower.contains("toc")
                && !lower.contains("cover")
        })
        .map(str::to_string)
        .collect();
    names.sort();
    names.truncate(6);
    read_entries(zip, &names, None, &["p", "div", "br", "h1", "h2", "h3", "h4", "h5", "h6", "li", "tr", "section", "article"], &["script", "style"])
}

fn read_entries(
    zip: &mut ZipArchive<std::fs::File>,
    names: &[String],
    text_tags: Option<&[&str]>,
    break_tags: &[&str],
    skip_tags: &[&str],
) -> Option<String> {
    let mut out = String::new();
    let mut read = 0;
    for name in names {
        if read >= MAX_ENTRIES {
            break;
        }
        let Some(text) = extract_entry(zip, name, text_tags, break_tags, skip_tags) else {
            continue;
        };
        if !text.trim().is_empty() {
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(&text);
            read += 1;
        }
    }
    (!out.trim().is_empty()).then_some(out)
}

/// The text inside the tags named in `text_tags`, with a newline wherever one of
/// `break_tags` closes. `text_tags == None` means every text node, which is what
/// XHTML and ODF want. Tags in `skip_tags` and everything inside them are left
/// out, so a `<script>` is not part of the book.
fn extract(xml: &str, text_tags: Option<&[&str]>, break_tags: &[&str], skip_tags: &[&str]) -> String {
    let mut out = String::new();
    let mut at = 0;
    let mut capture = false;
    let mut skip = 0usize;
    while let Some(open) = xml[at..].find('<') {
        let start = at + open;
        let Some(close) = xml[start..].find('>') else {
            break;
        };
        let end = start + close;
        let body = &xml[start + 1..end];
        let text = &xml[at..start];
        if capture || (text_tags.is_none() && skip == 0) {
            out.push_str(&decode_entities(text));
        }
        let trimmed = body.trim();
        let closing = trimmed.starts_with('/');
        let name = trimmed
            .trim_start_matches('/')
            .trim_end_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let self_closing = !closing && trimmed.ends_with('/');
        if skip_tags.iter().any(|tag| tag.eq_ignore_ascii_case(&name)) {
            if closing {
                skip = skip.saturating_sub(1);
            } else if !self_closing {
                skip += 1;
            }
            at = end + 1;
            continue;
        }
        if skip > 0 {
            at = end + 1;
            continue;
        }
        if let Some(tags) = text_tags
            && tags.iter().any(|tag| tag.eq_ignore_ascii_case(&name))
        {
            if closing {
                capture = false;
            } else if !self_closing {
                capture = true;
            }
        }
        if name == "w:tab" || name == "tab" {
            out.push(' ');
        }
        if break_tags.iter().any(|tag| tag.eq_ignore_ascii_case(&name))
            && (closing || self_closing)
        {
            out.push('\n');
        }
        at = end + 1;
    }
    if capture || text_tags.is_none() {
        out.push_str(&decode_entities(&xml[at..]));
    }
    out
}

fn decode_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(offset) = text[at..].find('&') {
        let start = at + offset;
        out.push_str(&text[at..start]);
        let Some(end) = text[start..].find(';') else {
            out.push_str(&text[start..]);
            return out;
        };
        let end = start + end;
        let entity = &text[start + 1..end];
        let decoded = match entity {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                u32::from_str_radix(&entity[2..], 16).ok().and_then(char::from_u32)
            }
            _ if entity.starts_with('#') => {
                entity[1..].parse::<u32>().ok().and_then(char::from_u32)
            }
            _ => None,
        };
        match decoded {
            Some(c) => out.push(c),
            None => out.push_str(&text[start..=end]),
        }
        at = end + 1;
    }
    out.push_str(&text[at.min(text.len())..]);
    out
}

/// Trim each line and drop runs of blank lines. XML is mostly indentation; the
/// preview is the words, not the whitespace around them.
fn tidy(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut blank = false;
    for line in text.lines() {
        let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
        if line.is_empty() {
            if !blank && !out.is_empty() {
                out.push('\n');
                blank = true;
            }
            continue;
        }
        blank = false;
        out.push_str(&line);
        out.push('\n');
    }
    out.trim_end().to_string()
}

fn cap(text: &str, max: usize) -> (String, bool) {
    if text.chars().count() <= max {
        return (text.to_string(), false);
    }
    let mut cut: String = text.chars().take(max).collect();
    cut.push_str("\n\n… preview shortened. Open the file for the rest.");
    (cut, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn archive(path: &Path, entries: &[(&str, &str)]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        for (name, body) in entries {
            zip.start_file(*name, options).unwrap();
            zip.write_all(body.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn a_word_document_reads_its_paragraphs_and_entities() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.docx");
        archive(
            &path,
            &[(
                "word/document.xml",
                r#"<?xml version="1.0"?><w:document><w:body>
                <w:p><w:r><w:t>Hello &amp; goodbye</w:t></w:r></w:p>
                <w:p><w:r><w:t>Second</w:t></w:r></w:p>
                </w:body></w:document>"#,
            )],
        );
        let preview = preview(path.to_str().unwrap(), "a.docx").unwrap();
        assert_eq!(preview.kind, "Word document");
        assert_eq!(preview.text, "Hello & goodbye\nSecond");
        assert!(!preview.truncated);
    }

    #[test]
    fn an_epub_reads_its_chapters_and_leaves_scripts_out() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("book.epub");
        archive(
            &path,
            &[(
                "OEBPS/ch1.xhtml",
                "<html><body><h1>One</h1><p>Two &amp; three</p><script>bad()</script></body></html>",
            )],
        );
        let preview = preview(path.to_str().unwrap(), "book.epub").unwrap();
        assert_eq!(preview.kind, "EPUB");
        assert!(preview.text.contains("One"), "{:?}", preview.text);
        assert!(preview.text.contains("Two & three"), "{:?}", preview.text);
        assert!(!preview.text.contains("bad()"), "{:?}", preview.text);
    }

    #[test]
    fn slides_and_sheets_read_their_text_and_a_bad_archive_is_not_a_crash() {
        let dir = tempfile::tempdir().unwrap();
        let slides = dir.path().join("deck.pptx");
        archive(
            &slides,
            &[(
                "ppt/slides/slide1.xml",
                r#"<p:sld><a:p><a:r><a:t>Slide one</a:t></a:r></a:p></p:sld>"#,
            )],
        );
        let deck = preview(slides.to_str().unwrap(), "deck.pptx").unwrap();
        assert!(deck.text.contains("Slide one"));

        let sheet = dir.path().join("book.xlsx");
        archive(
            &sheet,
            &[("xl/sharedStrings.xml", "<sst><si><t>Total</t></si></sst>")],
        );
        let book = preview(sheet.to_str().unwrap(), "book.xlsx").unwrap();
        assert!(book.text.contains("Total"));

        let bad = dir.path().join("broken.docx");
        std::fs::write(&bad, b"not a zip").unwrap();
        assert!(preview(bad.to_str().unwrap(), "broken.docx").is_none());
    }

    #[test]
    fn a_long_document_is_capped_at_a_character_boundary() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("long.docx");
        let body = "日".repeat(MAX_CHARS + 10);
        let xml = format!(
            "<w:document><w:body><w:p><w:r><w:t>{body}</w:t></w:r></w:p></w:body></w:document>"
        );
        archive(&path, &[("word/document.xml", &xml)]);
        let preview = preview(path.to_str().unwrap(), "long.docx").unwrap();
        assert!(preview.truncated);
        assert!(preview.text.chars().count() > MAX_CHARS);
        assert!(preview.text.is_char_boundary(preview.text.len()));
    }
}
