use std::env;
use std::path::PathBuf;

/// Release version baked into the binary at build time.
/// CI sets `PIXELHEART_VERSION` from the git tag (e.g. `1.0.1`) so tagged releases
/// report their true semver without requiring a manual Cargo.toml bump.
pub const APP_VERSION: &str = match option_env!("PIXELHEART_VERSION") {
    Some(v) if !v.is_empty() => v,
    _ => env!("CARGO_PKG_VERSION"),
};

pub const DEFAULT_UPDATE_MANIFEST_URL: &str = "https://releases.pixelheart.io/latest.json";

fn env_var(primary: &str, legacy: &str) -> Option<String> {
    env::var(primary).ok().or_else(|| env::var(legacy).ok())
}

fn env_bool(primary: &str, legacy: &str) -> Option<bool> {
    env_var(primary, legacy).map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
}

#[derive(Clone, Debug)]
pub struct AppConfig {
    pub production: bool,
    pub https: bool,
    pub port: u16,
    pub ssl_cert: PathBuf,
    pub ssl_key: PathBuf,
    pub latitude: f64,
    pub longitude: f64,
    pub fps: u32,
    pub persist_dir: PathBuf,
    #[cfg_attr(feature = "esp-ota", allow(dead_code))]
    pub install_dir: PathBuf,
    pub audio_dir: PathBuf,
    pub client_dir: PathBuf,
    pub volume_command: String,
    pub audio_command: String,
    pub homekit_port: u16,
    pub homekit_pin: [u8; 8],
    pub homekit_mac: [u8; 6],
    pub homekit_enabled: bool,
    pub drop_user: Option<String>,
    pub headless: bool,
    pub wifi_iface: String,
    pub provisioning_enabled: bool,
    pub mock_wifi: bool,
    pub mock_wifi_password: String,
    pub mock_wifi_ip: String,
    pub update_manifest_url: String,
    pub update_pubkey_b64: Option<String>,
    #[cfg_attr(feature = "esp-ota", allow(dead_code))]
    pub update_restart_cmd: String,
    pub update_interval_secs: u64,
    pub update_target: Option<String>,
}

