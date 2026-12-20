//! ESP32 A/B partition OTA update backend (enabled via `--features esp-ota` or `--features esp32`).
//!
//! On `target_os = "espidf"`, streams verified firmware `.bin` chunks directly into the
//! inactive `ota_0`/`ota_1` flash partition via `esp_idf_svc::ota::EspOta` and relies on
//! the ESP-IDF bootloader's `CONFIG_BOOTLOADER_APP_ROLLBACK_ENABLE` mechanism to roll back
//! automatically if the new firmware fails to call `mark_running_slot_valid()`.
//!
//! On host targets (macOS / Linux), compiles against a file-backed `SimulatedOtaBackend`
//! implementing the exact same `OtaSlotBackend` trait and `otadata` state machine so the
//! full streaming OTA, Ed25519 verification, abort, and rollback paths are testable locally.

use crate::config::AppConfig;
use crate::updater::verify_ed25519;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::io::Read;

/// 4 KB streaming chunk size — matches ESP32 flash sector size and stays small on stack.
const OTA_CHUNK_SIZE: usize = 4096;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct OtaSlotStatus {
    pub active_slot: String,
    pub pending_verify: bool,
    pub rollback_available: bool,
}

/// Hardware abstraction over an ESP32 A/B OTA partition table (`ota_0` / `ota_1` + `otadata`).
pub trait OtaSlotBackend {
    /// Opens an OTA update session on the inactive slot and invokes `stream_fn` with a chunk writer.
    ///
    /// - If `stream_fn` returns `Ok(())`, finalizes the inactive partition and marks it as the next
    ///   boot slot (`ESP_OTA_IMG_NEW` / `PENDING_VERIFY`).
    /// - If `stream_fn` returns `Err(_)`, aborts the session and leaves the active boot partition
    ///   completely untouched.
    fn flash_update<F>(&mut self, stream_fn: F) -> Result<(), String>
    where
        F: FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String>;

    /// Marks the currently running OTA slot as valid (`esp_ota_mark_app_valid_cancel_rollback`),
    /// disarming automatic bootloader rollback.
    fn mark_running_valid(&mut self) -> Result<(), String>;

    /// Marks the currently running OTA slot invalid and triggers immediate rollback to the
    /// previous working slot (`esp_ota_mark_app_invalid_and_reboot`).
    #[allow(dead_code)]
    fn rollback_and_reboot(&mut self) -> Result<(), String>;

    /// Reboots into the newly activated OTA slot (`esp_restart`).
    fn reboot(&mut self) -> Result<(), String>;

    /// Reports the current OTA slot state for status/diagnostics.
    fn status(&self) -> OtaSlotStatus;
}

/// Streams a raw firmware `.bin` from `reader` directly into the inactive OTA partition via
/// `backend`, verifying both the Ed25519 signature (before erasing flash!) and the streamed
/// SHA-256 digest (before committing the boot partition).
pub fn install_firmware_stream<R: Read, B: OtaSlotBackend>(
    backend: &mut B,
    reader: &mut R,
    expected_sha256: &str,
    pubkey_b64: Option<&str>,
    ed25519_sig: Option<&str>,
    reboot_on_install: bool,
) -> Result<u64, String> {
    let expected_hex = expected_sha256.trim();
    let expected_digest = hex::decode(expected_hex)
        .map_err(|e| format!("invalid expected sha256 hex '{}': {}", expected_hex, e))?;
    if expected_digest.len() != 32 {
        return Err(format!(
            "expected sha256 must be 32 bytes, got {}",
            expected_digest.len()
        ));
    }

    // Verify the Ed25519 signature over the declared SHA-256 digest BEFORE touching flash,
    // so an unauthenticated or tampered manifest cannot even trigger an OTA flash erase.
    if let Some(pk_b64) = pubkey_b64 {
        let sig_b64 = ed25519_sig.ok_or_else(|| {
            "update pubkey configured but manifest artifact has no ed25519_sig".to_string()
        })?;
        verify_ed25519(&expected_digest, pk_b64, sig_b64)?;
    }

    let mut total_bytes: u64 = 0;

    backend.flash_update(|write_chunk| {
        let mut hasher = Sha256::new();
        let mut buf = [0u8; OTA_CHUNK_SIZE];
        loop {
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("OTA download read error: {}", e))?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            write_chunk(&buf[..n])?;
            total_bytes += n as u64;
        }

        if total_bytes == 0 {
            return Err("OTA firmware image is empty (0 bytes)".to_string());
        }

        let digest = hasher.finalize();
        let actual_sha = hex::encode(digest);
        if !actual_sha.eq_ignore_ascii_case(expected_hex) {
            return Err(format!(
                "OTA SHA-256 mismatch: expected {}, got {}",
                expected_hex, actual_sha
            ));
        }

        // Defense-in-depth: re-verify signature against the actual computed digest.
        if let Some(pk_b64) = pubkey_b64 {
            if let Some(sig_b64) = ed25519_sig {
                verify_ed25519(&digest, pk_b64, sig_b64)?;
            }
        }

        Ok(())
    })?;

    if reboot_on_install {
        backend.reboot()?;
    }

    Ok(total_bytes)
}

