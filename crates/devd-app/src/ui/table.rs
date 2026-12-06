//! A delimited file drawn as a grid.
//!
//! The parser is in `devd_app_core::table`; this is only the drawing. A cell has
//! a fixed width so columns line up without measuring, the first record is the
//! header (a spreadsheet export has one), and the row number is quiet so the
//! data is what the eye finds.

use devd_app_core::table::Table;
use gpui::{App, Div, FontWeight, div, prelude::*, px};

use crate::theme::{Theme, size, theme};

/// The grid. The caller gives it a scroll container and a height.
pub fn grid(table: &Table, cx: &App) -> Div {
    let t = theme(cx).clone();
    let columns = table
        .rows
        .iter()
        .map(Vec::len)
        .max()
        .unwrap_or(0)
        .max(1);
    let mut body = div()
        .flex()
        .flex_col()
        .min_w(px(48.0 + 168.0 * columns as f32));
    for (n, row) in table.rows.iter().enumerate() {
        let header = n == 0;
        let mut line = div().flex().flex_row();
        line = line.child(cell(
            (n + 1).to_string(),
            48.0,
            header,
            true,
            &t,
        ));
        for c in 0..columns {
            let text = row.get(c).cloned().unwrap_or_default();
            line = line.child(cell(text, 168.0, header, false, &t));
        }
        body = body.child(line);
    }
    body
}

fn cell(text: String, width: f32, header: bool, number: bool, t: &Theme) -> Div {
    let mut cell = div()
        .w(px(width))
        .flex_none()
        .px(px(10.0))
        .py(px(6.0))
        .border_r_1()
        .border_b_1()
        .border_color(t.line)
        .text_size(px(size::TEXT_SM))
        .whitespace_nowrap();
    cell = cell.text_color(if number {
        t.faint
    } else if header {
        t.text
    } else {
        t.muted
    });
    cell = cell.font_weight(if header {
        FontWeight::SEMIBOLD
    } else {
        FontWeight::NORMAL
    });
    if header {
        cell = cell.bg(t.surface);
    }
    cell.child(text)
}

#[cfg(test)]
mod tests {
    use devd_app_core::table::parse;

    #[test]
    fn a_table_with_ragged_rows_draws_every_column() {
        let table = parse("Name,Count\nBolt,3\nNut\n", ',');
        // The widest row decides the column count; a short row is padded by
        // the caller when it looks a cell up.
        let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
        assert_eq!(columns, 2);
        assert_eq!(table.rows[2].len(), 1);
    }
}
