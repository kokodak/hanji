use super::*;
use gpui::{Entity, TestAppContext, VisualTestContext};

#[cfg(target_os = "macos")]
mod benchmark;

fn editor_window<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
) -> (Entity<Hanji>, &'a mut VisualTestContext) {
    editor_window_with_images(cx, source, images::RemoteImages::fixture())
}

fn editor_window_with_images<'a>(
    cx: &'a mut TestAppContext,
    source: &str,
    images: images::RemoteImages,
) -> (Entity<Hanji>, &'a mut VisualTestContext) {
    cx.update(configure_app_actions);
    let session = DocumentSession::new(new_scratch_session().path(), source);
    let (view, cx) = cx.add_window_view(|window, cx| {
        let mut view = Hanji::new(session, window, cx);
        view.remote_images = images;
        view
    });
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
            assert!(!view.pending_prompt);
            assert!(view.session.is_dirty());
            assert_eq!(view.session.editor().source(), "notes");
        });
    }
}

fn browser_folder(name: &str) -> PathBuf {
    let root = env::temp_dir().join(format!("hanji-{name}-{}", process::id()));
    std::fs::create_dir(&root).unwrap();
    for name in ["alpha.md", "beta.md", "other.md"] {
        std::fs::write(root.join(name), name).unwrap();
    }
    root
}

fn pick(view: &Entity<Hanji>, cx: &mut VisualTestContext, path: &Path) {
    view.update_in(cx, |editor, window, cx| {
        editor.open_local_document(path.to_owned(), OpenSource::Picker, window, cx);
    });
    cx.run_until_parked();
}

