#[cfg(not(any(feature = "linux-updater", feature = "esp-ota")))]
compile_error!("Enable either the default `linux-updater` feature or `--features esp-ota` / `--features esp32`.");

use crate::config::{AppConfig, APP_VERSION};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
#[cfg(not(feature = "esp-ota"))]
use flate2::read::GzDecoder;
use rand::rngs::OsRng;
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
#[cfg(not(feature = "esp-ota"))]
use std::fs::File;
#[cfg(not(feature = "esp-ota"))]
use std::io::{self, Read};
#[cfg(not(feature = "esp-ota"))]
use std::os::unix::fs::symlink;
use std::path::Path;
#[cfg(not(feature = "esp-ota"))]
use std::path::{Component, PathBuf};
#[cfg(not(feature = "esp-ota"))]
use std::process::Command;
#[cfg(not(feature = "esp-ota"))]
use tar::Archive;

/// Optional compile-time release signing public key (base64-encoded 32-byte Ed25519 key).
/// Set via `PIXELHEART_RELEASE_PUBKEY` at compile time or `PIXELHEART_UPDATE_PUBKEY` at runtime.
const COMPILED_PUBKEY_B64: Option<&str> = option_env!("PIXELHEART_RELEASE_PUBKEY");

#[cfg(not(feature = "esp-ota"))]
const MAX_FAILED_BOOTS: u32 = 2;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ReleaseManifest {
    pub version: String,
    pub artifacts: BTreeMap<String, ArtifactEntry>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ArtifactEntry {
    pub url: String,
    pub sha256: String,
    pub ed25519_sig: Option<String>,
}

#[cfg(not(feature = "esp-ota"))]
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PendingUpdate {
    pub version: String,
    pub previous: Option<String>,
    pub boots: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct BadVersions {
    versions: BTreeSet<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct UpdateSettings {
    auto_update: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self { auto_update: true }
    }
}

pub fn is_auto_update_enabled(persist_dir: &Path) -> bool {
    let path = persist_dir.join("update_settings.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<UpdateSettings>(&s).ok())
        .map(|s| s.auto_update)
        .unwrap_or(true)
}

pub fn set_auto_update_enabled(persist_dir: &Path, enabled: bool) -> Result<bool, String> {
    let path = persist_dir.join("update_settings.json");
    let settings = UpdateSettings {
        auto_update: enabled,
    };
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create dir {}: {}", parent.display(), e))?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(&settings)
        .map_err(|e| format!("json serialize failed: {}", e))?;
    fs::write(&tmp, json).map_err(|e| format!("write failed: {}", e))?;
    fs::rename(&tmp, &path).map_err(|e| format!("rename failed: {}", e))?;
    Ok(enabled)
}

#[derive(Clone, Debug, Serialize)]
pub struct UpdateStatus {
    pub version: &'static str,
    pub backend: &'static str,
    pub target: String,
    pub manifest_url: String,
    pub in_progress: bool,
    pub auto_update: bool,
    #[cfg(feature = "esp-ota")]
    pub ota_slot: crate::esp_ota::OtaSlotStatus,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
}

pub fn current_target_triple() -> &'static str {
    #[cfg(all(target_os = "espidf", target_arch = "xtensa"))]
    {
        "xtensa-esp32s3-espidf"
    }
    #[cfg(all(target_os = "espidf", target_arch = "riscv32"))]
    {
        "riscv32imc-esp-espidf"
    }
    #[cfg(all(feature = "esp-ota", not(target_os = "espidf")))]
    {
        "xtensa-esp32s3-espidf"
    }
    #[cfg(all(not(feature = "esp-ota"), target_os = "linux", target_arch = "aarch64"))]
    {
        "aarch64-unknown-linux-gnu"
    }
    #[cfg(all(not(feature = "esp-ota"), target_os = "linux", target_arch = "arm"))]
    {
        "armv7-unknown-linux-gnueabihf"
    }
    #[cfg(all(not(feature = "esp-ota"), target_os = "linux", target_arch = "x86_64"))]
    {
        "x86_64-unknown-linux-gnu"
    }
    #[cfg(all(not(feature = "esp-ota"), target_os = "macos", target_arch = "aarch64"))]
    {
        "aarch64-apple-darwin"
    }
    #[cfg(all(not(feature = "esp-ota"), target_os = "macos", target_arch = "x86_64"))]
    {
        "x86_64-apple-darwin"
    }
}

pub fn update_status(cfg: &AppConfig, in_progress: bool) -> UpdateStatus {
    let target = cfg
        .update_target
        .clone()
        .unwrap_or_else(|| current_target_triple().to_string());
    UpdateStatus {
        version: APP_VERSION,
        backend: if cfg!(feature = "esp-ota") {
            "esp-ota"
        } else {
            "linux-symlink"
        },
        target,
        manifest_url: cfg.update_manifest_url.clone(),
        in_progress,
        auto_update: is_auto_update_enabled(&cfg.persist_dir),
        #[cfg(feature = "esp-ota")]
        ota_slot: crate::esp_ota::slot_status(cfg),
    }
}

/// Generates a fresh Ed25519 signing keypair and prints base64-encoded private & public keys.
pub fn cmd_keygen() {
    let signing = SigningKey::generate(&mut OsRng);
    let verifying = signing.verifying_key();
    println!("PIXELHEART_SIGNING_KEY={}", B64.encode(signing.to_bytes()));
    println!("PIXELHEART_RELEASE_PUBKEY={}", B64.encode(verifying.to_bytes()));
}

/// Computes SHA-256 and Ed25519 signature for a release tarball using `PIXELHEART_SIGNING_KEY`.
pub fn cmd_sign(file_path: &Path) -> Result<(), String> {
    let key_b64 = std::env::var("PIXELHEART_SIGNING_KEY")
        .map_err(|_| "PIXELHEART_SIGNING_KEY env var not set".to_string())?;
    let key_bytes = B64
        .decode(key_b64.trim())
        .map_err(|e| format!("invalid base64 signing key: {}", e))?;
    let key_arr: [u8; 32] = key_bytes
        .try_into()
        .map_err(|_| "signing key must be 32 bytes".to_string())?;
    let signing = SigningKey::from_bytes(&key_arr);

    let data = fs::read(file_path)
        .map_err(|e| format!("failed to read {}: {}", file_path.display(), e))?;
    let digest = Sha256::digest(&data);
    let sig = signing.sign(&digest);

    println!(
        "{}",
        serde_json::json!({
            "sha256": hex::encode(digest),
            "ed25519_sig": B64.encode(sig.to_bytes()),
        })
    );
    Ok(())
}

/// Boot guard:
/// - Under `--features esp-ota`: invokes the ESP OTA boot slot check (handled by the ESP-IDF
///   bootloader on hardware; simulated via `otadata.json` on host).
/// - On Linux/Pi: increments boot attempts for a pending update and rolls `current` back to
///   `previous` if the new release crash-looped.
pub fn cmd_verify_boot(cfg: &AppConfig) -> Result<(), String> {
    #[cfg(feature = "esp-ota")]
    {
        crate::esp_ota::verify_boot_slot(cfg)
    }

    #[cfg(not(feature = "esp-ota"))]
    {
        let pending_path = cfg.persist_dir.join("pending_update.json");
        if !pending_path.exists() {
            return Ok(());
        }

        let raw = fs::read_to_string(&pending_path)
            .map_err(|e| format!("failed to read pending_update.json: {}", e))?;
        let mut pending: PendingUpdate = serde_json::from_str(&raw)
            .map_err(|e| format!("corrupt pending_update.json: {}", e))?;

        pending.boots += 1;
        if pending.boots > MAX_FAILED_BOOTS {
            eprintln!(
                "Update {} failed {} boot attempts; rolling back!",
                pending.version, pending.boots
            );
            record_bad_version(&cfg.persist_dir, &pending.version);

            let previous_link = cfg.install_dir.join("previous");
            if let Ok(prev_target) = fs::read_link(&previous_link) {
                let current_link = cfg.install_dir.join("current");
                atomic_symlink(&prev_target, &current_link)?;
                eprintln!("Rolled back current -> {}", prev_target.display());
            } else if let Some(ref prev_ver) = pending.previous {
                let prev_rel = PathBuf::from("releases").join(prev_ver);
                let current_link = cfg.install_dir.join("current");
                atomic_symlink(&prev_rel, &current_link)?;
                eprintln!("Rolled back current -> {}", prev_rel.display());
            }

            let _ = fs::remove_file(&pending_path);
            return Ok(());
        }

        write_json_atomic(&pending_path, &pending)
    }
}

/// Called by the running server once it has started cleanly and stayed healthy.
/// - Under `--features esp-ota`: marks the running OTA partition valid
///   (`esp_ota_mark_app_valid_cancel_rollback`), disarming bootloader rollback.
/// - On Linux/Pi: removes `pending_update.json` and prunes old releases.
pub fn commit_healthy_boot(cfg: &AppConfig) {
    #[cfg(feature = "esp-ota")]
    {
        if let Err(err) = crate::esp_ota::confirm_running_slot_valid(cfg) {
            eprintln!("Failed to confirm ESP OTA running slot: {}", err);
        }
    }

    #[cfg(not(feature = "esp-ota"))]
    {
        let pending_path = cfg.persist_dir.join("pending_update.json");
        if !pending_path.exists() {
            return;
        }

        if let Ok(raw) = fs::read_to_string(&pending_path) {
            if let Ok(pending) = serde_json::from_str::<PendingUpdate>(&raw) {
                eprintln!("Update {} verified healthy; committing.", pending.version);
            }
        }
        let _ = fs::remove_file(&pending_path);
        prune_old_releases(&cfg.install_dir);
    }
}

fn evaluate_manifest(
    current_ver_str: &str,
    manifest: &ReleaseManifest,
    target: &str,
    bad: &BadVersions,
) -> Result<UpdateCheckResult, String> {
    let current_ver = Version::parse(current_ver_str.trim_start_matches('v'))
        .map_err(|e| format!("invalid current semver '{}': {}", current_ver_str, e))?;
    let latest_ver = Version::parse(manifest.version.trim_start_matches('v'))
        .map_err(|e| format!("invalid manifest version '{}': {}", manifest.version, e))?;

    let update_available = latest_ver > current_ver
        && !bad.versions.contains(&manifest.version)
        && manifest.artifacts.contains_key(target);

    Ok(UpdateCheckResult {
        current_version: current_ver.to_string(),
        latest_version: latest_ver.to_string(),
        update_available,
    })
}

/// Fetches `manifest_url` and checks whether a newer release artifact is available for this target,
/// without downloading or installing it.
pub fn check_available_update(cfg: &AppConfig) -> Result<UpdateCheckResult, String> {
    let mut resp = ureq::get(&cfg.update_manifest_url)
        .call()
        .map_err(|e| format!("failed to fetch manifest {}: {}", cfg.update_manifest_url, e))?;
    let manifest: ReleaseManifest = resp
        .body_mut()
        .read_json()
        .map_err(|e| format!("failed to parse manifest JSON: {}", e))?;

    let bad = load_bad_versions(&cfg.persist_dir);
    let target = cfg
        .update_target
        .as_deref()
        .unwrap_or(current_target_triple());

    evaluate_manifest(APP_VERSION, &manifest, target, &bad)
}

/// Checks `manifest_url`, downloads + verifies any newer release, installs it via the
/// active platform backend (ESP32 A/B OTA under `--features esp-ota`, or Linux tarball +
/// atomic symlink swap by default), and triggers a restart/reboot.
/// Returns `Ok(true)` if an update was installed.
pub fn cmd_check_update(cfg: &AppConfig, restart_service: bool) -> Result<bool, String> {
    let current_ver = Version::parse(APP_VERSION.trim_start_matches('v'))
        .map_err(|e| format!("invalid current semver '{}': {}", APP_VERSION, e))?;

    let mut resp = ureq::get(&cfg.update_manifest_url)
        .call()
        .map_err(|e| format!("failed to fetch manifest {}: {}", cfg.update_manifest_url, e))?;
    let manifest: ReleaseManifest = resp
        .body_mut()
        .read_json()
        .map_err(|e| format!("failed to parse manifest JSON: {}", e))?;

    let latest_ver = Version::parse(manifest.version.trim_start_matches('v'))
        .map_err(|e| format!("invalid manifest version '{}': {}", manifest.version, e))?;

    if latest_ver <= current_ver {
        eprintln!(
            "PixelHeart is up to date (current {}, latest {})",
            current_ver, latest_ver
        );
        return Ok(false);
    }

    let bad = load_bad_versions(&cfg.persist_dir);
    if bad.versions.contains(&manifest.version) {
        eprintln!(
            "Skipping version {} (previously failed health check)",
            manifest.version
        );
        return Ok(false);
    }

    let target = cfg
        .update_target
        .as_deref()
        .unwrap_or(current_target_triple());
    let artifact = manifest
        .artifacts
        .get(target)
        .ok_or_else(|| format!("manifest has no artifact for target '{}'", target))?;

    let pubkey_b64 = cfg
        .update_pubkey_b64
        .as_deref()
        .or(COMPILED_PUBKEY_B64);

    #[cfg(feature = "esp-ota")]
    {
        eprintln!(
            "Streaming ESP32 OTA firmware {} ({}) from {}...",
            manifest.version, target, artifact.url
        );
        let mut dl = ureq::get(&artifact.url)
            .call()
            .map_err(|e| format!("failed to download OTA firmware: {}", e))?;
        let mut reader = dl.body_mut().as_reader();
        let mut backend = crate::esp_ota::open_backend(cfg);
        let bytes = crate::esp_ota::install_firmware_stream(
            &mut backend,
            &mut reader,
            &artifact.sha256,
            pubkey_b64,
            artifact.ed25519_sig.as_deref(),
            restart_service,
        )?;
        eprintln!(
            "Flashed PixelHeart {} ({} bytes) into inactive OTA slot",
            manifest.version, bytes
        );
        return Ok(true);
    }

    #[cfg(not(feature = "esp-ota"))]
    {
        let staging_dir = cfg.install_dir.join("staging");
        fs::create_dir_all(&staging_dir)
            .map_err(|e| format!("failed to create staging dir: {}", e))?;
        let archive_path = staging_dir.join(format!("{}.tar.gz", manifest.version));

        eprintln!(
            "Downloading PixelHeart {} from {}...",
            manifest.version, artifact.url
        );
        let mut dl = ureq::get(&artifact.url)
            .call()
            .map_err(|e| format!("failed to download artifact: {}", e))?;
        let mut reader = dl.body_mut().as_reader();
        let mut file = File::create(&archive_path)
            .map_err(|e| format!("failed to create staging file: {}", e))?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 32 * 1024];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("download read error: {}", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            io::Write::write_all(&mut file, &buf[..n])
                .map_err(|e| format!("staging write error: {}", e))?;
        }
        file.sync_all()
            .map_err(|e| format!("staging fsync error: {}", e))?;
        drop(file);

        let digest = hasher.finalize();
        let actual_sha = hex::encode(digest);
        if !actual_sha.eq_ignore_ascii_case(artifact.sha256.trim()) {
            let _ = fs::remove_file(&archive_path);
            return Err(format!(
                "SHA-256 mismatch: expected {}, got {}",
                artifact.sha256, actual_sha
            ));
        }

        if let Some(pk_b64) = pubkey_b64 {
            let sig_b64 = artifact
                .ed25519_sig
                .as_deref()
                .ok_or_else(|| "update pubkey configured but manifest artifact has no ed25519_sig".to_string())?;
            verify_ed25519(&digest, pk_b64, sig_b64)?;
        }

        let release_dir = cfg.install_dir.join("releases").join(&manifest.version);
        if release_dir.exists() {
            fs::remove_dir_all(&release_dir)
                .map_err(|e| format!("failed to clean existing release dir: {}", e))?;
        }
        fs::create_dir_all(&release_dir)
            .map_err(|e| format!("failed to create release dir: {}", e))?;

        extract_tar_gz_safe(&archive_path, &release_dir)?;
        let _ = fs::remove_file(&archive_path);

        // Record previous target + pending_update.json BEFORE swapping symlink.
        let current_link = cfg.install_dir.join("current");
        let previous_link = cfg.install_dir.join("previous");
        let prev_target = fs::read_link(&current_link).ok();
        if let Some(ref prev) = prev_target {
            atomic_symlink(prev, &previous_link)?;
        }

        let pending = PendingUpdate {
            version: manifest.version.clone(),
            previous: prev_target
                .as_ref()
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().to_string()),
            boots: 0,
        };
        write_json_atomic(&cfg.persist_dir.join("pending_update.json"), &pending)?;

        let new_rel_target = PathBuf::from("releases").join(&manifest.version);
        atomic_symlink(&new_rel_target, &current_link)?;
        eprintln!(
            "Installed PixelHeart {} -> {}",
            manifest.version,
            release_dir.display()
        );

        if restart_service {
            run_restart_command(&cfg.update_restart_cmd)?;
        }
        Ok(true)
    }
}

