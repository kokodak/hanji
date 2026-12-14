//! Block boundaries are relative to each row. A splice can move an unchanged
//! block without rewriting absolute byte ranges or retaining old source slices.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Block {
    Normal(MarkdownLine),
    Literal,
    Definition,
    Fence,
    Table { columns: usize },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Row {
    block: Block,
    offset: usize,
    count: usize,
    pub(super) may_have_image: bool,
}

impl Row {
    pub(super) fn literal() -> Self {
        Self {
            block: Block::Literal,
            offset: 0,
            count: 1,
            may_have_image: false,
        }
    }

    pub(super) fn can_reference(&self) -> bool {
        matches!(self.block, Block::Normal(_))
    }

    pub(super) fn kind(&self) -> MarkdownLine {
        let first = self.offset == 0;
        match self.block {
            Block::Normal(kind) => kind,
            Block::Definition | Block::Literal => MarkdownLine::Paragraph,
            Block::Fence => MarkdownLine::CodeBlock {
                role: if first {
                    MarkdownCodeBlockLine::OpeningFence
                } else if self.offset + 1 == self.count {
                    MarkdownCodeBlockLine::ClosingFence
                } else {
                    MarkdownCodeBlockLine::Content
                },
            },
            Block::Table { .. } => MarkdownLine::Table {
                role: match self.offset {
                    0 => MarkdownTableLine::Header,
                    1 => MarkdownTableLine::Delimiter,
                    _ => MarkdownTableLine::Body,
                },
            },
        }
    }

    pub(super) fn definition<'a>(
        &self,
        document: &'a Document,
        i: usize,
    ) -> Option<(&'a str, &'a str)> {
        if self.block != Block::Definition {
            return None;
        }
        definition(document_line(document, i).1)
    }

    pub(super) fn project<'a>(&self, document: &'a Document, index: usize) -> ProjectedLine<'a> {
        let (range, source) = document_line(document, index);
        let block_range = || {
            let start = index - self.offset;
            let end = start + self.count - 1;
            TextRange::new(
                document_line(document, start).0.start,
                document_line(document, end).0.end,
            )
        };
        match self.block {
            Block::Literal | Block::Definition => literal_line(range, source),
            Block::Normal(kind) => project_normal_line(range, source, kind),
            Block::Fence => {
                let MarkdownLine::CodeBlock { role } = self.kind() else {
                    unreachable!()
                };
                let marker = if role == MarkdownCodeBlockLine::Content {
                    None
                } else {
                    opening_code_fence(source, range.start).map(|fence| fence.marker_range)
                };
                project_code_block_line(range, source, role, marker, block_range())
            }
            Block::Table { columns } => {
                let MarkdownLine::Table { role } = self.kind() else {
                    unreachable!()
                };
                let row = parse_table_row(source).expect("indexed table row");
                project_table_line(range, source, role, &row, block_range(), columns)
            }
        }
    }
}

pub(super) fn index(document: &Document) -> Vec<Row> {
    let mut rows = Vec::with_capacity(document.line_count());
    while rows.len() < document.line_count() {
        append_block(document, &mut rows);
    }
    rows
}

fn append_block(document: &Document, rows: &mut Vec<Row>) {
    let start = rows.len();
    let (block, count) = read_block(document, start);
    for offset in 0..count {
        let may_have_image = matches!(block, Block::Normal(_) | Block::Table { .. })
            && document_line(document, start + offset).1.contains("![");
        rows.push(Row {
            block,
            offset,
            count,
            may_have_image,
        });
    }
}

fn read_block(document: &Document, start: usize) -> (Block, usize) {
    let (range, source) = document_line(document, start);
    let remaining = document.line_count() - start;
    if source.contains("<!--") {
        let mut open = false;
        for offset in 0..remaining {
            let mut rest = document_line(document, start + offset).1;
            loop {
                let delimiter = if open { "-->" } else { "<!--" };
                let Some((_, tail)) = rest.split_once(delimiter) else {
                    break;
                };
                open = !open;
                rest = tail;
            }
            if !open {
                return (Block::Literal, offset + 1);
            }
        }
        return (Block::Literal, remaining);
    }
    if let Some(fence) = opening_code_fence(source, range.start) {
        return match find_closing_code_fence(document, start + 1, fence.marker, fence.marker_len) {
            Some((end, _)) => (Block::Fence, end + 1 - start),
            None => (Block::Literal, remaining),
        };
    }
    if (source.starts_with("    ") || source.starts_with('\t'))
        && crate::list_item(source).is_none()
    {
        return (Block::Literal, 1);
    }
    if remaining >= 2
        && let Some((count, columns)) = table(document, start, source)
    {
        return (Block::Table { columns }, count);
    }
    if definition(source).is_some() {
        return (Block::Definition, 1);
    }
    let kind = if let Some(quote) = blockquote_content_start(source)
        && let Some(item) = crate::list_item(&source[quote..])
    {
        MarkdownLine::ListItem {
            marker: item.marker,
            task: item.task,
        }
    } else {
        classify_line(source)
    };
    (Block::Normal(kind), 1)
}

fn table(document: &Document, start: usize, source: &str) -> Option<(usize, usize)> {
    let header = parse_table_row(source)?;
    if header.cells.len() < 2
        && (header.leading_separator.is_none() || header.trailing_separator.is_none())
    {
        return None;
    }
    let source = document_line(document, start + 1).1;
    let delimiter = parse_table_row(source)?;
    let mut columns = header.cells.len();
    if delimiter.cells.len() != columns || !is_delimiter_row(source, &delimiter) {
        return None;
    }
    let mut end = start + 2;
    while end < document.line_count() {
        let Some(row) = parse_table_row(document_line(document, end).1) else {
            break;
        };
        columns = columns.max(row.cells.len());
        end += 1;
    }
    Some((end - start, columns))
}

fn definition(source: &str) -> Option<(&str, &str)> {
    let (key, value) = source.trim_start().strip_prefix('[')?.split_once("]:")?;
    let key = key.trim();
    if key.is_empty() || key.contains(['[', ']']) {
        return None;
    }
    Some((key, link_target(value.trim())?))
}
