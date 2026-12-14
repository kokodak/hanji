use super::*;
use gpui::{Asset, RenderImage, Size};
use hanji_markdown::MarkdownInline;
use std::{collections::HashMap, fs, sync::Arc};

const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_PIXELS: u64 = 20_000_000;

struct LocalImage;

impl Asset for LocalImage {
    type Source = PathBuf;
    type Output = Option<Arc<RenderImage>>;

    fn load(path: PathBuf, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move {
            let info = fs::metadata(&path).ok()?;
            if !info.is_file() || info.len() > MAX_BYTES {
                return None;
            }
            let mut reader = image::ImageReader::open(path)
                .ok()?
                .with_guessed_format()
                .ok()?;
            let mut limits = image::Limits::default();
            limits.max_alloc = Some(MAX_PIXELS * 4);
            limits.max_image_height = Some(8192);
            limits.max_image_width = Some(8192);
            reader.limits(limits);
            let decoded = reader.decode().ok()?;
            if u64::from(decoded.width()) * u64::from(decoded.height()) > MAX_PIXELS {
                return None;
            }
            let mut rgba = if decoded.width() > 1600 || decoded.height() > 960 {
                decoded.thumbnail(1600, 960)
            } else {
                decoded
            }
            .into_rgba8();
            for pixel in rgba.pixels_mut() {
                pixel.0.swap(0, 2);
            }
            Some(Arc::new(RenderImage::new(vec![image::Frame::new(rgba)])))
        }
    }
}

fn preview_path(document: &Path, destination: &str) -> Option<PathBuf> {
    if is_scratch_document_path(document) {
        return None;
    }
    let path = navigation::relative_path(destination)?;
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    if !matches!(
        ext.as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff"
    ) {
        return None;
    }
    Some(document.with_file_name(path))
}

fn sources(session: &DocumentSession) -> Vec<(usize, PathBuf)> {
    let doc = session.editor();
    if doc.source_mode() || !doc.source().contains("![") {
        return Vec::new();
    }
    let selection = doc.selection().range();
    doc.projection()
        .lines()
        .iter()
        .flat_map(|l| &l.inlines)
        .filter_map(|inline| {
            let MarkdownInline::Image { markers } = inline.kind else {
                return None;
            };
            let r = inline.source_range;
            if selection.is_empty() && (r.start..=r.end).contains(&selection.start)
                || selection.start < r.end && selection.end > r.start
            {
                return None;
            }
            let path = preview_path(
                session.path(),
                &doc.source()[markers.destination.start..markers.destination.end],
            )?;
            Some((r.start, path))
        })
        .collect()
}

pub(super) type LoadedImages = HashMap<usize, Arc<RenderImage>>;
pub(super) fn load(
    editor: &gpui::Entity<Hanji>,
    window: &mut Window,
    cx: &mut App,
) -> LoadedImages {
    sources(&editor.read(cx).session)
        .into_iter()
        .filter_map(|(offset, path)| {
            let data = window.use_asset::<LocalImage>(&path, cx)??;
            Some((offset, data))
        })
        .collect()
}

#[derive(Clone)]
pub(super) struct Preview {
    pub offset: usize,
    pub data: Arc<RenderImage>,
    pub size: Size<Pixels>,
}

impl Preview {
    pub fn new(offset: usize, data: &Arc<RenderImage>, width: Pixels) -> Self {
        let size = data.size(0);
        let w = size.width.0.max(1) as f32;
        let h = size.height.0.max(1) as f32;
        let scale = 1_f32.min(f32::from(width) / w).min(320. / h);
        Self {
            offset,
            data: data.clone(),
            size: gpui::size(px(w * scale), px(h * scale)),
        }
    }
    pub fn height(&self) -> Pixels {
        self.size.height + px(12.)
    }
}