pub(crate) fn verify_ed25519(digest: &[u8], pubkey_b64: &str, sig_b64: &str) -> Result<(), String> {
    let pk_bytes = B64
        .decode(pubkey_b64.trim())
        .map_err(|e| format!("invalid base64 pubkey: {}", e))?;
    let pk_arr: [u8; 32] = pk_bytes
        .try_into()
        .map_err(|_| "Ed25519 pubkey must be 32 bytes".to_string())?;
    let vk = VerifyingKey::from_bytes(&pk_arr)
        .map_err(|e| format!("invalid Ed25519 pubkey: {}", e))?;

    let sig_bytes = B64
        .decode(sig_b64.trim())
        .map_err(|e| format!("invalid base64 signature: {}", e))?;
    let sig_arr: [u8; 64] = sig_bytes
        .try_into()
        .map_err(|_| "Ed25519 signature must be 64 bytes".to_string())?;
    let sig = Signature::from_bytes(&sig_arr);

    vk.verify(digest, &sig)
        .map_err(|_| "Ed25519 signature verification failed".to_string())
}

#[cfg(not(feature = "esp-ota"))]
fn extract_tar_gz_safe(archive_path: &Path, dest_dir: &Path) -> Result<(), String> {
    let file = File::open(archive_path)
        .map_err(|e| format!("failed to open archive: {}", e))?;
    let gz = GzDecoder::new(file);
    let mut archive = Archive::new(gz);

    for entry_res in archive
        .entries()
        .map_err(|e| format!("failed to read tar entries: {}", e))?
    {
        let mut entry = entry_res.map_err(|e| format!("bad tar entry: {}", e))?;
        let rel_path = entry
            .path()
            .map_err(|e| format!("invalid tar entry path: {}", e))?
            .into_owned();

        // Reject absolute paths or parent traversal (`..`) inside tarballs.
        for comp in rel_path.components() {
            match comp {
                Component::Normal(_) | Component::CurDir => {}
                Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                    return Err(format!(
                        "unsafe path '{}' in release tarball",
                        rel_path.display()
                    ));
                }
            }
        }

        let out_path = dest_dir.join(&rel_path);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("failed to create parent dir: {}", e))?;
        }
        entry
            .unpack(&out_path)
            .map_err(|e| format!("failed to unpack {}: {}", rel_path.display(), e))?;
    }
    Ok(())
}

