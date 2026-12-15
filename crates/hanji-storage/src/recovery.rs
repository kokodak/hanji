use super::*;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// The lock survives atomic replacement of the adjacent draft.
pub struct Recovery {
    path: PathBuf,
    _lock: File,
    generation: AtomicU64,
    writer: Mutex<()>,
}

impl Recovery {
    pub fn create(root: &Path) -> io::Result<Self> {
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(root)?;
        if !root.symlink_metadata()?.is_dir() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        Self::acquire(root.join(format!("{nonce}-{}.draft", std::process::id())))
    }

    fn acquire(path: PathBuf) -> io::Result<Self> {
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        Ok(Self {
            path,
            _lock: lock,
            generation: AtomicU64::new(0),
            writer: Mutex::new(()),
        })
    }

    pub fn latest(root: &Path) -> io::Result<Option<(Self, DocumentSession)>> {
        let mut files = Vec::new();
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            if entry.path().extension().is_some_and(|e| e == "draft")
                && entry.file_type()?.is_file()
            {
                files.push((entry.metadata()?.modified()?, entry.path()));
            }
        }
        files.sort_unstable();
        for (_, path) in files.into_iter().rev() {
            if let Ok(journal) = Self::acquire(path)
                && let Ok(session) = journal.read()
            {
                return Ok(Some((journal, session)));
            }
        }
        Ok(None)
    }

    fn read(&self) -> io::Result<DocumentSession> {
        let raw = fs::read_to_string(&self.path)?;
        let invalid = || io::Error::from(io::ErrorKind::InvalidData);
        let (header, body) = raw.split_once('\n').ok_or_else(invalid)?;
        let mut fields = header.split(' ');
        let mut number = || {
            fields
                .next()
                .and_then(|n| n.parse::<usize>().ok())
                .ok_or_else(invalid)
        };
        let (path, body) = body.split_at_checked(number()?).ok_or_else(invalid)?;
        let (baseline, source) = body.split_at_checked(number()?).ok_or_else(invalid)?;
        let mut session = DocumentSession::new(path, source);
        session.saved_text = Arc::new(baseline.to_owned());
        session.on_disk = number()? == 1;
        if !session.is_dirty() {
            return Err(invalid());
        }
        Ok(session)
    }

    /// Capture the revision on the editor thread and write it in the background.
    pub fn checkpoint(
        self: &Arc<Self>,
        session: &DocumentSession,
    ) -> io::Result<impl FnOnce() -> io::Result<()> + Send + 'static> {
        let path = session.path.to_str().ok_or(io::ErrorKind::InvalidData)?;
        let draft = format!(
            "{} {} {}\n{}{}{}",
            path.len(),
            session.saved_text.len(),
            u8::from(session.on_disk),
            path,
            session.saved_text,
            session.editor.source()
        );
        let journal = self.clone();
        let ticket = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        Ok(move || {
            let _guard = journal.writer.lock().unwrap();
            if journal.generation.load(Ordering::SeqCst) == ticket {
                write_atomic(&journal.path, draft.as_bytes())?;
            }
            Ok(())
        })
    }

    pub fn clear(&self) -> io::Result<()> {
        self.generation.fetch_add(1, Ordering::SeqCst);
        let _guard = self.writer.lock().unwrap();
        match fs::remove_file(&self.path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

impl Drop for Recovery {
    fn drop(&mut self) {
        if !self.path.exists() {
            let _ = fs::remove_file(self.path.with_extension("lock"));
        }
    }
}
