//! Word, OpenDocument, PowerPoint, Excel, EPUB and PDF text, without a renderer.
//!
//! A `.docx` or `.epub` is a zip of XML or XHTML. This reads the text a person
//! wants to read first — paragraphs, headings, slide text, shared strings — and
//! leaves the layout to the format. It is deliberately a preview: the file still
//! opens in its own program, and nothing here writes to it.
//!
//! A PDF is not a zip: this reads the strings its page content streams draw,
//! after undoing `FlateDecode`. There is no layout engine and no font programme,
//! so a document whose text is embedded as glyph indices comes back empty rather
//! than guessed; the preview says so and the system viewer still has the file.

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
/// The most of a PDF that is read. The preview is capped far below this; the
/// limit is so a huge file cannot be pulled into memory just because it was
/// clicked.
const MAX_PDF_BYTES: u64 = 64 * 1024 * 1024;

/// A document reduced to its text, and what kind of document it was.
pub struct Preview {
    pub kind: &'static str,
    /// A short fact beside the kind, such as a PDF's page count.
    pub detail: Option<String>,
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
        "pdf" => Some("PDF"),
        _ => None,
    }
}

/// Read a document's text, or nothing when it is not one of the kinds above or
/// cannot be opened. A corrupt archive is not a crash: the caller falls back to
/// the binary view.
pub fn preview(abs: &str, rel: &str) -> Option<Preview> {
    let kind = kind(rel)?;
    if kind == "PDF" {
        return pdf(abs);
    }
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
        detail: None,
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

/// A PDF's text, read from the strings in its page content streams.
///
/// A PDF has no outline to walk for this: the words are the operands of `Tj`,
/// `'`, `"` and `TJ` inside (usually compressed) content streams. This undoes
/// `FlateDecode`, joins those strings and leaves the layout out. A document that
/// draws its text as glyph indices from an embedded subset font has no readable
/// strings, so it previews as empty rather than as invented words.
fn pdf(abs: &str) -> Option<Preview> {
    let mut bytes = Vec::new();
    std::fs::File::open(abs)
        .ok()?
        .take(MAX_PDF_BYTES)
        .read_to_end(&mut bytes)
        .ok()?;
    if !bytes.starts_with(b"%PDF-") {
        return None;
    }
    let pages = page_count(&bytes);
    let mut out = String::new();
    for body in streams(&bytes) {
        if out.chars().count() >= MAX_CHARS {
            break;
        }
        text_from_stream(&body, &mut out);
    }
    let text = tidy(&out);
    let (text, truncated) = cap(&text, MAX_CHARS);
    let detail = (pages > 0).then(|| match pages {
        1 => "1 page".to_string(),
        n => format!("{n} pages"),
    });
    Some(Preview {
        kind: "PDF",
        detail,
        text,
        truncated,
    })
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Every content stream in the file, decoded. A stream whose dictionary names a
/// filter this does not understand is skipped rather than guessed at.
fn streams(bytes: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(found) = find(&bytes[at..], b"stream") {
        let start = at + found;
        // `endstream` also contains `stream`; only the keyword itself begins a body.
        if start >= 3 && &bytes[start - 3..start] == b"end" {
            at = start + 6;
            continue;
        }
        let mut data = start + 6;
        if bytes.get(data) == Some(&b'\r') {
            data += 1;
        }
        if bytes.get(data) == Some(&b'\n') {
            data += 1;
        }
        let Some(close) = find(&bytes[data..], b"endstream") else {
            break;
        };
        let end = data + close;
        let dict = &bytes[start.saturating_sub(512)..start];
        let body = &bytes[data..end];
        // An object stream and an xref stream are containers of objects, not
        // pages: their strings are titles and field names, not the words drawn.
        if find(dict, b"/ObjStm").is_some() || find(dict, b"/XRef").is_some() {
            at = end + 9;
            continue;
        }
        if find(dict, b"/FlateDecode").is_some() {
            let mut plain = Vec::new();
            if flate2::read::ZlibDecoder::new(body)
                .take(MAX_ENTRY_BYTES)
                .read_to_end(&mut plain)
                .is_ok()
            {
                out.push(plain);
            }
        } else if find(dict, b"/Filter").is_none() {
            out.push(body.to_vec());
        }
        at = end + 9;
    }
    out
}

/// The page objects a PDF declares. `/Type /Pages` is the tree, not a page.
fn page_count(bytes: &[u8]) -> usize {
    let mut count = 0;
    let mut at = 0;
    while let Some(found) = find(&bytes[at..], b"/Type") {
        let mut i = at + found + 5;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if bytes[i..].starts_with(b"/Page") && bytes.get(i + 5) != Some(&b's') {
            count += 1;
        }
        at = at + found + 5;
    }
    count
}

/// The text a content stream draws, in the order the operators occur.
fn text_from_stream(content: &[u8], out: &mut String) {
    let mut i = 0;
    let mut pending = String::new();
    let mut array = false;
    // The adjustment before the next string in a `TJ` array: a large negative
    // one is where a word space is drawn.
    let mut adjustment: Option<f64> = None;
    // A stream that draws no text is a font or an image, and its decoded bytes
    // are not words: nothing is appended for it.
    let mut drew = false;
    while i < content.len() {
        match content[i] {
            b'(' => {
                let (text, next) = literal_string(content, i + 1);
                if array && !pending.is_empty() && adjustment.is_some_and(|n| n <= -100.0) {
                    pending.push(' ');
                }
                pending.push_str(&text);
                adjustment = None;
                i = next;
            }
            b'<' if content.get(i + 1) != Some(&b'<') => {
                let (text, next) = hex_string(content, i + 1);
                if array && !pending.is_empty() && adjustment.is_some_and(|n| n <= -100.0) {
                    pending.push(' ');
                }
                pending.push_str(&text);
                adjustment = None;
                i = next;
            }
            b'[' => {
                array = true;
                adjustment = None;
                i += 1;
            }
            b']' => {
                array = false;
                adjustment = None;
                i += 1;
            }
            b'-' | b'+' | b'.' | b'0'..=b'9' => {
                let start = i;
                while i < content.len()
                    && (content[i].is_ascii_digit() || matches!(content[i], b'-' | b'+' | b'.'))
                {
                    i += 1;
                }
                if array {
                    adjustment = std::str::from_utf8(&content[start..i])
                        .ok()
                        .and_then(|n| n.parse::<f64>().ok());
                }
            }
            b'%' => {
                while i < content.len() && content[i] != b'\n' {
                    i += 1;
                }
            }
            b if b.is_ascii_alphabetic() || matches!(b, b'\'' | b'"' | b'*') => {
                let start = i;
                while i < content.len()
                    && (content[i].is_ascii_alphanumeric() || matches!(content[i], b'\'' | b'"' | b'*'))
                {
                    i += 1;
                }
                match &content[start..i] {
                    b"Tj" | b"TJ" | b"'" | b"\"" => {
                        drew = true;
                        push_text(out, &pending);
                        pending.clear();
                    }
                    b"Td" | b"TD" | b"T*" | b"ET" => {
                        drew = true;
                        pending.clear();
                        newline(out);
                    }
                    b"BT" => {
                        drew = true;
                        pending.clear();
                    }
                    _ => pending.clear(),
                }
            }
            _ => i += 1,
        }
    }
    if drew {
        push_text(out, &pending);
    }
}

fn push_text(out: &mut String, text: &str) {
    let text = text.trim();
    if text.is_empty() {
        return;
    }
    if !out.ends_with([' ', '\n']) && !out.is_empty() {
        out.push(' ');
    }
    out.push_str(text);
}

fn newline(out: &mut String) {
    while out.ends_with(' ') {
        out.pop();
    }
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
}

/// A literal string, starting just inside its `(`. Nesting is allowed, and the
/// escapes are PDF's, not Rust's.
fn literal_string(bytes: &[u8], mut i: usize) -> (String, usize) {
    let mut raw = Vec::new();
    let mut depth = 1usize;
    while i < bytes.len() {
        let byte = bytes[i];
        i += 1;
        match byte {
            b'\\' => {
                let Some(escape) = bytes.get(i).copied() else {
                    break;
                };
                i += 1;
                match escape {
                    b'n' => raw.push(b'\n'),
                    b'r' => raw.push(b'\r'),
                    b't' => raw.push(b'\t'),
                    b'\r' => {
                        if bytes.get(i) == Some(&b'\n') {
                            i += 1;
                        }
                    }
                    b'\n' => {}
                    b'0'..=b'7' => {
                        let mut value = u32::from(escape - b'0');
                        for _ in 0..2 {
                            match bytes.get(i) {
                                Some(c @ b'0'..=b'7') => {
                                    value = value * 8 + u32::from(c - b'0');
                                    i += 1;
                                }
                                _ => break,
                            }
                        }
                        raw.push(value as u8);
                    }
                    other => raw.push(other),
                }
            }
            b'(' => {
                depth += 1;
                raw.push(b'(');
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
                raw.push(b')');
            }
            other => raw.push(other),
        }
    }
    (decode_pdf_text(&raw), i)
}

/// A hex string, starting just inside its `<`.
fn hex_string(bytes: &[u8], mut i: usize) -> (String, usize) {
    let mut digits = Vec::new();
    while i < bytes.len() {
        let byte = bytes[i];
        i += 1;
        if byte == b'>' {
            break;
        }
        if byte.is_ascii_hexdigit() {
            digits.push(byte);
        }
    }
    let raw: Vec<u8> = digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let text = std::str::from_utf8(pair).unwrap_or("00");
            u8::from_str_radix(text, 16).unwrap_or(0)
        })
        .collect();
    (decode_pdf_text(&raw), i)
}

