use super::*;

fn footprint() -> (u64, u64) {
    let mut info = std::mem::MaybeUninit::<libc::rusage_info_v4>::uninit();
    // SAFETY: the flavor and storage match. Read only after the kernel fills the struct.
    let usage = unsafe {
        let rc = libc::proc_pid_rusage(
            libc::getpid(),
            libc::RUSAGE_INFO_V4,
            info.as_mut_ptr().cast(),
        );
        assert_eq!(rc, 0, "{}", std::io::Error::last_os_error());
        info.assume_init()
    };
    (
        usage.ri_phys_footprint,
        usage.ri_lifetime_max_phys_footprint,
    )
}

#[gpui::test]
#[ignore = "Run with make benchmark on macOS"]
fn editor_workflow(cx: &mut TestAppContext) {
    let Some(path) = std::env::var_os("HANJI_BENCHMARK_FILE").map(PathBuf::from) else {
        eprintln!("Set HANJI_BENCHMARK_FILE or use make benchmark");
        return;
    };

    let start = Instant::now();
    let (view, cx) = editor_window(cx, "");
    let init = start.elapsed().as_nanos();

    let start = Instant::now();
    cx.simulate_keystrokes("cmd-n");
    cx.run_until_parked();
    let new = start.elapsed().as_nanos();
    view.update(cx, |v, _| {
        assert!(!v.welcome_visible);
        assert!(v.session.editor().is_empty());
    });
    let (empty, _) = footprint();

    let start = Instant::now();
    view.update_in(cx, |v, window, cx| {
        v.open_local_document(path.clone(), OpenSource::Sidebar, window, cx);
        v.remote_images = images::RemoteImages::fixture();
    });
    cx.run_until_parked();
    let open = start.elapsed().as_nanos();
    let (opened, _) = footprint();
    let (bytes, lines) = view.update(cx, |v, _| {
        assert_eq!(v.session.path(), path);
        assert!(v.line_for_offset(0).is_some());
        (v.session.editor().len(), v.session.editor().line_count())
    });

    // Sample positions across the full height. A test-platform update is not a display frame.
    let mut scroll = [0u128; 32];
    let steps = scroll.len() as f32;
    for (i, ns) in scroll.iter_mut().enumerate() {
        let start = Instant::now();
        view.update(cx, |v, cx| {
            let y = v.editor_scroll.max_offset().height * ((i + 1) as f32 / steps);
            v.editor_scroll.set_offset(point(px(0.), -y));
            cx.notify();
        });
        cx.run_until_parked();
        *ns = start.elapsed().as_nanos();
        view.update(cx, |v, _| assert!(!v.last_lines.is_empty()));
    }
    view.update(cx, |v, _| assert!(v.line_for_offset(bytes).is_some()));

    let offset = view.update(cx, |v, cx| {
        let pos = v.session.editor().line_range(lines / 2).unwrap().start;
        v.move_caret(pos, cx);
        pos
    });
    cx.run_until_parked();
    view.update(cx, |v, _| assert!(v.line_for_offset(offset).is_some()));

    let mut typing = [0u128; 20];
    for ns in &mut typing {
        let start = Instant::now();
        cx.simulate_input("x");
        cx.run_until_parked();
        *ns = start.elapsed().as_nanos();
    }
    view.update(cx, |v, _| {
        let doc = v.session.editor();
        assert_eq!(doc.len(), bytes + typing.len());
        assert_eq!(
            &doc.source()[offset..offset + typing.len()],
            "x".repeat(typing.len())
        );
    });
    let (_, peak) = footprint();
    println!(
        "HANJI_BENCH {{\"bytes\":{bytes},\"lines\":{lines},\"init_ns\":{init},\"new_ns\":{new},\
         \"open_ns\":{open},\"scroll_ns\":{scroll:?},\"typing_ns\":{typing:?},\
         \"empty_bytes\":{empty},\"open_bytes\":{opened},\"peak_bytes\":{peak}}}"
    );
}
