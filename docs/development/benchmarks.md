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