// ============================================================================
// Real ESP-IDF OTA backend (`target_os = "espidf"`)
// ============================================================================

#[cfg(target_os = "espidf")]
mod platform {
    use super::{OtaSlotBackend, OtaSlotStatus};
    use crate::config::AppConfig;
    use esp_idf_svc::hal::reset;
    use esp_idf_svc::ota::{EspOta, SlotState};
    use std::sync::Mutex;

    /// Guards `EspOta::new()`, which is a singleton in `esp-idf-svc`.
    static OTA_LOCK: Mutex<()> = Mutex::new(());

    pub struct EspIdfOtaBackend;

    impl EspIdfOtaBackend {
        pub fn new(_cfg: &AppConfig) -> Self {
            Self
        }
    }

    impl OtaSlotBackend for EspIdfOtaBackend {
        fn flash_update<F>(&mut self, stream_fn: F) -> Result<(), String>
        where
            F: FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String>,
        {
            let _guard = OTA_LOCK
                .lock()
                .map_err(|_| "OTA mutex poisoned".to_string())?;
            let mut ota =
                EspOta::new().map_err(|e| format!("EspOta::new failed: {:?}", e))?;
            let mut update = ota
                .initiate_update()
                .map_err(|e| format!("EspOta::initiate_update failed: {:?}", e))?;

            let mut write_cb = |chunk: &[u8]| -> Result<(), String> {
                update
                    .write(chunk)
                    .map_err(|e| format!("EspOtaUpdate::write failed: {:?}", e))
            };

            match stream_fn(&mut write_cb) {
                Ok(()) => update
                    .complete()
                    .map_err(|e| format!("EspOtaUpdate::complete failed: {:?}", e)),
                Err(err) => {
                    let _ = update.abort();
                    Err(err)
                }
            }
        }

        fn mark_running_valid(&mut self) -> Result<(), String> {
            let _guard = OTA_LOCK
                .lock()
                .map_err(|_| "OTA mutex poisoned".to_string())?;
            let mut ota =
                EspOta::new().map_err(|e| format!("EspOta::new failed: {:?}", e))?;
            ota.mark_running_slot_valid()
                .map_err(|e| format!("mark_running_slot_valid failed: {:?}", e))
        }

        fn rollback_and_reboot(&mut self) -> Result<(), String> {
            let _guard = OTA_LOCK
                .lock()
                .map_err(|_| "OTA mutex poisoned".to_string())?;
            let mut ota =
                EspOta::new().map_err(|e| format!("EspOta::new failed: {:?}", e))?;
            let err = ota.mark_running_slot_invalid_and_reboot();
            Err(format!("mark_running_slot_invalid_and_reboot failed: {:?}", err))
        }

        fn reboot(&mut self) -> Result<(), String> {
            reset::restart();
        }

        fn status(&self) -> OtaSlotStatus {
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
    }

    pub type PlatformOtaBackend = EspIdfOtaBackend;
}

// ============================================================================
// Host-side simulated ESP32 A/B OTA backend (`not(target_os = "espidf")`)
// ============================================================================

#[cfg(not(target_os = "espidf"))]
mod platform {
    use super::{OtaSlotBackend, OtaSlotStatus};
    use crate::config::AppConfig;
    use serde::{Deserialize, Serialize};
    use std::fs::{self, File};
    use std::io::Write;
    use std::path::{Path, PathBuf};

    #[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
    pub enum OtaSlot {
        #[serde(rename = "ota_0")]
        Ota0,
        #[serde(rename = "ota_1")]
        Ota1,
    }

    impl OtaSlot {
        pub fn other(self) -> Self {
            match self {
                Self::Ota0 => Self::Ota1,
                Self::Ota1 => Self::Ota0,
            }
        }

        pub fn label(self) -> &'static str {
            match self {
                Self::Ota0 => "ota_0",
                Self::Ota1 => "ota_1",
            }
        }
    }

