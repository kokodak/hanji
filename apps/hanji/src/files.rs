use super::*;
use gpui::{ScrollStrategy, Task, UniformListScrollHandle, uniform_list};

#[derive(Default)]
pub(super) struct Files {
    pub root: Option<PathBuf>,
    pub entries: Vec<MarkdownFile>,
    scroll: UniformListScrollHandle,
    stale: bool,
    scan: Option<Task<()>>,
    error: Option<String>,
}

impl Files {
    pub fn set_root(&mut self, root: Option<PathBuf>) {
        if self.root != root {
            // Dropping the previous task prevents late results replacing this folder.
            *self = Self {
                root,
                stale: true,
                ..Self::default()
            };
        }
    }

    pub fn reveal(&mut self, path: &Path) {
        if let Some(row) = self.entries.iter().position(|entry| entry.path == path) {
            self.scroll.scroll_to_item(row, ScrollStrategy::Center);
        }
    }

    fn message(&self) -> Option<&str> {
        if self.root.is_none() {
            Some("Choose a Markdown file or folder.")
        } else if let Some(error) = &self.error {
            Some(error)
        } else if self.entries.is_empty() {
            Some(if self.scan.is_some() {
                "Reading folder…"
            } else {
                "No Markdown files found."
            })
        } else {
            None
        }
    }
}

impl Hanji {
    pub(super) fn refresh_files(&mut self, cx: &mut Context<Self>) {
        self.files.stale = true;
        self.ensure_files(cx);
    }

    pub(super) fn ensure_files(&mut self, cx: &mut Context<Self>) {
        if !self.file_browser_visible || !self.files.stale || self.files.scan.is_some() {
            return;
        }
        let Some(root) = self.files.root.clone() else {
            return;
        };
        self.files.stale = false;
        self.files.error = None;
        let scan = cx
            .background_executor()
            .spawn(async move { markdown_files_in(&root) });
        self.files.scan = Some(cx.spawn(async move |editor, cx| {
            let result = scan.await;
            let _ = editor.update(cx, |editor, cx| {
                let files = &mut editor.files;
                files.scan = None;
                match result {
                    Ok(entries) => {
                        if entries != files.entries {
                            let current = editor.session.path();
                            let reveal = !files.entries.iter().any(|entry| entry.path == current);
                            files.entries = entries;
                            if reveal {
                                files.reveal(current);
                            }
                        }
                        // An activation or save during a scan requests just one follow-up.
                        editor.ensure_files(cx);
                    }
                    Err(error) => {
                        files.entries.clear();
                        files.error = Some(format!("Could not read folder: {error}"));
                        files.stale = true;
                    }
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn update_file_browser_root_for_session(&mut self) {
        let path = self.session.path();
        if is_scratch_document_path(path) {
            return;
        }
        if !self
            .files
            .root
            .as_ref()
            .is_some_and(|root| path.starts_with(root))
        {
            self.files.set_root(file_browser_root_for_document(path));
        }
    }

    pub(super) fn show_file_browser(&mut self, window: &Window, cx: &mut Context<Self>) {
        self.file_browser_visible = true;
        self.ensure_files(cx);
        self.files.reveal(self.session.path());
        self.animate_file_browser_width(window, cx);
        cx.notify();
    }

    fn select_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.open_local_document(path, OpenSource::Sidebar, window, cx);
    }

    fn render_file_row(&self, row: usize, cx: &mut Context<Self>) -> gpui::Stateful<gpui::Div> {
        let file = &self.files.entries[row];
        let path = file.path.clone();
        navigation::file_link(file, path == self.session.path()).on_click(cx.listener(
            move |editor, _, window, cx| {
                editor.select_file(path.clone(), window, cx);
            },
        ))
    }

    pub(super) fn render_file_browser(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let count = self.files.entries.len();
        let mut panel = div().flex().flex_col().flex_1().min_h(px(0.)).child(
            div()
                .flex()
                .mb(px(14.))
                .child(navigation::link("Open", OpenDocument)),
        );
        if let Some(root) = self.files.root.as_deref() {
            let name = folder_label(root);
            panel = panel.child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(14.))
                    .mb(px(6.))
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(format!("{}/", name.trim_end_matches('/'))),
            );
        }
        if let Some(message) = self.files.message() {
            return panel.child(div().text_color(rgb(0x6b7280)).child(message.to_owned()));
        }
        panel.child(
            uniform_list(
                "file-browser-files",
                count,
                cx.processor(|editor, rows: Range<usize>, _, cx| {
                    rows.map(|row| editor.render_file_row(row, cx)).collect()
                }),
            )
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .track_scroll(self.files.scroll.clone()),
        )
    }
}
