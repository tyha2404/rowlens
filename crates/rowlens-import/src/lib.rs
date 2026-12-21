//! Bring connections over from other database tools, so nobody has to type
//! them in again.
//!
//! [`scan`] looks through this computer for what other tools saved (DataGrip
//! and other JetBrains IDEs, DBeaver, pgAdmin, TablePlus, Valentina Studio,
//! Beekeeper Studio, DbGate, MySQL Workbench, Azure Data Studio, VS Code
//! (SQL Server and SQLTools extensions), Sequel Ace / Sequel Pro, MongoDB
//! Compass, Robo 3T, RedisInsight, RESP.app, `~/.pgpass`, `~/.pg_service.conf`)
//! and groups it by kind of database, so
//! the person can say "my PostgreSQL ones" and see which app each came from.
//! [`read_file`] and [`read_urls`] cover a file or a list of URLs that
//! cannot be found by itself. This crate only reads files; the app shows the
//! result, and the person picks what to keep. Nothing is written or sent
//! anywhere from here.

mod beekeeper;
mod compass;
mod dbeaver;
mod dbgate;
mod heidisql;
mod jdbc;
mod jetbrains;
mod navicat;
mod nosql_tools;
mod pgadmin;
mod pgadmin_db;
mod pgpass;
mod sequel;
mod tableplus;
mod urls;
mod util;
mod valentina;
mod vscode;
mod workbench;

use std::path::{Path, PathBuf};

use rowlens_core::{ConnectionConfig, Product};

pub use jdbc::{FromJdbc, from_jdbc};

/// The tool a file comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    DataGrip,
    DBeaver,
    PgAdmin,
    TablePlus,
    Valentina,
    Beekeeper,
    DbGate,
    Workbench,
    AzureDataStudio,
    VsCode,
    SequelAce,
    SequelPro,
    Navicat,
    HeidiSql,
    Compass,
    Robo3T,
    RedisInsight,
    RespApp,
    PgPass,
    PgService,
    Urls,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::DataGrip => "DataGrip",
            Source::DBeaver => "DBeaver",
            Source::PgAdmin => "pgAdmin",
            Source::TablePlus => "TablePlus",
            Source::Valentina => "Valentina Studio",
            Source::Beekeeper => "Beekeeper Studio",
            Source::DbGate => "DbGate",
            Source::Workbench => "MySQL Workbench",
            Source::AzureDataStudio => "Azure Data Studio",
            Source::VsCode => "VS Code",
            Source::SequelAce => "Sequel Ace",
            Source::SequelPro => "Sequel Pro",
            Source::Navicat => "Navicat",
            Source::HeidiSql => "HeidiSQL",
            Source::Compass => "MongoDB Compass",
            Source::Robo3T => "Robo 3T",
            Source::RedisInsight => "RedisInsight",
            Source::RespApp => "RESP.app",
            Source::PgPass => ".pgpass",
            Source::PgService => "pg_service.conf",
            Source::Urls => "URL list",
        }
    }
}

/// A connection found in a file, ready to be saved.
#[derive(Debug, Clone)]
pub struct Candidate {
    /// `id` is empty: saving assigns one. `password` is set only when the
    /// source file really had it.
    pub config: ConnectionConfig,
    /// What did not come across, or needs a look (a missing password…).
    pub notes: Vec<String>,
}

/// An entry that cannot be imported, and why.
#[derive(Debug, Clone)]
pub struct Skipped {
    pub name: String,
    pub reason: String,
}

#[derive(Debug, Clone)]
pub struct Import {
    pub source: Source,
    pub candidates: Vec<Candidate>,
    pub skipped: Vec<Skipped>,
}

impl Import {
    pub(crate) fn new(source: Source) -> Self {
        Self {
            source,
            candidates: Vec::new(),
            skipped: Vec::new(),
        }
    }
}

/// The other tool may not have an environment at all (DataGrip does not), but
/// a connection called `…-production` is one: mark it, so Rowlens asks for
/// confirmation before writes, and say so. Never downgrades what the file set.
fn mark_production(mut import: Import) -> Import {
    use rowlens_core::Environment;
    for c in &mut import.candidates {
        if c.config.environment == Environment::None && looks_like_production(&c.config.name) {
            c.config.environment = Environment::Production;
            c.notes.push(
                "Marked as Production because its name says so: Rowlens asks before it writes."
                    .into(),
            );
        }
    }
    import
}