    #[derive(Clone, Debug, Serialize, Deserialize)]
    pub struct SimulatedOtaData {
        pub active_slot: OtaSlot,
        pub previous_slot: Option<OtaSlot>,
        pub pending_verify: bool,
        pub unconfirmed_boots: u32,
        pub reboots: u32,
    }

    impl Default for SimulatedOtaData {
        fn default() -> Self {
            Self {
                active_slot: OtaSlot::Ota0,
                previous_slot: None,
                pending_verify: false,
                unconfirmed_boots: 0,
                reboots: 0,
            }
        }
    }

    /// File-backed A/B OTA slot simulator (`ota_0.bin`, `ota_1.bin`, `otadata.json`)
    /// so `--features esp-ota` builds and tests end-to-end on macOS/Linux.
    pub struct SimulatedOtaBackend {
        ota_dir: PathBuf,
    }

    impl SimulatedOtaBackend {
        pub fn new(cfg: &AppConfig) -> Self {
            Self::from_dir(cfg.persist_dir.join("ota"))
        }

        pub fn from_dir(ota_dir: PathBuf) -> Self {
            Self { ota_dir }
        }

        fn state_path(&self) -> PathBuf {
            self.ota_dir.join("otadata.json")
        }

        pub fn slot_file(&self, slot: OtaSlot) -> PathBuf {
            self.ota_dir.join(format!("{}.bin", slot.label()))
        }

        pub fn load_state(&self) -> SimulatedOtaData {
            fs::read_to_string(self.state_path())
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_default()
        }

        fn save_state(&self, state: &SimulatedOtaData) -> Result<(), String> {
            fs::create_dir_all(&self.ota_dir)
                .map_err(|e| format!("failed to create OTA dir: {}", e))?;
            let path = self.state_path();
            let tmp = path.with_extension("json.tmp");
            let json = serde_json::to_string_pretty(state)
                .map_err(|e| format!("failed to serialize otadata: {}", e))?;
            fs::write(&tmp, json).map_err(|e| format!("failed to write otadata: {}", e))?;
            fs::rename(&tmp, &path).map_err(|e| format!("failed to commit otadata: {}", e))
        }

        /// Models the ESP-IDF bootloader check on boot: if a `PENDING_VERIFY` slot
        /// rebooted without calling `mark_running_valid()`, automatically rolls back
        /// to `previous_slot`.
        pub fn simulate_bootloader_check(&mut self) -> Result<bool, String> {
            let mut state = self.load_state();
            if !state.pending_verify {
                return Ok(false);
            }
            if state.unconfirmed_boots >= 1 {
                if let Some(prev) = state.previous_slot {
                    eprintln!(
                        "ESP OTA bootloader: slot {} failed to confirm validity; rolling back to {}",
                        state.active_slot.label(),
                        prev.label()
                    );
                    state.active_slot = prev;
                    state.pending_verify = false;
                    state.unconfirmed_boots = 0;
                    self.save_state(&state)?;
                    return Ok(true);
                }
            }
            state.unconfirmed_boots += 1;
            self.save_state(&state)?;
            Ok(false)
        }
    }

    impl OtaSlotBackend for SimulatedOtaBackend {
        fn flash_update<F>(&mut self, stream_fn: F) -> Result<(), String>
        where
            F: FnOnce(&mut dyn FnMut(&[u8]) -> Result<(), String>) -> Result<(), String>,
        {
            fs::create_dir_all(&self.ota_dir)
                .map_err(|e| format!("failed to create OTA dir: {}", e))?;

            let mut state = self.load_state();
            let target_slot = state.active_slot.other();
            let target_path = self.slot_file(target_slot);
            let tmp_path = Path::new(&self.ota_dir).join(format!("{}.bin.tmp", target_slot.label()));

            let mut file = File::create(&tmp_path)
                .map_err(|e| format!("failed to open inactive OTA slot: {}", e))?;

            let stream_res = {
                let mut write_cb = |chunk: &[u8]| -> Result<(), String> {
                    file.write_all(chunk)
                        .map_err(|e| format!("simulated OTA write failed: {}", e))
                };
                stream_fn(&mut write_cb)
            };

            match stream_res {
                Ok(()) => {
                    file.sync_all()
                        .map_err(|e| format!("simulated OTA fsync failed: {}", e))?;
                    drop(file);
                    fs::rename(&tmp_path, &target_path)
                        .map_err(|e| format!("failed to finalize OTA slot: {}", e))?;
                    state.previous_slot = Some(state.active_slot);
                    state.active_slot = target_slot;
                    state.pending_verify = true;
                    state.unconfirmed_boots = 0;
                    self.save_state(&state)?;
                    eprintln!(
                        "ESP OTA (simulated): wrote {} and marked PENDING_VERIFY",
                        target_slot.label()
                    );
                    Ok(())
                }
                Err(err) => {
                    drop(file);
                    let _ = fs::remove_file(&tmp_path);
                    Err(err)
                }
            }
        }

