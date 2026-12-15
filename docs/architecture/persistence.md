# Persistence

Status: Current

Hanji treats local Markdown files as durable state. Persistence is intentionally a native adapter around the portable editor, not a feature of the editor engine itself.

## Document Session

`hanji-storage::DocumentSession` owns:

- the current file path;
- a `hanji-editor::Editor`;
- the source from the last successful save;
- a monotonic text revision;
- whether an existing file established the baseline.

The session forwards `set_selection`, `replace_text`, and `execute` to the editor. It exposes the editor only as `&Editor`, preventing callers from changing source without dirty-state tracking.

## Dirty and Revision Semantics

Dirty state answers one question: does the current source differ from the last successfully saved source?

It is computed from source equality, not revision equality. This means an edit marks the session dirty, but undoing exactly back to the saved source makes it clean again.

The revision is a monotonic notification counter. It increments for each successful operation whose `Update::text_changed()` is true. Selection-only operations and no-op commands do not increment it.

## Open and Save

Opening reads the complete UTF-8 Markdown file into a new editor. Opening and successful saves share the source allocation with the saved baseline. The first subsequent single edit copies the unchanged prefix and suffix directly around the replacement, reserving up to 4 KiB for further typing. The editor can reuse its line index because the saved baseline holds only the source.

Before a normal save the session compares the disk bytes with its baseline. Changes, deletion, or unexpected creation block the write. Save As allows a separate copy or a replacement explicitly confirmed in the native dialog. The comparison does not lock out concurrent writers during the subsequent atomic write.

Creating or opening a document, closing a window, and quitting all use the same Save, Cancel, or Discard prompt for unsaved changes. Save resumes the requested action only after a successful write, including when an untitled draft needs a destination. Cancellation and save errors keep the document open. Selecting a folder leaves the active document untouched.

Saving performs these steps.

1. Borrow the editor's current source or use the supplied copy with rebased paths.
2. Create a unique temporary file beside the destination.
3. Write all bytes and synchronize the temporary file.
4. Rename the temporary file over the destination.
5. Best-effort synchronize the parent directory.
6. Update the saved baseline only after the write succeeds.

On failure, the temporary file is removed when possible and the session keeps its previous path and saved baseline. `save_as` updates the active path only after a successful write.

## Image Imports

Pasting raster image data or dropping raster files creates new files in `assets/` beside a named document. Imports use unique names and leave the original files untouched. Undo removes the Markdown insertion only. Files remain available for redo and for other references. Save As keeps the original images in place. When copying a named document to another folder the app rewrites recognized relative image destinations, including shared reference definitions, relative to the new directory. It updates the editor in one undo step after the file write succeeds.

## Boundaries

- File dialogs and unsaved-change prompts belong to `apps/hanji`.
- File bytes, paths, atomic replacement, and saved-state tracking belong to `hanji-storage`.
- Source editing and history belong to `hanji-editor` and lower layers.
- Browser persistence is a future platform adapter and must not be added to `hanji-storage`.

Hanji reads and writes the whole file.

## File Monitoring and Auto Save

The desktop window checks the modification timestamp and length of saved files once per second and compares the file with the saved baseline on a change. External edits never replace the open document automatically. Reload prompts before discarding local edits. Auto Save is off by default and applies to previously saved documents in this window after two idle seconds. Composition, conflicts, and unsaved new paths suspend automatic writes. The normal save path always compares file bytes before writing.

## Recovery

The desktop app checkpoints unsaved drafts in a private Hanji application support directory. Each window holds a lock. The journal records the original path, saved baseline and current source so restoring retains conflict detection. A checkpoint replaces its predecessor atomically. Saving, undoing to the baseline or explicitly discarding a document clears its checkpoint. The latest edits since the previous checkpoint can be lost on abrupt exit.

A new window offers the latest abandoned draft. Recovery requires an explicit choice and never writes to the document on its own.
