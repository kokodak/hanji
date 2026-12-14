mod paths;
mod remote;
mod resize;
pub(super) use resize::Resize;
use resize::Sizing;

use super::*;
use gpui::{Asset, RenderImage, Size};
use hanji_markdown::{MarkdownInline, ProjectedInline, ProjectedVisibleSegment};
pub(super) use remote::RemoteImages;
use reqwest::Url;
use std::{collections::HashMap, fs, io::Read, rc::Rc, sync::Arc};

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
            decode(fs::File::open(path).ok()?)
        }
    }
}

fn decode(reader: impl Read) -> Option<Arc<RenderImage>> {
    let mut bytes = Vec::new();
    reader.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > MAX_BYTES {
        return None;
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        reader.format()?,
        image::ImageFormat::Png
            | image::ImageFormat::Jpeg
            | image::ImageFormat::Gif
            | image::ImageFormat::WebP
            | image::ImageFormat::Bmp
            | image::ImageFormat::Tiff
    ) {
        return None;
    }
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

#[derive(Debug, PartialEq, Eq)]
enum Source {
    Local(PathBuf),
    Remote(Url),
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

fn sources(session: &DocumentSession, cache: &RemoteImages) -> Vec<(usize, Source)> {
    let doc = session.editor();
    if doc.source_mode() || !doc.source().contains("![") {
        return Vec::new();
    }
    let projection = doc.cached_projection();
    projection
        .lines()
        .iter()
        .flat_map(|l| &l.inlines)
        .filter_map(|inline| {
            let MarkdownInline::Image { markers } = inline.kind else {
                return None;
            };
            let url = projection
                .reference_destination(inline.content_range.start)
                .unwrap_or(&doc.source()[markers.destination.start..markers.destination.end]);
            let source = if let Some(url) = remote::destination(url) {
                // A generated closing parenthesis can make a partially typed URL look complete.
                let caret = doc.selection().head();
                if (markers.destination.start..=markers.destination.end).contains(&caret)
                    && !cache.contains(&url)
                {
                    return None;
                }
                Source::Remote(url)
            } else {
                Source::Local(preview_path(session.path(), url)?)
            };
            Some((inline.source_range.start, source))
        })
        .collect()
}

pub(super) enum Image {
    Ready(Arc<RenderImage>),
    Message(String, Option<Url>),
}

pub(super) type LoadedImages = HashMap<usize, Image>;

pub(super) fn load(
    editor: &gpui::Entity<Hanji>,
    window: &mut Window,
    cx: &mut App,
) -> LoadedImages {
    let view = editor.read(cx);
    let sources = sources(&view.session, &view.remote_images);
    if sources
        .iter()
        .any(|(_, source)| matches!(source, Source::Remote(_)))
    {
        editor.update(cx, |editor, cx| editor.load_remote_images(&sources, cx));
    }
    sources
        .into_iter()
        .map(|(offset, source)| {
            let image = match source {
                Source::Local(path) => match window.use_asset::<LocalImage>(&path, cx) {
                    Some(Some(data)) => Image::Ready(data),
                    Some(None) => Image::Message("Image unavailable".into(), None),
                    None => Image::Message("Loading image…".into(), None),
                },
                Source::Remote(url) => editor.read(cx).remote_images.preview(url),
            };
            (offset, image)
        })
        .collect()
}

#[derive(Clone)]
pub(super) struct Hitbox {
    pub bounds: Bounds<Pixels>,
    pub range: TextRange,
    pub request: Option<Url>,
    sizing: Option<Sizing>,
}

#[derive(Clone)]
enum Content {
    Raster(Arc<RenderImage>),
    Label(Rc<gpui::WrappedLine>, Option<Url>),
}

#[derive(Clone)]
pub(super) struct Preview {
    pub range: TextRange,
    pub hidden_source: bool,
    selected: bool,
    resizing: bool,
    sizing: Option<Sizing>,
    content: Content,
    pub size: Size<Pixels>,
}

const LABEL_HEIGHT: f32 = 20.;
const LABEL_PADDING: f32 = 10.;

impl Preview {
    pub fn new(
        inline: &ProjectedInline<'_>,
        editor: &Hanji,
        image: &Image,
        width: Pixels,
        window: &Window,
    ) -> Self {
        let range = inline.source_range;
        let selection = editor.session.editor().selection().range();
        let draft = editor
            .image_resize
            .as_ref()
            .and_then(|r| r.width_for(range));
        let (content, size, sizing) = match image {
            Image::Ready(data) => {
                let size = data.size(0);
                let saved = inline.image_width();
                let suffix = saved
                    .map_or(TextRange::caret(inline.content_range.end), |(_, range)| {
                        range
                    });
                let sizing = Sizing::new(
                    size.width.0.max(1) as f32,
                    size.height.0.max(1) as f32,
                    f32::from(width),
                    suffix,
                );
                let width = draft.or_else(|| saved.map(|(value, _)| value as f32));
                (
                    Content::Raster(data.clone()),
                    sizing.size(width),
                    Some(sizing),
                )
            }
            Image::Message(text, request) => {
                let run = gpui::TextRun {
                    len: text.len(),
                    font: window.text_style().font(),
                    color: rgb(if request.is_some() {
                        0x23643a
                    } else {
                        0x6b7280
                    })
                    .into(),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                let available = (width - px(2. * LABEL_PADDING)).max(px(1.));
                let line = window
                    .text_system()
                    .shape_text(text.clone().into(), px(13.), &[run], Some(available), None)
                    .ok()
                    .and_then(|mut lines| lines.pop())
                    .unwrap_or_default();
                let size = line.size(px(LABEL_HEIGHT));
                (
                    Content::Label(Rc::new(line), request.clone()),
                    gpui::size(size.width + px(2. * LABEL_PADDING), size.height + px(8.)),
                    None,
                )
            }
        };
        let inside = |pos| range.start < pos && pos < range.end;
        Self {
            range,
            hidden_source: !inside(selection.start) && !inside(selection.end),
            selected: selection.start <= range.start && range.end <= selection.end,
            resizing: draft.is_some(),
            sizing,
            content,
            size,
        }
    }

    pub fn height(&self) -> Pixels {
        self.size.height + px(12.)
    }

    pub fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) -> Hitbox {
        let request = match &self.content {
            Content::Raster(data) => {
                let _ = window.paint_image(bounds, Default::default(), data.clone(), 0, false);
                None
            }
            Content::Label(line, request) => {
                let color = if request.is_some() {
                    0xeaf5ed
                } else {
                    0xf3f4f6
                };
                window.paint_quad(gpui::quad(
                    bounds,
                    px(6.),
                    rgb(color),
                    px(0.),
                    rgb(color),
                    gpui::BorderStyle::Solid,
                ));
                let origin = bounds.origin + point(px(LABEL_PADDING), px(4.));
                let _ = line.paint(
                    origin,
                    px(LABEL_HEIGHT),
                    gpui::TextAlign::Left,
                    None,
                    window,
                    cx,
                );
                request.clone()
            }
        };
        if self.selected || self.resizing {
            window.paint_quad(gpui::quad(
                bounds,
                px(0.),
                gpui::transparent_black(),
                px(2.),
                rgb(MARKDOWN_MARKER_COLOR),
                gpui::BorderStyle::Solid,
            ));
        }
        let hit = Hitbox {
            bounds,
            range: self.range,
            request,
            sizing: self.sizing,
        };
        let mouse = window.mouse_position();
        if self.sizing.is_some()
            && (self.selected
                || self.resizing
                || bounds_contains_point(bounds, mouse)
                || hit.on_handle(mouse))
        {
            resize::paint_handle(bounds, window);
        }
        hit
    }
}

pub(super) fn hide_preview_sources(
    segments: &mut Vec<ProjectedVisibleSegment<'_>>,
    previews: &[Preview],
) {
    if previews.is_empty() {
        return;
    }
    let mut hidden = previews.iter().filter(|p| p.hidden_source).peekable();
    let mut offset = 0;
    segments.retain_mut(|segment| {
        let range = segment.source_range;
        while hidden.peek().is_some_and(|p| p.range.end <= range.start) {
            hidden.next();
        }
        if hidden
            .peek()
            .is_some_and(|p| p.range.start <= range.start && range.end <= p.range.end)
        {
            return false;
        }
        segment.visible_range = TextRange::new(offset, offset + segment.source.len());
        offset = segment.visible_range.end;
        true
    });
}

impl Hanji {
    pub(super) fn clear_image_layout(&mut self) {
        self.last_images.clear();
        self.image_resize = None;
        self.hovered_image = None;
    }

    pub(super) fn image_at(&self, position: gpui::Point<Pixels>) -> Option<&Hitbox> {
        self.last_images
            .iter()
            .find(|hit| bounds_contains_point(hit.bounds, position))
    }

    pub(super) fn image_edge(&self, offset: usize, direction: isize) -> Option<usize> {
        self.last_images.iter().find_map(|hit| {
            if direction < 0 && offset == hit.range.end {
                Some(hit.range.start)
            } else if direction > 0 && offset == hit.range.start {
                Some(hit.range.end)
            } else {
                None
            }
        })
    }

    pub(super) fn select_adjacent_image(
        &mut self,
        direction: isize,
        cx: &mut Context<Self>,
    ) -> bool {
        let range = self.session.editor().selection().range();
        if range.is_empty()
            && let Some(end) = self.image_edge(range.start, direction)
        {
            self.select_from_anchor_to(range.start, end, None, cx);
            return true;
        }
        false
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
        let Source::Local(saved) = &sources(&session, &RemoteImages::default())[0].1 else {
            panic!("expected local asset")
        };
        assert_eq!(fs::read(saved).unwrap(), bytes.as_slice());
        fs::remove_file(saved).unwrap();
        fs::remove_dir(root.join("assets")).unwrap();
        fs::remove_dir(root).unwrap();
    }

    #[test]
    fn preview_stays_visible_during_edits_and_disappears_in_source_mode() {
        let mut s = DocumentSession::new("/notes/page.md", "Text ![a](./one%20two.png)");
        assert_eq!(
            sources(&s, &RemoteImages::default()),
            vec![(5, Source::Local(PathBuf::from("/notes/one two.png")))]
        );
        let expected = sources(&s, &RemoteImages::default());
        for selection in [
            TextSelection::caret(5),
            TextSelection::caret(6),
            TextSelection::caret(s.editor().source().find(')').unwrap() + 1),
            TextSelection::new(0, s.editor().len()),
        ] {
            s.set_selection(selection).unwrap();
            assert_eq!(sources(&s, &RemoteImages::default()), expected);
        }
        s.set_source_mode(true);
        assert!(sources(&s, &RemoteImages::default()).is_empty());
        for invalid in ["file:///bad.jpg", "//remote/a.jpg", "/tmp/a.jpg", "bad.md"] {
            assert!(preview_path(s.path(), invalid).is_none());
        }
    }
}