/// Whether a connection name has `prod` or `production` as a word of its own
/// (`shop-production@host`, `prod db`), not inside another (`product`).
fn looks_like_production(name: &str) -> bool {
    name.split(|c: char| !c.is_alphanumeric())
        .any(|w| w.eq_ignore_ascii_case("prod") || w.eq_ignore_ascii_case("production"))
}

/// Read what `path` holds: a file of any supported tool, detected from its
/// name and content. Files that belong with it (`dataSources.local.xml`,
/// `sshConfigs.xml`, `credentials-config.json`) are read from the same folder.
pub fn read_file(path: &Path) -> Result<Import, String> {
    read_file_unmarked(path).map(mark_production)
}

fn read_file_unmarked(path: &Path) -> Result<Import, String> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    let lower_path = path.to_string_lossy().to_lowercase();
    // Known by name, read their own way (Valentina's file also holds every
    // recent query and can be huge).
    match name.as_str() {
        "bookmarksandrecents.conf" => return valentina::read(path),
        "connections.jsonl" => return dbgate::read(path),
        "robo3t.json" | "robomongo.json" => return nosql_tools::read_robo3t(path),
        _ => {}
    }
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if name == "credentials-config.json" {
        return Err(
            "That file holds only logins: choose data-sources.json in the same folder.".into(),
        );
    }
    let text = || {
        String::from_utf8(bytes.clone())
            .map_err(|_| format!("{} is not a text file", path.display()))
    };
    let dir = path.parent().unwrap_or(Path::new("."));
    let sibling = |file: &str| std::fs::read_to_string(dir.join(file)).ok();

    if bytes.starts_with(b"SQLite format 3\0") {
        let tables = sqlite_tables(path);
        let has = |t: &str| tables.iter().any(|n| n == t);
        return if has("saved_connection") {
            beekeeper::read(path)
        } else if has("database_instance") {
            nosql_tools::read_redisinsight(path)
        } else {
            pgadmin_db::read(path)
        };
    }
    if name.ends_with(".plist") || bytes.starts_with(b"bplist") {
        if bytes.windows(14).any(|w| w == b"Favorites Root") {
            let source = if lower_path.contains("sequel pro") {
                Source::SequelPro
            } else {
                Source::SequelAce
            };
            return sequel::parse(&bytes, source);
        }
        return tableplus::parse(&bytes);
    }
    if name == "portable_settings.txt" || bytes.windows(5).any(|w| w == b"<|||>") {
        return Ok(heidisql::parse(&text()?));
    }
    if name == "settings.json" {
        let source = if lower_path.contains("azuredatastudio") {
            Source::AzureDataStudio
        } else {
            Source::VsCode
        };
        return vscode::parse(&text()?, source);
    }
    if name == ".pgpass" || name == "pgpass.conf" {
        return Ok(pgpass::parse_pgpass(&text()?));
    }
    if name == ".pg_service.conf" || name == "pg_service.conf" {
        return Ok(pgpass::parse_service(&text()?));
    }

    let trimmed = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).into_owned();
    let head = trimmed.trim_start();
    if name.ends_with(".ncx") {
        return navicat::parse(&text()?);
    }
    if name.ends_with(".xml") || head.starts_with("<?xml") || head.starts_with("<project") {
        let all = text()?;
        if all.contains("db.mgmt.Connection") {
            return workbench::parse(&all);
        }
        if all.contains("ConnType=") && all.contains("<Connection") {
            return navicat::parse(&all);
        }
        // dataSources.local.xml alone has no URLs: look for the main file.
        let main = if name == "datasources.local.xml" {
            sibling("dataSources.xml").ok_or(
                "That file has no connection URLs: choose dataSources.xml in the same folder.",
            )?
        } else {
            text()?
        };
        let local = if name == "datasources.local.xml" {
            Some(text()?)
        } else {
            sibling("dataSources.local.xml")
        };
        let ssh = sibling("sshConfigs.xml");
        return jetbrains::parse(&jetbrains::Files {
            data_sources: &main,
            local: local.as_deref(),
            ssh: ssh.as_deref(),
        });
    }
    if head.starts_with('[') {
        return nosql_tools::parse_resp(&text()?);
    }
    if head.starts_with('{') {
        let text = text()?;
        if text.contains("\"serverHost\"") {
            return nosql_tools::parse_robo3t(&text, None);
        }
        for key in [
            "datasource.connections",
            "mssql.connections",
            "sqltools.connections",
        ] {
            if text.contains(key) {
                return vscode::parse(&text, Source::VsCode);
            }
        }
        if text.contains("\"Servers\"") {
            return pgadmin::parse(&text);
        }
        if text.contains("\"connectionInfo\"") {
            return compass::parse(&text);
        }
        if text.contains("\"connections\"") {
            let credentials = std::fs::read(dir.join("credentials-config.json"))
                .ok()
                .map(|bytes| dbeaver::decrypt_credentials(&bytes))
                .transpose()?;
            return dbeaver::parse(&text, credentials.as_deref());
        }
        return Err(
            "This JSON file is not a DBeaver, pgAdmin or MongoDB Compass connection file.".into(),
        );
    }
    let text = text()?;
    let import = urls::parse(&text);
    if import.candidates.is_empty() {
        return Err(match import.skipped.first() {
            Some(first) => format!(
                "Nothing to import: the file is not a list of connection URLs ({}: {}).",
                first.name, first.reason
            ),
            None => "Nothing to import: the file has no connection URLs.".into(),
        });
    }
    Ok(import)
}

