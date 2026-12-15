use super::*;
use file_browser::{Entry, FileTree};
use gpui::{Entity, ScrollStrategy, Task, UniformListScrollHandle, uniform_list};

#[derive(Default)]
pub(super) struct Files {
    pub root: Option<PathBuf>,
    pub entries: Vec<MarkdownFile>,
    pub tree: FileTree,
    scroll: UniformListScrollHandle,
    stale: bool,
    scan: Option<Task<()>>,
    error: Option<String>,
    filter: Option<FileFilter>,
}

struct FileFilter {
    input: Entity<field::Field>,
    query: String,
    matches: Vec<usize>,
    selected: usize,
    was_hidden: bool,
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

    fn refilter(&mut self) {
        if let Some(filter) = &mut self.filter {
            filter.matches = file_browser::matching_files(&self.entries, &filter.query);
            filter.selected = 0;
            self.scroll.scroll_to_item_strict(0, ScrollStrategy::Top);
        }
    }

    pub fn reveal(&mut self, path: &Path) {
        if self.filter.is_none()
            && let Some(root) = self.root.as_deref()
            && let Some(index) = self.entries.iter().position(|entry| entry.path == path)
            && let Some(row) = self.tree.reveal(root, path, index)
        {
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
        } else if self.filter.as_ref().is_some_and(|f| f.matches.is_empty()) {
            Some("No matches.")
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
        let scan = cx.background_executor().spawn(async move {
            markdown_files_in(&root).map(|entries| {
                let tree = FileTree::new(&root, &entries);
                (root, entries, tree)
            })
        });
        self.files.scan = Some(cx.spawn(async move |editor, cx| {
            let result = scan.await;
            let _ = editor.update(cx, |editor, cx| {
                let files = &mut editor.files;
                files.scan = None;
                match result {
                    Ok((root, entries, mut tree)) => {
                        if entries != files.entries {
                            let current = editor.session.path();
                            let reveal = !files.entries.iter().any(|entry| entry.path == current);
                            tree.retain_expansion(&root, &mut files.tree);
                            files.tree = tree;
                            files.entries = entries;
                            files.refilter();
                            if reveal {
                                files.reveal(current);
                            }
                        }
                        // An activation or save during a scan requests just one follow-up.
                        editor.ensure_files(cx);
                    }
                    Err(error) => {
                        files.entries.clear();
                        files.tree = FileTree::default();
                        files.refilter();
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

    pub(super) fn find_file(&mut self, _: &FindFile, window: &mut Window, cx: &mut Context<Self>) {
        if self.files.root.is_none() {
            self.open_document(&OpenDocument, window, cx);
            return;
        }
        self.search = None;
        if self.files.filter.is_none() {
            let input = cx.new(field::Field::file_filter);
            cx.observe(&input, |editor, input, cx| {
                let Some(filter) = &mut editor.files.filter else {
                    return;
                };
                let query = input.read(cx).value();
                if filter.input == input && filter.query != query {
                    filter.query = query.to_owned();
                    editor.files.refilter();
                    cx.notify();
                }
            })
            .detach();
            self.files.filter = Some(FileFilter {
                input,
                query: String::new(),
                matches: Vec::new(),
                selected: 0,
                was_hidden: !self.file_browser_visible,
            });
            self.files.refilter();
            self.show_file_browser(window, cx);
        }
        self.files
            .filter
            .as_ref()
            .unwrap()
            .input
            .update(cx, |field, cx| field.select_all(window, cx));
    }

    pub(super) fn dismiss_file_filter(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(filter) = self.files.filter.take() else {
            return false;
        };
        window.focus(&self.focus_handle);
        if filter.was_hidden {
            self.file_browser_visible = false;
            self.animate_file_browser_width(window, cx);
        } else {
            self.files.reveal(self.session.path());
        }
        cx.notify();
        true
    }

    fn step_file(&mut self, direction: isize, cx: &mut Context<Self>) {
        let Some(filter) = &mut self.files.filter else {
            return;
        };
        let count = filter.matches.len();
        if count == 0 {
            return;
        }
        filter.selected =
            (filter.selected as isize + direction).rem_euclid(count as isize) as usize;
        self.files
            .scroll
            .scroll_to_item(filter.selected, ScrollStrategy::Center);
        cx.notify();
    }

    fn select_file(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.dismiss_file_filter(window, cx);
        self.open_local_document(path, OpenSource::Sidebar, window, cx);
    }

    fn accept_file(&mut self, _: &AcceptFile, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(filter) = &self.files.filter
            && let Some(index) = filter.matches.get(filter.selected)
        {
            self.select_file(self.files.entries[*index].path.clone(), window, cx);
        }
    }

    fn render_file_row(
        &self,
        row: usize,
        width: Pixels,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let (index, depth, selected) = if let Some(filter) = &self.files.filter {
            (filter.matches[row], 0, filter.selected == row)
        } else {
            let (depth, entry) = &self.files.tree.rows[row];
            match entry {
                Entry::Folder(path) => {
                    let open = self.files.tree.is_open(path);
                    let folder = path.clone();
                    return navigation::folder_link(path, open, *depth, width).on_click(
                        cx.listener(move |editor, _, _, cx| {
                            if let Some(root) = editor.files.root.as_deref() {
                                editor.files.tree.toggle(root, folder.clone());
                                cx.notify();
                            }
                        }),
                    );
                }
                Entry::File(index) => (*index, *depth, false),
            }
        };
        let file = &self.files.entries[index];
        let path = file.path.clone();
        let label = if self.files.filter.is_some() {
            file.label.clone()
        } else {
            file.label
                .rsplit('/')
                .next()
                .unwrap_or(&file.label)
                .to_owned()
        };
        navigation::file_link(
            file,
            label,
            path == self.session.path(),
            depth,
            width,
            window,
        )
        .when(selected, |row| {
            row.debug_selector(|| format!("selected-file:{}", file.label))
                .bg(rgb(0xe7f4e9))
        })
        .on_click(cx.listener(move |editor, _, window, cx| {
            editor.select_file(path.clone(), window, cx);
        }))
    }

    pub(super) fn render_file_browser(
        &self,
        width: Pixels,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let count = self
            .files
            .filter
            .as_ref()
            .map_or(self.files.tree.rows.len(), |f| f.matches.len());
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
        if let Some(filter) = &self.files.filter {
            panel = panel.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .mb_2()
                    .on_action(
                        cx.listener(|editor, _: &PreviousFile, _, cx| editor.step_file(-1, cx)),
                    )
                    .on_action(cx.listener(|editor, _: &NextFile, _, cx| editor.step_file(1, cx)))
                    .on_action(cx.listener(Self::accept_file))
                    .child(div().text_color(rgb(MARKDOWN_MARKER_COLOR)).child("/"))
                    .child(filter.input.clone())
                    .child(navigation::link("Esc", CloseSearch)),
            );
        }
        if let Some(message) = self.files.message() {
            return panel.child(div().text_color(rgb(0x6b7280)).child(message.to_owned()));
        }
        panel.child(
            uniform_list(
                "file-browser-files",
                count,
                cx.processor(move |editor, rows: Range<usize>, window, cx| {
                    rows.map(|row| editor.render_file_row(row, width, window, cx))
                        .collect()
                }),
            )
            .flex_1()
            .w_full()
            .min_h(px(0.))
            .track_scroll(self.files.scroll.clone()),
        )
    }
}
