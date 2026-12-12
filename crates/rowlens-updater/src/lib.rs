//! GitHub Releases update checker and self-updater for Rowlens.
//!
//! Checks `https://api.github.com/repos/<owner>/<repo>/releases/latest`,
//! compares semantic versions, downloads the matching platform package,
//! verifies it before anything is replaced, swaps the running binary /
//! `.app` bundle, and relaunches Rowlens.
//!
//! Verification fails closed:
//! - the release must publish `SHA256SUMS` with a line for the package;
//! - when the build embeds a minisign public key (`ROWLENS_UPDATE_PUBKEY` at
//!   compile time), `SHA256SUMS.minisig` must be a valid signature of it;
//! - on macOS, when the running bundle is signed by a team, the new one must
//!   pass `codesign --verify --deep --strict` with the same Team ID.

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use futures::StreamExt;
use serde::Deserialize;
use sha2::{Digest, Sha256};

const DEFAULT_REPO: &str = "tyha2404/rowlens";
const DEFAULT_API_BASE: &str = "https://api.github.com";
/// minisign public key that signs `SHA256SUMS`, embedded at build time.
const UPDATE_PUBKEY: Option<&str> = option_env!("ROWLENS_UPDATE_PUBKEY");

#[derive(Debug, thiserror::Error)]
pub enum UpdateError {
    #[error("network request failed: {0}")]
    Network(#[from] reqwest::Error),
    #[error("GitHub API returned HTTP {status}: {message}")]
    HttpStatus { status: u16, message: String },
    #[error("update could not be verified: {0}")]
    Verification(String),
    #[error("self-update is not available: {0}")]
    Unsupported(String),
    #[error("invalid version or release metadata: {0}")]
    Parse(String),
    #[error("no compatible package found for {os}/{arch} in release {version}")]
    NoAsset {
        os: String,
        arch: String,
        version: String,
    },
    #[error("checksum mismatch for {asset}: expected {expected}, got {actual}")]
    ChecksumMismatch {
        asset: String,
        expected: String,
        actual: String,
    },
    #[error("failed to install update: {0}")]
    Install(String),
    #[error("I/O error: {0}")]
    Io(#[from] io::Error),
}

impl UpdateError {
    /// A short sentence for the UI. Details (HTTP bodies, paths, OS errors)
    /// stay in `Display`, which goes to the log.
    pub fn user_message(&self) -> String {
        match self {
            Self::Network(e) if e.is_timeout() => {
                "The update server did not answer in time. Check your connection and try again."
                    .into()
            }
            Self::Network(_) => {
                "Could not reach GitHub. Check your internet connection and try again.".into()
            }
            Self::HttpStatus { status: 403 | 429, .. } => {
                "GitHub is limiting update checks right now. Try again in a few minutes.".into()
            }
            Self::HttpStatus { .. } | Self::Parse(_) => {
                "The update server sent an unexpected answer. Try again later.".into()
            }
            Self::NoAsset { os, arch, .. } => {
                format!("This release has no package for {os}/{arch}. Download it from the releases page instead.")
            }
            Self::ChecksumMismatch { .. } | Self::Verification(_) => {
                "The downloaded update failed verification and was not installed.".into()
            }
            Self::Unsupported(how) => how.clone(),
            Self::Io(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                "Rowlens cannot write to its install folder. Update it from the releases page or with administrator rights.".into()
            }
            Self::Io(e) if e.kind() == io::ErrorKind::StorageFull => {
                "Not enough disk space to install the update.".into()
            }
            Self::Install(_) | Self::Io(_) => {
                "The update could not be installed. Rowlens was left unchanged; see the log for details.".into()
            }
        }
    }
}

/// How this copy of Rowlens may be updated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SelfUpdate {
    Supported,
    /// Built from source (debug build): never replace it.
    DevBuild,
    /// Installed by a package manager, which must do the update. Holds the
    /// sentence to show the user.
    Managed(String),
}

/// Whether the running executable may replace itself.
pub fn self_update_support() -> SelfUpdate {
    if cfg!(debug_assertions) {
        return SelfUpdate::DevBuild;
    }
    let Ok(exe) = std::env::current_exe() else {
        return SelfUpdate::Managed("Cannot locate the Rowlens executable.".into());
    };
    let cask = [
        "/opt/homebrew/Caskroom/rowlens",
        "/usr/local/Caskroom/rowlens",
    ]
    .iter()
    .any(|p| Path::new(p).exists());
    classify_install(&exe, cask)
}

/// Classify an install location (pure, for tests).
pub fn classify_install(exe: &Path, homebrew_cask: bool) -> SelfUpdate {
    let p = exe
        .to_string_lossy()
        .replace('\\', "/")
        .to_ascii_lowercase();
    if homebrew_cask || p.contains("/caskroom/") || p.contains("/cellar/") {
        return SelfUpdate::Managed(
            "Rowlens was installed with Homebrew. Update it with: brew upgrade --cask rowlens"
                .into(),
        );
    }
    if p.contains("/scoop/apps/") {
        return SelfUpdate::Managed(
            "Rowlens was installed with Scoop. Update it with: scoop update rowlens".into(),
        );
    }
    if p.contains("/winget/packages/") || p.contains("/windowsapps/") {
        return SelfUpdate::Managed(
            "Rowlens was installed with WinGet. Update it with: winget upgrade rowlens".into(),
        );
    }
    // The Windows installer puts Rowlens under Program Files, which a normal
    // user cannot write to: replacing the .exe in place would fail.
    if p.contains("/program files/") || p.contains("/program files (x86)/") {
        return SelfUpdate::Managed(
            "Rowlens is installed in Program Files. Download and run the new installer (rowlens-*-setup.exe) from the release page.".into(),
        );
    }
    if cfg!(target_os = "linux") && (p.starts_with("/usr/") || p.starts_with("/nix/")) {
        return SelfUpdate::Managed(
            "Rowlens was installed by your system package manager. Update it from there.".into(),
        );
    }
    SelfUpdate::Supported
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub tag_name: String,
    pub html_url: String,
    pub notes: String,
    pub asset_name: String,
    pub download_url: String,
    pub asset_size: u64,
    pub checksum_url: Option<String>,
    pub signature_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckOutcome {
    UpToDate { current: String },
    NoReleases { current: String },
    UpdateAvailable(ReleaseInfo),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledUpdate {
    pub version: String,
    pub relaunch_target: PathBuf,
    pub is_macos_bundle: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GitHubAsset {
    pub name: String,
    pub browser_download_url: String,
    #[serde(default)]
    pub size: u64,
}

#[derive(Debug, Clone, Deserialize)]
struct GitHubRelease {
    tag_name: String,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GitHubAsset>,
}

pub fn current_version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

fn repo() -> String {
    std::env::var("ROWLENS_UPDATE_REPO")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_REPO.to_owned())
}

fn api_base() -> String {
    std::env::var("ROWLENS_UPDATE_BASE_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_owned())
        .filter(|s| is_https(s))
        .unwrap_or_else(|| DEFAULT_API_BASE.to_owned())
}

fn is_https(url: &str) -> bool {
    url.get(..8)
        .is_some_and(|scheme| scheme.eq_ignore_ascii_case("https://"))
}

fn require_https(url: &str) -> Result<(), UpdateError> {
    if is_https(url) {
        Ok(())
    } else {
        Err(UpdateError::Verification(format!(
            "refusing a non-HTTPS URL: {url}"
        )))
    }
}

fn http_client() -> Result<reqwest::Client, UpdateError> {
    // rustls deprecated the ring provider (no post-quantum key exchange); it is
    // still the one this app ships.
    #[allow(deprecated)]
    let provider = rustls::crypto::ring::default_provider();
    let _ = provider.install_default();
    // No total timeout: a large package on a slow link may take minutes.
    // A stalled connection still fails through the read timeout.
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .https_only(true)
        .user_agent(format!("rowlens/{}", current_version()))
        .build()
        .map_err(UpdateError::Network)
}

/// Returns `Ok(Some(normalized_version))` when `candidate_tag` is strictly
/// newer than `current` according to SemVer, or `Ok(None)` otherwise.
pub fn is_newer_version(current: &str, candidate_tag: &str) -> Result<Option<String>, UpdateError> {
    let cur_str = current.trim().trim_start_matches(['v', 'V']);
    let cand_str = candidate_tag.trim().trim_start_matches(['v', 'V']);
    let cur = semver::Version::parse(cur_str)
        .map_err(|e| UpdateError::Parse(format!("current version `{current}`: {e}")))?;
    let cand = semver::Version::parse(cand_str)
        .map_err(|e| UpdateError::Parse(format!("release tag `{candidate_tag}`: {e}")))?;
    if cand > cur {
        Ok(Some(cand.to_string()))
    } else {
        Ok(None)
    }
}

/// Pick the matching release archive asset for the given `(os, arch)`.
pub fn select_asset_for_platform<'a>(
    version: &str,
    os: &str,
    arch: &str,
    assets: &'a [GitHubAsset],
) -> Option<&'a GitHubAsset> {
    let candidates: Vec<String> = match os {
        "macos" => {
            let mac_arch = if arch == "aarch64" { "arm64" } else { arch };
            vec![
                format!("rowlens-{version}-macos-universal.zip"),
                format!("rowlens-{version}-macos-{mac_arch}.zip"),
            ]
        }
        "linux" => vec![format!("rowlens-{version}-linux-{arch}.tar.gz")],
        "windows" => vec![format!("rowlens-{version}-windows-{arch}.zip")],
        _ => Vec::new(),
    };

    for expected in &candidates {
        if let Some(asset) = assets.iter().find(|a| a.name == *expected) {
            return Some(asset);
        }
    }
    None
}

/// Extract the hex SHA-256 digest for `asset_name` from a `SHA256SUMS` file.
pub fn parse_sha256_for_asset(sums_text: &str, asset_name: &str) -> Option<String> {
    for line in sums_text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let mut parts = line.splitn(2, char::is_whitespace);
        let hash = parts.next()?.trim();
        let file = parts.next()?.trim().trim_start_matches('*');
        let file_base = Path::new(file)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or(file);
        if file_base == asset_name
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

/// Check GitHub Releases for a version newer than `current`.
pub async fn check_for_updates(current: &str) -> Result<CheckOutcome, UpdateError> {
    let client = http_client()?;
    let url = format!("{}/repos/{}/releases/latest", api_base(), repo());
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await?;

    let status = resp.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Ok(CheckOutcome::NoReleases {
            current: current.to_owned(),
        });
    }
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(UpdateError::HttpStatus {
            status: status.as_u16(),
            message: truncate(&body, 300),
        });
    }

    let release: GitHubRelease = resp
        .json()
        .await
        .map_err(|e| UpdateError::Parse(e.to_string()))?;

    if release.draft || release.prerelease {
        return Ok(CheckOutcome::UpToDate {
            current: current.to_owned(),
        });
    }

    let Some(new_version) = is_newer_version(current, &release.tag_name)? else {
        return Ok(CheckOutcome::UpToDate {
            current: current.to_owned(),
        });
    };

    let os = std::env::consts::OS;
    let arch = std::env::consts::ARCH;
    let asset =
        select_asset_for_platform(&new_version, os, arch, &release.assets).ok_or_else(|| {
            UpdateError::NoAsset {
                os: os.to_owned(),
                arch: arch.to_owned(),
                version: new_version.clone(),
            }
        })?;

    let checksum_url = release
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS")
        .map(|a| a.browser_download_url.clone());
    let signature_url = release
        .assets
        .iter()
        .find(|a| a.name == "SHA256SUMS.minisig")
        .map(|a| a.browser_download_url.clone());

    Ok(CheckOutcome::UpdateAvailable(ReleaseInfo {
        version: new_version,
        tag_name: release.tag_name,
        html_url: release.html_url,
        notes: release.body.unwrap_or_default(),
        asset_name: asset.name.clone(),
        download_url: asset.browser_download_url.clone(),
        asset_size: asset.size,
        checksum_url,
        signature_url,
    }))
}

/// Download `release`, verify its SHA-256 checksum if `SHA256SUMS` is published,
/// and install it in place of the running application.
pub async fn download_and_install<F>(
    release: &ReleaseInfo,
    on_progress: F,
) -> Result<InstalledUpdate, UpdateError>
where
    F: Fn(DownloadProgress) + Send + Sync + 'static,
{
    if let SelfUpdate::Managed(how) = self_update_support() {
        return Err(UpdateError::Unsupported(how));
    }
    if self_update_support() == SelfUpdate::DevBuild {
        return Err(UpdateError::Unsupported(
            "This is a development build. Update it with git pull and cargo build.".into(),
        ));
    }
    require_https(&release.download_url)?;
    let client = http_client()?;

    // Fetch and check the expected digest first: nothing is downloaded or
    // installed for a release that cannot be verified.
    let expected = expected_sha256(&client, release).await?;

    // Private, unpredictable directory (removed when dropped).
    let tmp = tempfile::Builder::new()
        .prefix("rowlens-update-")
        .tempdir()?;
    let tmp_dir = tmp.path().to_path_buf();
    let archive_path = tmp_dir.join(&release.asset_name);

    // Download archive with streaming progress.
    let resp = client.get(&release.download_url).send().await?;
    let status = resp.status();
    if !status.is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(UpdateError::HttpStatus {
            status: status.as_u16(),
            message: truncate(&body, 300),
        });
    }