/// The tables of a SQLite file (empty when it cannot be opened).
fn sqlite_tables(path: &Path) -> Vec<String> {
    let Ok(db) = rusqlite::Connection::open_with_flags(
        path,
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    ) else {
        return Vec::new();
    };
    let Ok(mut stmt) = db.prepare("SELECT name FROM sqlite_master WHERE type = 'table'") else {
        return Vec::new();
    };
    stmt.query_map([], |r| r.get::<_, String>(0))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}

/// Connections typed or pasted as text: one URL per line.
pub fn read_urls(text: &str) -> Import {
    mark_production(urls::parse(text))
}

/// A file of another tool found on this computer.
#[derive(Debug, Clone)]
pub struct Found {
    pub source: Source,
    pub path: PathBuf,
    /// Where in that tool: "DataGrip project “default”".
    pub label: String,
}

/// Folders that never hold a project's `.idea` and are slow or huge.
const SKIP_DIRS: &[&str] = &[
    "Library",
    "Applications",
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    "venv",
    "Pictures",
    "Movies",
    "Music",
    "AppData",
    "Downloads",
];
/// How many folders [`find_idea_data_sources`] looks at before it stops.
const WALK_BUDGET: usize = 40_000;
const WALK_DEPTH: usize = 6;

/// `…/.idea/dataSources.xml` of JetBrains projects under `home`: a bounded walk
/// that skips hidden and heavy folders, so a big disk does not make it slow.
/// Level by level, so when the budget runs out it is the deepest folders that
/// are left unread, not whatever came after one huge folder.
fn find_idea_data_sources(home: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut budget = WALK_BUDGET;
    let mut queue = std::collections::VecDeque::from([(home.to_path_buf(), 0usize)]);
    while let Some((dir, depth)) = queue.pop_front() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if budget == 0 {
                found.sort();
                return found;
            }
            budget -= 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if kind.is_dir() {
                if name == ".idea" {
                    let file = entry.path().join("dataSources.xml");
                    if file.is_file() {
                        found.push(file);
                    }
                } else if depth < WALK_DEPTH
                    && !name.starts_with('.')
                    && !SKIP_DIRS.contains(&name.as_ref())
                {
                    queue.push_back((entry.path(), depth + 1));
                }
            }
        }
    }
    found.sort();
    found
}

