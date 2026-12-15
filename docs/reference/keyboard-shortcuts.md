# Keyboard Shortcuts

Status: Current

The desktop app binds these shortcuts in [`main.rs`](../../apps/hanji/src/main.rs). The [File, Edit, Format, and View menus](../../apps/hanji/src/menus.rs) expose the same actions for document management, search, formatting, and navigation.

## Document

| Action | Shortcut |
| --- | --- |
| New document | ⌘ N |
| Open Markdown file or folder | ⌘ O |
| Find file in the current folder | ⌘ P |
| Save | ⌘ S |
| Save As | ⌘ Shift S |
| Close document | ⌘ W |
| Quit | ⌘ Q |

**Open** accepts a Markdown file or a folder. Choosing a file opens it and shows its parent folder in **Files**. Choosing a folder updates the list and leaves the current document open.

**New** keeps the current folder and uses it as the initial save location. If a new or opened document would replace unsaved work, choose **Save**, **Cancel**, or **Discard**. The status bar shows `[+]` for unsaved work and the current source line and line count. Click the document name to reveal it in **Files**.

**Find File** (also `:find`) filters the current list by filename or relative path, ignoring case. Filename matches come first. Use ↑ and ↓ or Shift Tab and Tab to select a result, Enter to open it, and Escape to cancel. With no folder selected, ⌘ P opens the file or folder picker. Hover over a file to see its full path.

**Files** shows folders containing Markdown documents. Click `+ folder/` to expand it or `- folder/` to collapse it. Find File searches collapsed folders too. Opening a result reveals its parent folders. Drag the divider to resize the sidebar, or press Escape during the drag to restore the previous width. The width lasts for the current window.

The list refreshes when the window becomes active. Folder scans skip nested `.git`, `.hg`, `.svn`, `target`, `node_modules`, `.venv`, `.build`, and `.next` directories. You can open one of these directories directly.

The File menu also offers **Toggle Auto Save** and **Reload from Disk…**. Auto Save starts off in each window and saves existing files after two idle seconds. Unsaved drafts are checkpointed separately for recovery on the next launch.

## Find and Replace

| Action | Shortcut |
| --- | --- |
| Find in source | ⌘ F |
| Find and replace | ⌘ Option F |
| Next match | ⌘ G or Enter in Find |
| Previous match | ⌘ Shift G or Shift Enter in a search field |
| Switch fields | Tab or Shift Tab |
| Replace current and advance | Enter in Replace |
| Close search | Escape |

Search is literal and case-sensitive. Matches wrap at both ends and include hidden Markdown. Replace All is one undo step.

## Formatting

| Action | Shortcut |
| --- | --- |
| Toggle strong | ⌘ B |
| Toggle italic | ⌘ I |
| Toggle inline code | ⌘ E |
| Select fenced code language | ⌘ Shift L |
| Insert link | ⌘ K |

## Editing

| Action | Shortcut |
| --- | --- |
| Select all | ⌘ A |
| Copy | ⌘ C |
| Cut | ⌘ X |
| Paste | ⌘ V |
| Undo | ⌘ Z |
| Redo | ⌘ Shift Z |
| Delete previous word | ⌥ Backspace |
| Delete to start of line | ⌘ Backspace |
| Indent list item or fenced code | Tab |
| Outdent list item or fenced code | Shift Tab |

## Tables

Use the Table menu to insert a two-column table, add or delete rows and columns, move body rows or columns, and align a column. Tab moves to the next cell and adds a body row at the end. Shift Tab moves back. Enter inserts a cell break. Cut and Delete clear rectangular selections. Paste tab-separated spreadsheet cells to expand a table.

Copying a rectangle puts Markdown on the clipboard. Pasting it into a Hanji table restores the cells from the target position, preserves inline Markdown, and keeps the destination column alignment. Pasting into ordinary text or source mode inserts the Markdown as written.

## View

| Action | Shortcut |
| --- | --- |
| Toggle Markdown source | ⌘ Shift M |
| Toggle file browser | ⌘ Shift E |