    let total = resp
        .content_length()
        .or((release.asset_size > 0).then_some(release.asset_size));
    let mut file = File::create(&archive_path)?;
    let mut downloaded: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk?;
        file.write_all(&chunk)?;
        downloaded += chunk.len() as u64;
        on_progress(DownloadProgress { downloaded, total });
    }
    file.flush()?;
    drop(file);

    let actual = sha256_file(&archive_path)?;
    if actual != expected {
        return Err(UpdateError::ChecksumMismatch {
            asset: release.asset_name.clone(),
            expected,
            actual,
        });
    }

    let version = release.version.clone();
    let archive_clone = archive_path.clone();
    let tmp_clone = tmp_dir.clone();
    let installed = tokio::task::spawn_blocking(move || {
        install_from_archive(&version, &archive_clone, &tmp_clone)
    })
    .await
    .map_err(|e| UpdateError::Install(format!("install task panicked: {e}")))??;

    drop(tmp);
    Ok(installed)
}

fn truncate(text: &str, max: usize) -> String {
    match text.char_indices().nth(max) {
        Some((ix, _)) => format!("{}…", &text[..ix]),
        None => text.to_owned(),
    }
}

/// The SHA-256 the release publishes for its package. Fails when
/// `SHA256SUMS` is missing, unreadable, lacks the package, or (with an
/// embedded public key) is not signed by that key.
async fn expected_sha256(
    client: &reqwest::Client,
    release: &ReleaseInfo,
) -> Result<String, UpdateError> {
    let url = release.checksum_url.as_deref().ok_or_else(|| {
        UpdateError::Verification("the release does not publish SHA256SUMS".into())
    })?;
    require_https(url)?;
    let sums = fetch_text(client, url).await?;
    if let Some(pubkey) = UPDATE_PUBKEY.filter(|k| !k.trim().is_empty()) {
        let sig_url = release.signature_url.as_deref().ok_or_else(|| {
            UpdateError::Verification("the release does not publish SHA256SUMS.minisig".into())
        })?;
        require_https(sig_url)?;
        let signature = fetch_text(client, sig_url).await?;
        verify_signature(pubkey, &sums, &signature)?;
    }
    parse_sha256_for_asset(&sums, &release.asset_name).ok_or_else(|| {
        UpdateError::Verification(format!(
            "SHA256SUMS has no entry for {}",
            release.asset_name
        ))
    })
}

