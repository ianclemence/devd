//! Delimited text as a table: CSV, TSV and semicolon-separated exports.
//!
//! A spreadsheet export is text a person wants to see as a grid, not as a wall
//! of commas. This reads one without a CSV library and without assuming the
//! file is well formed: a quote that never closes keeps the text that arrived
//! and marks the table truncated, because a file can be read while it is still
//! being written. The limits are part of the contract: a hostile or huge file
//! cannot make the window allocate it whole.

/// The most rows a preview shows.
pub const MAX_ROWS: usize = 100;
/// The most columns one row may have.
pub const MAX_COLUMNS: usize = 30;
/// The most characters one cell keeps.
pub const MAX_CELL_CHARS: usize = 2_000;

/// A delimited file reduced to cells.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Table {
    /// The records, in file order. Every row has at most [`MAX_COLUMNS`] cells.
    pub rows: Vec<Vec<String>>,
    /// Whether a limit was reached, a quote was left open, or the file went on.
    pub truncated: bool,
    /// The separator that was used: `,`, `;` or a tab.
    pub delimiter: char,
}

/// The separator a name promises, if it is a delimited file at all.
pub fn delimiter_for(name: &str) -> Option<char> {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name).to_ascii_lowercase();
    if name.ends_with(".csv") {
        Some(',')
    } else if name.ends_with(".tsv") {
        Some('\t')
    } else {
        None
    }
}

/// A comma-separated export from a locale that writes decimals with a comma
/// often separates fields with a semicolon instead. The first record decides:
/// more semicolons than commas outside quotes means `;`, and everything else
/// keeps the name's promise.
pub fn delimiter_for_text(text: &str, fallback: char) -> char {
    if fallback != ',' {
        return fallback;
    }
    let mut chars = text.chars().peekable();
    if chars.peek() == Some(&'\u{feff}') {
        chars.next();
    }
    while matches!(chars.peek(), Some('\n' | '\r')) {
        chars.next();
    }
    let (mut commas, mut semicolons) = (0usize, 0usize);
    let mut quoted = false;
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
            }
            '"' => quoted = !quoted,
            '\n' | '\r' if !quoted => break,
            ',' if !quoted => commas += 1,
            ';' if !quoted => semicolons += 1,
            _ => {}
        }
    }
    if semicolons > commas { ';' } else { fallback }
}

/// Read delimited text into cells.
///
/// Quoted fields may contain the separator, a quote written twice, and a line
/// break. A byte-order mark and blank lines before the header are skipped. A
/// final line without a newline is a record; a final newline is not an extra
/// empty record.
pub fn parse(text: &str, delimiter: char) -> Table {
    let delimiter = delimiter_for_text(text, delimiter);
    let mut chars = text.chars().peekable();
    if chars.peek() == Some(&'\u{feff}') {
        chars.next();
    }
    while matches!(chars.peek(), Some('\n' | '\r')) {
        chars.next();
    }

    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut cell_chars = 0usize;
    let mut quoted = false;
    let mut truncated = false;
    let mut row_open = false;
    let mut full = false;

    while let Some(c) = chars.next() {
        if full {
            truncated = true;
            break;
        }
        if c == '"' {
            if quoted && chars.peek() == Some(&'"') {
                chars.next();
                push_cell_char(&mut cell, &mut cell_chars, '"', &mut truncated);
            } else if quoted {
                quoted = false;
            } else if cell.is_empty() {
                quoted = true;
            } else {
                // A quote inside an unquoted field is the text it looks like.
                push_cell_char(&mut cell, &mut cell_chars, c, &mut truncated);
            }
            row_open = true;
            continue;
        }
        if !quoted && (c == delimiter || c == '\n' || c == '\r') {
            end_cell(&mut row, &mut cell, &mut cell_chars, &mut truncated);
            row_open = true;
            if c != delimiter {
                push_row(&mut rows, std::mem::take(&mut row), &mut truncated, &mut full);
                if c == '\r' && chars.peek() == Some(&'\n') {
                    chars.next();
                }
                row_open = false;
            }
            continue;
        }
        push_cell_char(&mut cell, &mut cell_chars, c, &mut truncated);
        row_open = true;
    }

    if !full && (row_open || !cell.is_empty() || !row.is_empty()) {
        end_cell(&mut row, &mut cell, &mut cell_chars, &mut truncated);
        push_row(&mut rows, row, &mut truncated, &mut full);
    }
    if quoted {
        // The file stopped inside a quote: what arrived is shown, and the
        // preview says it is not the whole cell.
        truncated = true;
    }
    Table {
        rows,
        truncated,
        delimiter,
    }
}

fn push_cell_char(
    cell: &mut String,
    cell_chars: &mut usize,
    c: char,
    truncated: &mut bool,
) {
    if *cell_chars < MAX_CELL_CHARS {
        cell.push(c);
        *cell_chars += 1;
    } else {
        *truncated = true;
    }
}

fn end_cell(
    row: &mut Vec<String>,
    cell: &mut String,
    cell_chars: &mut usize,
    truncated: &mut bool,
) {
    if row.len() < MAX_COLUMNS {
        row.push(std::mem::take(cell));
    } else {
        *truncated = true;
        cell.clear();
    }
    *cell_chars = 0;
}

