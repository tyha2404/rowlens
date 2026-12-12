//! Icons the app uses beyond gpui-kit's default component set.

use std::borrow::Cow;

use gpui_kit::component::Icon;
use gpui_kit::{App, AssetSource, Hsla, Result, SharedString, Styled as _, rgb};
use rowlens_core::{ConnectionConfig, DriverKind, Product};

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
        ChevronsDownUp,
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
        ListFilter,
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

/// Monochrome database logos (Simple Icons, CC0; the trademarks belong to their
/// owners), tinted at render time. The first six are the driver families, in
/// `DriverKind` order of `driver_icon_path`; the rest are products.
const DRIVER_ICONS: [(&str, &[u8]); 13] = [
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
    (
        "icons/db/sqlserver.svg",
        include_bytes!("../assets/icons/db/sqlserver.svg"),
    ),
    (
        "icons/db/mongodb.svg",
        include_bytes!("../assets/icons/db/mongodb.svg"),
    ),
    (
        "icons/db/redis.svg",
        include_bytes!("../assets/icons/db/redis.svg"),
    ),
    (
        "icons/db/cockroachdb.svg",
        include_bytes!("../assets/icons/db/cockroachdb.svg"),
    ),
    (
        "icons/db/timescaledb.svg",
        include_bytes!("../assets/icons/db/timescaledb.svg"),
    ),
    (
        "icons/db/supabase.svg",
        include_bytes!("../assets/icons/db/supabase.svg"),
    ),
    (
        "icons/db/neon.svg",
        include_bytes!("../assets/icons/db/neon.svg"),
    ),
    (
        "icons/db/tidb.svg",
        include_bytes!("../assets/icons/db/tidb.svg"),
    ),
    (
        "icons/db/planetscale.svg",
        include_bytes!("../assets/icons/db/planetscale.svg"),
    ),
    (
        "icons/db/yugabytedb.svg",
        include_bytes!("../assets/icons/db/yugabytedb.svg"),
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
        DriverKind::SqlServer => DRIVER_ICONS[3].0,
        DriverKind::MongoDb => DRIVER_ICONS[4].0,
        DriverKind::Redis => DRIVER_ICONS[5].0,
    }
}

fn product_icon_path(product: Product) -> &'static str {
    match product {
        Product::CockroachDb => DRIVER_ICONS[6].0,
        Product::TimescaleDb => DRIVER_ICONS[7].0,
        Product::Supabase => DRIVER_ICONS[8].0,
        Product::Neon => DRIVER_ICONS[9].0,
        Product::TiDb => DRIVER_ICONS[10].0,
        Product::PlanetScale => DRIVER_ICONS[11].0,
        Product::YugabyteDb => DRIVER_ICONS[12].0,
        // The plain products show their family's logo.
        other => driver_icon_path(other.kind()),
    }
}

/// The brand tint for a database family's logo.
pub fn driver_color(kind: DriverKind) -> Hsla {
    match kind {
        DriverKind::Postgres => rgb(0x4F81B8).into(),
        DriverKind::MySql => rgb(0xC26A00).into(),
        DriverKind::Sqlite => rgb(0x0F80CC).into(),
        DriverKind::SqlServer => rgb(0xCC2927).into(),
        DriverKind::MongoDb => rgb(0x47A248).into(),
        DriverKind::Redis => rgb(0xDC382D).into(),
    }
}

/// The brand tint for a product's logo (readable on light and dark themes).
pub fn product_color(product: Product) -> Hsla {
    match product {
        Product::CockroachDb => rgb(0x6933FF).into(),
        Product::TimescaleDb => rgb(0xD08A00).into(),
        Product::Supabase => rgb(0x3ECF8E).into(),
        Product::Neon => rgb(0x00B37E).into(),
        Product::TiDb => rgb(0xDC150B).into(),
        Product::PlanetScale => rgb(0x8A8F98).into(),
        Product::YugabyteDb => rgb(0xFF6947).into(),
        other => driver_color(other.kind()),
    }
}

/// The logo of a product (a family's own logo for the plain ones).
pub fn product_icon(product: Product) -> Icon {
    Icon::default()
        .path(product_icon_path(product))
        .text_color(product_color(product))
}

/// The logo of a saved connection: its product's, else its family's.
pub fn config_icon(config: &ConnectionConfig) -> Icon {
    product_icon(config.product())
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
