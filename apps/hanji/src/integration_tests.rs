use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};

fn editor_window<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
) -> (Entity<Hanji>, &'a mut VisualTestContext) {
    cx.update(configure_app_actions);
    let session = DocumentSession::new(new_scratch_session().path(), source);
    let (view, cx) = cx.add_window_view(|_, cx| Hanji::new(session, cx));
    cx.update(|window, cx| {
        window.focus(&view.read(cx).focus_handle);
        window.activate_window();
    });
    cx.run_until_parked();
    (view, cx)
}

#[gpui::test]
fn search_fields_route_text_and_replace_all_is_one_undo(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "one two one");
    cx.simulate_keystrokes("cmd-alt-f");
    cx.simulate_input("one");
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().selection().range(),
            TextRange::new(0, 3)
        );
    });
    cx.simulate_keystrokes("enter");
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().selection().range(),
            TextRange::new(8, 11)
        );
    });
    cx.simulate_keystrokes("shift-enter");
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().selection().range(),
            TextRange::new(0, 3)
        );
    });
    cx.simulate_keystrokes("tab");
    cx.simulate_input("new");
    cx.dispatch_action(ReplaceAll);
    cx.simulate_keystrokes("escape");
    view.update(cx, |view, _| {
        assert!(view.search.is_none());
        assert_eq!(view.session.editor().source(), "new two new");
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), "one two one");
        assert!(!view.session.is_dirty());
    });
}

#[gpui::test]
fn canceling_close_and_quit_keeps_unsaved_changes(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "note");
    cx.simulate_keystrokes("cmd-right");
    cx.simulate_input("s");
    for shortcut in ["cmd-w", "cmd-q"] {
        cx.simulate_keystrokes(shortcut);
        assert!(cx.has_pending_prompt());
        cx.simulate_prompt_answer("Cancel");
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert!(!view.closing);
            assert!(view.session.is_dirty());
            assert_eq!(view.session.editor().source(), "notes");
        });
    }
}

#[gpui::test]
fn link_navigation_and_view_shortcuts_leave_the_source_unchanged(cx: &mut TestAppContext) {
    let source = "# Title\n[Go](#details)\n## Details";
    let (view, cx) = editor_window(cx, source);
    let target = view.update(cx, |view, _| view.last_link_hitboxes[0].bounds.center());
    cx.simulate_click(target, Default::default());
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().selection().head(),
            source.find("##").unwrap()
        );
    });
    cx.simulate_keystrokes("cmd-shift-o cmd-shift-m");
    view.update(cx, |view, _| {
        assert!(view.outline_visible);
        assert!(view.session.editor().source_mode());
        assert!(view.last_link_hitboxes.is_empty());
        assert!(!view.session.is_dirty());
    });
}

#[gpui::test]
fn canceling_save_as_during_close_leaves_the_editor_ready_to_type(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "note");
    cx.simulate_keystrokes("cmd-right s cmd-w");
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    assert!(cx.did_prompt_for_new_path());
    cx.simulate_new_path_selection(|_| None);
    cx.run_until_parked();
    cx.simulate_input("!");
    view.update(cx, |view, _| {
        assert!(view.session.is_dirty());
        assert_eq!(view.session.editor().source(), "notes!");
    });
}

#[gpui::test]
fn completing_a_fence_then_editing_its_language_reuses_the_empty_line(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "Title\n");
    cx.simulate_keystrokes("cmd-down");
    cx.simulate_input("```");
    cx.simulate_keystrokes("cmd-shift-l");
    cx.simulate_input("python");
    cx.simulate_keystrokes("enter");
    cx.simulate_input("2**3");
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().source(),
            "Title\n```python\n2**3\n```"
        );
    });
}

#[gpui::test]
fn navigation_in_the_find_field_does_not_move_the_document_selection(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "first\nsecond");
    cx.simulate_keystrokes("cmd-f");
    cx.simulate_input("second");
    cx.simulate_keystrokes("cmd-shift-left cmd-c");
    assert_eq!(
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .as_deref(),
        Some("second")
    );
    cx.simulate_keystrokes("up cmd-down cmd-shift-up");
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().selection().range(),
            TextRange::new(6, 12)
        );
    });
}

#[gpui::test]
fn menu_actions_have_handlers_in_the_editor_window(cx: &mut TestAppContext) {
    let (_view, cx) = editor_window(cx, "note");
    cx.update(|window, cx| {
        for menu in menus::app_menus() {
            for item in menu.items {
                if let gpui::MenuItem::Action { name, action, .. } = item {
                    assert!(
                        window.is_action_available(&*action, cx),
                        "Missing handler for {name}"
                    );
                }
            }
        }
    });
}