fn push_row(
    rows: &mut Vec<Vec<String>>,
    row: Vec<String>,
    truncated: &mut bool,
    full: &mut bool,
) {
    if rows.len() < MAX_ROWS {
        rows.push(row);
    } else {
        *truncated = true;
        *full = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A field written the way a spreadsheet writes it: quoted only when it has
    /// to be, with an inner quote doubled.
    fn field(text: &str, delimiter: char) -> String {
        if text.contains([delimiter, '"', '\n', '\r']) {
            format!("\"{}\"", text.replace('"', "\"\""))
        } else {
            text.to_string()
        }
    }

    fn record(row: &[String], delimiter: char) -> String {
        row.iter()
            .map(|cell| field(cell, delimiter))
            .collect::<Vec<_>>()
            .join(&delimiter.to_string())
    }

    fn document(rows: &[Vec<String>], delimiter: char) -> String {
        rows.iter()
            .map(|row| record(row, delimiter))
            .collect::<Vec<_>>()
            .join("\n")
    }

    struct Rng(u64);

    impl Rng {
        fn new(seed: u64) -> Self {
            Self(seed | 1)
        }

        fn next(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            x
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }
    }

    const PIECES: &[&str] = &[
        "", "a", "Bolt", "3,5", "semi;colon", "say \"hi\"", "two\nlines", "tab\there",
        "café", "  padded  ", "=1+1", "0012",
    ];

    #[test]
    fn a_quoted_export_round_trips_through_the_parser() {
        let mut rng = Rng::new(0x7ab1_e5ee_d0c5);
        for _ in 0..1_000 {
            // A plain two-word header says comma unambiguously; a single-column
            // header containing a semicolon is the ambiguous case the detector
            // test covers instead.
            let mut rows: Vec<Vec<String>> = vec![vec!["Name".to_string(), "Value".to_string()]];
            for _ in 0..1 + rng.below(12) {
                let cells = 1 + rng.below(8);
                let mut row: Vec<String> = Vec::new();
                for _ in 0..cells {
                    let mut text = String::new();
                    for _ in 0..rng.below(4) {
                        text.push_str(PIECES[rng.below(PIECES.len())]);
                    }
                    row.push(text);
                }
                // A record of only empty fields is written as a blank line, and a
                // blank line before the header (or at the end of the file) is not a
                // record. Keep at least one word in every record so the property is
                // about the round trip, not about that documented rule.
                if row.iter().all(|cell| cell.trim().is_empty()) {
                    row[0] = "x".to_string();
                }
                rows.push(row);
            }
            let text = document(&rows, ',');
            let table = parse(&text, ',');
            assert_eq!(table.rows, rows, "the table changed: {text:?}");
            assert!(!table.truncated, "the table was cut short: {text:?}");
            assert_eq!(table.delimiter, ',');
        }
    }

    #[test]
    fn every_generated_table_stays_inside_its_limits() {
        let mut rng = Rng::new(0x11a1_e5ee);
        const CHARS: &[&str] = &["a", ",", ";", "\"", "\n", "\r", "\t", "é", " "];
        for _ in 0..2_000 {
            let mut text = String::new();
            for _ in 0..rng.below(400) {
                text.push_str(CHARS[rng.below(CHARS.len())]);
            }
            let table = parse(&text, ',');
            assert!(table.rows.len() <= MAX_ROWS, "{} rows", table.rows.len());
            for row in &table.rows {
                assert!(row.len() <= MAX_COLUMNS, "{} cells", row.len());
                for cell in row {
                    assert!(
                        cell.chars().count() <= MAX_CELL_CHARS,
                        "{} characters",
                        cell.chars().count()
                    );
                }
            }
        }
    }

    #[test]
    fn an_unclosed_quote_is_shown_and_says_it_is_incomplete() {
        let table = parse("name,notes\nAlice,\"unfinished", ',');
        assert_eq!(table.rows[1][0], "Alice");
        assert_eq!(table.rows[1][1], "unfinished");
        assert!(table.truncated);
    }

    #[test]
    fn a_bom_leading_blank_lines_and_windows_line_endings_are_read() {
        let table = parse("\u{feff}\r\n\r\nName,Count\r\nBolt,3\r\n", ',');
        assert_eq!(
            table.rows,
            vec![
                vec!["Name".to_string(), "Count".to_string()],
                vec!["Bolt".to_string(), "3".to_string()],
            ]
        );
        assert!(!table.truncated);
    }

    #[test]
    fn a_semicolon_export_is_noticed_and_tsv_is_a_tab() {
        assert_eq!(delimiter_for("report.CSV"), Some(','));
        assert_eq!(delimiter_for("data.tsv"), Some('\t'));
        assert_eq!(delimiter_for("notes.md"), None);
        let table = parse("Name;Price\nBolt;3,5\n", ',');
        assert_eq!(table.delimiter, ';');
        assert_eq!(table.rows[1], vec!["Bolt".to_string(), "3,5".to_string()]);
        assert_eq!(parse("a\tb\n1\t2", '\t').rows[1], vec!["1", "2"]);
    }

    #[test]
    fn more_rows_or_columns_than_the_preview_shows_are_cut_and_flagged() {
        let wide = "a,".repeat(MAX_COLUMNS + 5);
        let table = parse(&wide, ',');
        assert_eq!(table.rows[0].len(), MAX_COLUMNS);
        assert!(table.truncated);

        let tall = "x\n".repeat(MAX_ROWS + 5);
        let table = parse(&tall, ',');
        assert_eq!(table.rows.len(), MAX_ROWS);
        assert!(table.truncated);
    }
}
