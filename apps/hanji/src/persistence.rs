use super::*;
use hanji_storage::Recovery;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Persistence {
    draft: Option<Arc<Recovery>>,
    checkpoint: Option<u64>,
    pub(super) autosave: bool,
    pub(super) external: bool,
    pub(super) last_change: Option<Instant>,
    observed: Option<Option<(SystemTime, u64)>>,
}

fn recovery_root() -> Option<PathBuf> {
    let home = PathBuf::from(env::var_os("HOME")?);
    #[cfg(target_os = "macos")]
    return Some(home.join("Library/Application Support/Hanji/Recovery"));
    #[cfg(not(target_os = "macos"))]
    Some(home.join(".local/state/hanji/recovery"))
}

impl Hanji {
    pub(super) fn start_persistence(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(root) = recovery_root() {
            self.persistence.draft = Recovery::create(&root).ok().map(Arc::new);
            if let Ok(Some((draft, session))) = Recovery::latest(&root) {
                let answer = window.prompt(
                    PromptLevel::Warning,
                    "Recover unsaved changes?",
                    Some(&document_path_label(session.path())),
                    &[
                        PromptButton::ok("Recover"),
                        PromptButton::cancel("Later"),
                        PromptButton::new("Discard Draft"),
                    ],
                    cx,
                );
                cx.spawn_in(window, async move |view, cx| {
                    let choice = answer.await;
                    let _ = view.update_in(cx, |editor, window, cx| match choice {
                        Ok(0) if !editor.session.is_dirty() => {
                            editor.replace_session(session, window, cx);
                            editor.persistence.draft = Some(Arc::new(draft));
                            editor.persistence.checkpoint = Some(editor.session.revision());
                            editor.status_message =
                                Some("Recovered draft. Save to keep changes.".into());
                        }
                        Ok(2) => {
                            if draft.clear().is_err() {
                                editor.status_message = Some("Could not remove draft.".into());
                                cx.notify();
                            }
                        }
                        _ => {}
                    });
                })
                .detach();
            }
        }
        if self.persistence.draft.is_none() {
            self.status_message = Some("Draft recovery unavailable.".into());
        }
        cx.spawn_in(window, async move |view, cx| {
            loop {
                Timer::after(Duration::from_secs(1)).await;
                let Ok(job) = view.update_in(cx, |editor, window, cx| {
                    editor.poll_file(window, cx);
                    editor.checkpoint(cx)
                }) else {
                    break;
                };
                if let Some(job) = job
                    && let Err(error) = job.await
                {
                    let _ = view.update_in(cx, |editor, _, cx| {
                        editor.persistence.checkpoint = None;
                        editor.status_message = Some(format!("Draft recovery failed: {error}"));
                        cx.notify();
                    });
                }
            }
        })
        .detach();
    }

    fn checkpoint(&mut self, cx: &mut Context<Self>) -> Option<gpui::Task<std::io::Result<()>>> {
        let draft = self.persistence.draft.as_ref()?;
        if self.persistence.checkpoint == Some(self.session.revision())
            || !self.session.is_dirty()
            || self.marked_range.is_some()
        {
            return None;
        }
        let write = match draft.checkpoint(&self.session) {
            Ok(write) => write,
            Err(e) => {
                self.status_message = Some(format!("Draft recovery failed: {e}"));
                cx.notify();
                return None;
            }
        };
        self.persistence.checkpoint = Some(self.session.revision());
        Some(cx.background_executor().spawn(async move { write() }))
    }

    pub(super) fn clear_recovery(&mut self) {
        if self.persistence.checkpoint.take().is_some()
            && let Some(journal) = &self.persistence.draft
            && journal.clear().is_err()
        {
            self.status_message = Some("Could not remove recovery draft.".into());
        }
    }
}

impl Persistence {
    pub(super) fn reset_watch(&mut self) {
        self.external = false;
        self.observed = None;
        self.last_change = None;
    }
}

impl Hanji {
    pub(super) fn toggle_autosave(
        &mut self,
        _: &ToggleAutosave,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.persistence.autosave = !self.persistence.autosave;
        self.persistence.last_change = Some(Instant::now());
        self.status_message = Some(
            if self.persistence.autosave {
                "Auto Save on for saved documents."
            } else {
                "Auto Save off."
            }
            .into(),
        );
        cx.notify();
    }

    pub(super) fn poll_file(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.session.on_disk() || self.pending_prompt {
            return;
        }
        let stamp = std::fs::metadata(self.session.path())
            .ok()
            .and_then(|m| Some((m.modified().ok()?, m.len())));
        if self.persistence.observed != Some(stamp) {
            self.persistence.observed = Some(stamp);
            let changed = self.session.disk_changed().unwrap_or(true);
            if self.persistence.external != changed {
                self.persistence.external = changed;
                self.status_message =
                    changed.then(|| "Reload from Disk or Save As to keep a copy.".into());
                cx.notify();
            }
        }
        if self.persistence.autosave
            && !self.persistence.external
            && self.marked_range.is_none()
            && self.session.is_dirty()
            && self
                .persistence
                .last_change
                .is_some_and(|t| t.elapsed() >= Duration::from_secs(2))
        {
            self.persistence.last_change = None;
            self.save(&Save, window, cx);
            if self.session.is_dirty() {
                self.persistence.autosave = false;
            }
        }
    }

    pub(super) fn reload_document(
        &mut self,
        _: &ReloadDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.session.on_disk() {
            return;
        }
        let revision = self.session.revision();
        let path = self.session.path().to_owned();
        let prompt = self.session.is_dirty().then(|| {
            window.prompt(
                PromptLevel::Warning,
                "Discard unsaved changes and reload?",
                Some(&document_path_label(&path)),
                &[PromptButton::cancel("Cancel"), PromptButton::new("Reload")],
                cx,
            )
        });
        cx.spawn_in(window, async move |view, cx| {
            if let Some(prompt) = prompt
                && !matches!(prompt.await, Ok(1))
            {
                return;
            }
            let _ = view.update_in(cx, |v, window, cx| {
                if v.session.path() != path || v.session.revision() != revision {
                    return;
                }
                match DocumentSession::open(path) {
                    Ok(mut session) => {
                        session.set_source_mode(v.session.editor().source_mode());
                        v.replace_session(session, window, cx);
                    }
                    Err(e) => {
                        v.status_message = Some(format!("Reload failed: {e}"));
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }
}