/// Look in the places where the tools keep their connections. Only paths:
/// nothing is read.
pub fn discover() -> Vec<Found> {
    let Some(home) = dirs::home_dir() else {
        return Vec::new();
    };
    let data = dirs::data_dir().unwrap_or_default();
    let config = dirs::config_dir().unwrap_or_default();
    let local = dirs::data_local_dir().unwrap_or_default();
    let mut found = Vec::new();
    let mut add = |source: Source, path: PathBuf, label: String| {
        if path.is_file() {
            found.push(Found {
                source,
                path,
                label,
            });
        }
    };

    // JetBrains IDEs: data sources shared by every project of an IDE…
    if let Ok(entries) = std::fs::read_dir(config.join("JetBrains")) {
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().unwrap_or_default().to_string_lossy();
            add(
                Source::DataGrip,
                dir.join("options").join("dataSources.xml"),
                format!("{name} (all projects)"),
            );
        }
    }
    // …and the data sources of each project, wherever it lives.
    for file in find_idea_data_sources(&home) {
        let project = file
            .parent()
            .and_then(Path::parent)
            .and_then(Path::file_name)
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let in_datagrip = file
            .components()
            .any(|c| c.as_os_str() == "DataGripProjects");
        let label = if in_datagrip {
            format!("DataGrip project “{project}”")
        } else {
            format!("JetBrains project “{project}”")
        };
        add(Source::DataGrip, file, label);
    }

    // DBeaver's workspace.
    for root in [
        home.join("Library/DBeaverData"),      // macOS
        home.join(".local/share/DBeaverData"), // Linux
        data.join("DBeaverData"),              // Windows (%APPDATA%)
    ] {
        let Ok(entries) = std::fs::read_dir(root.join("workspace6/General/.dbeaver")) else {
            continue;
        };
        let mut files: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name().is_some_and(|n| {
                    let n = n.to_string_lossy();
                    n.starts_with("data-sources") && n.ends_with(".json")
                })
            })
            .collect();
        files.sort();
        for path in files {
            add(Source::DBeaver, path, "DBeaver workspace".into());
        }
    }

    // pgAdmin: the servers saved in the app (desktop mode).
    for path in [
        home.join(".pgadmin/pgadmin4.db"),
        data.join("pgadmin/pgadmin4.db"),
    ] {
        add(Source::PgAdmin, path, "pgAdmin servers".into());
    }
    // TablePlus: a property list on macOS and on Windows (%LOCALAPPDATA%).
    add(
        Source::TablePlus,
        data.join("com.tinyapp.TablePlus/Data/Connections.plist"),
        "TablePlus connections".into(),
    );
    add(
        Source::TablePlus,
        local.join("com.tinyapp.TablePlus/data/Connections.plist"),
        "TablePlus connections".into(),
    );
    // Valentina Studio (Qt settings file).
    for root in [config.clone(), home.join(".config")] {
        add(
            Source::Valentina,
            root.join("ParadigmaSoft/VStudio/BookmarksAndRecents.conf"),
            "Valentina Studio bookmarks".into(),
        );
    }
    // Beekeeper Studio.
    for dir in ["beekeeper-studio", "Beekeeper Studio"] {
        add(
            Source::Beekeeper,
            config.join(dir).join("app.db"),
            "Beekeeper Studio connections".into(),
        );
    }
    // DbGate.
    add(
        Source::DbGate,
        home.join(".dbgate/connections.jsonl"),
        "DbGate connections".into(),
    );
    // MySQL Workbench.
    add(
        Source::Workbench,
        home.join(".mysql/workbench/connections.xml"),
        "MySQL Workbench connections".into(),
    );
    add(
        Source::Workbench,
        config.join("MySQL/Workbench/connections.xml"),
        "MySQL Workbench connections".into(),
    );
    // Editors with connections in their settings.
    add(
        Source::AzureDataStudio,
        config.join("azuredatastudio/User/settings.json"),
        "Azure Data Studio settings".into(),
    );
    for app in ["Code", "Code - Insiders", "VSCodium", "Cursor"] {
        add(
            Source::VsCode,
            config.join(app).join("User/settings.json"),
            format!("{app} settings"),
        );
    }
    // Sequel Ace and Sequel Pro (macOS).
    add(
        Source::SequelAce,
        home.join(
            "Library/Containers/com.sequel-ace.sequel-ace/Data/Library/Application Support/Sequel Ace/Data/Favorites.plist",
        ),
        "Sequel Ace favorites".into(),
    );
    add(
        Source::SequelPro,
        home.join("Library/Application Support/Sequel Pro/Data/Favorites.plist"),
        "Sequel Pro favorites".into(),
    );
    // MongoDB Compass: one file per connection.
    if let Ok(entries) = std::fs::read_dir(config.join("MongoDB Compass/Connections")) {
        let mut files: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        files.sort();
        for path in files {
            add(Source::Compass, path, "MongoDB Compass".into());
        }
    }
    // Robo 3T: one folder per version.
    if let Ok(entries) = std::fs::read_dir(home.join(".3T/robo-3t")) {
        let mut dirs: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        dirs.sort();
        for dir in dirs {
            let version = dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            add(
                Source::Robo3T,
                dir.join("robo3t.json"),
                format!("Robo 3T {version}"),
            );
        }
    }
    // RedisInsight and RESP.app.
    add(
        Source::RedisInsight,
        home.join(".redis-insight/redisinsight.db"),
        "RedisInsight databases".into(),
    );
    for path in [
        home.join(".rdm/connections.json"),
        home.join("Library/Preferences/rdm/connections.json"),
    ] {
        add(Source::RespApp, path, "RESP.app connections".into());
    }
    // PostgreSQL's own files.
    add(Source::PgPass, home.join(".pgpass"), "~/.pgpass".into());
    add(
        Source::PgPass,
        data.join("postgresql/pgpass.conf"),
        "pgpass.conf".into(),
    );
    add(
        Source::PgService,
        home.join(".pg_service.conf"),
        "~/.pg_service.conf".into(),
    );

    let mut seen = std::collections::HashSet::new();
    found.retain(|f| seen.insert(f.path.clone()));
    found
}

