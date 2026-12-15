# Hanji benchmarks

Status: Current

These checks measure Hanji on fixed local documents. They do not require network access, a private notebook, or a screen recording.

## Test documents

Generate the fixtures in a new directory from the repository root. The generator refuses to overwrite an existing directory.

```sh
python3 -B scripts/benchmarks/fixtures.py target/bench-fixtures
python3 -B -m unittest discover -s scripts/benchmarks
```

| File | Bytes | Source lines | Purpose |
| --- | ---: | ---: | --- |
| `small.md` | 2,048 | 173 | Everyday note with inline emphasis |
| `book.md` | 4,502,442 | 51,512 | Long-form text with 1,223 headings and blank lines |
| `short-lines.md` | 5,242,880 | 162,945 | Many small paragraphs |
| `long-lines.md` | 5,242,880 | 5,217 | Soft wrapping and fewer line records |

The [generator](../../scripts/benchmarks/fixtures.py) produces UTF-8 text with LF endings. The final newline creates an empty source line. The two 5 MiB cases share the same 128 central lines of 256 bytes each. Outside that span, only the placement of line breaks changes. Time edits in the center to distinguish line-count effects from changes in the text immediately around the caret.

## Release-mode GPUI workload

Use `make benchmark` on macOS with Xcode and Metal installed. The [runner](../../scripts/benchmarks/run.py) builds the release test binary once, generates disposable input, and runs each fixture in four warm-up processes followed by five recorded processes. If needed, pass `METAL_TOOLCHAIN` as for `make app`.

- `target/benchmarks/summary.md` contains the human-readable table.
- `target/benchmarks/results.json` contains the revision, Rust version, platform, sample counts, fixture hashes, individual samples and summaries.
- `make benchmark FILE=/absolute/path/to/document.md` runs a local file on a temporary copy and writes to `target/benchmarks/custom/`. The result uses the label `custom`. Keep custom runs private. The file hash and document dimensions are recorded.

The [test](../../apps/hanji/src/integration_tests/benchmark.rs) observes these intervals inside each fresh test process.

| Metric | Measurement |
| --- | --- |
| Init | Test editor creation through the first settled welcome view |
| New | Dispatch of Command-N through completion of the test event queue |
| Open | Local file open through initial layout with the sidebar closed |
| Scroll update | One of 32 evenly spaced vertical offsets through layout. The test checks that the last source offset is reachable |
| Input | Insertion of one ASCII character at the middle source line through layout, repeated 20 times. The test checks the exact inserted text |
| Empty, opened, peak | macOS physical footprint after New and Open, and process lifetime high-water mark sampled after typing |

Each phase ends when the test event queue settles. The runner reports milliseconds and MiB. Timing samples in JSON use nanoseconds and memory samples use bytes. The table shows medians across processes for single observations, and nearest-rank p95 across the 100 input and 160 scroll events per fixture. Individual events from the same process share caches. Compare runs from equivalent hardware and builds.

These are test-process measurements. They exclude application launch, Metal presentation, and display timing. A scroll update duration cannot establish how many frames the display dropped. Whole-process memory includes the test runtime. Use separate native runs to characterize the shipped app.
