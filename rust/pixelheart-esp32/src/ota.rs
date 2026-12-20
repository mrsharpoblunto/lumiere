//! Signed Cloudflare R2 A/B partition OTA updater for ESP32-S3.
//!
//! Fetches `https://releases.pixelheart.io/latest.json`, verifies the Ed25519 signature over
//! the declared SHA-256 **before** touching flash, streams the firmware `.bin` in 4 KB chunks
//! straight into the inactive `ota_0`/`ota_1` slot while hashing on the fly, and reboots into
//! the new slot (`PENDING_VERIFY`). After 30s of healthy operation, `confirm_running_slot_valid()`
//! disarms automatic bootloader rollback.

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use embedded_svc::http::client::Client as HttpClient;
use embedded_svc::http::Method;
use esp_idf_svc::hal::reset;
use esp_idf_svc::http::client::{Configuration as HttpConfig, EspHttpConnection};
use esp_idf_svc::ota::{EspOta, SlotState};
use log::{error, info, warn};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const APP_VERSION: &str = match option_env!("PIXELHEART_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

pub const MANIFEST_URL: &str = match option_env!("PIXELHEART_UPDATE_MANIFEST_URL") {
    Some(u) if !u.is_empty() => u,
    _ => "https://releases.pixelheart.io/latest.json",
};

const COMPILED_PUBKEY_B64: Option<&str> = option_env!("PIXELHEART_RELEASE_PUBKEY");

pub const TARGET_TRIPLE: &str = "xtensa-esp32s3-espidf";
const OTA_CHUNK_SIZE: usize = 4096;

/// Guards `EspOta::new()` singleton access across status queries, boot confirmation, and OTA runs.
static OTA_LOCK: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Deserialize)]
struct ReleaseManifest {
    version: String,
    artifacts: BTreeMap<String, ArtifactEntry>,
}