#[gpui::test]
fn new_document_keeps_the_folder_and_save_resumes_the_requested_open(cx: &mut TestAppContext) {
    let root = browser_folder("save-then-open");
    let (view, cx) = editor_window(cx, "");
    pick(&view, cx, &root.join("alpha.md"));
    cx.simulate_keystrokes("cmd-n");
    view.update(cx, |editor, _| {
        assert_eq!(editor.files.root.as_ref(), Some(&root));
        assert_eq!(editor.files.entries.len(), 3);
        assert!(editor.session.editor().is_empty());
    });
    cx.simulate_input("unsaved");
    let target = root.join("beta.md");
    let saved = root.join("notes.md");
    for cancel in [true, false] {
        pick(&view, cx, &target);
        cx.simulate_prompt_answer("Save");
        cx.run_until_parked();
        cx.simulate_new_path_selection(|dir| {
            assert_eq!(dir, root);
            (!cancel).then(|| saved.clone())
        });
        cx.run_until_parked();
        view.update(cx, |editor, _| {
            assert!(!editor.pending_prompt);
            if cancel {
                assert!(editor.session.is_dirty());
                assert_eq!(editor.session.editor().source(), "unsaved");
            } else {
                assert_eq!(editor.session.path(), target);
                assert!(!editor.session.is_dirty());
                assert_eq!(editor.files.entries.len(), 4);
                assert_eq!(std::fs::read_to_string(&saved).unwrap(), "unsaved");
            }
        });
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn new_document_waits_for_a_successful_save_or_explicit_discard(cx: &mut TestAppContext) {
    let root = browser_folder("new-on-conflict");
    let path = root.join("alpha.md");
    let (view, cx) = editor_window(cx, "");
    pick(&view, cx, &path);
    cx.simulate_input("edit ");
    std::fs::write(&path, "external").unwrap();
    for answer in ["Cancel", "Save", "Discard"] {
        cx.simulate_keystrokes("cmd-n");
        cx.simulate_prompt_answer(answer);
        cx.run_until_parked();
        view.update(cx, |editor, _| {
            assert_eq!(editor.files.root.as_ref(), Some(&root));
            if answer == "Discard" {
                assert!(editor.session.editor().is_empty());
            } else {
                assert_eq!(editor.session.path(), path);
                assert_eq!(editor.session.editor().source(), "edit alpha.md");
                assert!(editor.session.is_dirty());
            }
        });
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "external");
    }
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn file_filter_routes_keys_and_preserves_the_document_until_open(cx: &mut TestAppContext) {
    let root = browser_folder("file-filter");
    let (view, cx) = editor_window(cx, "");
    pick(&view, cx, &root.join("other.md"));
    let duration = Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS);
    cx.background_executor.advance_clock(duration);
    cx.simulate_keystrokes("cmd-shift-e");
    cx.background_executor.advance_clock(duration);
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("missing");
    cx.simulate_keystrokes("enter escape");
    cx.background_executor.advance_clock(duration);
    view.update(cx, |editor, _| {
        assert!(!editor.file_browser_visible);
        assert_eq!(editor.session.editor().source(), "other.md");
        assert!(!editor.session.is_dirty());
    });
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("A.");
    cx.simulate_keystrokes("down up down enter");
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(editor.session.path(), root.join("beta.md"));
        assert!(!editor.file_browser_visible);
        assert!(!editor.session.is_dirty());
    });
    cx.simulate_input("save ");
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("ALPH");
    cx.simulate_keystrokes("enter");
    cx.simulate_prompt_answer("Save");
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(editor.session.path(), root.join("alpha.md"));
        assert_eq!(
            std::fs::read_to_string(root.join("beta.md")).unwrap(),
            "save beta.md"
        );
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn file_search_scrolls_to_distant_results_and_the_title_stays_passive(cx: &mut TestAppContext) {
    let root = browser_folder("list-scroll");
    for i in 0..100 {
        std::fs::write(root.join(format!("file-{i:03}.md")), "").unwrap();
    }
    let (view, cx) = editor_window(cx, "");
    let duration = Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS);
    let last = root.join("other.md");
    pick(&view, cx, &last);
    cx.background_executor.advance_clock(duration);
    assert!(cx.debug_bounds(">>").is_some());
    assert!(cx.debug_bounds(":find").is_none());
    cx.simulate_keystrokes("cmd-p");
    cx.run_until_parked();
    assert!(cx.debug_bounds("selected-file:alpha.md").is_some());
    cx.simulate_keystrokes("up");
    assert!(cx.debug_bounds("selected-file:other.md").is_some());
    cx.simulate_input("beta");
    assert!(cx.debug_bounds("selected-file:beta.md").is_some());
    cx.simulate_keystrokes("escape cmd-shift-e");
    cx.background_executor.advance_clock(duration);
    let name = cx.debug_bounds("current-document").unwrap();
    cx.simulate_click(name.center(), Default::default());
    cx.background_executor.advance_clock(duration);
    view.update(cx, |editor, _| {
        assert_eq!(editor.session.path(), last);
        assert!(!editor.file_browser_visible);
    });
    cx.simulate_keystrokes("cmd-shift-e");
    cx.background_executor.advance_clock(duration);
    assert!(cx.debug_bounds(">>").is_some());
    view.update(cx, |editor, _| {
        assert_eq!(editor.session.path(), last);
        assert!(editor.file_browser_visible);
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn reuses_the_folder_until_activation_and_ignores_superseded_scans(cx: &mut TestAppContext) {
    let root = browser_folder("activation");
    let previous = browser_folder("previous");
    std::fs::write(previous.join("old.md"), "").unwrap();
    let (view, cx) = editor_window(cx, "");
    view.update_in(cx, |editor, window, cx| {
        for folder in [&previous, &root] {
            editor.open_local_document(folder.clone(), OpenSource::Picker, window, cx);
        }
        assert!(editor.files.entries.is_empty());
    });
    cx.run_until_parked();
    std::fs::rename(root.join("other.md"), root.join("renamed.md")).unwrap();
    std::fs::write(root.join("added.md"), "").unwrap();
    view.update_in(cx, |editor, window, cx| {
        editor.open_local_document(root.join("beta.md"), OpenSource::Sidebar, window, cx);
    });
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(editor.files.entries.len(), 3);
        assert_eq!(editor.files.entries[2].path, root.join("other.md"));
    });
    cx.deactivate_window();
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(editor.files.entries.len(), 4);
        assert_eq!(editor.files.entries[0].label, "added.md");
        assert_eq!(editor.files.entries[3].label, "renamed.md");
        assert_eq!(editor.session.editor().source(), "beta.md");
    });
    std::fs::remove_dir_all(previous).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn nested_folders_toggle_independently_and_search_reveals_the_selected_path(
    cx: &mut TestAppContext,
) {
    let root = browser_folder("nested-tree");
    let guide = root.join("guide");
    let parts = guide.join("parts");
    std::fs::create_dir_all(&parts).unwrap();
    std::fs::write(guide.join("index.md"), "Guide").unwrap();
    std::fs::write(parts.join("summary.md"), "Summary").unwrap();
    let (view, cx) = editor_window(cx, "draft");
    cx.simulate_input("my ");
    pick(&view, cx, &root);
    cx.background_executor
        .advance_clock(Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS));
    let click = |id, cx: &mut VisualTestContext| {
        let bounds = cx.debug_bounds(id).unwrap();
        cx.simulate_click(bounds.center(), Default::default());
        cx.run_until_parked();
        bounds.left()
    };
    let left = click("+ guide/", cx);
    assert!(click("+ parts/", cx) >= left);
    view.update(cx, |editor, _| {
        assert!(editor.files.tree.is_open(&guide));
        assert!(editor.files.tree.is_open(&parts));
        assert_eq!(editor.files.tree.rows.len(), 7);
        assert_eq!(editor.session.editor().source(), "my draft");
    });
    click("- guide/", cx);
    assert!(!cx.has_pending_prompt());
    view.update(cx, |editor, _| {
        assert!(!editor.files.tree.is_open(&guide));
        assert_eq!(editor.files.tree.rows.len(), 4);
    });
    click("+ guide/", cx);
    click("- parts/", cx);
    click("- guide/", cx);
    cx.simulate_keystrokes("cmd-p");
    cx.simulate_input("summary");
    cx.simulate_keystrokes("enter");
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(editor.session.path(), parts.join("summary.md"));
        assert_eq!(editor.files.root.as_ref(), Some(&root));
        assert!(editor.files.tree.is_open(&guide));
        assert!(editor.files.tree.is_open(&parts));
    });
    assert!(cx.debug_bounds(">>").unwrap().left() > left + px(20.));
    std::fs::write(parts.join("added.md"), "Added").unwrap();
    cx.deactivate_window();
    cx.update(|window, _| window.activate_window());
    cx.run_until_parked();
    click("file:guide/parts/added.md", cx);
    view.update(cx, |editor, _| {
        assert_eq!(editor.session.editor().source(), "Added");
        assert_eq!(editor.files.tree.rows.len(), 8);
    });
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn deep_file_names_shorten_between_the_active_markers_and_expand_again(cx: &mut TestAppContext) {
    let root = browser_folder("label-width");
    let path = root.join("a/b/c/d/e/f/weekly-planning.md");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "Plan").unwrap();
    let (view, cx) = editor_window(cx, "");
    pick(&view, cx, &root);
    cx.background_executor
        .advance_clock(Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS));
    view.update_in(cx, |editor, window, cx| {
        editor.open_local_document(path.clone(), OpenSource::Sidebar, window, cx);
    });
    cx.run_until_parked();

    let resize = |cx: &mut VisualTestContext, width| {
        let grip = cx.debug_bounds("sidebar-divider").unwrap().center();
        let target = point(px(width), grip.y);
        cx.simulate_mouse_down(grip, MouseButton::Left, Default::default());
        cx.simulate_mouse_move(target, MouseButton::Left, Default::default());
        cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
    };
    resize(cx, 168.);
    let left = cx.debug_bounds(">>").unwrap();
    let right = cx.debug_bounds("<<").unwrap();
    let short = cx
        .debug_bounds("short-label:a/b/c/d/e/f/weekly-planning.md")
        .unwrap();
    assert!(left.right() < short.left() && short.right() < right.left());
    assert!(short.size.width >= px(24.));
    assert!(right.right() <= px(168. - 17.));
    resize(cx, 400.);
    let full = cx
        .debug_bounds("full-label:a/b/c/d/e/f/weekly-planning.md")
        .unwrap();
    assert!(full.size.width > short.size.width);
    assert!(full.right() < cx.debug_bounds("<<").unwrap().left());
    view.update(cx, |editor, _| assert_eq!(editor.session.path(), path));
    std::fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn divider_drag_is_bounded_cancelable_and_survives_toggling_files(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "Body");
    let duration = Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS);
    let toggle = |cx: &mut VisualTestContext| {
        cx.simulate_keystrokes("cmd-shift-e");
        cx.background_executor.advance_clock(duration);
    };
    toggle(cx);
    let grip = |cx: &mut VisualTestContext| cx.debug_bounds("sidebar-divider").unwrap().center();
    let start = grip(cx);
    let end = start + point(px(90.), px(12.));
    cx.simulate_mouse_down(start, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(end, MouseButton::Left, Default::default());
    assert_eq!(grip(cx).x, end.x);
    cx.simulate_mouse_up(end, MouseButton::Left, Default::default());
    toggle(cx);
    toggle(cx);
    assert_eq!(grip(cx).x, end.x);
    cx.simulate_mouse_down(end, MouseButton::Left, Default::default());
    let narrow = point(px(15.), end.y);
    cx.simulate_mouse_move(narrow, MouseButton::Left, Default::default());
    assert_eq!(grip(cx).x, px(167.5));
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(narrow, MouseButton::Left, Default::default());
    assert_eq!(grip(cx).x, end.x);
    let width = cx.update(|window, _| window.viewport_size().width);
    let wide = point(width - px(1.), end.y);
    cx.simulate_mouse_down(end, MouseButton::Left, Default::default());
    cx.simulate_mouse_move(wide, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(wide, MouseButton::Left, Default::default());
    assert!(grip(cx).x <= width - px(300.));
    view.update(cx, |editor, _| {
        assert!(editor.sidebar_resize.is_none());
        assert_eq!(editor.file_browser_width, editor.sidebar_preference);
        assert_eq!(editor.session.editor().selection().head(), 0);
        assert!(!editor.session.is_dirty());
    });
}

#[gpui::test]
fn files_toggle_wraps_as_one_line_and_ignores_input_until_it_settles(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "# Title\n\nSome text");
    let link = cx.debug_bounds("files-toggle").unwrap();
    let underline = cx.debug_bounds("files-underline").unwrap();
    assert_eq!(underline.left(), link.left());
    assert_eq!(underline.right(), link.right());
    let start = cx.debug_bounds("files-strip").unwrap();
    let cell = link.size.width / 8.;
    assert!((start.left() + cell * 6. - link.left()).abs() < px(1.));

    let duration = Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS);
    cx.simulate_click(start.center(), Default::default());
    cx.simulate_click(link.center(), Default::default());
    cx.background_executor.advance_clock(duration / 2);
    view.update(cx, |view, _| {
        assert!(view.file_browser_width > FILE_BROWSER_WIDTH / 2.);
        assert!((view.files_toggle_progress - 0.5).abs() < 0.05);
    });
    let passing = cx.debug_bounds("files-strip").unwrap();
    assert!(passing.left() > start.left());
    assert_eq!(passing.top(), start.top());
    // Both copies of Files are partially visible during the wrap.
    assert!(passing.left() < link.left() && passing.left() + cell * 5. > link.left());
    assert!(passing.right() > link.right() && passing.right() - cell * 5. < link.right());
    assert_eq!(cx.debug_bounds("files-toggle").unwrap(), link);
    assert_eq!(cx.debug_bounds("files-underline").unwrap(), underline);
    cx.simulate_keystrokes("cmd-shift-e");
    cx.background_executor.advance_clock(duration / 2);
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert!(view.file_browser_visible);
        assert_eq!(view.file_browser_width, FILE_BROWSER_WIDTH);
        assert_eq!(view.files_toggle_progress, 1.);
    });
    let end = cx.debug_bounds("files-strip").unwrap();
    assert_eq!(end.left(), link.left());
    assert_eq!(end.top(), start.top());
    assert_eq!(cx.debug_bounds("files-toggle").unwrap(), link);
    assert_eq!(cx.debug_bounds("files-underline").unwrap(), underline);

    cx.simulate_click(end.center(), Default::default());
    cx.background_executor.advance_clock(duration / 2);
    view.update(cx, |view, _| {
        assert!(view.file_browser_width < FILE_BROWSER_WIDTH / 2.);
        assert!((view.files_toggle_progress - 0.5).abs() < 0.05);
    });
    let returning = cx.debug_bounds("files-strip").unwrap();
    assert!(returning.left() < end.left());
    assert_eq!(returning.top(), end.top());
    assert_eq!(cx.debug_bounds("files-underline").unwrap(), underline);
    cx.background_executor
        .advance_clock(duration / 2 - Duration::from_millis(1));
    cx.simulate_click(link.center(), Default::default());
    cx.simulate_keystrokes("cmd-shift-e");
    cx.background_executor.advance_clock(duration);
    cx.run_until_parked();
    view.update(cx, |view, _| {
        assert!(!view.file_browser_visible);
        assert_eq!(view.file_browser_width, 0.);
        assert_eq!(view.files_toggle_progress, 0.);
        assert!(!view.session.is_dirty());
    });
    assert_eq!(cx.debug_bounds("files-strip").unwrap(), start);
    cx.simulate_keystrokes("cmd-shift-e");
    view.update(cx, |view, _| assert!(view.file_browser_visible));
}