/// Where a connection was found.
#[derive(Debug, Clone)]
pub struct Origin {
    pub source: Source,
    pub label: String,
    pub path: PathBuf,
}

/// One connection, with every tool that has it.
#[derive(Debug, Clone)]
pub struct Located {
    pub candidate: Candidate,
    /// At least one. The same connection saved in several tools is one entry.
    pub origins: Vec<Origin>,
}

impl Located {
    /// The tools that have it, once each, in the order they were found.
    pub fn apps(&self) -> Vec<Source> {
        let mut apps = Vec::new();
        for o in &self.origins {
            if !apps.contains(&o.source) {
                apps.push(o.source);
            }
        }
        apps
    }
}

/// What a search of this computer found.
#[derive(Debug, Clone, Default)]
pub struct Scan {
    pub items: Vec<Located>,
    /// Entries of the tools that Rowlens cannot import, with the reason.
    pub skipped: Vec<Skipped>,
    /// Files that were there but could not be read: (label, why).
    pub unreadable: Vec<(String, String)>,
    /// How many files were looked at, readable or not.
    pub files: usize,
}

impl Scan {
    /// Add what one file held. A connection the scan already has (same kind of
    /// database, host, port, user and database) only gains the new origin, and
    /// takes the password or environment if the first one lacked it.
    pub fn add(&mut self, origin: Origin, import: Import) {
        self.files += 1;
        self.skipped.extend(import.skipped);
        for candidate in import.candidates {
            let found = self
                .items
                .iter_mut()
                .find(|l| is_duplicate(&l.candidate.config, &[&candidate.config]));
            match found {
                Some(existing) => {
                    let (have, new) = (&mut existing.candidate, candidate);
                    if have.config.password.is_none() && new.config.password.is_some() {
                        have.config.password = new.config.password;
                        have.config.remember_password = true;
                        have.notes.retain(|n| !n.contains("password"));
                    }
                    if have.config.environment == rowlens_core::Environment::None {
                        have.config.environment = new.config.environment;
                    }
                    if have.config.ssh.is_none() {
                        have.config.ssh = new.config.ssh;
                    }
                    existing.origins.push(origin.clone());
                }
                None => self.items.push(Located {
                    candidate,
                    origins: vec![origin.clone()],
                }),
            }
        }
    }

    /// How many connections there are of each kind of database, for the kinds
    /// that have any, in the order Rowlens lists them.
    pub fn products(&self) -> Vec<(Product, usize)> {
        Product::ALL
            .into_iter()
            .filter_map(|p| {
                let n = self.of(p).len();
                (n > 0).then_some((p, n))
            })
            .collect()
    }

    /// The connections of one kind of database.
    pub fn of(&self, product: Product) -> Vec<&Located> {
        self.items
            .iter()
            .filter(|l| l.candidate.config.product() == product)
            .collect()
    }
}

/// Search this computer for connections saved by other tools. It reads files,
/// so call it off the UI thread.
pub fn scan() -> Scan {
    scan_files(&discover())
}

/// [`scan`] over a given list of files.
pub fn scan_files(files: &[Found]) -> Scan {
    let mut scan = Scan::default();
    for f in files {
        let origin = Origin {
            source: f.source,
            label: f.label.clone(),
            path: f.path.clone(),
        };
        match read_file(&f.path) {
            Ok(import) => scan.add(origin, import),
            Err(e) => {
                scan.files += 1;
                scan.unreadable.push((f.label.clone(), e));
            }
        }
    }
    scan
}

