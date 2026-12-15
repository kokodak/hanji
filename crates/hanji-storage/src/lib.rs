//! Native Markdown file persistence and document sessions.
//!
//! Storage delegates editing behavior to `hanji-editor`; it does not define editor policy.

mod recovery;
pub use recovery::Recovery;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use hanji_editor::{Command, Editor, Error as EditorError, TextInput, TextSelection, Update};

#[derive(Debug)]
pub struct DocumentSession {
    path: PathBuf,
    editor: Editor,
    saved_text: String,
    on_disk: bool,
    revision: u64,
}

impl DocumentSession {
    pub fn open(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let text = read_markdown(&path)?;

        let mut session = Self::new(path, text);
        session.on_disk = true;
        Ok(session)
    }

    pub fn new(path: impl Into<PathBuf>, text: impl Into<String>) -> Self {
        let text = text.into();
        // Leave room for typing in the existing editable copy. Keep the disk
        // baseline exact and bound the extra space to 4 KiB per session.
        let mut editable = String::with_capacity(text.len() + text.len().min(4096));
        editable.push_str(&text);

        Self {
            path: path.into(),
            editor: Editor::new(editable),
            saved_text: text,
            on_disk: false,
            revision: 0,
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn editor(&self) -> &Editor {
        &self.editor
    }

    pub fn on_disk(&self) -> bool {
        self.on_disk
    }

    pub fn disk_changed(&self) -> io::Result<bool> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(!self.on_disk || bytes != self.saved_text.as_bytes()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(self.on_disk),
            Err(e) => Err(e),
        }
    }

    pub fn is_dirty(&self) -> bool {
        self.editor.source() != self.saved_text
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    pub fn set_source_mode(&mut self, enabled: bool) {
        self.editor.set_source_mode(enabled);
    }

    pub fn end_undo_group(&mut self) {
        self.editor.end_undo_group();
    }

    pub fn execute(&mut self, command: Command) -> Result<Update, EditorError> {
        let update = self.editor.execute(command)?;
        self.track_update(update);
        Ok(update)
    }

    pub fn replace_text(&mut self, input: TextInput) -> Result<Update, EditorError> {
        let update = self.editor.replace_text(input)?;
        self.track_update(update);
        Ok(update)
    }

    pub fn set_selection(&mut self, selection: TextSelection) -> Result<Update, EditorError> {
        let update = self.editor.set_selection(selection)?;
        self.track_update(update);
        Ok(update)
    }

    pub fn save(&mut self) -> io::Result<()> {
        self.end_undo_group();
        // Compare contents even for a clean editor. Another writer may have replaced the file.
        match fs::read(&self.path) {
            Ok(bytes) if self.on_disk && bytes == self.saved_text.as_bytes() => {
                if !self.is_dirty() {
                    return Ok(());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound && !self.on_disk => {}
            Ok(_) => return Err(conflict()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(conflict()),
            Err(e) => return Err(e),
        }
        self.save_as(self.path.clone())
    }

    pub fn save_as(&mut self, path: impl Into<PathBuf>) -> io::Result<()> {
        self.save_copy(path, self.editor.source().to_owned())
    }

    /// Commit any rebased paths to the open document only after the destination is durable.
    pub fn save_copy(&mut self, path: impl Into<PathBuf>, text: String) -> io::Result<()> {
        let path = path.into();
        write_markdown(&path, &text)?;
        if text != self.editor.source() {
            let end = self.editor.len();
            let input = TextInput::literal(&text)
                .replacing(hanji_editor::TextRange::new(0, end))
                .selecting_after(TextSelection::caret(0));
            self.replace_text(input)
                .map_err(|_| io::Error::other("Could not apply rebased paths"))?;
        }
        self.end_undo_group();
        self.path = path;
        self.saved_text = text;
        self.on_disk = true;
        Ok(())
    }

    fn track_update(&mut self, update: Update) {
        if update.text_changed() {
            self.mark_changed();
        }
    }

    fn mark_changed(&mut self) {
        self.revision = self.revision.saturating_add(1);
    }
}

fn conflict() -> io::Error {
    io::Error::new(
        io::ErrorKind::AlreadyExists,
        "File changed on disk. Use Save As to keep a copy.",
    )
}

pub fn read_markdown(path: impl AsRef<Path>) -> io::Result<String> {
    fs::read_to_string(path)
}

/// Create a unique sibling asset without replacing existing files.
pub fn store_image(document: &Path, extension: &str, bytes: &[u8]) -> io::Result<PathBuf> {
    if !matches!(extension, "png" | "jpg" | "gif" | "webp" | "bmp" | "tiff") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Unsupported image type.",
        ));
    }
    let parent = document.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let directory = parent.join("assets");
    match fs::create_dir(&directory) {
        Ok(()) => {}
        Err(e)
            if e.kind() == io::ErrorKind::AlreadyExists
                && directory.symlink_metadata()?.is_dir() => {}
        Err(e) => return Err(e),
    }
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let relative = PathBuf::from("assets").join(format!("image-{timestamp}.{extension}"));
    let path = parent.join(&relative);
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    if let Err(error) = file.write_all(bytes).and_then(|_| file.sync_all()) {
        let _ = fs::remove_file(path);
        return Err(error);
    }
    Ok(relative)
}

pub fn write_markdown(path: impl AsRef<Path>, text: &str) -> io::Result<()> {
    write_atomic(path, text.as_bytes())
}

pub fn write_atomic(path: impl AsRef<Path>, bytes: &[u8]) -> io::Result<()> {
    let path = path.as_ref();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let temp_path = unique_temp_path(path)?;

    let result = write_temp_and_rename(path, &temp_path, bytes);

    if result.is_err() {
        let _ = fs::remove_file(&temp_path);
    }

    result?;
    sync_directory(parent);

    Ok(())
}

fn write_temp_and_rename(path: &Path, temp_path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut temp_file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(temp_path)?;

    temp_file.write_all(bytes)?;
    temp_file.sync_all()?;
    drop(temp_file);

    fs::rename(temp_path, path)
}

fn unique_temp_path(path: &Path) -> io::Result<PathBuf> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "atomic writes require a file path",
        )
    })?;

    let file_name = file_name.to_string_lossy();
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();

    Ok(parent.join(format!(
        ".{}.{}.{}.tmp",
        file_name,
        std::process::id(),
        timestamp
    )))
}

