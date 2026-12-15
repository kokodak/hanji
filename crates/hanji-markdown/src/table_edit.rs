use crate::{MarkdownLine, MarkdownProjection, MarkdownTableLine};
use hanji_core::TextRange;

#[derive(Debug, Clone, Copy)]
pub enum TableAction<'a> {
    Next,
    Previous,
    AddRow,
    RemoveRow,
    MoveRowUp,
    MoveRowDown,
    AddColumn,
    RemoveColumn,
    MoveColumnLeft,
    MoveColumnRight,
    AlignLeft,
    AlignCenter,
    AlignRight,
    Clear {
        last_row: usize,
        last_column: usize,
    },
    Paste(&'a str),
    PasteMarkdown {
        source: &'a str,
        includes_delimiter: bool,
    },
}

#[derive(Debug)]
pub enum TableChange {
    Caret(usize),
    Replace {
        range: TextRange,
        text: String,
        caret: usize,
    },
}

fn cells_from_markdown(source: &str, includes_delimiter: bool) -> Option<Vec<Vec<String>>> {
    source
        .lines()
        .enumerate()
        .filter(|(i, _)| !includes_delimiter || *i != 1)
        .map(|(_, line)| {
            if line.trim() == "|" {
                return Some(vec![String::new()]);
            }
            let row = crate::table::parse_table_row(line)?;
            Some(
                row.cells
                    .into_iter()
                    .map(|cell| line[cell].trim().to_owned())
                    .collect(),
            )
        })
        .collect()
}

fn cells_from_tsv(text: &str) -> Vec<Vec<String>> {
    let mut rows = vec![];
    let mut row = vec![];
    let mut value = String::new();
    let mut quoted = false;
    let mut chars = text.trim_end_matches(['\r', '\n']).chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '"' if quoted && chars.peek() == Some(&'"') => {
                chars.next();
                value.push('"');
            }
            '"' if quoted || value.is_empty() => quoted = !quoted,
            '\r' if chars.peek() == Some(&'\n') => {}
            '\r' | '\n' if quoted => value.push_str("<br>"),
            '\n' | '\r' | '\t' if !quoted => {
                row.push(std::mem::take(&mut value));
                if c != '\t' {
                    rows.push(std::mem::take(&mut row));
                }
            }
            '|' => value.push_str(r"\|"),
            '\\' => value.push_str(r"\\"),
            _ => value.push(c),
        }
    }
    row.push(value);
    rows.push(row);
    rows
}

/// Plan one source edit. The delimiter row stays attached to the header.
pub fn table_edit(
    source: &str,
    projection: &MarkdownProjection<'_>,
    offset: usize,
    action: TableAction<'_>,
) -> Option<TableChange> {
    let current = projection
        .lines()
        .iter()
        .find(|l| l.range.start <= offset && offset <= l.range.end)?;
    let range = current.table_range()?;
    let rows: Vec<_> = projection
        .lines()
        .iter()
        .filter(|l| l.table_range() == Some(range))
        .collect();
    edit_rows(source, rows, offset, action)
}