        fn mark_running_valid(&mut self) -> Result<(), String> {
            let mut state = self.load_state();
            if state.pending_verify {
                eprintln!(
                    "ESP OTA (simulated): marked {} valid (rollback disarmed)",
                    state.active_slot.label()
                );
                state.pending_verify = false;
                state.unconfirmed_boots = 0;
                self.save_state(&state)?;
            }
            Ok(())
        }

        fn rollback_and_reboot(&mut self) -> Result<(), String> {
            let mut state = self.load_state();
            let prev = state
                .previous_slot
                .ok_or_else(|| "no previous OTA slot available for rollback".to_string())?;
            eprintln!(
                "ESP OTA (simulated): rolling back {} -> {}",
                state.active_slot.label(),
                prev.label()
            );
            state.active_slot = prev;
            state.pending_verify = false;
            state.unconfirmed_boots = 0;
            state.reboots += 1;
            self.save_state(&state)
        }

        fn reboot(&mut self) -> Result<(), String> {
            let mut state = self.load_state();
            state.reboots += 1;
            self.save_state(&state)?;
            eprintln!(
                "ESP OTA (simulated): reboot requested into {} (total reboots={})",
                state.active_slot.label(),
                state.reboots
            );
            Ok(())
        }

        fn status(&self) -> OtaSlotStatus {
            let state = self.load_state();
            OtaSlotStatus {
                active_slot: state.active_slot.label().to_string(),
                pending_verify: state.pending_verify,
                rollback_available: state.previous_slot.is_some(),
            }
        }
    }

    pub type PlatformOtaBackend = SimulatedOtaBackend;
}

pub use platform::PlatformOtaBackend;

/// Opens the platform ESP32 OTA backend (real ESP-IDF on `target_os = "espidf"`,
/// file-backed slot simulator on host).
pub fn open_backend(cfg: &AppConfig) -> PlatformOtaBackend {
    PlatformOtaBackend::new(cfg)
}

/// Confirms the running OTA slot is healthy (`esp_ota_mark_app_valid_cancel_rollback`).
pub fn confirm_running_slot_valid(cfg: &AppConfig) -> Result<(), String> {
    let mut backend = open_backend(cfg);
    backend.mark_running_valid()
}

/// Runs the simulated bootloader rollback check on host (no-op on ESP-IDF where the
/// ROM/second-stage bootloader performs this before `app_main`).
pub fn verify_boot_slot(cfg: &AppConfig) -> Result<(), String> {
    #[cfg(not(target_os = "espidf"))]
    {
        let mut backend = open_backend(cfg);
        let _ = backend.simulate_bootloader_check()?;
    }
    #[cfg(target_os = "espidf")]
    {
        let _ = cfg;
    }
    Ok(())
}

/// Returns current OTA slot status.
pub fn slot_status(cfg: &AppConfig) -> OtaSlotStatus {
    open_backend(cfg).status()
}

#[cfg(all(test, not(target_os = "espidf")))]
mod tests {
    use super::platform::{OtaSlot, SimulatedOtaBackend};
    use super::*;
    use base64::engine::general_purpose::STANDARD as B64;
    use base64::Engine;
    use ed25519_dalek::{Signer, SigningKey};
    use rand::rngs::OsRng;
    use std::fs;
    use std::io::Cursor;

    fn sign_firmware(bytes: &[u8]) -> (String, String, String) {
        let signing = SigningKey::generate(&mut OsRng);
        let pub_b64 = B64.encode(signing.verifying_key().to_bytes());
        let digest = Sha256::digest(bytes);
        let sig_b64 = B64.encode(signing.sign(&digest).to_bytes());
        (hex::encode(digest), pub_b64, sig_b64)
    }

