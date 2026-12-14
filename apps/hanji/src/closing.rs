use super::*;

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

    pub(super) fn finish_close(quit: bool, window: &mut Window, cx: &mut Context<Self>) {
        if quit {
            cx.quit();
        } else {
            window.remove_window();
        }
    }

    pub(super) fn confirm_close(
        &mut self,
        quit: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.closing {
            return;
        }
        if !self.session.is_dirty() {
            Self::finish_close(quit, window, cx);
            return;
        }
        self.closing = true;
        let answer = window.prompt(
            PromptLevel::Warning,
            "Save changes before closing?",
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
                editor.closing = false;
                match choice {
                    Ok(0) if is_scratch_document_path(editor.session.path()) => {
                        editor.choose_save_path(Some(quit), window, cx);
                    }
                    Ok(0) => {
                        editor.save(&Save, window, cx);
                        if !editor.session.is_dirty() {
                            Self::finish_close(quit, window, cx);
                        }
                    }
                    Ok(2) => {
                        editor.clear_recovery();
                        Self::finish_close(quit, window, cx)
                    }
                    _ => {}
                }
            });
        })
        .detach();
    }
}