#[derive(Clone, Debug, Deserialize)]
struct ArtifactEntry {
    url: String,
    sha256: String,
    ed25519_sig: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct OtaSlotStatus {
    pub active_slot: String,
    pub pending_verify: bool,
    pub rollback_available: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct UpdateStatus {
    pub version: &'static str,
    pub backend: &'static str,
    pub target: &'static str,
    pub manifest_url: &'static str,
    pub in_progress: bool,
    pub auto_update: bool,
    pub ota_slot: OtaSlotStatus,
}

#[derive(Clone, Debug, Serialize)]
pub struct UpdateCheckResult {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
}

pub fn slot_status() -> OtaSlotStatus {
    let Ok(_guard) = OTA_LOCK.lock() else {
        return OtaSlotStatus {
            active_slot: "unknown".into(),
            pending_verify: false,
            rollback_available: false,
        };
    };
    match EspOta::new() {
        Ok(ota) => {
            let slot = ota.get_running_slot().ok();
            let active_slot = slot
                .as_ref()
                .map(|s| s.label.as_str().to_string())
                .unwrap_or_else(|| "ota_0".into());
            let pending_verify = slot
                .as_ref()
                .map(|s| matches!(s.state, SlotState::Unverified))
                .unwrap_or(false);
            let rollback_available = ota
                .get_last_invalid_slot()
                .ok()
                .flatten()
                .is_some()
                || pending_verify;
            OtaSlotStatus {
                active_slot,
                pending_verify,
                rollback_available,
            }
        }
        Err(_) => OtaSlotStatus {
            active_slot: "unknown".into(),
            pending_verify: false,
            rollback_available: false,
        },
    }
}

pub fn update_status(in_progress: bool, auto_update: bool) -> UpdateStatus {
    UpdateStatus {
        version: APP_VERSION,
        backend: "esp-ota",
        target: TARGET_TRIPLE,
        manifest_url: MANIFEST_URL,
        in_progress,
        auto_update,
        ota_slot: slot_status(),
    }
}

/// Fetches `MANIFEST_URL` and checks whether a newer `xtensa-esp32s3-espidf` firmware
/// is available without downloading or flashing it.
pub fn check_available_update() -> Result<UpdateCheckResult, String> {
    let current_ver = Version::parse(APP_VERSION.trim_start_matches('v'))
        .map_err(|e| format!("invalid current semver '{}': {}", APP_VERSION, e))?;
    let manifest = fetch_manifest()?;
    let latest_ver = Version::parse(manifest.version.trim_start_matches('v'))
        .map_err(|e| format!("invalid manifest version '{}': {}", manifest.version, e))?;

    let update_available =
        latest_ver > current_ver && manifest.artifacts.contains_key(TARGET_TRIPLE);

    Ok(UpdateCheckResult {
        current_version: current_ver.to_string(),
        latest_version: latest_ver.to_string(),
        update_available,
    })
}

/// Calls `esp_ota_mark_app_valid_cancel_rollback()` once the device has booted cleanly.
pub fn confirm_running_slot_valid() {
    let Ok(_guard) = OTA_LOCK.lock() else {
        return;
    };
    match EspOta::new() {
        Ok(mut ota) => match ota.mark_running_slot_valid() {
            Ok(()) => info!("ESP OTA: running slot marked valid (rollback disarmed)"),
            Err(err) => warn!("ESP OTA: mark_running_slot_valid failed: {:?}", err),
        },
        Err(err) => warn!("ESP OTA: EspOta::new failed during boot confirm: {:?}", err),
    }
}

fn verify_ed25519(digest: &[u8], pubkey_b64: &str, sig_b64: &str) -> Result<(), String> {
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

fn new_https_client() -> Result<HttpClient<EspHttpConnection>, String> {
    let cfg = HttpConfig {
        crt_bundle_attach: Some(esp_idf_svc::sys::esp_crt_bundle_attach),
        timeout: Some(std::time::Duration::from_secs(30)),
        buffer_size: Some(4096),
        buffer_size_tx: Some(1024),
        ..Default::default()
    };
    let conn = EspHttpConnection::new(&cfg)
        .map_err(|e| format!("HTTPS client init failed: {:?}", e))?;
    Ok(HttpClient::wrap(conn))
}

fn fetch_manifest() -> Result<ReleaseManifest, String> {
    let mut client = new_https_client()?;
    let req = client
        .request(Method::Get, MANIFEST_URL, &[("accept", "application/json")])
        .map_err(|e| format!("manifest request build failed: {:?}", e))?;
    let mut resp = req
        .submit()
        .map_err(|e| format!("manifest request failed: {:?}", e))?;
    let status = resp.status();
    if status < 200 || status >= 300 {
        return Err(format!("manifest HTTP status {}", status));
    }

    let mut body = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = resp
            .read(&mut buf)
            .map_err(|e| format!("manifest read error: {:?}", e))?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
        if body.len() > 32 * 1024 {
            return Err("manifest exceeds 32 KB limit".into());
        }
    }

    serde_json::from_slice(&body).map_err(|e| format!("invalid manifest JSON: {}", e))
}

/// Checks `MANIFEST_URL`, verifies Ed25519 + SHA-256, streams any newer `xtensa-esp32s3-espidf`
/// `.bin` directly into the inactive OTA partition, and reboots if an update was installed.
pub fn check_and_apply_update() -> Result<bool, String> {
    let current_ver = Version::parse(APP_VERSION.trim_start_matches('v'))
        .map_err(|e| format!("invalid current semver '{}': {}", APP_VERSION, e))?;

    let manifest = fetch_manifest()?;
    let latest_ver = Version::parse(manifest.version.trim_start_matches('v'))
        .map_err(|e| format!("invalid manifest version '{}': {}", manifest.version, e))?;

    if latest_ver <= current_ver {
        info!(
            "ESP OTA: up to date (current {}, latest {})",
            current_ver, latest_ver
        );
        return Ok(false);
    }

    let artifact = manifest
        .artifacts
        .get(TARGET_TRIPLE)
        .ok_or_else(|| format!("manifest has no artifact for '{}'", TARGET_TRIPLE))?;

    let expected_hex = artifact.sha256.trim();
    let expected_digest = hex::decode(expected_hex)
        .map_err(|e| format!("invalid expected sha256 '{}': {}", expected_hex, e))?;
    if expected_digest.len() != 32 {
        return Err(format!(
            "expected sha256 must be 32 bytes, got {}",
            expected_digest.len()
        ));
    }

    // Verify Ed25519 signature over the declared SHA-256 BEFORE erasing flash!
    if let Some(pk_b64) = COMPILED_PUBKEY_B64.filter(|s| !s.trim().is_empty()) {
        let sig_b64 = artifact
            .ed25519_sig
            .as_deref()
            .ok_or_else(|| "release pubkey compiled in, but manifest lacks ed25519_sig".to_string())?;
        verify_ed25519(&expected_digest, pk_b64, sig_b64)?;
    }

    info!(
        "ESP OTA: streaming PixelHeart {} from {}...",
        manifest.version, artifact.url
    );

    let mut client = new_https_client()?;
    let req = client
        .request(Method::Get, &artifact.url, &[])
        .map_err(|e| format!("firmware request build failed: {:?}", e))?;
    let mut resp = req
        .submit()
        .map_err(|e| format!("firmware download failed: {:?}", e))?;
    let status = resp.status();
    if status < 200 || status >= 300 {
        return Err(format!("firmware HTTP status {}", status));
    }

    let _guard = OTA_LOCK
        .lock()
        .map_err(|_| "OTA mutex poisoned".to_string())?;
    let mut ota = EspOta::new().map_err(|e| format!("EspOta::new failed: {:?}", e))?;
    let mut update = ota
        .initiate_update()
        .map_err(|e| format!("EspOta::initiate_update failed: {:?}", e))?;

    let mut hasher = Sha256::new();
    let mut buf = [0u8; OTA_CHUNK_SIZE];
    let mut total_bytes: u64 = 0;

    let stream_res: Result<(), String> = (|| {
        loop {
            let n = resp
                .read(&mut buf)
                .map_err(|e| format!("firmware stream read error: {:?}", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            update
                .write(&buf[..n])
                .map_err(|e| format!("OTA flash write failed: {:?}", e))?;
            total_bytes += n as u64;
        }

        if total_bytes == 0 {
            return Err("firmware image is empty (0 bytes)".into());
        }

        let digest = hasher.finalize();
        let actual_sha = hex::encode(digest);
        if !actual_sha.eq_ignore_ascii_case(expected_hex) {
            return Err(format!(
                "OTA SHA-256 mismatch: expected {}, got {}",
                expected_hex, actual_sha
            ));
        }

        if let Some(pk_b64) = COMPILED_PUBKEY_B64.filter(|s| !s.trim().is_empty()) {
            if let Some(sig_b64) = artifact.ed25519_sig.as_deref() {
                verify_ed25519(&digest, pk_b64, sig_b64)?;
            }
        }

        Ok(())
    })();

    match stream_res {
        Ok(()) => {
            update
                .complete()
                .map_err(|e| format!("EspOtaUpdate::complete failed: {:?}", e))?;
            info!(
                "ESP OTA: flashed {} bytes for v{}; rebooting into new slot...",
                total_bytes, manifest.version
            );
            std::thread::sleep(std::time::Duration::from_millis(250));
            reset::restart();
        }
        Err(err) => {
            error!("ESP OTA failed ({}); aborting without changing boot slot", err);
            let _ = update.abort();
            Err(err)
        }
    }
}