fn import_image(document: &Path, bytes: &[u8]) -> Result<String, String> {
    if is_scratch_document_path(document) {
        return Err("Save this document before adding images.".into());
    }
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Image exceeds 32 MiB.".into());
    }
    use image::ImageFormat::*;
    let extension = match image::guess_format(bytes) {
        Ok(Png) => "png",
        Ok(Jpeg) => "jpg",
        Ok(WebP) => "webp",
        Ok(Gif) => "gif",
        Ok(Bmp) => "bmp",
        Ok(Tiff) => "tiff",
        _ => return Err("Unsupported image type.".into()),
    };
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .into_dimensions()
        .map_err(|_| "Invalid image.".to_string())?;
    if width > 8192 || height > 8192 || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err("Image dimensions are too large.".into());
    }
    let path = hanji_storage::store_image(document, extension, bytes)
        .map_err(|e| format!("Could not save image: {e}"))?;
    Ok(format!(
        "![Image]({})",
        path.to_string_lossy().replace('\\', "/")
    ))
}

impl Hanji {
    pub(super) fn paste_image(
        &mut self,
        bytes: &[u8],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let range = self.snap_table_caret_range(self.selected_range());
        match import_image(self.session.path(), bytes) {
            Ok(markdown) => {
                self.marked_range = None;
                self.apply_text_input(
                    TextInput::literal(markdown).replacing(TextRange::new(range.start, range.end)),
                    "Could not insert image.",
                    window,
                    cx,
                );
            }
            Err(message) => {
                self.status_message = Some(message);
                cx.notify();
            }
        }
    }

    pub(super) fn drop_images(
        &mut self,
        files: &gpui::ExternalPaths,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.index_for_mouse_position(window.mouse_position());
        let range = self.snap_table_caret_range(offset..offset);
        let mut images = Vec::new();
        let mut failure = None;
        for path in files.paths() {
            let result = fs::metadata(path)
                .ok()
                .filter(|m| m.is_file() && m.len() <= MAX_BYTES)
                .and_then(|_| fs::read(path).ok())
                .ok_or_else(|| "Choose an image up to 32 MiB.".to_string())
                .and_then(|data| import_image(self.session.path(), &data));
            match result {
                Ok(image) => images.push(image),
                Err(error) => failure = Some(error),
            }
        }
        if !images.is_empty() {
            window.focus(&self.focus_handle);
            self.marked_range = None;
            self.apply_text_input(
                TextInput::literal(
                    images.join(hanji_core::line_ending(self.session.editor().source())),
                )
                .replacing(TextRange::caret(range.start)),
                "Could not insert images.",
                window,
                cx,
            );
        }
        if let Some(error) = failure {
            self.status_message = Some(error);
            cx.notify();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_import_requires_a_document_and_valid_raster_data() {
        let doc = new_scratch_session();
        assert!(import_image(doc.path(), b"").unwrap_err().contains("Save"));
        let root = env::temp_dir().join(format!("hanji-import-{}", process::id()));
        fs::create_dir_all(&root).unwrap();
        let path = root.join("notes.md");
        assert!(import_image(&path, b"plain text").is_err());
        assert!(!root.join("assets").exists());
        let bytes = include_bytes!("../../../site/assets/hanji-icon.png");
        let markdown = import_image(&path, bytes).unwrap();
        let mut session = DocumentSession::new(&path, format!("Text {markdown}"));
        session.set_selection(TextSelection::caret(0)).unwrap();
        let saved = &sources(&session)[0].1;
        assert_eq!(fs::read(saved).unwrap(), bytes.as_slice());
        fs::remove_file(saved).unwrap();
        fs::remove_dir(root.join("assets")).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn preview_uses_only_relative_local_files_outside_the_active_range() {
        let mut s = DocumentSession::new(
            "/notes/page.md",
            "Text ![a](./one%20two.png) ![](https://example.com/a.png)",
        );
        assert_eq!(sources(&s), vec![(5, PathBuf::from("/notes/one two.png"))]);
        s.set_selection(TextSelection::caret(6)).unwrap();
        assert!(sources(&s).is_empty());
        s.set_selection(TextSelection::caret(0)).unwrap();
        s.set_source_mode(true);
        assert!(sources(&s).is_empty());
        for invalid in ["file:///bad.jpg", "//remote/a.jpg", "/tmp/a.jpg", "bad.md"] {
            assert!(preview_path(s.path(), invalid).is_none());
        }
    }
}
