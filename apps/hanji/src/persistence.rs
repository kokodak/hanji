use super::*;
use hanji_storage::Recovery;
use std::sync::Arc;

#[derive(Default)]
pub(super) struct Persistence {
    draft: Option<Arc<Recovery>>,
    checkpoint: Option<u64>,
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
                let Ok(job) = view.update_in(cx, |editor, _, cx| editor.checkpoint(cx)) else {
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