#[gpui::test]
fn welcome_open_accepts_a_folder_or_a_file_and_keeps_both_markers_visible(cx: &mut TestAppContext) {
    use std::fs;
    let root = env::temp_dir().join(format!("hanji-welcome-{}", process::id()));
    let path = root.join("a-long-filename-that-cannot-fit-in-the-file-browser.md");
    fs::create_dir(&root).unwrap();
    fs::write(&path, "# Notes").unwrap();
    let (view, cx) = editor_window(cx, "");
    assert!(cx.debug_bounds("Create").is_some());

    view.update_in(cx, |editor, window, cx| {
        editor.open_local_document(root.clone(), OpenSource::Picker, window, cx);
        assert!(editor.welcome_visible && editor.file_browser_visible);
    });
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(editor.files.entries[0].path, path)
    });
    assert!(cx.debug_bounds("Create").is_some());
    assert!(cx.debug_bounds("Open").is_some());

    let duration = Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS);
    cx.background_executor.advance_clock(duration);
    cx.simulate_keystrokes("cmd-shift-e");
    cx.background_executor.advance_clock(duration);
    view.update_in(cx, |editor, window, cx| {
        assert!(!editor.file_browser_visible);
        editor.open_local_document(path.clone(), OpenSource::Picker, window, cx);
    });
    cx.run_until_parked();
    cx.background_executor.advance_clock(duration);
    view.update(cx, |editor, _| {
        assert!(!editor.welcome_visible && editor.file_browser_visible);
        assert_eq!(editor.files.root.as_ref(), Some(&root));
        assert_eq!(editor.session.path(), path);
        assert_eq!(editor.session.editor().source(), "# Notes");
        assert_eq!(editor.file_browser_width, FILE_BROWSER_WIDTH);
    });
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(
            editor.last_lines[0].range,
            TextRange::new(0, "# Notes".len())
        );
    });
    let left = cx.debug_bounds(">>").unwrap();
    let right = cx.debug_bounds("<<").unwrap();
    assert!(left.right() < right.left());
    assert!(
        right.right() <= px(FILE_BROWSER_WIDTH),
        "{left:?} {right:?}"
    );
    fs::remove_dir_all(root).unwrap();
}

