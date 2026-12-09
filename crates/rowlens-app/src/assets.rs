//! Icons the app uses beyond gpui-kit's default component set.

use std::borrow::Cow;

use gpui_kit::component::Icon;
use gpui_kit::{App, AssetSource, Hsla, Result, SharedString, Styled as _, rgb};
use rowlens_core::DriverKind;

// Every icon the app uses (the test below keeps this list complete).
gpui_kit::assets::icon_assets!(
    ExtraIcons,
    [
        Activity,
        ArchiveRestore,
        ArrowDown,
        ArrowLeftRight,
        ArrowRightLeft,
        ArrowUp,
        ArrowUpRight,
        Blocks,
        Bookmark,
        Boxes,
        Camera,
        ChartLine,
        Check,
        ChevronDown,
        ChevronLeft,
        ChevronRight,
        CircleStop,
        Clock,
        Close,
        Code,
        Columns3,
        Copy,
        CornerDownLeft,
        Crosshair,
        Database,
        Delete,
        Diff,
        Eraser,
        Eye,
        FileCode,
        FileInput,
        FileOutput,
        FileText,
        FolderClosed,
        FolderOpen,
        Funnel,
        FunnelX,
        GitCompareArrows,
        HardDriveDownload,
        Hash,
        Inbox,
        KeyRound,
        Layers,
        LayoutGrid,
        ListChecks,
        ListOrdered,
        ListTree,
        ListVideo,
        ListX,
        Minimize2,
        Minus,
        Network,
        OctagonX,
        PanelRight,
        Pencil,
        PencilLine,
        Play,
        Plug,
        PlugZap,
        Plus,
        Radio,
        RefreshCw,
        RotateCcw,
        Rows3,
        Save,
        Scan,
        ScanEye,
        ScanText,
        Search,
        SendHorizontal,
        Settings,
        Sparkles,
        Square,
        SquareFunction,
        SquareTerminal,
        Table,
        Trash,
        Undo2,
        Unplug,
        WandSparkles,
        Wrench,
        Zap,
    ]
);

/// The app font (JetBrains Mono NL, SIL OFL 1.1, see `assets/fonts/OFL.txt`),
/// bundled so every platform looks the same.
pub const APP_FONT: &str = "JetBrains Mono NL";

/// Register the bundled app font with the text system.
pub fn load_fonts(cx: &mut App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNL-Regular.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Medium.ttf")),
        Cow::Borrowed(include_bytes!(
            "../assets/fonts/JetBrainsMonoNL-SemiBold.ttf"
        )),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Bold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/JetBrainsMonoNL-Italic.ttf")),
    ];
    if let Err(e) = cx.text_system().add_fonts(fonts) {
        tracing::warn!("cannot load the bundled font: {e}");
    }
}

/// The default component icons plus [`ExtraIcons`].
pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = driver_svg(path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        if let Some(bytes) = ExtraIcons.load(path)? {
            return Ok(Some(bytes));
        }
        gpui_kit::assets::Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = gpui_kit::assets::Assets.list(path)?;
        paths.extend(ExtraIcons.list(path)?);
        paths.extend(
            DRIVER_ICONS
                .iter()
                .map(|(p, _)| *p)
                .filter(|p| p.starts_with(path))
                .map(SharedString::from),
        );
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

/// Official monochrome database logos (Simple Icons, CC0), tinted at render time.
const DRIVER_ICONS: [(&str, &[u8]); 3] = [
    (
        "icons/db/postgres.svg",
        include_bytes!("../assets/icons/db/postgres.svg"),
    ),
    (
        "icons/db/mysql.svg",
        include_bytes!("../assets/icons/db/mysql.svg"),
    ),
    (
        "icons/db/sqlite.svg",
        include_bytes!("../assets/icons/db/sqlite.svg"),
    ),
];

fn driver_svg(path: &str) -> Option<&'static [u8]> {
    DRIVER_ICONS
        .iter()
        .find(|(p, _)| *p == path)
        .map(|(_, b)| *b)
}

fn driver_icon_path(kind: DriverKind) -> &'static str {
    match kind {
        DriverKind::Postgres => DRIVER_ICONS[0].0,
        DriverKind::MySql => DRIVER_ICONS[1].0,
        DriverKind::Sqlite => DRIVER_ICONS[2].0,
    }
}

/// The brand tint for a database family's logo.
pub fn driver_color(kind: DriverKind) -> Hsla {
    match kind {
        DriverKind::Postgres => rgb(0x4F81B8).into(),
        DriverKind::MySql => rgb(0xC26A00).into(),
        DriverKind::Sqlite => rgb(0x0F80CC).into(),
    }
}

/// The logo of a database family, in its brand colour.
pub fn driver_icon(kind: DriverKind) -> Icon {
    Icon::default()
        .path(driver_icon_path(kind))
        .text_color(driver_color(kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_driver_has_a_loadable_logo() {
        for kind in DriverKind::ALL {
            let bytes = AppAssets.load(driver_icon_path(kind)).unwrap().unwrap();
            assert!(std::str::from_utf8(&bytes).unwrap().contains("<svg"));
        }
    }

    /// Every icon name (`IconName::` + variant) written anywhere in the app's sources loads: an
    /// icon missing from [`ExtraIcons`] (and not bundled by gpui-kit) would
    /// otherwise render as an empty box and flood the log.
    #[test]
    fn every_icon_used_in_the_sources_is_bundled() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = vec![src];
        let mut names = std::collections::BTreeSet::new();
        while let Some(path) = files.pop() {
            if path.is_dir() {
                files.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            } else if path.extension().is_some_and(|e| e == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                for (ix, _) in text.match_indices("IconName::") {
                    let name: String = text[ix + "IconName::".len()..]
                        .chars()
                        .take_while(char::is_ascii_alphanumeric)
                        .collect();
                    if name.starts_with(|c: char| c.is_ascii_uppercase()) && name != "ALL" {
                        names.insert(name);
                    }
                }
            }
        }
        assert!(names.len() > 20, "found only {names:?}");
        let mut missing = Vec::new();
        for name in &names {
            let icon = gpui_kit::assets::IconName::ALL
                .iter()
                .find(|i| format!("{i:?}") == *name)
                .unwrap_or_else(|| panic!("IconName::{name} does not exist"));
            if !matches!(AppAssets.load(&icon.path()), Ok(Some(_))) {
                missing.push(name.clone());
            }
        }
        assert!(
            missing.is_empty(),
            "add these to ExtraIcons in assets.rs: {missing:?}"
        );
    }
}