pub(crate) fn edit_rows(
    source: &str,
    rows: Vec<&crate::ProjectedLine<'_>>,
    offset: usize,
    action: TableAction<'_>,
) -> Option<TableChange> {
    use TableAction::*;
    let mut row = rows
        .iter()
        .position(|l| l.range.start <= offset && offset <= l.range.end)?;
    let current = rows[row];
    let range = current.table_range()?;
    if row == 1 {
        return None;
    }
    let mut col = current
        .table_cells()
        .iter()
        .position(|c| c.range.start <= offset && offset <= c.range.end)
        .unwrap_or_else(|| {
            if offset == current.range.start {
                0
            } else {
                current.table_cells().len().saturating_sub(1)
            }
        });
    if matches!(action, Previous | Next) {
        let positions: Vec<_> = rows
            .iter()
            .enumerate()
            .filter(|(r, _)| *r != 1)
            .flat_map(|(r, l)| {
                l.table_cells()
                    .iter()
                    .enumerate()
                    .map(move |(i, c)| (r, i, c.content_range.start))
            })
            .collect();
        let i = positions
            .iter()
            .position(|&(r, c, _)| r == row && c == col)?;
        if matches!(action, Previous) {
            return Some(TableChange::Caret(positions[i.saturating_sub(1)].2));
        }
        if let Some(next) = positions.get(i + 1) {
            return Some(TableChange::Caret(next.2));
        }
        col = 0;
    }
    let width = current.table_column_count()?;
    if width.saturating_mul(rows.len()) > 1_000_000 {
        return Some(TableChange::Caret(offset));
    }
    let mut data: Vec<Vec<String>> = rows
        .iter()
        .map(|l| {
            let mut values: Vec<_> = l
                .table_cells()
                .iter()
                .map(|c| source[c.content_range.start..c.content_range.end].to_string())
                .collect();
            let delimiter = matches!(
                l.kind,
                MarkdownLine::Table {
                    role: MarkdownTableLine::Delimiter
                }
            );
            values.resize(
                width,
                if delimiter {
                    "---".into()
                } else {
                    String::new()
                },
            );
            values
        })
        .collect();
    match action {
        Next | AddRow => {
            row = (row + 1).max(2);
            data.insert(row, vec![String::new(); width]);
        }
        RemoveRow if row >= 2 => {
            data.remove(row);
            row = row.min(data.len() - 1);
            if row == 1 {
                row = 0;
            }
        }
        MoveRowUp if row > 2 => {
            data.swap(row, row - 1);
            row -= 1;
        }
        MoveRowDown if row >= 2 && row + 1 < data.len() => {
            data.swap(row, row + 1);
            row += 1;
        }
        AddColumn => {
            col += 1;
            for (r, line) in data.iter_mut().enumerate() {
                line.insert(col, if r == 1 { "---".into() } else { String::new() });
            }
        }
        RemoveColumn if width > 1 => {
            for line in &mut data {
                line.remove(col);
            }
            col = col.min(width - 2);
        }
        MoveColumnLeft if col > 0 => {
            for line in &mut data {
                line.swap(col, col - 1);
            }
            col -= 1;
        }
        MoveColumnRight if col + 1 < width => {
            for line in &mut data {
                line.swap(col, col + 1);
            }
            col += 1;
        }
        AlignLeft => data[1][col] = ":---".into(),
        AlignCenter => data[1][col] = ":---:".into(),
        AlignRight => data[1][col] = "---:".into(),
        Clear {
            last_row,
            last_column,
        } => {
            for (r, values) in data.iter_mut().enumerate().skip(row) {
                if rows[r].range.start > last_row {
                    break;
                }
                if r == 1 {
                    continue;
                }
                for cell in values.iter_mut().take(last_column + 1).skip(col) {
                    cell.clear();
                }
            }
        }
        Paste(_) | PasteMarkdown { .. } => {
            let incoming = match action {
                Paste(tsv) => cells_from_tsv(tsv),
                PasteMarkdown {
                    source,
                    includes_delimiter,
                } => cells_from_markdown(source, includes_delimiter)?,
                _ => unreachable!(),
            };
            let new_width = width.max(col + incoming.iter().map(Vec::len).max()?);
            let new_len = data.len().max(row.max(1) + incoming.len());
            if new_width.saturating_mul(new_len) > 1_000_000 {
                return Some(TableChange::Caret(offset));
            }
            let mut changed = new_len != data.len() || new_width != width;
            data.resize(new_len, Vec::new());
            for (r, values) in data.iter_mut().enumerate() {
                values.resize(new_width, if r == 1 { "---".into() } else { String::new() });
            }
            for (i, values) in incoming.into_iter().enumerate() {
                let r = if row == 0 && i > 0 { i + 1 } else { row + i };
                for (j, value) in values.into_iter().enumerate() {
                    changed |= data[r][col + j] != value;
                    data[r][col + j] = value;
                }
            }
            if !changed {
                return Some(TableChange::Caret(offset));
            }
        }
        _ => return Some(TableChange::Caret(offset)),
    }
    let mut text = String::new();
    let mut caret = 0;
    let eol = hanji_core::line_ending(source);
    for (r, values) in data.iter().enumerate() {
        if r > 0 {
            text.push_str(eol)
        }
        text.push('|');
        for (c, value) in values.iter().enumerate() {
            text.push(' ');
            if (r, c) == (row, col) {
                caret = range.start + text.len();
            }
            text.push_str(value);
            text.push_str(" |");
        }
    }
    Some(TableChange::Replace { range, text, caret })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hanji_core::Document;
    fn run(source: &str, at: &str, action: TableAction<'_>) -> String {
        let d = Document::new(source);
        let p = crate::project_document(&d);
        let Some(TableChange::Replace { text, .. }) =
            table_edit(source, &p, source.find(at).unwrap(), action)
        else {
            panic!("expected edit")
        };
        text
    }
    #[test]
    fn operations_preserve_escaped_pipes_and_move_alignment_with_columns() {
        use TableAction::*;
        let s = "| A | B |\r\n| --- | ---: |\r\n| ``a|b`` | ![pic|210](img.png) |";
        let result = run(s, "pic", MoveColumnLeft);
        assert_eq!(
            result,
            "| B | A |\r\n| ---: | --- |\r\n| ![pic|210](img.png) | ``a|b`` |"
        );
        assert!(run(s, "pic", Next).ends_with("\r\n|  |  |"));
        assert_eq!(
            run(&run(s, "pic", AddColumn), "pic", RemoveColumn)
                .lines()
                .next(),
            Some("| A |  |")
        );
    }
    #[test]
    fn paste_grows_the_grid_and_skips_the_delimiter() {
        let result = run(
            "A | B\n--- | ---",
            "A",
            TableAction::Paste("a\tb\tc\r\nx|y\t\"one\ntwo\"\t3\r\n"),
        );
        assert_eq!(
            result,
            "| a | b | c |\n| --- | --- | --- |\n| x\\|y | one<br>two | 3 |"
        );
    }
}