#[gpui::test]
fn picker_shows_the_parent_folder_only_after_opening_the_file(cx: &mut TestAppContext) {
    use std::fs;
    let root = env::temp_dir().join(format!("hanji-open-{}", process::id()));
    let folder = root.join("notes");
    let path = folder.join("draft.md");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&folder).unwrap();
    fs::write(&path, "Saved text").unwrap();
    fs::write(folder.join("other.md"), "Other").unwrap();
    let (view, cx) = editor_window(cx, "Note");
    cx.simulate_input("My ");
    let choose = |path: &Path, cx: &mut VisualTestContext| {
        view.update_in(cx, |editor, window, cx| {
            editor.open_local_document(path.to_path_buf(), OpenSource::Picker, window, cx)
        });
        cx.run_until_parked();
    };

    choose(&root, cx);
    assert!(!cx.has_pending_prompt());
    view.update(cx, |editor, _| {
        assert!(editor.file_browser_visible);
        assert_eq!(editor.files.root.as_ref(), Some(&root));
        assert_eq!(editor.files.entries[0].label, "notes/draft.md");
        assert_eq!(editor.session.editor().source(), "My Note");
        assert!(editor.session.is_dirty());
    });

    choose(&path, cx);
    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert_eq!(editor.files.root.as_ref(), Some(&root));
        assert!(editor.session.is_dirty());
    });

    cx.background_executor
        .advance_clock(Duration::from_millis(FILE_BROWSER_ANIMATION_DURATION_MS));
    cx.simulate_keystrokes("cmd-shift-e");
    choose(&path, cx);
    cx.simulate_prompt_answer("Discard");
    cx.run_until_parked();
    view.update(cx, |editor, _| {
        assert!(editor.file_browser_visible);
        assert_eq!(editor.files.root.as_ref(), Some(&folder));
        assert_eq!(editor.files.entries[0].label, "draft.md");
        assert_eq!(editor.files.entries[1].label, "other.md");
        assert_eq!(editor.session.editor().source(), "Saved text");
    });

    cx.simulate_input("New ");
    choose(&root, cx);
    choose(&path, cx);
    assert!(!cx.has_pending_prompt());
    view.update(cx, |editor, _| {
        assert_eq!(editor.files.root.as_ref(), Some(&folder));
        assert_eq!(editor.session.editor().source(), "New Saved text");
        assert!(editor.session.is_dirty());
    });
    fs::remove_dir_all(root).unwrap();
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
    cx.simulate_keystrokes("cmd-shift-e cmd-shift-m");
    view.update(cx, |view, _| {
        assert!(view.file_browser_visible);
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

#[gpui::test]
fn remote_image_loads_automatically_in_an_untitled_document(cx: &mut TestAppContext) {
    let source = "![avatar](https://example.org/u/42?v=4)\nnext";
    let (view, cx) = editor_window(cx, source);
    cx.simulate_keystrokes("cmd-right");
    view.update(cx, |view, _| {
        let hit = &view.last_images[0];
        assert_eq!(hit.range.start, 0);
        assert_eq!(view.last_lines[0].visible_len, 0);
        assert_eq!(hit.bounds.top(), view.last_lines[0].bounds.top() + px(6.));
        assert_eq!(
            hit.bounds.bottom() + px(6.),
            view.last_lines[1].bounds.top()
        );
        assert!(hit.request.is_none());
        assert!(hit.bounds.size.height > px(100.));
        assert!(hit.bounds.bottom() < view.last_lines[1].bounds.top());
        assert!(!view.session.is_dirty());
    });
    cx.simulate_keystrokes("cmd-shift-m");
    view.update(cx, |view, _| {
        assert!(view.last_images.is_empty());
        assert_eq!(
            view.last_lines[0].layout.text.as_ref(),
            source.lines().next().unwrap()
        );
        assert_eq!(view.session.editor().source(), source);
    });
}

#[gpui::test]
#[ignore = "requires a live HTTPS connection"]
fn automatically_preview_an_extensionless_github_avatar_without_editing(cx: &mut TestAppContext) {
    let source = "![avatar](https://avatars.githubusercontent.com/u/1?v=4)\nnext";
    let (view, cx) = editor_window_with_images(cx, source, Default::default());
    view.update(cx, |view, _| {
        let hit = &view.last_images[0];
        assert!(hit.request.is_none());
        assert!(hit.bounds.size.height > px(100.));
        assert!(hit.bounds.bottom() < view.last_lines[1].bounds.top());
        assert_eq!(view.session.editor().source(), source);
        assert!(!view.session.is_dirty());
    });
}

#[gpui::test]
fn rendered_images_keep_surrounding_text_and_edit_as_units(cx: &mut TestAppContext) {
    let source = "A ![](https://example.org/photo) B";
    let (view, cx) = editor_window(cx, source);
    let (position, range) = view.update(cx, |view, _| {
        assert_eq!(view.last_lines[0].layout.text.as_ref(), "A  B");
        let hit = &view.last_images[0];
        (hit.bounds.center(), hit.range)
    });
    cx.simulate_click(position, Default::default());
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().selection().range(), range);
        assert_eq!(view.last_lines[0].layout.text.as_ref(), "A  B");
    });
    cx.simulate_keystrokes("right left");
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().selection().range(),
            TextRange::caret(range.start)
        );
    });
    cx.simulate_keystrokes("right backspace");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().selection().range(), range);
        assert!(!view.session.is_dirty());
    });
    cx.simulate_keystrokes("backspace");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), "A  B");
        assert!(view.last_images.is_empty());
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), source)
    });
}

