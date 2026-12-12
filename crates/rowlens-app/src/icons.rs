//! The app's icon vocabulary: one Lucide icon per meaning, so the same action
//! looks the same in every toolbar, menu and dialog.
//!
//! Prefer these names over a raw [`IconName`] for actions. Any icon used here
//! (or anywhere in the app) must also be listed in `assets::ExtraIcons` unless
//! gpui-kit already bundles it; `assets::tests` checks that for every source
//! file, so a missing SVG fails the tests instead of rendering an empty box.

use gpui_kit::assets::IconName;

// ----- running queries -----------------------------------------------------
pub const RUN: IconName = IconName::Play;
pub const RUN_SCRIPT: IconName = IconName::ListVideo;
pub const STOP: IconName = IconName::Square;
pub const PLAN: IconName = IconName::ListTree;
pub const CONSOLE: IconName = IconName::SquareTerminal;
/// Open or insert SQL into a console.
pub const TO_CONSOLE: IconName = IconName::SquareTerminal;
pub const INSERT: IconName = IconName::CornerDownLeft;

// ----- editing ---------------------------------------------------------------
pub const SAVE: IconName = IconName::Save;
pub const APPLY: IconName = IconName::Check;
pub const REVERT: IconName = IconName::Undo2;
pub const RENAME: IconName = IconName::PencilLine;
pub const DELETE: IconName = IconName::Trash;
pub const CLEAR: IconName = IconName::Eraser;
pub const CLEAR_FILTERS: IconName = IconName::FunnelX;
pub const RESET: IconName = IconName::RotateCcw;
pub const RETRY: IconName = IconName::RotateCcw;
pub const REFRESH: IconName = IconName::RefreshCw;
pub const FORMAT: IconName = IconName::WandSparkles;
pub const GENERATE: IconName = IconName::WandSparkles;
pub const MINIFY: IconName = IconName::Minimize2;
pub const PARSE: IconName = IconName::ScanText;
pub const PREVIEW: IconName = IconName::Eye;
pub const SELECT_ALL: IconName = IconName::ListChecks;
pub const SELECT_NONE: IconName = IconName::ListX;

// ----- files and data movement ------------------------------------------------
pub const BROWSE: IconName = IconName::FolderOpen;
pub const OPEN_FILE: IconName = IconName::FolderOpen;
pub const IMPORT: IconName = IconName::FileInput;
pub const EXPORT: IconName = IconName::FileOutput;
pub const SAVE_SCRIPT: IconName = IconName::FileCode;
pub const SNAPSHOT: IconName = IconName::Camera;
pub const DUMP: IconName = IconName::HardDriveDownload;
pub const RESTORE: IconName = IconName::ArchiveRestore;
pub const TRANSFER: IconName = IconName::ArrowRightLeft;
pub const COMPARE: IconName = IconName::GitCompareArrows;
pub const SWAP: IconName = IconName::ArrowLeftRight;
pub const COLUMNS: IconName = IconName::Columns3;

// ----- connections and server -------------------------------------------------
pub const CONNECT: IconName = IconName::Plug;
pub const TEST_CONNECTION: IconName = IconName::PlugZap;
pub const KEY: IconName = IconName::KeyRound;
pub const SETTINGS: IconName = IconName::Settings;
pub const DASHBOARD: IconName = IconName::Activity;
pub const LIVE: IconName = IconName::Radio;
pub const CHART: IconName = IconName::ChartLine;
pub const CANCEL_QUERY: IconName = IconName::CircleStop;
pub const KILL: IconName = IconName::OctagonX;

// ----- AI ----------------------------------------------------------------------
pub const SEND: IconName = IconName::SendHorizontal;

// ----- tools -------------------------------------------------------------------
pub const TOOLS: IconName = IconName::Wrench;
pub const QUERY_BUILDER: IconName = IconName::Blocks;
pub const ER_DIAGRAM: IconName = IconName::Network;
pub const SQL_DIFF: IconName = IconName::Diff;
pub const BOOKMARKS: IconName = IconName::Bookmark;
pub const DATA_COMPARE: IconName = IconName::Rows3;
pub const FIT: IconName = IconName::Scan;
pub const AUTO_LAYOUT: IconName = IconName::LayoutGrid;

// ----- explorer tree -----------------------------------------------------------
pub const DATABASE: IconName = IconName::Database;
pub const SCHEMA: IconName = IconName::Boxes;
pub const TABLE: IconName = IconName::Table;
pub const VIEW: IconName = IconName::ScanEye;
pub const MATERIALIZED_VIEW: IconName = IconName::Layers;
/// "All databases" in the focus pickers: every database of a connection.
pub const ALL_DATABASES: IconName = IconName::Layers;
pub const ROUTINE: IconName = IconName::SquareFunction;
pub const SEQUENCE: IconName = IconName::Hash;
pub const TRIGGER: IconName = IconName::Zap;
pub const FOLDER: IconName = IconName::FolderClosed;
pub const FOLDER_OPEN: IconName = IconName::FolderOpen;
pub const COLUMN: IconName = IconName::Columns3;
pub const KEY_COLUMN: IconName = IconName::KeyRound;

/// The colour an object kind is drawn in, so a table, a view and a function
/// are told apart at a glance. Containers (folders, schemas, columns) stay
/// muted so the colour points at the objects themselves.
#[derive(Clone, Copy)]
pub enum Tint {
    Database,
    Table,
    View,
    Routine,
    Sequence,
    Trigger,
    Key,
}

impl Tint {
    pub fn color(self, cx: &gpui_kit::App) -> gpui_kit::Hsla {
        use gpui_kit::component::ActiveTheme as _;
        let theme = cx.theme();
        match self {
            Tint::Database | Tint::Table => theme.blue,
            Tint::View => theme.green,
            Tint::Routine => theme.magenta,
            Tint::Sequence => theme.cyan,
            Tint::Trigger | Tint::Key => theme.yellow,
        }
    }
}
