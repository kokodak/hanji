//! Repeatable release-mode timings. No filesystem or network inputs.
use hanji_editor::{Command, Editor, TextInput, TextSelection};
use std::{hint::black_box, time::Instant};

fn report(name: &str, mut run: impl FnMut()) {
    let mut times = Vec::new();
    for _ in 0..11 {
        let start = Instant::now();
        run();
        times.push(start.elapsed().as_micros());
    }
    times.sort_unstable();
    println!("{name} median={} us max={} us", times[5], times[10]);
}

fn main() {
    let paragraph =
        "Text with **bold** and [docs](doc.md), a task and more words to exercise line wrapping. "
            .repeat(3)
            + "\n";
    for mb in [1, 5] {
        let source = paragraph.repeat(mb * 1024 * 1024 / paragraph.len());
        let mut editor = Editor::new(&source);
        println!("bytes={} lines={}", editor.len(), editor.line_count());
        report("paste", || {
            let mut target = Editor::new("");
            black_box(target.replace_text(TextInput::literal(&source)).unwrap());
        });
        report("projection", || {
            black_box(editor.projection().lines());
        });
        let pos = editor.len() / 2;
        report("move", || {
            for offset in pos..pos + 10 {
                black_box(editor.set_selection(TextSelection::caret(offset)).unwrap());
            }
        });
        report("edit + undo", || {
            editor.replace_text(TextInput::typing("x")).unwrap();
            black_box(editor.execute(Command::Undo).unwrap());
        });

        let middle = editor.line_count() / 2;
        let pos = editor.line_range(middle).unwrap().start + 5;
        editor.set_selection(TextSelection::caret(pos)).unwrap();
        let read_window = |editor: &Editor| {
            let projection = editor.cached_projection();
            for index in middle - 50..middle + 50 {
                black_box(projection.line(index).unwrap());
            }
        };
        read_window(&editor);
        report("type + project 100 lines", || {
            editor.replace_text(TextInput::typing("x")).unwrap();
            read_window(&editor);
        });
    }
}