#[gpui::test]
fn double_clicking_an_image_reveals_just_its_source(cx: &mut TestAppContext) {
    let source = "![one](https://example.org/photo)![](https://example.org/photo)";
    let (view, cx) = editor_window(cx, source);
    let position = view.update(cx, |view, _| {
        assert_eq!(view.last_images.len(), 2);
        assert_eq!(view.last_lines[0].visible_len, 0);
        view.last_images[0].bounds.center()
    });
    cx.simulate_event(MouseDownEvent {
        position,
        button: MouseButton::Left,
        click_count: 2,
        first_mouse: false,
        modifiers: Default::default(),
    });
    cx.simulate_mouse_up(position, MouseButton::Left, Default::default());
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().selection().range(),
            TextRange::caret(2)
        );
        assert_eq!(
            view.last_lines[0].layout.text.as_ref(),
            "![one](https://example.org/photo)"
        );
        assert_eq!(view.last_images.len(), 2);
        assert!(!view.session.is_dirty());
    });
    cx.simulate_keystrokes("cmd-right");
    view.update(cx, |view, _| assert_eq!(view.last_lines[0].visible_len, 0));
}

#[gpui::test]
fn resizing_a_collapsed_image_keeps_the_definition_and_undo(cx: &mut TestAppContext) {
    let source = "![chart][]\n\n[chart]: https://example.org/a?q=1";
    let (view, cx) = editor_window(cx, source);
    let handle = view.update(cx, |view, _| {
        view.last_images[0].bounds.bottom_right() - point(px(8.), px(8.))
    });
    cx.simulate_mouse_down(handle, MouseButton::Left, Default::default());
    let target = handle - point(px(140.), px(140.));
    cx.simulate_mouse_move(target, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
    view.update(cx, |v, _| {
        assert_eq!(
            v.session.editor().source(),
            "![chart|180][chart]\n\n[chart]: https://example.org/a?q=1"
        );
        assert_eq!(v.last_images[0].bounds.size.width, px(180.));
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |v, _| assert_eq!(v.session.editor().source(), source));
}

#[gpui::test]
fn resize_only_the_dragged_image_and_undo_once(cx: &mut TestAppContext) {
    let source = "![chart](https://example.org/a?q=1)\n![](https://example.org/a?q=1)";
    let (view, cx) = editor_window(cx, source);
    let handle = view.update(cx, |view, _| {
        let hit = &view.last_images[0];
        assert_eq!(hit.bounds.size, size(px(320.), px(320.)));
        hit.bounds.bottom_right() - point(px(8.), px(8.))
    });
    cx.simulate_mouse_move(handle, None, Default::default());
    cx.simulate_mouse_down(handle, MouseButton::Left, Default::default());
    let target = handle - point(px(140.), px(140.));
    cx.simulate_mouse_move(
        handle - point(px(60.), px(60.)),
        MouseButton::Left,
        Default::default(),
    );
    cx.simulate_mouse_move(target, MouseButton::Left, Default::default());
    view.update(cx, |view, _| {
        assert_eq!(view.last_images[0].bounds.size, size(px(180.), px(180.)));
        assert_eq!(view.last_images[1].bounds.size, size(px(320.), px(320.)));
        assert_eq!(view.session.editor().source(), source);
        assert!(!view.session.is_dirty());
    });
    cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
    let resized = source.replace("chart", "chart|180");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), resized);
        assert_eq!(view.last_lines[0].visible_len, 0);
        assert_eq!(view.last_images[0].bounds.size.width, px(180.));
        assert!(view.session.is_dirty());
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), source);
        assert_eq!(view.last_images[0].bounds.size.width, px(320.));
        assert!(!view.session.is_dirty());
    });
    cx.simulate_keystrokes("cmd-shift-z");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), resized)
    });
}

