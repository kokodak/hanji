# Changelog

All notable changes to Hanji will be documented in this file.

The format is based on [Keep a Changelog], and this project follows [Semantic Versioning].

## [Unreleased]

## [0.3.0] - 2026-12-15

### Added

- Press `Command+P` to find a Markdown file by name or relative path, including files in collapsed folders. Use the arrow keys and Enter to open a result.
- Expand nested folders in Files and drag the divider to resize the sidebar. Press Escape during a drag to restore its previous width.
- Added repeatable benchmarks for opening, editing and scrolling through Markdown documents, along with macOS launch and memory measurements.

### Changed

- One Open action now accepts files and folders. Opening a file shows its parent folder in Files. Choosing a folder keeps the current document open.
- Replaced the heading outline in the sidebar with the file tree. The status bar shows the current line, line count and a `[+]` marker for unsaved changes.
- Folder scans run in the background. Files reuses the results and renders only visible rows.
- Formatting a selection across several lines applies markers to each nonempty line, preserving existing styles, list prefixes and blank lines.
- Editing large documents now reuses the text buffer and unchanged Markdown rows. Undo history stores reversible edits, and opening a file shares the saved text until the first edit.

### Fixed

- Hanji asks before replacing unsaved work when creating or opening a document.
- Typing a complete closing marker now skips the matching characters that Hanji already inserted. Nested bold and italic spans can share opening or closing markers on the same line.
- Enter and Backspace preserve list and quote boundaries. Nested items align with the parent text and move with their parent when indented.
- Editing a reference link targets its shared definition. Resizing a reference image keeps its original reference key.
- Copying Markdown cells between tables preserves inline formatting and the destination column alignment.
- macOS packages now include Hanji's license and third-party notices in the app bundle.

## [0.2.0] - 2026-12-14

### Added

- Added source mode (`Command+Shift+M`) and find and replace across the Markdown source, including hidden markers. Replace All can be undone in one step.
- Added a heading outline and navigation to local Markdown files and headings.
- Added local and HTTPS image previews, image paste and drop for saved documents, and proportional resizing by dragging the lower-right handle. Double-click an image to edit its Markdown.
- Added a Table menu for inserting tables, editing rows and columns, and aligning cells. Use Tab and Shift+Tab to move between cells or paste a range from a spreadsheet.
- Added language selection and syntax highlighting for fenced code blocks, plus support for nested blockquotes, underscore emphasis, multi-backtick code spans, link titles, and reference links and images.
- Added draft recovery, external file change detection, and Reload from Disk. Optional Auto Save writes changes to saved files after two idle seconds.
- Added a portable Rust editor API, a project website, and a developer guide.

### Changed

- Extended automatic marker pairing, multiline formatting, and ordered list renumbering. Pasting a URL over selected text now creates a link.
- Grouped continuous typing and input method composition into logical undo steps. Keyboard navigation now crosses line boundaries and respects hidden Markdown.
- Table cells now render inline formatting, links, and images.
- Improved typing and scrolling in large documents by reusing unchanged Markdown blocks and measuring rows near the viewport.
- Live preview loads HTTPS images automatically. Opening a document can disclose your IP address and the requested URL to image hosts. Source mode skips image loading.

### Fixed

- Fixed crashes when typing `![` or editing image and link labels around Unicode text. Image requests now wait until the caret leaves a new destination.
- Fixed clipped heading text on macOS and kept the caret visible after large pastes and jumps through long documents.
- Preserved CRLF line endings during Markdown edits and relative image paths when saving a copy in another folder.
- Protected unsaved edits when closing documents or quitting and added conflict checks before overwriting a file.

## [0.1.2] - 2026-07-15

### Added

- Added source-backed Markdown table preview with wrapped cell editing, rectangular cell selection, and Markdown source copying.
- Added `Option+Backspace` and `Command+Backspace` shortcuts for word and line-prefix deletion.
- Added keyboard shortcut reference documentation.
- Added GitHub Actions CI for app and workspace checks.

### Changed

- Updated the README and contributor guidance, including AI-assisted contribution disclosure.

### Fixed

- Fixed long soft-wrapped documents so their final rendered rows remain within the reachable scroll extent.

## [0.1.1] - 2026-07-04

### Added

- Added a welcome screen with create and open actions.
- Added a Markdown file browser sidebar for opened folders.

### Changed

- Refined the file browser sidebar layout and status bar integration.
- Updated the README project overview and contributor-facing templates.

### Fixed

- Restored Hanji windows when reopening the macOS app after closing them.
- Improved save-as behavior for new untitled documents.
- Restricted document opening to Markdown files.
- Removed redundant opened-file status copy from the editor chrome.

## [0.1.0] - 2026-07-02

### Added

- Added the Rust GPUI desktop editor as the main Hanji app.
- Added source-backed WYSIWYG Markdown preview for headings, inline emphasis, strong text, inline code, links, autolinks, raw URLs, strikethrough, blockquotes, lists, checkboxes, horizontal rules, and fenced code blocks.
- Added local file open and save support for Markdown files.
- Added core crates for text editing, Markdown projection, local storage, and future plugin API boundaries.
- Added macOS DMG packaging and GitHub Release automation for preview distribution.

[Unreleased]: https://github.com/kokodak/hanji/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/kokodak/hanji/compare/v0.2.0...v0.3.0
[0.2.0]: https://github.com/kokodak/hanji/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/kokodak/hanji/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/kokodak/hanji/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/kokodak/hanji/releases/tag/v0.1.0
[Keep a Changelog]: https://keepachangelog.com/en/2.0.0/
[Semantic Versioning]: https://semver.org/spec/v2.0.0.html