    #[test]
    fn esp_ota_streams_verifies_swaps_and_confirms_slots() {
        let tmp = std::env::temp_dir().join(format!("ph-esp-ota-happy-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mut backend = SimulatedOtaBackend::from_dir(tmp.clone());

        assert_eq!(backend.status().active_slot, "ota_0");
        assert!(!backend.status().pending_verify);

        // First OTA: streams into inactive ota_1
        let fw_v2 = vec![0xA5u8; 10_000];
        let (sha_v2, pub_b64, sig_v2) = sign_firmware(&fw_v2);
        let mut reader = Cursor::new(&fw_v2);
        let written = install_firmware_stream(
            &mut backend,
            &mut reader,
            &sha_v2,
            Some(&pub_b64),
            Some(&sig_v2),
            true,
        )
        .unwrap();
        assert_eq!(written, fw_v2.len() as u64);
        assert_eq!(fs::read(backend.slot_file(OtaSlot::Ota1)).unwrap(), fw_v2);

        let st = backend.status();
        assert_eq!(st.active_slot, "ota_1");
        assert!(st.pending_verify);
        assert!(st.rollback_available);
        assert_eq!(backend.load_state().reboots, 1);

        // First boot enters pending_verify without rolling back yet
        assert!(!backend.simulate_bootloader_check().unwrap());
        // Healthy startup confirms ota_1
        backend.mark_running_valid().unwrap();
        assert!(!backend.status().pending_verify);

        // Second OTA: streams into inactive ota_0
        let fw_v3 = vec![0x5Au8; 6_500];
        let (sha_v3, pub_b64_3, sig_v3) = sign_firmware(&fw_v3);
        let mut reader3 = Cursor::new(&fw_v3);
        install_firmware_stream(
            &mut backend,
            &mut reader3,
            &sha_v3,
            Some(&pub_b64_3),
            Some(&sig_v3),
            false,
        )
        .unwrap();
        assert_eq!(backend.status().active_slot, "ota_0");
        assert_eq!(fs::read(backend.slot_file(OtaSlot::Ota0)).unwrap(), fw_v3);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn esp_ota_rejects_bad_signature_before_touching_flash_and_aborts_on_corrupt_stream() {
        let tmp = std::env::temp_dir().join(format!("ph-esp-ota-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mut backend = SimulatedOtaBackend::from_dir(tmp.clone());

        let fw = vec![0x11u8; 8_192];
        let (sha, _pub_b64, sig) = sign_firmware(&fw);
        // Different keypair -> signature must fail BEFORE touching flash
        let wrong_pub = B64.encode(SigningKey::generate(&mut OsRng).verifying_key().to_bytes());
        let mut reader = Cursor::new(&fw);
        let err = install_firmware_stream(
            &mut backend,
            &mut reader,
            &sha,
            Some(&wrong_pub),
            Some(&sig),
            true,
        )
        .unwrap_err();
        assert!(err.contains("Ed25519"), "unexpected error: {err}");
        assert!(!backend.slot_file(OtaSlot::Ota1).exists());
        assert_eq!(backend.status().active_slot, "ota_0");
        assert_eq!(backend.load_state().reboots, 0);

        // Valid signature for `fw`, but corrupted bytes arrive over the wire -> must abort!
        let (sha_good, pub_good, sig_good) = sign_firmware(&fw);
        let mut corrupted = fw.clone();
        corrupted[4099] ^= 0xFF;
        let mut bad_reader = Cursor::new(&corrupted);
        let err = install_firmware_stream(
            &mut backend,
            &mut bad_reader,
            &sha_good,
            Some(&pub_good),
            Some(&sig_good),
            true,
        )
        .unwrap_err();
        assert!(err.contains("SHA-256 mismatch"), "unexpected error: {err}");
        assert!(!backend.slot_file(OtaSlot::Ota1).exists());
        assert_eq!(backend.status().active_slot, "ota_0");
        assert!(!backend.status().pending_verify);

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn esp_ota_auto_rolls_back_when_new_slot_never_confirms() {
        let tmp = std::env::temp_dir().join(format!("ph-esp-ota-rb-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let mut backend = SimulatedOtaBackend::from_dir(tmp.clone());

        let fw = vec![0x42u8; 5_000];
        let (sha, pub_b64, sig) = sign_firmware(&fw);
        let mut reader = Cursor::new(&fw);
        install_firmware_stream(
            &mut backend,
            &mut reader,
            &sha,
            Some(&pub_b64),
            Some(&sig),
            true,
        )
        .unwrap();
        assert_eq!(backend.status().active_slot, "ota_1");
        assert!(backend.status().pending_verify);

        // Boot 1 into ota_1 crashes before calling mark_running_valid()
        assert!(!backend.simulate_bootloader_check().unwrap());
        // Boot 2: bootloader detects unconfirmed boot and rolls back to ota_0!
        assert!(backend.simulate_bootloader_check().unwrap());
        assert_eq!(backend.status().active_slot, "ota_0");
        assert!(!backend.status().pending_verify);

        let _ = fs::remove_dir_all(&tmp);
    }
}