#[gpui::test]
fn local_image_resize_survives_save_and_reopen(cx: &mut TestAppContext) {
    use std::fs;
    let root = env::temp_dir().join(format!("hanji-resize-{}", process::id()));
    fs::create_dir(&root).unwrap();
    let doc = root.join("preview.md");
    let image = root.join("cover.png");
    let original = include_bytes!("../../../site/assets/og.png");
    fs::write(&image, original).unwrap();
    fs::write(&doc, "# Preview\n\n![Cover|420](cover.png)\n\nMore text").unwrap();
    let (view, cx) = editor_window(cx, "");
    let open = |view: &mut Hanji, window: &mut Window, cx: &mut Context<Hanji>| {
        view.replace_session(DocumentSession::open(&doc).unwrap(), window, cx);
    };
    view.update_in(cx, open);
    cx.run_until_parked();
    // GPUI schedules local asset notifications for the next frame.
    cx.update(|window, _| window.refresh());
    cx.run_until_parked();
    let (handle, before) = view.update(cx, |view, _| {
        let bounds = view.last_images[0].bounds;
        assert_eq!(bounds.size.width, px(420.));
        assert!(bounds.size.height < bounds.size.width);
        assert_eq!(view.last_lines[2].visible_len, 0);
        (bounds.bottom_right() - point(px(8.), px(8.)), bounds.size)
    });
    cx.simulate_mouse_down(handle, MouseButton::Left, Default::default());
    let target = handle - point(px(210.), px(0.));
    cx.simulate_mouse_move(target, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(target, MouseButton::Left, Default::default());
    view.update(cx, |view, _| view.session.save().unwrap());
    assert_eq!(
        fs::read_to_string(&doc).unwrap(),
        "# Preview\n\n![Cover|210](cover.png)\n\nMore text"
    );
    assert_eq!(fs::read(&image).unwrap(), original.as_slice());
    view.update_in(cx, open);
    cx.run_until_parked();
    view.update(cx, |view, _| {
        let after = view.last_images[0].bounds.size;
        assert_eq!(after.width * 2., before.width);
        assert_eq!(after.height * 2., before.height);
        assert_eq!(view.last_lines[2].visible_len, 0);
        assert!(!view.session.is_dirty());
    });
    fs::remove_file(image).unwrap();
    fs::remove_file(doc).unwrap();
    fs::remove_dir(root).unwrap();
}

#[gpui::test]
fn resize_an_existing_width_or_cancel_before_release(cx: &mut TestAppContext) {
    let source = "![|120](https://example.org/a)";
    let (view, cx) = editor_window(cx, source);
    let handle = view.update(cx, |view, _| {
        let hit = &view.last_images[0];
        assert_eq!(hit.bounds.size.width, px(120.));
        hit.bounds.bottom_right() - point(px(8.), px(8.))
    });
    cx.simulate_click(handle, Default::default());
    cx.simulate_mouse_down(handle, MouseButton::Left, Default::default());
    let smaller = handle - point(px(100.), px(0.));
    cx.simulate_mouse_move(smaller, MouseButton::Left, Default::default());
    view.update(cx, |view, _| {
        assert_eq!(view.last_images[0].bounds.size.width, px(80.))
    });
    cx.simulate_keystrokes("escape");
    cx.simulate_mouse_up(smaller, MouseButton::Left, Default::default());
    view.update(cx, |view, _| {
        assert_eq!(view.last_images[0].bounds.size.width, px(120.));
        assert_eq!(view.session.editor().source(), source);
        assert!(!view.session.is_dirty());
    });
    cx.simulate_mouse_down(handle, MouseButton::Left, Default::default());
    let larger = handle + point(px(0.), px(100.));
    cx.simulate_mouse_move(larger, MouseButton::Left, Default::default());
    cx.simulate_mouse_up(larger, MouseButton::Left, Default::default());
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().source(),
            "![|220](https://example.org/a)"
        );
        assert_eq!(view.last_images[0].bounds.size.width, px(220.));
        assert_eq!(view.last_lines[0].visible_len, 0);
    });
}

#[gpui::test]
fn typing_an_image_opener_repeatedly_keeps_the_editor_responsive(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "");
    cx.simulate_keystrokes("cmd-n");
    for _ in 0..3 {
        cx.simulate_input("![");
        view.update(cx, |view, _| {
            assert_eq!(view.session.editor().source(), "![]()");
            assert_eq!(view.session.editor().selection().head(), 2);
            assert!(view.last_images.is_empty());
        });
        cx.simulate_keystrokes("backspace");
    }
    cx.simulate_input("![photo](image.png)");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), "![photo](image.png)");
    });
}

#[gpui::test]
fn typing_an_image_opener_before_unicode_text_preserves_the_label(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "📷");
    cx.simulate_input("![");
    cx.simulate_keystrokes("cmd-right");
    cx.simulate_input("](https://example.org/photo)");
    view.update(cx, |view, _| {
        assert_eq!(
            view.session.editor().source(),
            "![📷](https://example.org/photo)"
        );
        assert!(view.last_images[0].bounds.size.height > px(100.));
    });
}

#[gpui::test]
fn korean_composition_in_an_unfinished_image_label_can_be_undone(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "![");
    cx.simulate_keystrokes("cmd-right");
    for syllable in ["ㅎ", "하", "한"] {
        view.update_in(cx, |view, window, cx| {
            view.replace_and_mark_text_in_range(None, syllable, Some(1..1), window, cx);
        });
        cx.run_until_parked();
        view.update(cx, |view, _| {
            assert_eq!(view.session.editor().source(), format!("![{syllable}"));
            assert!(view.last_images.is_empty());
        });
    }
    view.update_in(cx, |view, window, cx| {
        view.replace_text_in_range(None, "한", window, cx);
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |view, _| {
        assert_eq!(view.session.editor().source(), "![")
    });
}

#[gpui::test]
fn paste_url_over_plain_text_preserves_label_and_undo(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "Read this");
    cx.update(|_, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string("https://example.org/a".into()))
    });
    cx.simulate_keystrokes("cmd-a cmd-v");
    view.update(cx, |v, _| {
        assert_eq!(
            v.session.editor().source(),
            "[Read this](https://example.org/a)"
        )
    });
    cx.simulate_keystrokes("cmd-z cmd-shift-m cmd-a cmd-v");
    view.update(cx, |v, _| {
        assert_eq!(v.session.editor().source(), "https://example.org/a")
    });
}