/// Atomically creates or replaces a symlink via temp symlink + POSIX `rename`.
#[cfg(not(feature = "esp-ota"))]
pub fn atomic_symlink(target: &Path, link_path: &Path) -> Result<(), String> {
    if let Some(parent) = link_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create symlink parent: {}", e))?;
    }
    let tmp = link_path.with_extension("tmp_link");
    let _ = fs::remove_file(&tmp);
    symlink(target, &tmp).map_err(|e| format!("symlink failed: {}", e))?;
    fs::rename(&tmp, link_path).map_err(|e| format!("atomic symlink rename failed: {}", e))
}

#[cfg(not(feature = "esp-ota"))]
fn run_restart_command(cmd_str: &str) -> Result<(), String> {
    let mut parts = cmd_str.split_whitespace();
    let Some(program) = parts.next() else {
        return Ok(());
    };
    let status = Command::new(program)
        .args(parts)
        .status()
        .map_err(|e| format!("failed to execute restart command '{}': {}", cmd_str, e))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "restart command '{}' exited with {}",
            cmd_str, status
        ))
    }
}

fn load_bad_versions(persist_dir: &Path) -> BadVersions {
    let path = persist_dir.join("bad_versions.json");
    fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

#[cfg(not(feature = "esp-ota"))]
fn record_bad_version(persist_dir: &Path, version: &str) {
    let mut bad = load_bad_versions(persist_dir);
    bad.versions.insert(version.to_string());
    let _ = write_json_atomic(&persist_dir.join("bad_versions.json"), &bad);
}

#[cfg(not(feature = "esp-ota"))]
fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create dir {}: {}", parent.display(), e))?;
    }
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_string_pretty(value)
        .map_err(|e| format!("json serialize failed: {}", e))?;
    fs::write(&tmp, json).map_err(|e| format!("write failed: {}", e))?;
    fs::rename(&tmp, path).map_err(|e| format!("rename failed: {}", e))
}

