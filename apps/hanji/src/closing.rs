use super::*;

pub(super) enum DocumentAction {
    New,
    Open(PathBuf, OpenSource),
    Close { quit: bool },
}

impl DocumentAction {
    fn prompt(&self) -> &'static str {
        match self {
            Self::New => "Save changes before creating a new document?",
            Self::Open(..) => "Save changes before opening another file?",
            Self::Close { .. } => "Save changes before closing?",
        }
    }
}

impl Hanji {
    pub(super) fn quit(&mut self, _: &Quit, window: &mut Window, cx: &mut Context<Self>) {
        self.confirm_close(true, window, cx);
    }

    pub(super) fn close_document(
        &mut self,
        _: &CloseDocument,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_close(false, window, cx);
    }

    pub(super) fn finish_action(
        &mut self,
        action: DocumentAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match action {
            DocumentAction::New => self.replace_session(new_scratch_session(), window, cx),
            DocumentAction::Open(path, source) => {
                self.open_confirmed_document(path, source, window, cx)
            }
            DocumentAction::Close { quit } => {
                self.clear_recovery();
                if quit {
                    cx.quit();
                } else {
                    window.remove_window();
                }
            }
        }
    }

    pub(super) fn confirm_close(
        &mut self,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.confirm_action(DocumentAction::Close { quit }, window, cx);
    }

    pub(super) fn confirm_action(
        &mut self,
        action: DocumentAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.pending_prompt {
            return;
        }
        if !self.session.is_dirty() {
            self.finish_action(action, window, cx);
            return;
        }
        self.pending_prompt = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            action.prompt(),
            Some(&document_path_label(self.session.path())),
            &[
                PromptButton::ok("Save"),
                PromptButton::cancel("Cancel"),
                PromptButton::new("Discard"),
            ],
            cx,
        );
        cx.spawn_in(window, async move |editor, cx| {
            let choice = answer.await;
            let _ = editor.update_in(cx, |editor, window, cx| {
                editor.pending_prompt = false;
                match choice {
                    Ok(0) if is_scratch_document_path(editor.session.path()) => {
                        editor.choose_save_path(Some(action), window, cx);
                    }
                    Ok(0) => {
                        editor.save(&Save, window, cx);
                        if !editor.session.is_dirty() {
                            editor.finish_action(action, window, cx);
                        }
                    }
                    Ok(2) => editor.finish_action(action, window, cx),
                    _ => {}
                }
            });
        })
        .detach();
    }
}