async fn fetch_text(client: &reqwest::Client, url: &str) -> Result<String, UpdateError> {
    let resp = client.get(url).send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(UpdateError::Verification(format!(
            "HTTP {} while fetching {url}",
            status.as_u16()
        )));
    }
    Ok(resp.text().await?)
}

/// Check a minisign signature (`signature` is the `.minisig` file) of `data`.
pub fn verify_signature(pubkey: &str, data: &str, signature: &str) -> Result<(), UpdateError> {
    let key = minisign_verify::PublicKey::from_base64(pubkey.trim())
        .or_else(|_| minisign_verify::PublicKey::decode(pubkey))
        .map_err(|e| UpdateError::Verification(format!("bad embedded public key: {e}")))?;
    let sig = minisign_verify::Signature::decode(signature)
        .map_err(|e| UpdateError::Verification(format!("bad signature file: {e}")))?;
    key.verify(data.as_bytes(), &sig, false)
        .map_err(|e| UpdateError::Verification(format!("signature check failed: {e}")))
}

fn sha256_file(path: &Path) -> Result<String, UpdateError> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 65_536];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hex::encode(hasher.finalize()))
}

fn install_from_archive(
    version: &str,
    archive_path: &Path,
    tmp_dir: &Path,
) -> Result<InstalledUpdate, UpdateError> {
    let current_exe = std::env::current_exe()?;
    let extract_dir = tmp_dir.join("extracted");
    fs::create_dir_all(&extract_dir)?;

    if cfg!(target_os = "macos") {
        install_macos(version, archive_path, &extract_dir, &current_exe)
    } else if cfg!(target_os = "linux") {
        install_linux(version, archive_path, &extract_dir, &current_exe)
    } else if cfg!(target_os = "windows") {
        install_windows(version, archive_path, &extract_dir, &current_exe)
    } else {
        Err(UpdateError::Install(format!(
            "self-update is not supported on {}",
            std::env::consts::OS
        )))
    }
}

