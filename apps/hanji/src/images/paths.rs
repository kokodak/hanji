use super::*;
use std::collections::BTreeMap;

fn relative_to(path: &Path, base: &Path) -> Option<PathBuf> {
    let common = base
        .components()
        .zip(path.components())
        .take_while(|(a, b)| a == b)
        .count();
    if common == 0 {
        return None;
    }
    let mut relative = PathBuf::new();
    for _ in base.components().skip(common) {
        relative.push("..");
    }
    relative.extend(path.components().skip(common));
    Some(relative)
}

fn rebased_source(source: &str, old: &Path, new: &Path) -> std::io::Result<String> {
    if !source.contains("![") || is_scratch_document_path(old) || old.parent() == new.parent() {
        return Ok(source.to_owned());
    }
    let old = std::path::absolute(old)?;
    let new = std::path::absolute(new)?;
    let Some(parent) = new.parent() else {
        return Ok(source.to_owned());
    };
    let document = hanji_core::Document::new(source);
    let projection = hanji_markdown::project_document(&document);
    let mut edits = BTreeMap::new();
    for inline in projection.lines().iter().flat_map(|line| &line.inlines) {
        let MarkdownInline::Image { markers } = inline.kind else {
            continue;
        };
        let target = projection
            .reference_destination(inline.content_range.start)
            .unwrap_or(&document.text()[markers.destination.start..markers.destination.end]);
        let Some(path) = navigation::relative_path(target) else {
            continue;
        };
        let Some(relative) = relative_to(&old.with_file_name(path), parent) else {
            continue;
        };
        let Some(value) = relative.to_str() else {
            return Err(std::io::ErrorKind::InvalidData.into());
        };
        let value = value.replace('\\', "/");
        const PATH_ESCAPES: &percent_encoding::AsciiSet = &percent_encoding::CONTROLS
            .add(b' ')
            .add(b'%')
            .add(b'(')
            .add(b')')
            .add(b'#')
            .add(b'|')
            .add(b'<')
            .add(b'>');
        let escaped = percent_encoding::utf8_percent_encode(&value, PATH_ESCAPES).to_string();
        // Inline and reference destinations both borrow directly from the projected document.
        let start = target.as_ptr().addr() - document.text().as_ptr().addr();
        edits.insert(start, (target.len(), escaped));
    }
    let mut text = source.to_string();
    for (start, (len, value)) in edits.into_iter().rev() {
        text.replace_range(start..start + len, &value);
    }
    Ok(text)
}

impl Hanji {
    pub(crate) fn save_copy_with_images(&mut self, path: PathBuf) -> std::io::Result<()> {
        let text = rebased_source(self.session.editor().source(), self.session.path(), &path)?;
        self.session.save_copy(path, text)?;
        self.clear_image_layout();
        self.clear_selection_tracking();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rebase_inline_and_shared_image_paths_only_once() {
        let source = "![chart|320](assets/a%20b.png \"Label\")\n![a][pic] ![b][pic]\n[pic]: image.png\n`![](a.png)`\n![](https://example.org/p)";
        let result = rebased_source(
            source,
            Path::new("/notes/old/page.md"),
            Path::new("/notes/new/copy.md"),
        )
        .unwrap();
        assert_eq!(
            result,
            source
                .replace("assets/", "../old/assets/")
                .replace("image.png", "../old/image.png")
        );
    }
}
