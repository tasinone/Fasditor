//! The one command registry (AGENTS.md section 4): menus and keyboard
//! shortcuts are both generated from [`COMMANDS`], and every action runs
//! through `Editor::dispatch_command`. There is no second shortcut table.

/// The five title-bar menus, in display order.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuKind {
    File,
    Edit,
    Find,
    View,
    Help,
    /// Keyboard-only commands that appear in no menu.
    KeyboardOnly,
}

impl MenuKind {
    pub const ALL: [MenuKind; 5] = [
        MenuKind::File,
        MenuKind::Edit,
        MenuKind::Find,
        MenuKind::View,
        MenuKind::Help,
    ];

    pub fn title(self) -> &'static str {
        match self {
            MenuKind::File => "File",
            MenuKind::Edit => "Edit",
            MenuKind::Find => "Find",
            MenuKind::View => "View",
            MenuKind::Help => "Help",
            MenuKind::KeyboardOnly => "",
        }
    }
}

/// Every user action. Editing keys that are not commands (arrows, typing,
/// Tab-indent) stay in the editor's key handler and are not listed here.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CommandId {
    // File
    NewFile,
    OpenFile,
    OpenFolder,
    CloseFolder,
    Save,
    SaveAs,
    SaveAll,
    NewWindow,
    CloseWindow,
    CloseFile,
    RevertFile,
    CloseAllFiles,
    Exit,
    // Edit
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    SelectAll,
    // Find
    Find,
    FindNext,
    FindPrevious,
    Replace,
    ReplaceNext,
    ReplaceAll,
    ToggleMatchCase,
    ToggleRegex,
    ToggleWholeWord,
    GoToLine,
    // View
    Appearance,
    AppearanceDark,
    AppearanceLight,
    OpenThemesFolder,
    /// A user theme from the themes folder; the payload indexes the
    /// editor's loaded user themes. Dynamic rows have no static entry
    /// in `COMMANDS` — the View menu builds them from the folder.
    UserTheme(usize),
    WordWrap,
    ZoomIn,
    ZoomOut,
    ZoomReset,
    Terminal,
    // Help
    ViewLicense,
    About,
    // Keyboard-only (no menu entry)
    ToggleSidebar,
    ToggleTheme,
    CycleTabNext,
    CycleTabPrevious,
    RenameSelected,
    SplitRight,
    FocusGroup1,
    FocusGroup2,
    FocusGroup3,
    Fold,
    Unfold,
}

/// A keyboard shortcut: exact key name plus modifier state, matched
/// against `Keystroke` fields.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Shortcut {
    pub key: &'static str,
    pub control: bool,
    pub shift: bool,
    pub alt: bool,
}

const fn ctrl(key: &'static str) -> Shortcut {
    Shortcut {
        key,
        control: true,
        shift: false,
        alt: false,
    }
}

const fn ctrl_shift(key: &'static str) -> Shortcut {
    Shortcut {
        key,
        control: true,
        shift: true,
        alt: false,
    }
}

const fn ctrl_alt(key: &'static str) -> Shortcut {
    Shortcut {
        key,
        control: true,
        shift: false,
        alt: true,
    }
}

const fn alt(key: &'static str) -> Shortcut {
    Shortcut {
        key,
        control: false,
        shift: false,
        alt: true,
    }
}

const fn plain(key: &'static str) -> Shortcut {
    Shortcut {
        key,
        control: false,
        shift: false,
        alt: false,
    }
}

const fn shift(key: &'static str) -> Shortcut {
    Shortcut {
        key,
        control: false,
        shift: true,
        alt: false,
    }
}

/// One menu row (or keyboard-only binding). `shortcut_label` is the text
/// shown at the menu row's right edge; `shortcut` is the binding itself
/// (`None` for display-only labels like Alt+F4).
#[derive(Clone, Copy)]
pub struct CommandDef {
    pub id: Option<CommandId>,
    pub menu: MenuKind,
    pub label: &'static str,
    pub shortcut: Option<Shortcut>,
    pub shortcut_label: &'static str,
    pub separator: bool,
}

const fn cmd(
    id: CommandId,
    menu: MenuKind,
    label: &'static str,
    shortcut: Option<Shortcut>,
    shortcut_label: &'static str,
) -> CommandDef {
    CommandDef {
        id: Some(id),
        menu,
        label,
        shortcut,
        shortcut_label,
        separator: false,
    }
}