#[gpui::test]
fn table_tab_and_menu_edits_keep_a_single_undo_boundary(cx: &mut TestAppContext) {
    let s = "| A | B |\n| --- | --- |\n| x | y |";
    let (view, cx) = editor_window(cx, s);
    cx.simulate_keystrokes("tab");
    view.update(cx, |v, _| {
        assert_eq!(v.session.editor().selection().head(), s.find('B').unwrap())
    });
    cx.simulate_keystrokes("shift-tab tab tab tab tab");
    view.update(cx, |v, _| {
        assert_eq!(v.session.editor().source(), format!("{s}\n|  |  |"))
    });
    cx.simulate_keystrokes("cmd-z");
    cx.dispatch_action(TableAddColumn);
    view.update(cx, |v, _| {
        assert!(v.session.editor().source().contains("| A | B |  |"))
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |v, _| assert_eq!(v.session.editor().source(), s));
}

#[gpui::test]
fn rectangular_copy_round_trips_markdown_cells_and_skips_the_delimiter(cx: &mut TestAppContext) {
    let source = "| A | B | C | D |\r\n| --- | :--- | --- | ---: |\r\n| **one** | `a|b` | x | y |\r\n| a\\|b | [two](file.md) | z | w |";
    let (view, cx) = editor_window(cx, source);
    let select = |column| TableCellSelection {
        table_range: TextRange::new(0, source.len()),
        row_start: 0,
        row_end: source.rfind("| a").unwrap(),
        column_start: column,
        column_end: column + 1,
    };
    view.update(cx, |v, _| v.table_cell_selection = Some(select(0)));
    cx.simulate_keystrokes("cmd-c cmd-v");
    view.update(cx, |v, cx| {
        let item = cx.read_from_clipboard().unwrap();
        assert_eq!(
            item.text().unwrap(),
            "| A | B |\r\n| --- | :--- |\r\n| **one** | `a|b` |\r\n| a\\|b | [two](file.md) |"
        );
        assert_eq!(v.session.editor().source(), source);
        assert!(!v.session.editor().can_undo());
        v.table_cell_selection = Some(select(2));
    });
    cx.simulate_keystrokes("cmd-v");
    view.update(cx, |v, _| {
        assert_eq!(v.session.editor().source(), "| A | B | A | B |\r\n| --- | :--- | --- | ---: |\r\n| **one** | `a|b` | **one** | `a|b` |\r\n| a\\|b | [two](file.md) | a\\|b | [two](file.md) |");
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |v, _| assert_eq!(v.session.editor().source(), source));
}

#[gpui::test]
fn rectangular_cut_clears_selected_cells_without_removing_structure(cx: &mut TestAppContext) {
    let source = "| A | B |\n| --- | --- |\n| x | y |";
    let (view, cx) = editor_window(cx, source);
    view.update(cx, |v, _| {
        v.table_cell_selection = Some(TableCellSelection {
            table_range: TextRange::new(0, source.len()),
            row_start: 0,
            row_end: source.find("| x").unwrap(),
            column_start: 0,
            column_end: 0,
        })
    });
    cx.simulate_keystrokes("cmd-x");
    view.update(cx, |v, _| {
        assert_eq!(
            v.session.editor().source(),
            "|  | B |\n| --- | --- |\n|  | y |"
        )
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |v, _| assert_eq!(v.session.editor().source(), source));
}

#[gpui::test]
fn table_cells_keep_link_targets_and_sized_images(cx: &mut TestAppContext) {
    let source = "| A | B |\n| --- | ---: |\n| [site](https://example.org) | ![logo|120](https://example.org/pic) |";
    let (view, cx) = editor_window(cx, source);
    view.update(cx, |v, _| {
        assert_eq!(v.last_link_hitboxes.len(), 1);
        let hit = &v.last_images[0];
        assert_eq!(hit.bounds.size.width, px(120.));
        assert!(hit.bounds.right() > v.last_lines[2].bounds.right() - px(12.));
        assert!(hit.bounds.bottom() < v.last_lines[2].bounds.bottom());
    });
}

#[gpui::test]
fn autosave_waits_for_idle_and_stops_on_external_changes(cx: &mut TestAppContext) {
    let path = env::temp_dir().join(format!("hanji-poll-{}.md", process::id()));
    std::fs::write(&path, "base").unwrap();
    let (view, cx) = editor_window(cx, "");
    view.update_in(cx, |v, w, c| {
        v.replace_session(DocumentSession::open(&path).unwrap(), w, c)
    });
    cx.simulate_input("a");
    cx.dispatch_action(ToggleAutosave);
    view.update_in(cx, |v, w, c| {
        v.poll_file(w, c);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "base");
        v.persistence.last_change = Some(Instant::now() - Duration::from_secs(3));
        v.poll_file(w, c);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "abase");
    });
    cx.simulate_input("b");
    std::fs::write(&path, "external edit").unwrap();
    view.update_in(cx, |v, w, c| {
        v.persistence.last_change = Some(Instant::now() - Duration::from_secs(3));
        v.poll_file(w, c);
        assert!(v.persistence.external);
        assert!(v.session.is_dirty());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "external edit");
    });
    std::fs::remove_file(path).unwrap();
}

#[gpui::test]
fn visible_references_follow_distant_definitions_and_fence_edits(cx: &mut TestAppContext) {
    let source = format!(
        "[read][id]\n![art][img]\n{}[id]: one.md\n[img]: https://example.org/image",
        "Paragraph with **bold** text.\n".repeat(2000)
    );
    let (view, cx) = editor_window(cx, &source);
    view.update_in(cx, |v, w, c| {
        assert_eq!(v.last_link_hitboxes[0].url, "one.md");
        assert_eq!(v.last_images.len(), 1);
        assert!(v.last_lines.len() < 300);
        let start = source.find("one.md").unwrap();
        v.replace_range(start..start + 6, "two.md", 0..0, w, c);
    });
    cx.run_until_parked();
    view.update_in(cx, |v, w, c| {
        assert_eq!(v.last_link_hitboxes[0].url, "two.md");
        v.replace_range(0..0, "```\n", 0..0, w, c);
    });
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.last_images.is_empty());
        assert!(v.last_link_hitboxes.is_empty());
    });
    cx.simulate_keystrokes("cmd-z");
    view.update(cx, |v, _| {
        assert_eq!(v.last_images.len(), 1);
        assert_eq!(v.last_link_hitboxes[0].url, "two.md");
    });
}

#[gpui::test]
fn caret_movement_reuses_the_layout_of_an_unaffected_row(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "First\n**Remaining text**");
    let prior = view.update(cx, |v, _| v.last_lines[1].layout.clone());
    cx.simulate_keystrokes("right right");
    view.update(cx, |v, _| {
        assert!(std::rc::Rc::ptr_eq(&prior, &v.last_lines[1].layout))
    });
    cx.simulate_keystrokes("cmd-down left left left");
    view.update(cx, |v, _| {
        assert!(!std::rc::Rc::ptr_eq(&prior, &v.last_lines[1].layout))
    });
}

