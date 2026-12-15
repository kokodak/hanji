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

## Native launch and memory

For an end-to-end process measurement, use an idle Mac with a logged-in desktop and a local **release** build of Hanji.app. Choose a trusted document without remote resources. The probe makes a temporary copy and opens visible Hanji windows. Leave the windows alone until the run finishes. Use a dedicated test account to keep the environment stable.

```sh
mkdir -p target/benchmarks
xcrun swiftc -O scripts/benchmarks/launch.swift -o target/benchmarks/launch
target/benchmarks/launch /path/to/Hanji.app /path/to/document.md > target/benchmarks/native.json
```

The [probe](../../scripts/benchmarks/launch.swift) launches the app bundle's executable directly. It alternates the welcome screen and the supplied file, reversing order each round. Discard the first four rounds, then use the median of five runs per case. The OS file cache is warm. No existing app instance is quit.

- `windowMS` starts immediately before spawning the child process. It ends on the first observation of an on-screen layer-zero window at least 300 × 180 points in that process. The probe polls approximately every 8 ms. A registered window does not confirm the text has appeared or input is ready.
- `footprintBytes` records the child process's physical footprint every 250 ms after window detection. For each measured run, take the median of the last eight samples of the six-second observation.
- `peakBytes` is the kernel's process lifetime high-water mark at the last sample. Divide by 1,048,576 for MiB. This probe measures the Hanji process only.

The probe uses window metadata and process statistics. It does not record screen contents. Record the app revision, hardware, power mode and display settings alongside results. Avoid combining these values with GPUI test-process measurements.

## Continuous integration

The regular Rust job checks the Python tooling and type-checks the native probe. To collect a new baseline, select **Actions → Hanji benchmarks → Run workflow** and choose a revision. The [manual workflow](../../.github/workflows/benchmarks.yml) runs the generated suite on macOS and posts a summary. It retains only `results.json` and `summary.md` for 30 days. Custom inputs and native windows stay local.

Match the fixture hashes, runner architecture and toolchain before comparing revisions. Shared runners can vary in load. Recheck suspected regressions on the same machine. A measurement or correctness failure fails the workflow. Timings have no pass/fail thresholds.
