use super::*;
use gpui::{Menu, MenuItem, OsAction, SystemMenuType};

pub(super) fn app_menus() -> Vec<Menu> {
    vec![
        Menu {
            name: "Hanji".into(),
            items: vec![
                MenuItem::os_submenu("Services", SystemMenuType::Services),
                MenuItem::separator(),
                MenuItem::action("Quit Hanji", Quit),
            ],
        },
        Menu {
            name: "File".into(),
            items: vec![
                MenuItem::action("New", NewDocument),
                MenuItem::action("Open…", OpenDocument),
                MenuItem::action("Open Folder…", OpenFolder),
                MenuItem::separator(),
                MenuItem::action("Close", CloseDocument),
                MenuItem::action("Save", Save),
                MenuItem::action("Save As…", SaveAs),
                MenuItem::action("Toggle Auto Save", ToggleAutosave),
                MenuItem::action("Reload from Disk…", ReloadDocument),
            ],
        },
        Menu {
            name: "Edit".into(),
            items: vec![
                MenuItem::os_action("Undo", Undo, OsAction::Undo),
                MenuItem::os_action("Redo", Redo, OsAction::Redo),
                MenuItem::separator(),
                MenuItem::os_action("Cut", Cut, OsAction::Cut),
                MenuItem::os_action("Copy", Copy, OsAction::Copy),
                MenuItem::os_action("Paste", Paste, OsAction::Paste),
                MenuItem::os_action("Select All", SelectAll, OsAction::SelectAll),
                MenuItem::separator(),
                MenuItem::action("Find…", Find),
                MenuItem::action("Find and Replace…", FindReplace),
                MenuItem::action("Find Next", FindNext),
                MenuItem::action("Find Previous", FindPrevious),
            ],
        },
        Menu {
            name: "Format".into(),
            items: vec![
                MenuItem::action("Bold", ToggleStrong),
                MenuItem::action("Italic", ToggleItalic),
                MenuItem::action("Inline Code", ToggleCode),
                MenuItem::action("Insert Link", InsertLink),
                MenuItem::separator(),
                MenuItem::action("Edit Code Block Language", EditCodeLanguage),
            ],
        },
        Menu {
            name: "Table".into(),
            items: vec![
                MenuItem::action("Insert Table", InsertTable),
                MenuItem::separator(),
                MenuItem::action("Insert Row Below", TableAddRow),
                MenuItem::action("Delete Row", TableRemoveRow),
                MenuItem::action("Move Row Up", TableMoveRowUp),
                MenuItem::action("Move Row Down", TableMoveRowDown),
                MenuItem::separator(),
                MenuItem::action("Insert Column Right", TableAddColumn),
                MenuItem::action("Delete Column", TableRemoveColumn),
                MenuItem::action("Move Column Left", TableMoveColumnLeft),
                MenuItem::action("Move Column Right", TableMoveColumnRight),
                MenuItem::separator(),
                MenuItem::action("Align Left", TableAlignLeft),
                MenuItem::action("Align Center", TableAlignCenter),
                MenuItem::action("Align Right", TableAlignRight),
            ],
        },
        Menu {
            name: "View".into(),
            items: vec![
                MenuItem::action("Toggle File Browser", ToggleFileBrowser),
                MenuItem::action("Toggle Outline", ToggleOutline),
                MenuItem::separator(),
                MenuItem::action("Toggle Markdown Source", ToggleSource),
            ],
        },
    ]
}