/// Detect if `exe` lives inside `<SomeName>.app/Contents/MacOS/<bin>`.
pub fn macos_app_bundle_root(exe: &Path) -> Option<PathBuf> {
    let macos_dir = exe.parent()?;
    if macos_dir.file_name()?.to_str()? != "MacOS" {
        return None;
    }
    let contents_dir = macos_dir.parent()?;
    if contents_dir.file_name()?.to_str()? != "Contents" {
        return None;
    }
    let app_dir = contents_dir.parent()?;
    let name = app_dir.file_name()?.to_str()?;
    if name.ends_with(".app") {
        Some(app_dir.to_path_buf())
    } else {
        None
    }
}

fn install_macos(
    version: &str,
    archive_path: &Path,
    extract_dir: &Path,
    current_exe: &Path,
) -> Result<InstalledUpdate, UpdateError> {
    // Use `ditto` on macOS to preserve code signatures, symlinks, and permissions.
    let status = Command::new("ditto")
        .arg("-x")
        .arg("-k")
        .arg(archive_path)
        .arg(extract_dir)
        .status()
        .map_err(|e| UpdateError::Install(format!("failed to run ditto: {e}")))?;
    if !status.success() {
        return Err(UpdateError::Install(format!(
            "ditto failed with exit code {:?}",
            status.code()
        )));
    }

    let new_app = extract_dir.join("Rowlens.app");
    let new_bin = new_app.join("Contents").join("MacOS").join("rowlens");
    if !new_bin.exists() {
        return Err(UpdateError::Install(
            "downloaded archive does not contain Rowlens.app/Contents/MacOS/rowlens".into(),
        ));
    }

    if let Some(app_bundle) = macos_app_bundle_root(current_exe) {
        verify_macos_signature(&app_bundle, &new_app)?;
        let backup = app_bundle.with_extension("app.bak");
        if backup.exists() {
            let _ = fs::remove_dir_all(&backup);
        }
        fs::rename(&app_bundle, &backup).map_err(|e| {
            UpdateError::Install(format!(
                "cannot replace {} (check folder permissions): {e}",
                app_bundle.display()
            ))
        })?;
        if let Err(e) = move_dir_or_copy(&new_app, &app_bundle) {
            // Rollback if moving the new bundle failed.
            let _ = fs::rename(&backup, &app_bundle);
            return Err(UpdateError::Install(format!(
                "failed to move new Rowlens.app into {}: {e}",
                app_bundle.display()
            )));
        }
        let _ = fs::remove_dir_all(&backup);

        Ok(InstalledUpdate {
            version: version.to_owned(),
            relaunch_target: app_bundle,
            is_macos_bundle: true,
        })
    } else {
        replace_single_binary(&new_bin, current_exe)?;
        Ok(InstalledUpdate {
            version: version.to_owned(),
            relaunch_target: current_exe.to_path_buf(),
            is_macos_bundle: false,
        })
    }
}