fn sync_directory(path: &Path) {
    if let Ok(directory) = File::open(path) {
        let _ = directory.sync_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_typing_run_reuses_the_opened_buffer_and_preserves_the_baseline() {
        let directory = TestDirectory::new("first-edit");
        let path = directory.path().join("note.md");
        let text = "text\n".repeat(20_000);
        fs::write(&path, &text).unwrap();
        let mut session = DocumentSession::open(&path).unwrap();
        let storage = session.editor().source().as_ptr();
        session
            .set_selection(TextSelection::caret(text.len() / 2))
            .unwrap();
        for _ in 0..20 {
            session.editor().projection_index().line(10_000).unwrap();
            session.replace_text(TextInput::typing("x")).unwrap();
            assert_eq!(session.editor().source().as_ptr(), storage);
        }
        assert!(session.is_dirty());
        assert!(!session.disk_changed().unwrap());
        session.execute(Command::Undo).unwrap();
        assert!(!session.is_dirty());
        assert_eq!(session.editor().source(), text);
    }

    #[test]
    fn imported_images_are_distinct_sibling_files() {
        let dir = TestDirectory::new("assets");
        let doc = dir.path().join("notes.md");
        let first = store_image(&doc, "png", b"first").unwrap();
        let next = store_image(&doc, "png", b"next").unwrap();
        assert_ne!(first, next);
        assert!(first.starts_with("assets"));
        assert_eq!(fs::read(dir.path().join(first)).unwrap(), b"first");
        assert!(store_image(&doc, "../other", b"").is_err());
        assert!(!doc.exists());
    }

    #[test]
    fn reads_and_writes_markdown() {
        let directory = TestDirectory::new("read-write");
        let path = directory.path().join("note.md");

        write_markdown(&path, "# Hanji\n").unwrap();

        assert_eq!(read_markdown(&path).unwrap(), "# Hanji\n");
    }

    #[test]
    fn replaces_existing_file_atomically() {
        let directory = TestDirectory::new("replace");
        let path = directory.path().join("note.md");

        fs::write(&path, "before").unwrap();
        write_markdown(&path, "after").unwrap();

        assert_eq!(read_markdown(&path).unwrap(), "after");
    }

    #[test]
    fn removes_temp_file_when_write_fails() {
        let directory = TestDirectory::new("cleanup");
        let missing_parent = directory.path().join("missing");
        let path = missing_parent.join("note.md");

        let error = write_markdown(&path, "content").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn rejects_directory_path() {
        let directory = TestDirectory::new("directory-path");

        let error = write_markdown(directory.path(), "content").unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::IsADirectory);
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 0);
    }

    #[test]
    fn recovery_skips_live_windows_and_preserves_the_conflict_baseline() {
        use std::sync::Arc;
        let dir = TestDirectory::new("drafts");
        let path = dir.path().join("a note.md");
        fs::write(&path, "on disk").unwrap();
        let mut s = DocumentSession::open(&path).unwrap();
        s.replace_text(TextInput::literal("draft\n")).unwrap();
        let journal = Arc::new(Recovery::create(dir.path()).unwrap());
        journal.checkpoint(&s).unwrap()().unwrap();
        assert!(Recovery::latest(dir.path()).unwrap().is_none());
        drop(journal);
        fs::write(&path, "external").unwrap();
        let (journal, mut recovered) = Recovery::latest(dir.path()).unwrap().unwrap();
        assert_eq!(recovered.editor().source(), "draft\non disk");
        assert!(recovered.save().is_err());
        let journal = Arc::new(journal);
        let pending = journal.checkpoint(&recovered).unwrap();
        journal.clear().unwrap();
        pending().unwrap();
        drop(journal);
        assert!(Recovery::latest(dir.path()).unwrap().is_none());
    }

    #[test]
    fn opens_document_session_from_disk() {
        let directory = TestDirectory::new("session-open");
        let path = directory.path().join("note.md");
        fs::write(&path, "# Hanji\n").unwrap();

        let session = DocumentSession::open(&path).unwrap();

        assert_eq!(session.path(), path.as_path());
        assert_eq!(session.editor().source(), "# Hanji\n");
        assert!(!session.is_dirty());
    }

    #[test]
    fn session_tracks_dirty_state_after_text_input() {
        let directory = TestDirectory::new("session-dirty");
        let path = directory.path().join("note.md");
        let mut session = DocumentSession::new(&path, "Hanji");

        let update = session.replace_text(TextInput::typing(" notes")).unwrap();

        assert!(update.text_changed());
        assert!(session.is_dirty());
        assert_eq!(session.revision(), 1);
        assert_eq!(session.editor().source(), " notesHanji");
    }

    #[test]
    fn session_does_not_mark_noop_command_dirty() {
        let directory = TestDirectory::new("session-noop");
        let path = directory.path().join("note.md");
        let mut session = DocumentSession::new(&path, "Hanji");

        let update = session.execute(Command::DeleteBackward).unwrap();

        assert!(!update.changed());
        assert!(!session.is_dirty());
        assert_eq!(session.revision(), 0);
    }

    #[test]
    fn session_save_clears_dirty_state_and_writes_file() {
        let directory = TestDirectory::new("session-save");
        let path = directory.path().join("note.md");
        let mut session = DocumentSession::new(&path, "Hanji");

        session.replace_text(TextInput::typing(" notes")).unwrap();
        session.save().unwrap();

        assert!(!session.is_dirty());
        assert_eq!(read_markdown(&path).unwrap(), " notesHanji");
    }

    #[test]
    fn session_save_as_updates_path_and_clears_dirty_state() {
        let directory = TestDirectory::new("session-save-as");
        let old_path = directory.path().join("scratch.md");
        let new_path = directory.path().join("note.md");
        let mut session = DocumentSession::new(&old_path, "Hanji");

        session.replace_text(TextInput::typing(" notes")).unwrap();
        session.save_as(&new_path).unwrap();

        assert_eq!(session.path(), new_path.as_path());
        assert!(!session.is_dirty());
        assert_eq!(read_markdown(&new_path).unwrap(), " notesHanji");
    }

    #[test]
    fn session_save_as_keeps_path_when_write_fails() {
        let directory = TestDirectory::new("session-save-as-failure");
        let old_path = directory.path().join("scratch.md");
        let missing_parent = directory.path().join("missing");
        let new_path = missing_parent.join("note.md");
        let mut session = DocumentSession::new(&old_path, "Hanji");

        let error = session.save_as(&new_path).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert_eq!(session.path(), old_path.as_path());
    }

    #[test]
    fn session_undo_back_to_saved_text_clears_dirty_state() {
        let directory = TestDirectory::new("session-undo-clean");
        let path = directory.path().join("note.md");
        let mut session = DocumentSession::new(&path, "Hanji");

        session.replace_text(TextInput::typing(" notes")).unwrap();
        assert!(session.is_dirty());

        let update = session.execute(Command::Undo).unwrap();

        assert!(update.text_changed());
        assert!(!session.is_dirty());
        assert_eq!(session.editor().source(), "Hanji");
    }

    #[test]
    fn undo_after_save_restores_the_saved_version() {
        let directory = TestDirectory::new("save-boundary");
        let mut session = DocumentSession::new(directory.path().join("note.md"), "");
        session.replace_text(TextInput::typing("a")).unwrap();
        session.save().unwrap();
        session.replace_text(TextInput::typing("b")).unwrap();
        session.execute(Command::Undo).unwrap();
        assert_eq!(session.editor().source(), "a");
        assert!(!session.is_dirty());
    }

    #[test]
    fn session_selection_change_is_not_undoable_or_dirty() {
        let directory = TestDirectory::new("session-selection-setter");
        let path = directory.path().join("note.md");
        let mut session = DocumentSession::new(&path, "Hanji");

        let update = session.set_selection(TextSelection::caret(5)).unwrap();

        assert!(update.selection_changed());
        assert!(!session.is_dirty());
        assert!(!session.editor().can_undo());
        assert_eq!(session.editor().selection(), TextSelection::caret(5));
    }

    #[test]
    fn refuses_external_changes_even_when_clean_and_preserves_unsaved_text() {
        let directory = TestDirectory::new("conflict");
        let path = directory.path().join("note.md");
        fs::write(&path, "base").unwrap();
        let mut session = DocumentSession::open(&path).unwrap();
        fs::write(&path, "edit").unwrap();
        assert_eq!(
            session.save().unwrap_err().kind(),
            io::ErrorKind::AlreadyExists
        );
        session.replace_text(TextInput::typing("local ")).unwrap();
        assert!(session.save().is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "edit");
        assert!(session.is_dirty());
        fs::remove_file(&path).unwrap();
        assert!(session.save().is_err());
        assert!(!path.exists());
        session.save_as(directory.path().join("copy.md")).unwrap();
        assert_eq!(read_markdown(session.path()).unwrap(), "local base");
        assert!(!session.is_dirty());
    }

    #[test]
    fn a_new_document_cannot_replace_a_file_created_after_open() {
        let directory = TestDirectory::new("late-creation");
        let path = directory.path().join("new.md");
        let mut session = DocumentSession::new(&path, "");
        fs::write(&path, "another document").unwrap();
        assert!(session.save().is_err());
        assert_eq!(read_markdown(path).unwrap(), "another document");
    }

    struct TestDirectory {
        path: PathBuf,
    }

    impl TestDirectory {
        fn new(name: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("hanji-storage-{}-{}", name, std::process::id()));

            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();

            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDirectory {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }
}