/// Whether `candidate` is a connection `existing` already has: the same
/// kind of database at the same place, for the same user.
pub fn is_duplicate(candidate: &ConnectionConfig, existing: &[&ConnectionConfig]) -> bool {
    let port = |c: &ConnectionConfig| c.port.or(c.kind.default_port());
    let lower = |s: &Option<String>| s.as_deref().unwrap_or("").to_lowercase();
    existing.iter().any(|e| {
        e.kind == candidate.kind
            && e.host.eq_ignore_ascii_case(&candidate.host)
            && port(e) == port(candidate)
            && lower(&e.user) == lower(&candidate.user)
            && e.database == candidate.database
    })
}

#[cfg(test)]
mod tests {
    use rowlens_core::{ConnectionConfig, DriverKind};

    use super::*;

    fn write(dir: &Path, name: &str, text: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn a_datagrip_folder_is_read_from_any_of_its_files() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "dataSources.xml",
            r#"<project><component><data-source name="a" uuid="1"><jdbc-url>jdbc:postgresql://h/db</jdbc-url></data-source></component></project>"#,
        );
        let local = write(
            dir.path(),
            "dataSources.local.xml",
            r#"<project><component><data-source name="a" uuid="1"><user-name>me</user-name></data-source></component></project>"#,
        );
        for file in ["dataSources.xml", "dataSources.local.xml"] {
            let import = read_file(&dir.path().join(file)).unwrap();
            assert_eq!(import.source, Source::DataGrip);
            assert_eq!(
                import.candidates[0].config.user.as_deref(),
                Some("me"),
                "{file}"
            );
        }
        let _ = local;
    }

    #[test]
    fn dbeaver_credentials_next_to_the_file_are_decrypted() {
        use aes::Aes128;
        use cbc::cipher::block_padding::Pkcs7;
        use cbc::cipher::{BlockEncryptMut, KeyIvInit};
        let dir = tempfile::tempdir().unwrap();
        let sources = r#"{"connections":{"c1":{"provider":"postgresql","driver":"postgres-jdbc","name":"X",
            "configuration":{"url":"jdbc:postgresql://h/db"}}}}"#;
        let creds = r##"{"c1":{"#connection":{"user":"u","password":"p"}}}"##;
        let key: [u8; 16] = [
            0xBA, 0xBB, 0x4A, 0x9F, 0x77, 0x4A, 0xB8, 0x53, 0xC9, 0x6C, 0x2D, 0x65, 0x3D, 0xFE,
            0x54, 0x4A,
        ];
        let iv = [1u8; 16];
        let mut buf = creds.as_bytes().to_vec();
        let len = buf.len();
        buf.resize(len + 16, 0);
        let encrypted = cbc::Encryptor::<Aes128>::new(&key.into(), &iv.into())
            .encrypt_padded_mut::<Pkcs7>(&mut buf, len)
            .unwrap()
            .to_vec();
        let mut file = iv.to_vec();
        file.extend(encrypted);
        std::fs::write(dir.path().join("credentials-config.json"), file).unwrap();
        let path = write(dir.path(), "data-sources.json", sources);

        let import = read_file(&path).unwrap();
        assert_eq!(import.source, Source::DBeaver);
        let c = &import.candidates[0].config;
        assert_eq!(
            (c.user.as_deref(), c.password.as_deref()),
            (Some("u"), Some("p"))
        );
        // The credentials file alone is not importable.
        assert!(read_file(&dir.path().join("credentials-config.json")).is_err());
    }

    #[test]
    fn pgadmin_urls_and_junk_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let pg = write(
            dir.path(),
            "servers.json",
            r#"{"Servers":{"1":{"Name":"a","Host":"h"}}}"#,
        );
        assert_eq!(read_file(&pg).unwrap().source, Source::PgAdmin);
        let urls = write(dir.path(), "list.txt", "postgres://u@h/db\n");
        assert_eq!(read_file(&urls).unwrap().source, Source::Urls);
        let junk = write(dir.path(), "notes.txt", "hello\n");
        assert!(read_file(&junk).is_err());
        let json = write(dir.path(), "other.json", r#"{"a":1}"#);
        assert!(read_file(&json).unwrap_err().contains("DBeaver, pgAdmin"));
        assert!(read_file(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn files_of_the_newer_tools_go_to_their_reader() {
        let dir = tempfile::tempdir().unwrap();
        let cases = [
            (
                "connections.jsonl",
                r#"{"engine":"postgres@dbgate-plugin-postgres","server":"h"}"#,
                Source::DbGate,
            ),
            (
                "connections.xml",
                r#"<?xml version="1.0"?><data><value type="object" struct-name="db.mgmt.Connection"><link key="driver">com.mysql.rdbms.mysql.driver.native</link><value key="name">a</value><value type="dict" key="parameterValues"><value key="hostName">h</value></value></value></data>"#,
                Source::Workbench,
            ),
            (
                "export.ncx",
                r#"<Connections><Connection ConnectionName="a" ConnType="MYSQL" Host="h"/></Connections>"#,
                Source::Navicat,
            ),
            (
                "portable_settings.txt",
                "Servers\\a\\Host<|||>1<|||>h\r\nServers\\a\\NetType<|||>3<|||>0\r\n",
                Source::HeidiSql,
            ),
            (
                "settings.json",
                "// c\n{\"sqltools.connections\": [{\"name\": \"a\", \"driver\": \"MySQL\", \"server\": \"h\"}]}",
                Source::VsCode,
            ),
            (
                "rdm.json",
                r#"[{"name":"a","host":"h","port":6379}]"#,
                Source::RespApp,
            ),
            (
                "robo3t.json",
                r#"{"connections":[{"connectionName":"a","serverHost":"h"}]}"#,
                Source::Robo3T,
            ),
        ];
        for (name, text, source) in cases {
            let path = write(dir.path(), name, text);
            let import = read_file(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(import.source, source, "{name}");
            assert_eq!(import.candidates.len(), 1, "{name}: {:?}", import.skipped);
        }
        // Azure Data Studio is told from VS Code by where its settings live.
        let ads = dir.path().join("azuredatastudio/User");
        std::fs::create_dir_all(&ads).unwrap();
        let path = write(&ads, "settings.json", r#"{"datasource.connections": []}"#);
        assert_eq!(read_file(&path).unwrap().source, Source::AzureDataStudio);
    }

    #[test]
    fn production_is_recognised_from_the_name_only_as_a_whole_word() {
        for yes in [
            "shop-production@1.2.3.4",
            "prod db",
            "Shop_PROD",
            "production",
        ] {
            assert!(looks_like_production(yes), "{yes}");
        }
        for no in [
            "product-catalog",
            "reproduction",
            "localhost@127.0.0.1",
            "EST-dev",
        ] {
            assert!(!looks_like_production(no), "{no}");
        }
        let import = read_urls("postgres://u@prod.example.com/db\npostgres://u@dev.example.com/db");
        // The URL list names a connection after its host, so `prod.` counts.
        assert_eq!(
            import.candidates[0].config.environment,
            rowlens_core::Environment::Production
        );
        assert!(import.candidates[0].notes[0].contains("Production"));
        assert_eq!(
            import.candidates[1].config.environment,
            rowlens_core::Environment::None
        );
    }

    #[test]
    fn duplicates_compare_the_place_and_the_user_not_the_name() {
        let mut existing = ConnectionConfig::new(DriverKind::Postgres);
        existing.host = "DB.example.com".into();
        existing.user = Some("Ana".into());
        existing.database = Some("shop".into());
        existing.name = "Production shop".into();

        let mut same = existing.clone();
        same.name = "@db.example.com".into();
        same.host = "db.example.com".into();
        same.port = Some(5432); // the default, written out
        same.user = Some("ana".into());
        assert!(is_duplicate(&same, &[&existing]));

        let mut other_db = same.clone();
        other_db.database = Some("blog".into());
        assert!(!is_duplicate(&other_db, &[&existing]));
        let mut other_port = same.clone();
        other_port.port = Some(6432);
        assert!(!is_duplicate(&other_port, &[&existing]));
        assert!(!is_duplicate(&same, &[]));
    }

    fn found(source: Source, path: &Path, label: &str) -> Found {
        Found {
            source,
            path: path.to_path_buf(),
            label: label.into(),
        }
    }

    #[test]
    fn a_scan_groups_by_kind_and_merges_the_same_connection_across_tools() {
        let dir = tempfile::tempdir().unwrap();
        let datagrip = write(
            dir.path(),
            "dataSources.xml",
            r#"<project><component>
              <data-source name="shop" uuid="1"><jdbc-url>jdbc:postgresql://db.example.com:5432/shop</jdbc-url></data-source>
              <data-source name="logs" uuid="2"><jdbc-url>jdbc:mysql://my.example.com/logs</jdbc-url></data-source>
              <data-source name="old" uuid="3"><jdbc-url>jdbc:oracle:thin:@h:1521:x</jdbc-url></data-source>
            </component></project>"#,
        );
        write(
            dir.path(),
            "dataSources.local.xml",
            r#"<project><component><data-source name="shop" uuid="1"><user-name>ana</user-name></data-source></component></project>"#,
        );
        let pgpass = write(
            dir.path(),
            ".pgpass",
            "db.example.com:5432:shop:ana:s3cret\nother:5432:*:bob:pw\n",
        );
        let scan = scan_files(&[
            found(Source::DataGrip, &datagrip, "DataGrip project “x”"),
            found(Source::PgPass, &pgpass, "~/.pgpass"),
            found(Source::DBeaver, &dir.path().join("missing.json"), "DBeaver"),
        ]);

        // shop is in two tools and is one entry, that took the password.
        let pg = scan.of(Product::Postgres);
        assert_eq!(pg.len(), 2, "shop (merged) and bob's");
        let shop = pg
            .iter()
            .find(|l| l.candidate.config.host == "db.example.com")
            .unwrap();
        assert_eq!(shop.apps(), vec![Source::DataGrip, Source::PgPass]);
        assert_eq!(shop.candidate.config.password.as_deref(), Some("s3cret"));
        assert!(
            !shop.candidate.notes.iter().any(|n| n.contains("password")),
            "no 'enter the password' note when it was found"
        );
        assert_eq!(
            scan.products(),
            vec![(Product::Postgres, 2), (Product::MySql, 1)]
        );
        assert_eq!(scan.skipped.len(), 1, "the Oracle one");
        assert_eq!(scan.unreadable.len(), 1, "the missing file is reported");
        assert_eq!(scan.files, 3, "the unreadable one was looked at too");
    }

    #[test]
    fn files_of_every_tool_are_recognised_by_what_they_hold() {
        use rusqlite::Connection;
        let dir = tempfile::tempdir().unwrap();
        // pgAdmin's database.
        let db = dir.path().join("pgadmin4.db");
        Connection::open(&db)
            .unwrap()
            .execute_batch(
                "CREATE TABLE server (id INTEGER PRIMARY KEY, name TEXT, host TEXT, port INTEGER,
                   maintenance_db TEXT, username TEXT);
                 INSERT INTO server VALUES (1, 'A', 'h', 5432, 'postgres', 'u');",
            )
            .unwrap();
        assert_eq!(read_file(&db).unwrap().source, Source::PgAdmin);
        // Compass.
        let compass = write(
            dir.path(),
            "c.json",
            r#"{"connectionInfo":{"connectionOptions":{"connectionString":"mongodb://localhost:27017"}}}"#,
        );
        assert_eq!(read_file(&compass).unwrap().source, Source::Compass);
        // TablePlus.
        let mut plist_bytes = Vec::new();
        plist::to_writer_xml(&mut plist_bytes, &plist::Value::Array(vec![])).unwrap();
        let plist_path = dir.path().join("Connections.plist");
        std::fs::write(&plist_path, plist_bytes).unwrap();
        assert_eq!(read_file(&plist_path).unwrap().source, Source::TablePlus);
        // PostgreSQL's own.
        let svc = write(dir.path(), ".pg_service.conf", "[a]\nhost=h\n");
        assert_eq!(read_file(&svc).unwrap().source, Source::PgService);
    }

    #[test]
    fn project_data_sources_are_found_in_nested_folders_but_not_in_heavy_ones() {
        let home = tempfile::tempdir().unwrap();
        let make = |rel: &str| {
            let idea = home.path().join(rel).join(".idea");
            std::fs::create_dir_all(&idea).unwrap();
            std::fs::write(idea.join("dataSources.xml"), "<project/>").unwrap();
        };
        make("code/active/shop");
        make("DataGripProjects/default");
        make("code/shop/node_modules/pkg");
        make(".hidden/proj");
        let found = find_idea_data_sources(home.path());
        let names: Vec<_> = found
            .iter()
            .map(|p| {
                p.parent()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        assert_eq!(names, ["default", "shop"]);
    }
}