#[cfg(not(feature = "esp-ota"))]
fn prune_old_releases(install_dir: &Path) {
    let mut keep = BTreeSet::new();
    for name in ["current", "previous"] {
        if let Ok(target) = fs::read_link(install_dir.join(name)) {
            if let Some(fname) = target.file_name() {
                keep.insert(fname.to_os_string());
            }
        }
    }
    let releases_dir = install_dir.join("releases");
    if let Ok(entries) = fs::read_dir(&releases_dir) {
        for entry in entries.flatten() {
            if !keep.contains(&entry.file_name()) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
}

#[cfg(all(test, not(feature = "esp-ota")))]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;

    #[test]
    fn ed25519_verification_and_rollback_work() {
        let tmp = std::env::temp_dir().join(format!("ph-upd-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let install_dir = tmp.join("opt");
        let persist_dir = tmp.join("persist");
        fs::create_dir_all(install_dir.join("releases/1.0.0")).unwrap();
        fs::create_dir_all(install_dir.join("releases/1.1.0")).unwrap();
        atomic_symlink(Path::new("releases/1.0.0"), &install_dir.join("previous")).unwrap();
        atomic_symlink(Path::new("releases/1.1.0"), &install_dir.join("current")).unwrap();

        // Test signing + verification
        let signing = SigningKey::generate(&mut OsRng);
        let pub_b64 = B64.encode(signing.verifying_key().to_bytes());
        let tar_path = tmp.join("release.tar.gz");
        {
            let f = File::create(&tar_path).unwrap();
            let enc = GzEncoder::new(f, Compression::default());
            let mut builder = tar::Builder::new(enc);
            let mut header = tar::Header::new_gnu();
            let data = b"hello pixelheart";
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_cksum();
            builder
                .append_data(&mut header, "pixelheart", &data[..])
                .unwrap();
            builder.finish().unwrap();
        }
        let bytes = fs::read(&tar_path).unwrap();
        let digest = Sha256::digest(&bytes);
        let sig_b64 = B64.encode(signing.sign(&digest).to_bytes());
        verify_ed25519(&digest, &pub_b64, &sig_b64).unwrap();
        assert!(verify_ed25519(b"wrong", &pub_b64, &sig_b64).is_err());

        // Test safe tar extraction
        let extract_dir = tmp.join("extracted");
        fs::create_dir_all(&extract_dir).unwrap();
        extract_tar_gz_safe(&tar_path, &extract_dir).unwrap();
        assert_eq!(
            fs::read(extract_dir.join("pixelheart")).unwrap(),
            b"hello pixelheart"
        );

        // Test crash-loop rollback on verify-boot
        let mut cfg = AppConfig::from_env();
        cfg.install_dir = install_dir.clone();
        cfg.persist_dir = persist_dir.clone();
        write_json_atomic(
            &persist_dir.join("pending_update.json"),
            &PendingUpdate {
                version: "1.1.0".into(),
                previous: Some("1.0.0".into()),
                boots: 0,
            },
        )
        .unwrap();

        cmd_verify_boot(&cfg).unwrap(); // boot 1
        assert_eq!(
            fs::read_link(install_dir.join("current")).unwrap(),
            PathBuf::from("releases/1.1.0")
        );
        cmd_verify_boot(&cfg).unwrap(); // boot 2
        assert_eq!(
            fs::read_link(install_dir.join("current")).unwrap(),
            PathBuf::from("releases/1.1.0")
        );
        cmd_verify_boot(&cfg).unwrap(); // boot 3 -> rollback!
        assert_eq!(
            fs::read_link(install_dir.join("current")).unwrap(),
            PathBuf::from("releases/1.0.0")
        );
        assert!(load_bad_versions(&persist_dir).versions.contains("1.1.0"));
        assert!(!persist_dir.join("pending_update.json").exists());

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn evaluate_manifest_detects_available_up_to_date_and_bad_versions() {
        let mut artifacts = BTreeMap::new();
        artifacts.insert(
            "aarch64-unknown-linux-gnu".into(),
            ArtifactEntry {
                url: "https://releases.pixelheart.io/v1.2.0/pi.tar.gz".into(),
                sha256: "deadbeef".into(),
                ed25519_sig: None,
            },
        );
        let manifest = ReleaseManifest {
            version: "1.2.0".into(),
            artifacts,
        };
        let empty_bad = BadVersions::default();

        // Newer version available for matching target
        let res = evaluate_manifest("1.1.0", &manifest, "aarch64-unknown-linux-gnu", &empty_bad)
            .unwrap();
        assert!(res.update_available);
        assert_eq!(res.current_version, "1.1.0");
        assert_eq!(res.latest_version, "1.2.0");

        // Already up to date
        let res = evaluate_manifest("1.2.0", &manifest, "aarch64-unknown-linux-gnu", &empty_bad)
            .unwrap();
        assert!(!res.update_available);

        // Missing artifact for target
        let res = evaluate_manifest("1.1.0", &manifest, "armv7-unknown-linux-gnueabihf", &empty_bad)
            .unwrap();
        assert!(!res.update_available);

        // Previously failed version skipped
        let mut bad = BadVersions::default();
        bad.versions.insert("1.2.0".into());
        let res = evaluate_manifest("1.1.0", &manifest, "aarch64-unknown-linux-gnu", &bad).unwrap();
        assert!(!res.update_available);
    }

    #[test]
    fn auto_update_setting_defaults_true_and_persists() {
        let tmp = std::env::temp_dir().join(format!("ph-autoupd-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);

        assert!(is_auto_update_enabled(&tmp));
        assert!(!set_auto_update_enabled(&tmp, false).unwrap());
        assert!(!is_auto_update_enabled(&tmp));
        assert!(set_auto_update_enabled(&tmp, true).unwrap());
        assert!(is_auto_update_enabled(&tmp));

        let _ = fs::remove_dir_all(&tmp);
    }
}