#[gpui::test]
fn cached_lines_follow_marker_reveal_mode_and_edits(cx: &mut TestAppContext) {
    let (view, cx) = editor_window(cx, "First\n**marked**");
    view.update(cx, |v, _| {
        assert_eq!(v.last_lines[1].layout.text.as_ref(), "marked")
    });
    cx.simulate_keystrokes("cmd-down left left left");
    view.update(cx, |v, _| {
        assert_eq!(v.last_lines[1].layout.text.as_ref(), "**marked**")
    });
    cx.simulate_keystrokes("cmd-up");
    view.update(cx, |v, _| {
        assert_eq!(v.last_lines[1].layout.text.as_ref(), "marked")
    });
    cx.simulate_keystrokes("cmd-shift-m");
    view.update(cx, |v, _| {
        assert_eq!(v.last_lines[1].layout.text.as_ref(), "**marked**")
    });
    cx.simulate_keystrokes("cmd-shift-m cmd-down left left");
    cx.simulate_input("!");
    cx.simulate_keystrokes("cmd-up");
    view.update(cx, |v, _| {
        assert_eq!(v.last_lines[1].layout.text.as_ref(), "marked!")
    });
}

#[gpui::test]
fn viewport_tracks_distant_jumps_and_scrolls_independently_of_the_caret(cx: &mut TestAppContext) {
    let source = "A **short** line\n".repeat(3000);
    let (view, cx) = editor_window(cx, &source);
    view.update(cx, |v, _| {
        assert!(v.last_lines.len() < 300);
        assert_eq!(v.last_lines[0].range.start, 0);
    });
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    view.update(cx, |v, cx| {
        let last = v.line_for_offset(source.len()).unwrap();
        let viewport = v.editor_scroll.bounds();
        assert!(last.bounds.top() >= viewport.top() && last.bounds.bottom() <= viewport.bottom());
        assert!(v.last_lines.len() < 300);
        assert!(v.line_for_offset(0).is_none());
        v.editor_scroll.set_offset(point(px(0.), px(-20000.)));
        cx.notify();
    });
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.last_lines[0].range.start > 0);
        assert!(v.line_for_offset(source.len()).is_none());
        assert_eq!(v.session.editor().selection().head(), source.len());
        let viewport = v.editor_scroll.bounds();
        assert!(v.last_lines[0].bounds.top() < viewport.top());
        assert!(v.last_lines.last().unwrap().bounds.bottom() > viewport.bottom());
    });
    cx.simulate_keystrokes("cmd-up");
    view.update(cx, |v, _| {
        assert!(v.line_for_offset(0).is_some());
        assert_eq!(v.editor_scroll.offset().y, px(0.));
    });
}

#[gpui::test]
fn large_wrapped_paste_reveals_its_end_then_undo_returns_to_the_start(cx: &mut TestAppContext) {
    let source = ("A **wrapped** paragraph with [links](docs.md). ".repeat(9) + "\n").repeat(800);
    let (view, cx) = editor_window(cx, "End");
    cx.update(|_, cx| cx.write_to_clipboard(ClipboardItem::new_string(source.clone())));
    cx.simulate_keystrokes("cmd-v");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.session.editor().selection().head(), source.len());
        let line = v.line_for_offset(source.len()).unwrap();
        assert_eq!(line.layout.text.as_ref(), "End");
        let viewport = v.editor_scroll.bounds();
        assert!(
            line.bounds.top() >= viewport.top() && line.bounds.bottom() <= viewport.bottom(),
            "caret line {:?}, viewport {:?}",
            line.bounds,
            viewport
        );
        assert!(v.last_lines.len() < 300);
    });
    cx.simulate_keystrokes("cmd-z");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert_eq!(v.session.editor().source(), "End");
        assert_eq!(v.last_lines.len(), 1);
        assert_eq!(v.last_lines[0].range.start, 0);
        assert_eq!(v.editor_scroll.offset().y, px(0.));
    });
}

#[gpui::test]
fn jumping_into_a_large_table_uses_the_offscreen_alignment_row(cx: &mut TestAppContext) {
    let source = format!(
        "| Name | Qty |\n| --- | ---: |\n{}| Last | 5 |",
        "| Item | 1 |\n".repeat(500)
    );
    let (view, cx) = editor_window(cx, &source);
    cx.simulate_keystrokes("cmd-down");
    cx.run_until_parked();
    view.update(cx, |v, _| {
        assert!(v.last_lines[0].range.start > 0);
        let last = v.line_for_offset(source.len()).unwrap();
        let qty = last
            .source_caret_position(source.rfind('5').unwrap())
            .unwrap();
        assert!(qty.x > last.bounds.size.width * 0.9);
    });
}

#[gpui::test]
#[ignore = "Local GPUI performance measurement"]
fn benchmark_large_document(cx: &mut TestAppContext) {
    let source =
        "A short paragraph with **bold** text and [docs](docs.md) to measure viewport rendering.\n"
            .repeat(12000);
    let start = Instant::now();
    let (view, cx) = editor_window(cx, &source);
    let open = start.elapsed();
    let start = Instant::now();
    cx.simulate_keystrokes("right right right left left left");
    let movement = start.elapsed();
    let start = Instant::now();
    cx.simulate_input("x");
    let edit = start.elapsed();
    let start = Instant::now();
    for y in [500., 1200., 2400., 5000., 10000.] {
        view.update(cx, |v, cx| {
            v.editor_scroll.set_offset(point(px(0.), px(-y)));
            cx.notify();
        });
        cx.run_until_parked();
    }
    let scroll = start.elapsed();
    view.update(cx,|v,_|{
        println!("GPUI bytes={} open={open:?} move6={movement:?} edit={edit:?} scroll5={scroll:?} snapshots={}",source.len(),v.last_lines.len());
    });
}