/// When the running bundle is signed by a team, the new one must have a
/// valid signature from that same team. (An unsigned build can only rely on
/// the checksum and minisign checks.)
fn verify_macos_signature(current: &Path, new: &Path) -> Result<(), UpdateError> {
    let Some(team) = macos_team_id(current) else {
        return Ok(());
    };
    let status = Command::new("codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(new)
        .status()
        .map_err(|e| UpdateError::Install(format!("failed to run codesign: {e}")))?;
    if !status.success() {
        return Err(UpdateError::Verification(
            "the new Rowlens.app has no valid code signature".into(),
        ));
    }
    match macos_team_id(new) {
        Some(new_team) if new_team == team => Ok(()),
        other => Err(UpdateError::Verification(format!(
            "the new Rowlens.app is signed by {other:?}, expected team {team}"
        ))),
    }
}

fn macos_team_id(bundle: &Path) -> Option<String> {
    let out = Command::new("codesign")
        .args(["-dv", "--verbose=2"])
        .arg(bundle)
        .output()
        .ok()?;
    parse_team_id(&String::from_utf8_lossy(&out.stderr))
}

/// `TeamIdentifier=…` from `codesign -dv` output; `None` when unsigned or
/// ad-hoc signed ("not set").
pub fn parse_team_id(codesign_output: &str) -> Option<String> {
    codesign_output
        .lines()
        .find_map(|l| l.strip_prefix("TeamIdentifier="))
        .map(str::trim)
        .filter(|t| !t.is_empty() && *t != "not set")
        .map(str::to_owned)
}

fn install_linux(
    version: &str,
    archive_path: &Path,
    extract_dir: &Path,
    current_exe: &Path,
) -> Result<InstalledUpdate, UpdateError> {
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(archive_path)
        .arg("-C")
        .arg(extract_dir)
        .status()
        .map_err(|e| UpdateError::Install(format!("failed to run tar: {e}")))?;
    if !status.success() {
        return Err(UpdateError::Install(format!(
            "tar failed with exit code {:?}",
            status.code()
        )));
    }

    let new_bin = find_file_named(extract_dir, "rowlens").ok_or_else(|| {
        UpdateError::Install("downloaded archive does not contain rowlens binary".into())
    })?;

    replace_single_binary(&new_bin, current_exe)?;
    Ok(InstalledUpdate {
        version: version.to_owned(),
        relaunch_target: current_exe.to_path_buf(),
        is_macos_bundle: false,
    })
}

fn install_windows(
    version: &str,
    archive_path: &Path,
    extract_dir: &Path,
    current_exe: &Path,
) -> Result<InstalledUpdate, UpdateError> {
    extract_zip(archive_path, extract_dir)?;
    let new_bin = find_file_named(extract_dir, "rowlens.exe").ok_or_else(|| {
        UpdateError::Install("downloaded archive does not contain rowlens.exe".into())
    })?;
    replace_single_binary(&new_bin, current_exe)?;
    Ok(InstalledUpdate {
        version: version.to_owned(),
        relaunch_target: current_exe.to_path_buf(),
        is_macos_bundle: false,
    })
}

fn extract_zip(archive_path: &Path, dest: &Path) -> Result<(), UpdateError> {
    let file = File::open(archive_path)?;
    let mut archive = zip::ZipArchive::new(file)
        .map_err(|e| UpdateError::Install(format!("invalid zip archive: {e}")))?;
    for i in 0..archive.len() {
        let mut entry = archive
            .by_index(i)
            .map_err(|e| UpdateError::Install(format!("zip entry error: {e}")))?;
        let Some(rel_path) = entry.enclosed_name() else {
            continue;
        };
        let out_path = dest.join(rel_path);
        if entry.is_dir() {
            fs::create_dir_all(&out_path)?;
        } else {
            if let Some(parent) = out_path.parent() {
                fs::create_dir_all(parent)?;
            }
            let mut out = File::create(&out_path)?;
            io::copy(&mut entry, &mut out)?;
        }
    }
    Ok(())
}

fn find_file_named(dir: &Path, target_name: &str) -> Option<PathBuf> {
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_file_named(&path, target_name) {
                return Some(found);
            }
        } else if path.file_name().and_then(|n| n.to_str()) == Some(target_name) {
            return Some(path);
        }
    }
    None
}

