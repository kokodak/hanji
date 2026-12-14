//! Lightweight, line-local highlighting. Offsets and lengths are always source bytes.
use gpui::{TextRun, rgb};

const KEYWORD: u32 = 0x7546a8;
const STRING: u32 = 0x16643a;
const NUMBER: u32 = 0x175aae;
const COMMENT: u32 = 0x747a80;

#[derive(Clone, Copy)]
pub(super) struct Language {
    keywords: &'static str,
    comment: &'static str,
}

pub(super) fn language(name: &str) -> Option<Language> {
    let (comment, keywords) = match name.to_ascii_lowercase().as_str() {
        "rust" | "rs" => (
            "//",
            "fn let mut impl struct enum const static mod pub use crate self Self super type trait where as ref in for while loop match if else break continue return true false async await move dyn unsafe extern",
        ),
        "js" | "javascript" | "ts" | "typescript" => (
            "//",
            "const let var function class extends async await if else true false null undefined this return new import from export default for while in of try catch throw interface type public private switch case break",
        ),
        "go" => (
            "//",
            "package import func var const type struct interface return go range for if else defer map chan select case true false nil",
        ),
        "py" | "python" => (
            "#",
            "def class in for while True False None if elif else and or is not return yield from import as try except raise with lambda pass break continue async await",
        ),
        "sh" | "bash" | "zsh" => (
            "#",
            "if then else elif fi case esac while for do done in function export local return",
        ),
        "json" => ("", "true false null"),
        _ => return None,
    };
    Some(Language { keywords, comment })
}

fn token(text: &str, language: Language) -> (usize, Option<u32>) {
    if !language.comment.is_empty() && text.starts_with(language.comment) {
        return (text.len(), Some(COMMENT));
    }
    let first = text.chars().next().unwrap();
    if matches!(first, '"' | '\'' | '`') {
        let mut escape = false;
        for (i, c) in text.char_indices().skip(1) {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == first {
                return (i + c.len_utf8(), Some(STRING));
            }
        }
        return (text.len(), Some(STRING));
    }
    if first.is_alphanumeric() || first == '_' {
        let end = text
            .find(|c: char| !c.is_alphanumeric() && c != '_')
            .unwrap_or(text.len());
        let word = &text[..end];
        let color = if first.is_ascii_digit() {
            Some(NUMBER)
        } else if language.keywords.split_whitespace().any(|k| k == word) {
            Some(KEYWORD)
        } else {
            None
        };
        return (end, color);
    }
    (first.len_utf8(), None)
}

pub(super) fn highlight(mut line: &str, language: Language, runs: &mut Vec<TextRun>) {
    let Some(base) = runs.first().cloned() else {
        return;
    };
    runs.clear();
    while !line.is_empty() {
        let (len, color) = token(line, language);
        let color = color.map_or(base.color, |v| rgb(v).into());
        if let Some(prev) = runs.last_mut()
            && prev.color == color
        {
            prev.len += len;
        } else {
            runs.push(TextRun {
                len,
                color,
                ..base.clone()
            });
        }
        line = &line[len..];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn comments_in_strings_do_not_truncate_the_line() {
        let lang = language("Rust").unwrap();
        assert_eq!(token("fn main()", lang), (2, Some(KEYWORD)));
        assert_eq!(token("\"//\" + 1", lang), (4, Some(STRING)));
        assert_eq!(token("// note", lang), (7, Some(COMMENT)));
        assert_eq!(token("42;", lang), (2, Some(NUMBER)));
        assert_eq!(token("π + 1", lang), (2, None));
        assert!(language("text").is_none());
    }
}