impl AppConfig {
    pub fn from_env() -> Self {
        let production = env_var("PIXELHEART_ENV", "LUMIERE_ENV")
            .or_else(|| env::var("NODE_ENV").ok())
            .map(|v| v.eq_ignore_ascii_case("production"))
            .unwrap_or(false);

        let https = env_bool("PIXELHEART_HTTPS", "LUMIERE_HTTPS").unwrap_or(false);

        let default_port = if production {
            if https { 443 } else { 80 }
        } else {
            3000
        };
        let port = env::var("PORT")
            .ok()
            .or_else(|| env_var("PIXELHEART_PORT", "LUMIERE_PORT"))
            .and_then(|v| v.parse().ok())
            .unwrap_or(default_port);

        let ssl_cert = PathBuf::from(
            env_var("PIXELHEART_SSL_CERT", "LUMIERE_SSL_CERT")
                .unwrap_or_else(|| "ssl/server.crt".into()),
        );
        let ssl_key = PathBuf::from(
            env_var("PIXELHEART_SSL_KEY", "LUMIERE_SSL_KEY")
                .unwrap_or_else(|| "ssl/server.key".into()),
        );

        let latitude = env_var("PIXELHEART_LATITUDE", "LUMIERE_LATITUDE")
            .and_then(|v| v.parse().ok())
            .unwrap_or(37.563);
        let longitude = env_var("PIXELHEART_LONGITUDE", "LUMIERE_LONGITUDE")
            .and_then(|v| v.parse().ok())
            .unwrap_or(-122.3255);

        let fps = env_var("PIXELHEART_FPS", "LUMIERE_FPS")
            .and_then(|v| v.parse().ok())
            .unwrap_or(30);

        let persist_dir = PathBuf::from(
            env_var("PIXELHEART_PERSIST_DIR", "LUMIERE_PERSIST_DIR")
                .unwrap_or_else(|| "persist".into()),
        );
        let install_dir = PathBuf::from(
            env::var("PIXELHEART_INSTALL_DIR").unwrap_or_else(|_| "/opt/pixelheart".into()),
        );
        let audio_dir = PathBuf::from(
            env_var("PIXELHEART_AUDIO_DIR", "LUMIERE_AUDIO_DIR").unwrap_or_else(|| "audio".into()),
        );
        let client_dir = PathBuf::from(
            env_var("PIXELHEART_CLIENT_DIR", "LUMIERE_CLIENT_DIR")
                .unwrap_or_else(|| "dist/client".into()),
        );

        let volume_command = env_var("PIXELHEART_VOLUME_COMMAND", "LUMIERE_VOLUME_COMMAND")
            .unwrap_or_else(|| "amixer set Master".into());
        let audio_command = env_var("PIXELHEART_AUDIO_COMMAND", "LUMIERE_AUDIO_COMMAND")
            .unwrap_or_else(|| "mpg123".into());

        let homekit_port = env_var("PIXELHEART_HOMEKIT_PORT", "LUMIERE_HOMEKIT_PORT")
            .and_then(|v| v.parse().ok())
            .unwrap_or(51826);

        let homekit_pin = env_var("PIXELHEART_HOMEKIT_PIN", "LUMIERE_HOMEKIT_PIN")
            .and_then(|s| parse_pin(&s))
            .unwrap_or([0, 3, 1, 4, 5, 1, 5, 5]);

        let homekit_mac = env_var("PIXELHEART_HOMEKIT_MAC", "LUMIERE_HOMEKIT_MAC")
            .and_then(|s| parse_mac(&s))
            .unwrap_or([0x1A, 0x2B, 0x3C, 0x4D, 0x5F, 0xFF]);

        let homekit_enabled =
            !env_bool("PIXELHEART_HOMEKIT_DISABLED", "LUMIERE_HOMEKIT_DISABLED").unwrap_or(false);

        let drop_user =
            env_var("PIXELHEART_DROP_USER", "LUMIERE_DROP_USER").filter(|s| !s.trim().is_empty());

        let headless = env::args().any(|a| a == "--headless")
            || env_bool("PIXELHEART_HEADLESS", "LUMIERE_HEADLESS").unwrap_or(false);

        let mock_wifi = env::args().any(|a| a == "--mock-wifi")
            || env::var("PIXELHEART_MOCK_WIFI")
                .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
                .unwrap_or(false);

        let default_provisioning = cfg!(all(
            target_os = "linux",
            any(target_arch = "arm", target_arch = "aarch64")
        )) || mock_wifi;
        let provisioning_enabled = env::var("PIXELHEART_PROVISIONING")
            .map(|v| matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes"))
            .unwrap_or(default_provisioning);

        let wifi_iface =
            env::var("PIXELHEART_WIFI_IFACE").unwrap_or_else(|_| "wlan0".into());
        let mock_wifi_password =
            env::var("PIXELHEART_MOCK_WIFI_PASSWORD").unwrap_or_else(|_| "secret123".into());
        let mock_wifi_ip =
            env::var("PIXELHEART_MOCK_WIFI_IP").unwrap_or_else(|_| "192.168.1.42".into());

        let update_manifest_url = env::var("PIXELHEART_UPDATE_MANIFEST_URL")
            .unwrap_or_else(|_| DEFAULT_UPDATE_MANIFEST_URL.into());
        let update_pubkey_b64 = env::var("PIXELHEART_UPDATE_PUBKEY")
            .ok()
            .filter(|s| !s.trim().is_empty());
        let update_restart_cmd = env::var("PIXELHEART_UPDATE_RESTART_CMD")
            .unwrap_or_else(|_| "systemctl restart pixelheart.service".into());
        let default_update_interval = if cfg!(feature = "esp-ota") {
            6 * 3600
        } else {
            0
        };
        let update_interval_secs = env::var("PIXELHEART_UPDATE_INTERVAL_SECS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(default_update_interval);
        let update_target = env::var("PIXELHEART_UPDATE_TARGET")
            .ok()
            .filter(|s| !s.trim().is_empty());

        Self {
            production,
            https,
            port,
            ssl_cert,
            ssl_key,
            latitude,
            longitude,
            fps,
            persist_dir,
            install_dir,
            audio_dir,
            client_dir,
            volume_command,
            audio_command,
            homekit_port,
            homekit_pin,
            homekit_mac,
            homekit_enabled,
            drop_user,
            headless,
            wifi_iface,
            provisioning_enabled,
            mock_wifi,
            mock_wifi_password,
            mock_wifi_ip,
            update_manifest_url,
            update_pubkey_b64,
            update_restart_cmd,
            update_interval_secs,
            update_target,
        }
    }
}

fn parse_pin(s: &str) -> Option<[u8; 8]> {
    let digits: Vec<u8> = s
        .chars()
        .filter(|c| c.is_ascii_digit())
        .map(|c| c as u8 - b'0')
        .collect();
    digits.try_into().ok()
}

fn parse_mac(s: &str) -> Option<[u8; 6]> {
    let bytes: Option<Vec<u8>> = s
        .split(':')
        .map(|part| u8::from_str_radix(part.trim(), 16).ok())
        .collect();
    bytes?.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_pin_and_mac() {
        assert_eq!(parse_pin("031-45-155"), Some([0, 3, 1, 4, 5, 1, 5, 5]));
        assert_eq!(
            parse_mac("1A:2B:3C:4D:5F:FF"),
            Some([0x1A, 0x2B, 0x3C, 0x4D, 0x5F, 0xFF])
        );
    }
}