/// PDF text is Latin-1 bytes, or UTF-16BE when a byte-order mark says so.
fn decode_pdf_text(raw: &[u8]) -> String {
    if raw.len() >= 2 && raw[0] == 0xFE && raw[1] == 0xFF {
        let units: Vec<u16> = raw[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_be_bytes(*pair))
            .collect();
        return String::from_utf16_lossy(&units);
    }
    raw.iter()
        .map(|&byte| match byte {
            b'\n' | b'\r' | b'\t' => byte as char,
            0x00..=0x1f | 0x7f..=0x9f => ' ',
            0x20..=0x7e => byte as char,
            _ => char::from_u32(u32::from(byte)).unwrap_or('\u{fffd}'),
        })
        .collect()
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

    #[test]
    fn a_pdf_reads_the_strings_its_content_stream_draws() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("manual.pdf");
        let content = "BT /F1 12 Tf 72 712 Td (Hello, PDF!) Tj 0 -14 Td [(Two) -250 (words)] TJ \
                       (a \\(quoted\\) line) ' <4869> Tj ET";
        let document = format!(
            "%PDF-1.4\n1 0 obj << /Type /Page /Contents 2 0 R >> endobj\n\
             2 0 obj << /Length {} >>\nstream\n{content}\nendstream\nendobj\n\
             3 0 obj << /Type /Pages /Kids [] >> endobj\n%%EOF",
            content.len()
        );
        std::fs::write(&path, document.as_bytes()).unwrap();
        let page = preview(path.to_str().unwrap(), "manual.pdf").unwrap();
        assert_eq!(page.kind, "PDF");
        assert_eq!(page.detail.as_deref(), Some("1 page"));
        assert!(page.text.contains("Hello, PDF!"), "{:?}", page.text);
        assert!(page.text.contains("Two words"), "{:?}", page.text);
        assert!(page.text.contains("a (quoted) line"), "{:?}", page.text);
        assert!(page.text.contains("Hi"), "{:?}", page.text);
    }

    #[test]
    fn a_compressed_pdf_is_decompressed_and_a_fake_pdf_is_refused() {
        use flate2::Compression;
        use flate2::write::ZlibEncoder;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("packed.pdf");
        let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(b"BT (Compressed words) Tj ET").unwrap();
        let packed = encoder.finish().unwrap();
        let mut document = b"%PDF-1.5\n1 0 obj << /Type /Page /Contents 2 0 R >> endobj\n\
                              2 0 obj << /Filter /FlateDecode /Length "
            .to_vec();
        document.extend_from_slice(packed.len().to_string().as_bytes());
        document.extend_from_slice(b" >>\nstream\n");
        document.extend_from_slice(&packed);
        document.extend_from_slice(b"\nendstream\nendobj\n%%EOF");
        std::fs::write(&path, &document).unwrap();
        let packed_page = preview(path.to_str().unwrap(), "packed.pdf").unwrap();
        assert!(
            packed_page.text.contains("Compressed words"),
            "{:?}",
            packed_page.text
        );

        // The extension is not the format: a file that is not a PDF falls back
        // to the binary view instead of being read as one.
        let fake = dir.path().join("fake.pdf");
        std::fs::write(&fake, b"not a pdf").unwrap();
        assert!(preview(fake.to_str().unwrap(), "fake.pdf").is_none());
    }
}