fn move_dir_or_copy(src: &Path, dst: &Path) -> io::Result<()> {
    if fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    copy_dir_recursive(src, dst)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let dst_path = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &dst_path)?;
        } else if ty.is_symlink() {
            #[cfg(unix)]
            {
                let target = fs::read_link(entry.path())?;
                std::os::unix::fs::symlink(target, &dst_path)?;
            }
            #[cfg(not(unix))]
            {
                fs::copy(entry.path(), &dst_path)?;
            }
        } else {
            fs::copy(entry.path(), &dst_path)?;
        }
    }
    Ok(())
}

/// Put `new_bin` in place of `current_exe` without ever leaving a partly
/// written file at `current_exe`: the copy goes to `<exe>.new` in the same
/// directory (same filesystem) and is flushed, then renames swap it in.
fn replace_single_binary(new_bin: &Path, current_exe: &Path) -> Result<(), UpdateError> {
    let staged = sibling_path(current_exe, ".new");
    let _ = fs::remove_file(&staged);
    let write_staged = || -> std::io::Result<()> {
        fs::copy(new_bin, &staged)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&staged, fs::Permissions::from_mode(0o755))?;
        }
        fs::File::open(&staged)?.sync_all()
    };
    if let Err(e) = write_staged() {
        let _ = fs::remove_file(&staged);
        return Err(UpdateError::Install(format!(
            "cannot write the new binary next to {} (try updating via your package manager or check permissions): {e}",
            current_exe.display()
        )));
    }

    // Unix: renaming over a running executable is atomic and allowed.
    #[cfg(unix)]
    if let Err(e) = fs::rename(&staged, current_exe) {
        let _ = fs::remove_file(&staged);
        return Err(UpdateError::Install(format!(
            "cannot replace {}: {e}",
            current_exe.display()
        )));
    }

    // Windows: a running .exe cannot be overwritten, but it can be renamed.
    #[cfg(not(unix))]
    {
        let old_backup = old_backup_path(current_exe);
        let _ = fs::remove_file(&old_backup);
        if let Err(e) = fs::rename(current_exe, &old_backup) {
            let _ = fs::remove_file(&staged);
            return Err(UpdateError::Install(format!(
                "cannot replace {} (try updating via your package manager or check permissions): {e}",
                current_exe.display()
            )));
        }
        if let Err(e) = fs::rename(&staged, current_exe) {
            let _ = fs::rename(&old_backup, current_exe);
            let _ = fs::remove_file(&staged);
            return Err(UpdateError::Install(format!(
                "cannot replace {}: {e}",
                current_exe.display()
            )));
        }
        // The running .old file is removed on next startup.
        let _ = fs::remove_file(&old_backup);
    }
    Ok(())
}

fn sibling_path(exe: &Path, suffix: &str) -> PathBuf {
    let mut os_str = exe.as_os_str().to_os_string();
    os_str.push(suffix);
    PathBuf::from(os_str)
}

fn old_backup_path(exe: &Path) -> PathBuf {
    sibling_path(exe, ".old")
}

