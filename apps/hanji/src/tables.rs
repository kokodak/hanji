use super::*;
use hanji_markdown::{TableChange, table_edit};

impl Hanji {
    pub(super) fn insert_table(
        &mut self,
        _: &InsertTable,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let doc = self.session.editor();
        let selection = doc.selection().range();
        let eol = hanji_core::line_ending(doc.source());
        let mut table = String::new();
        if selection.start > 0 && !doc.source()[..selection.start].ends_with('\n') {
            table.push_str(eol);
        }
        let start = selection.start + table.len() + 2;
        table.push_str(&["| Name | Value |", "| --- | --- |", "|  |  |"].join(eol));
        if !doc.source()[selection.end..].starts_with(['\r', '\n']) {
            table.push_str(eol);
        }
        self.replace_range(
            selection.start..selection.end,
            &table,
            start..start + 4,
            window,
            cx,
        );
    }

    pub(super) fn clear_cells(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.table_cell_selection else {
            return false;
        };
        self.edit_table(
            TableAction::Clear {
                last_row: s.row_end,
                last_column: s.column_end,
            },
            window,
            cx,
        )
    }

    pub(super) fn edit_table(
        &mut self,
        action: TableAction<'_>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let doc = self.session.editor();
        if doc.source_mode() || !doc.source().contains('|') {
            return false;
        }
        let projection = doc.cached_projection();
        let offset = if let Some(s) = self.table_cell_selection {
            let Some(cell) = projection
                .lines()
                .iter()
                .find(|l| l.range.start == s.row_start)
                .and_then(|l| l.table_cells().get(s.column_start))
            else {
                return false;
            };
            cell.content_range.start
        } else {
            doc.selection().head()
        };
        let Some(change) = table_edit(doc.source(), projection, offset, action) else {
            return false;
        };
        self.marked_range = None;
        match change {
            TableChange::Caret(offset) => self.move_caret(offset, cx),
            TableChange::Replace { range, text, caret } => {
                self.replace_range(range.start..range.end, &text, caret..caret, window, cx);
            }
        }
        true
    }
}