const fn sep(menu: MenuKind) -> CommandDef {
    CommandDef {
        id: None,
        menu,
        label: "",
        shortcut: None,
        shortcut_label: "",
        separator: true,
    }
}

const fn key_only(
    id: CommandId,
    label: &'static str,
    shortcut: Shortcut,
    shortcut_label: &'static str,
) -> CommandDef {
    CommandDef {
        id: Some(id),
        menu: MenuKind::KeyboardOnly,
        label,
        shortcut: Some(shortcut),
        shortcut_label,
        separator: false,
    }
}

use CommandId::*;
use MenuKind::*;

/// All commands in menu order. Keyboard-only bindings come last.
pub static COMMANDS: &[CommandDef] = &[
    // File
    cmd(NewFile, File, "New File", Some(ctrl("n")), "Ctrl+N"),
    cmd(OpenFile, File, "Open File…", Some(ctrl("o")), "Ctrl+O"),
    cmd(
        OpenFolder,
        File,
        "Open Folder…",
        Some(ctrl_shift("o")),
        "Ctrl+Shift+O",
    ),
    cmd(
        CloseFolder,
        File,
        "Close Folder",
        Some(ctrl_shift("w")),
        "Ctrl+Shift+W",
    ),
    sep(File),
    cmd(Save, File, "Save", Some(ctrl("s")), "Ctrl+S"),
    cmd(
        SaveAs,
        File,
        "Save As…",
        Some(ctrl_shift("s")),
        "Ctrl+Shift+S",
    ),
    cmd(SaveAll, File, "Save All", Some(ctrl_alt("s")), "Ctrl+Alt+S"),
    sep(File),
    cmd(
        NewWindow,
        File,
        "New Window",
        Some(ctrl_shift("n")),
        "Ctrl+Shift+N",
    ),
    // Alt+F4 is handled by the platform window-close path; label only.
    cmd(CloseWindow, File, "Close Window", None, "Alt+F4"),
    cmd(CloseFile, File, "Close File", Some(ctrl("w")), "Ctrl+W"),
    cmd(RevertFile, File, "Revert File", None, ""),
    cmd(
        CloseAllFiles,
        File,
        "Close All Files",
        Some(ctrl_alt("w")),
        "Ctrl+Alt+W",
    ),
    sep(File),
    cmd(Exit, File, "Exit", Some(ctrl("q")), "Ctrl+Q"),
    // Edit
    cmd(Undo, Edit, "Undo", Some(ctrl("z")), "Ctrl+Z"),
    cmd(Redo, Edit, "Redo", Some(ctrl("y")), "Ctrl+Y"),
    sep(Edit),
    cmd(Cut, Edit, "Cut", Some(ctrl("x")), "Ctrl+X"),
    cmd(Copy, Edit, "Copy", Some(ctrl("c")), "Ctrl+C"),
    cmd(Paste, Edit, "Paste", Some(ctrl("v")), "Ctrl+V"),
    sep(Edit),
    cmd(SelectAll, Edit, "Select All", Some(ctrl("a")), "Ctrl+A"),
    // Find
    cmd(
        CommandId::Find,
        MenuKind::Find,
        "Find",
        Some(ctrl("f")),
        "Ctrl+F",
    ),
    cmd(
        FindNext,
        MenuKind::Find,
        "Find Next",
        Some(plain("f3")),
        "F3",
    ),
    cmd(
        FindPrevious,
        MenuKind::Find,
        "Find Previous",
        Some(shift("f3")),
        "Shift+F3",
    ),
    cmd(
        Replace,
        MenuKind::Find,
        "Replace",
        Some(ctrl("h")),
        "Ctrl+H",
    ),
    cmd(
        ReplaceNext,
        MenuKind::Find,
        "Replace Next",
        Some(ctrl_shift("1")),
        "Ctrl+Shift+1",
    ),
    cmd(
        ReplaceAll,
        MenuKind::Find,
        "Replace All",
        Some(ctrl_alt("enter")),
        "Ctrl+Alt+Enter",
    ),
    sep(MenuKind::Find),
    cmd(
        ToggleMatchCase,
        MenuKind::Find,
        "Toggle Match Case",
        Some(alt("c")),
        "Alt+C",
    ),
    cmd(
        ToggleRegex,
        MenuKind::Find,
        "Toggle Regular Expression",
        Some(alt("r")),
        "Alt+R",
    ),
    cmd(
        ToggleWholeWord,
        MenuKind::Find,
        "Toggle Whole Word",
        Some(alt("w")),
        "Alt+W",
    ),
    sep(MenuKind::Find),
    cmd(
        GoToLine,
        MenuKind::Find,
        "Go to Line…",
        Some(ctrl("g")),
        "Ctrl+G",
    ),
    // View
    cmd(Appearance, View, "Theme", None, ""),
    sep(View),
    cmd(WordWrap, View, "Word Wrap", Some(alt("z")), "Alt+Z"),
    sep(View),
    cmd(ZoomIn, View, "Zoom In", Some(ctrl("=")), "Ctrl+="),
    cmd(ZoomOut, View, "Zoom Out", Some(ctrl("-")), "Ctrl+-"),
    cmd(ZoomReset, View, "Reset Zoom", Some(ctrl("0")), "Ctrl+0"),
    sep(View),
    cmd(Terminal, View, "Terminal", Some(ctrl("`")), "Ctrl+`"),
    // Help
    cmd(ViewLicense, Help, "View License", None, ""),
    cmd(About, Help, "About", None, ""),
    // Keyboard-only bindings (no menu row).
    key_only(ToggleSidebar, "Toggle Sidebar", ctrl("b"), "Ctrl+B"),
    key_only(ToggleTheme, "Toggle Theme", ctrl_shift("t"), "Ctrl+Shift+T"),
    key_only(CycleTabNext, "Next Tab", ctrl("tab"), "Ctrl+Tab"),
    key_only(
        CycleTabPrevious,
        "Previous Tab",
        ctrl_shift("tab"),
        "Ctrl+Shift+Tab",
    ),
    key_only(RenameSelected, "Rename", plain("f2"), "F2"),
    key_only(SplitRight, "Split Right", ctrl("\\"), "Ctrl+\\"),
    key_only(FocusGroup1, "Focus Group 1", ctrl("1"), "Ctrl+1"),
    key_only(FocusGroup2, "Focus Group 2", ctrl("2"), "Ctrl+2"),
    key_only(FocusGroup3, "Focus Group 3", ctrl("3"), "Ctrl+3"),
    // GPUI on Windows reports the shifted key name ("{" / "}") with the
    // shift modifier cleared, so these match as plain Ctrl+{ / Ctrl+}.
    key_only(Fold, "Fold", ctrl("{"), "Ctrl+Shift+["),
    key_only(Unfold, "Unfold", ctrl("}"), "Ctrl+Shift+]"),
    // Appearance submenu rows are rendered by the View menu itself;
    // they still dispatch through the registry like everything else.
    cmd(
        AppearanceDark,
        MenuKind::KeyboardOnly,
        "Fasditor Dark",
        None,
        "",
    ),
    cmd(
        AppearanceLight,
        MenuKind::KeyboardOnly,
        "Fasditor Light",
        None,
        "",
    ),
    cmd(
        OpenThemesFolder,
        MenuKind::KeyboardOnly,
        "Open Themes Folder",
        None,
        "",
    ),
];

/// Resolve a keystroke to a command, if it is bound to one.
pub fn command_for_keystroke(
    key: &str,
    control: bool,
    shift: bool,
    alt: bool,
) -> Option<CommandId> {
    // GPUI names the shifted main-keyboard plus and the numpad plus "+",
    // while Zoom In is registered on "=". Treat them as the same key.
    let key = if key == "+" { "=" } else { key };
    COMMANDS.iter().find_map(|def| {
        let shortcut = def.shortcut?;
        (shortcut.key == key
            && shortcut.control == control
            && shortcut.shift == shift
            && shortcut.alt == alt)
            .then_some(def.id?)
    })
}

/// The rows of one menu, in display order (separators included).
pub fn menu_commands(menu: MenuKind) -> impl Iterator<Item = &'static CommandDef> {
    COMMANDS.iter().filter(move |def| def.menu == menu)
}