/// Remove any leftover `.old` / `.app.bak` artifacts from a previous self-update.
pub fn cleanup_old_binaries() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old = old_backup_path(&exe);
    if old.exists() {
        let _ = fs::remove_file(&old);
    }
    if let Some(app_bundle) = macos_app_bundle_root(&exe) {
        let bak = app_bundle.with_extension("app.bak");
        if bak.exists() {
            let _ = fs::remove_dir_all(&bak);
        }
    }
}

/// Start the newly installed application once this process has exited, so
/// the two never run at once (the old one saves its consoles on quit, and
/// must not overwrite what the new one loaded). The caller quits right after.
pub fn relaunch(installed: &InstalledUpdate) -> Result<(), UpdateError> {
    let pid = std::process::id();
    let target = installed.relaunch_target.as_os_str();
    let spawned = if cfg!(windows) {
        Command::new("powershell")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-Command",
                // The path is passed as an argument, never spliced into the script.
                "param($p, $t) Wait-Process -Id $p -ErrorAction SilentlyContinue; Start-Process -FilePath $t",
            ])
            .arg(pid.to_string())
            .arg(target)
            .spawn()
    } else {
        let launch = if installed.is_macos_bundle {
            r#"open -n "$2""#
        } else {
            r#""$2" >/dev/null 2>&1 &"#
        };
        Command::new("/bin/sh")
            .arg("-c")
            .arg(format!(
                r#"while kill -0 "$1" 2>/dev/null; do sleep 0.2; done; {launch}"#
            ))
            .arg("rowlens-relaunch")
            .arg(pid.to_string())
            .arg(target)
            .spawn()
    };
    spawned
        .map(|_| ())
        .map_err(|e| UpdateError::Install(format!("failed to relaunch Rowlens: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison() {
        assert_eq!(
            is_newer_version("0.2.0", "v0.3.0").unwrap(),
            Some("0.3.0".into())
        );
        assert_eq!(
            is_newer_version("0.2.0", "0.2.1").unwrap(),
            Some("0.2.1".into())
        );
        assert_eq!(is_newer_version("0.2.0", "v0.2.0").unwrap(), None);
        assert_eq!(is_newer_version("0.3.0", "v0.2.9").unwrap(), None);
        assert!(is_newer_version("0.2.0", "not-a-version").is_err());
    }

    #[test]
    fn platform_asset_selection() {
        let assets = vec![
            GitHubAsset {
                name: "rowlens-0.3.0-macos-universal.zip".into(),
                browser_download_url: "https://example.com/mac-uni.zip".into(),
                size: 10,
            },
            GitHubAsset {
                name: "rowlens-0.3.0-macos-arm64.zip".into(),
                browser_download_url: "https://example.com/mac-arm.zip".into(),
                size: 10,
            },
            GitHubAsset {
                name: "rowlens-0.3.0-linux-x86_64.tar.gz".into(),
                browser_download_url: "https://example.com/linux-x64.tar.gz".into(),
                size: 10,
            },
            GitHubAsset {
                name: "rowlens-0.3.0-windows-x86_64.zip".into(),
                browser_download_url: "https://example.com/win.zip".into(),
                size: 10,
            },
        ];

        assert_eq!(
            select_asset_for_platform("0.3.0", "macos", "aarch64", &assets)
                .unwrap()
                .name,
            "rowlens-0.3.0-macos-universal.zip"
        );
        assert_eq!(
            select_asset_for_platform("0.3.0", "linux", "x86_64", &assets)
                .unwrap()
                .name,
            "rowlens-0.3.0-linux-x86_64.tar.gz"
        );
        assert_eq!(
            select_asset_for_platform("0.3.0", "windows", "x86_64", &assets)
                .unwrap()
                .name,
            "rowlens-0.3.0-windows-x86_64.zip"
        );

        // Falls back to arch-specific macOS zip if universal is absent.
        let arch_only = vec![assets[1].clone()];
        assert_eq!(
            select_asset_for_platform("0.3.0", "macos", "aarch64", &arch_only)
                .unwrap()
                .name,
            "rowlens-0.3.0-macos-arm64.zip"
        );
    }

    #[test]
    fn checksum_parsing() {
        let sums = "\
e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855  rowlens-0.3.0-macos-universal.zip
0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef *dist/rowlens-0.3.0-windows-x86_64.zip
";
        assert_eq!(
            parse_sha256_for_asset(sums, "rowlens-0.3.0-macos-universal.zip").as_deref(),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855")
        );
        assert_eq!(
            parse_sha256_for_asset(sums, "rowlens-0.3.0-windows-x86_64.zip").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256_for_asset(sums, "missing.zip"), None);
    }

    #[test]
    fn install_classification() {
        assert_eq!(
            classify_install(
                Path::new("/Applications/Rowlens.app/Contents/MacOS/rowlens"),
                false
            ),
            SelfUpdate::Supported
        );
        assert!(matches!(
            classify_install(
                Path::new("/Applications/Rowlens.app/Contents/MacOS/rowlens"),
                true
            ),
            SelfUpdate::Managed(_)
        ));
        assert!(matches!(
            classify_install(
                Path::new("C:\\Users\\me\\scoop\\apps\\rowlens\\current\\rowlens.exe"),
                false
            ),
            SelfUpdate::Managed(_)
        ));
        assert!(matches!(
            classify_install(
                Path::new(
                    "C:\\Users\\me\\AppData\\Local\\Microsoft\\WinGet\\Packages\\x\\rowlens.exe"
                ),
                false
            ),
            SelfUpdate::Managed(_)
        ));
        assert!(matches!(
            classify_install(Path::new("C:\\Program Files\\Rowlens\\rowlens.exe"), false),
            SelfUpdate::Managed(_)
        ));
        assert_eq!(
            classify_install(
                Path::new("C:\\Users\\me\\Tools\\rowlens\\rowlens.exe"),
                false
            ),
            SelfUpdate::Supported
        );
    }

    #[test]
    fn team_id_parsing() {
        let signed = "Executable=/x\nTeamIdentifier=ABCDE12345\nSealed Resources version=2";
        assert_eq!(parse_team_id(signed).as_deref(), Some("ABCDE12345"));
        assert_eq!(parse_team_id("TeamIdentifier=not set"), None);
        assert_eq!(parse_team_id("code object is not signed at all"), None);
    }

    #[test]
    fn only_https_urls_are_accepted() {
        assert!(require_https("https://github.com/x").is_ok());
        assert!(require_https("HTTPS://github.com/x").is_ok());
        assert!(require_https("http://github.com/x").is_err());
        assert!(require_https("file:///etc/passwd").is_err());
    }

    #[test]
    fn signature_verification() {
        // Test vector from the minisign-verify crate's own tests.
        let pk = "RWQf6LRCGA9i53mlYecO4IzT51TGPpvWucNSCh1CBM0QTaLn73Y7GFO3";
        let sig = "untrusted comment: signature from minisign secret key
RUQf6LRCGA9i559r3g7V1qNyJDApGip8MfqcadIgT9CuhV3EMhHoN1mGTkUidF/z7SrlQgXdy8ofjb7bNJJylDOocrCo8KLzZwo=
trusted comment: timestamp:1556193335\tfile:test
y/rUw2y8/hOUYjZU71eHp/Wo1KZ40fGy2VJEDl34XMJM+TX48Ss/17u3IvIfbVR1FkZZSNCisQbuQY+bHwhEBg==";
        assert!(verify_signature(pk, "test", sig).is_ok());
        assert!(verify_signature(pk, "tampered", sig).is_err());
    }

    #[test]
    fn user_messages_hide_details() {
        let e = UpdateError::HttpStatus {
            status: 500,
            message: "{\"secret\":\"body\"}".into(),
        };
        assert!(!e.user_message().contains("secret"));
        let e = UpdateError::HttpStatus {
            status: 429,
            message: String::new(),
        };
        assert!(e.user_message().contains("limiting"));
    }

    #[test]
    fn macos_bundle_detection() {
        let bundled = Path::new("/Applications/Rowlens.app/Contents/MacOS/rowlens");
        assert_eq!(
            macos_app_bundle_root(bundled).as_deref(),
            Some(Path::new("/Applications/Rowlens.app"))
        );
        let cli = Path::new("/usr/local/bin/rowlens");
        assert_eq!(macos_app_bundle_root(cli), None);
    }

    #[test]
    fn zip_extract_and_replace_binary() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("test.zip");
        {
            let f = File::create(&zip_path).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            zw.start_file(
                "rowlens-0.3.0/rowlens.exe",
                zip::write::SimpleFileOptions::default(),
            )
            .unwrap();
            zw.write_all(b"new-binary-bytes").unwrap();
            zw.finish().unwrap();
        }
        let extract_dir = dir.path().join("out");
        fs::create_dir_all(&extract_dir).unwrap();
        extract_zip(&zip_path, &extract_dir).unwrap();
        let extracted = find_file_named(&extract_dir, "rowlens.exe").unwrap();
        assert_eq!(fs::read(&extracted).unwrap(), b"new-binary-bytes");

        let target_exe = dir.path().join("rowlens.exe");
        fs::write(&target_exe, b"old-binary-bytes").unwrap();
        replace_single_binary(&extracted, &target_exe).unwrap();
        assert_eq!(fs::read(&target_exe).unwrap(), b"new-binary-bytes");
    }
}
