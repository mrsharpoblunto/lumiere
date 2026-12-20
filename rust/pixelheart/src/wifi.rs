use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::{IpAddr, UdpSocket};
use std::process::Command;
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

pub const AP_CONNECTION_NAME: &str = "pixelheart-ap";
pub const AP_GATEWAY_IP: &str = "10.42.0.1";

/// Detects the primary non-loopback LAN IPv4 address using the OS routing table
/// (UDP `connect` performs a local route lookup without sending any packets).
pub fn detect_local_ipv4() -> Option<String> {
    let sock = UdpSocket::bind("0.0.0.0:0").ok()?;
    sock.connect("1.1.1.1:80").ok()?;
    match sock.local_addr().ok()?.ip() {
        IpAddr::V4(ip) if !ip.is_loopback() && !ip.is_unspecified() => Some(ip.to_string()),
        _ => None,
    }
}

/// Formats a local HTTP control URL for `host` and `port` (omitting `:80`).
pub fn format_http_url(host: &str, port: u16) -> String {
    if port == 80 {
        format!("http://{}", host)
    } else {
        format!("http://{}:{}", host, port)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
}

pub trait WifiBackend: Send + Sync {
    fn device_uid(&self) -> String;
    /// Returns `Some((ssid, ipv4))` if currently connected to a client Wi-Fi network.
    fn current_client_connection(&self) -> Option<(String, String)>;
    fn scan_networks(&self, exclude_ssid: Option<&str>) -> Result<Vec<WifiNetwork>, String>;
    fn start_ap(&self, ssid: &str, ip: &str) -> Result<(), String>;
    fn stop_ap(&self) -> Result<(), String>;
    /// Attempts to connect to `ssid` with `password`. On success returns assigned IPv4.
    /// On failure removes the broken profile so the device can cleanly return to AP mode.
    fn connect(&self, ssid: &str, password: &str, timeout: Duration) -> Result<String, String>;
    /// Forgets all saved Wi-Fi profiles and disconnects the wireless interface (factory reset).
    fn forget_wifi(&self) -> Result<(), String>;
}

/// Real Raspberry Pi OS (Bookworm+) Wi-Fi controller backed by NetworkManager (`nmcli`).
pub struct NetworkManagerBackend {
    iface: String,
}

impl NetworkManagerBackend {
    pub fn new(iface: String) -> Self {
        Self { iface }
    }

    fn run_nmcli(&self, args: &[&str]) -> Result<String, String> {
        let out = Command::new("nmcli")
            .args(args)
            .output()
            .map_err(|e| format!("failed to run nmcli: {}", e))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).to_string())
        } else {
            let stderr = String::from_utf8_lossy(&out.stderr).trim().to_string();
            let stdout = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Err(if !stderr.is_empty() { stderr } else { stdout })
        }
    }

    fn iface_ipv4(&self) -> Option<String> {
        let out = self
            .run_nmcli(&["-g", "IP4.ADDRESS", "device", "show", &self.iface])
            .ok()?;
        for line in out.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Some(ip) = trimmed.split('/').next() {
                if !ip.is_empty() && ip != AP_GATEWAY_IP {
                    return Some(ip.to_string());
                }
            }
        }
        None
    }
}

impl WifiBackend for NetworkManagerBackend {
    fn device_uid(&self) -> String {
        read_pi_uid().unwrap_or_else(|| "0000".into())
    }

    fn current_client_connection(&self) -> Option<(String, String)> {
        let active = self
            .run_nmcli(&[
                "-t",
                "-f",
                "NAME,TYPE,DEVICE",
                "connection",
                "show",
                "--active",
            ])
            .ok()?;

        for line in active.lines() {
            let parts = split_nmcli_escaped(line);
            if parts.len() >= 3
                && parts[1] == "802-11-wireless"
                && parts[2] == self.iface
                && parts[0] != AP_CONNECTION_NAME
            {
                if let Some(ip) = self.iface_ipv4() {
                    return Some((parts[0].clone(), ip));
                }
            }
        }
        None
    }

    fn scan_networks(&self, exclude_ssid: Option<&str>) -> Result<Vec<WifiNetwork>, String> {
        let out = self.run_nmcli(&[
            "-t",
            "-f",
            "SSID,SIGNAL,SECURITY",
            "device",
            "wifi",
            "list",
            "ifname",
            &self.iface,
            "--rescan",
            "yes",
        ])?;

        Ok(parse_nmcli_wifi_list(&out, exclude_ssid))
    }

    fn start_ap(&self, ssid: &str, ip: &str) -> Result<(), String> {
        let _ = self.run_nmcli(&["connection", "delete", AP_CONNECTION_NAME]);
        let cidr = format!("{}/24", ip);
        self.run_nmcli(&[
            "connection",
            "add",
            "type",
            "wifi",
            "ifname",
            &self.iface,
            "con-name",
            AP_CONNECTION_NAME,
            "autoconnect",
            "no",
            "ssid",
            ssid,
            "802-11-wireless.mode",
            "ap",
            "802-11-wireless.band",
            "bg",
            "ipv4.method",
            "shared",
            "ipv4.addresses",
            &cidr,
        ])?;
        self.run_nmcli(&["connection", "up", AP_CONNECTION_NAME])?;
        Ok(())
    }

    fn stop_ap(&self) -> Result<(), String> {
        let _ = self.run_nmcli(&["connection", "down", AP_CONNECTION_NAME]);
        let _ = self.run_nmcli(&["connection", "delete", AP_CONNECTION_NAME]);
        Ok(())
    }

    fn connect(&self, ssid: &str, password: &str, timeout: Duration) -> Result<String, String> {
        let _ = self.stop_ap();
        // Brief pause for brcmfmac radio to switch from AP to STA mode cleanly.
        thread::sleep(Duration::from_millis(500));

        // Remove any stale profile with the same name so credentials are applied fresh.
        let _ = self.run_nmcli(&["connection", "delete", ssid]);

        let wait_secs = timeout.as_secs().max(10).to_string();
        let res = if password.is_empty() {
            self.run_nmcli(&[
                "--wait",
                &wait_secs,
                "device",
                "wifi",
                "connect",
                ssid,
                "ifname",
                &self.iface,
                "name",
                ssid,
            ])
        } else {
            self.run_nmcli(&[
                "--wait",
                &wait_secs,
                "device",
                "wifi",
                "connect",
                ssid,
                "password",
                password,
                "ifname",
                &self.iface,
                "name",
                ssid,
            ])
        };

        if let Err(err) = res {
            let _ = self.run_nmcli(&["connection", "delete", ssid]);
            return Err(format!("Failed to connect to '{}': {}", ssid, err));
        }

        // Wait for DHCP IPv4 address assignment.
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if let Some(ip) = self.iface_ipv4() {
                return Ok(ip);
            }
            thread::sleep(Duration::from_millis(250));
        }

        let _ = self.run_nmcli(&["connection", "delete", ssid]);
        Err(format!("Connected to '{}' but did not receive an IPv4 address", ssid))
    }

    fn forget_wifi(&self) -> Result<(), String> {
        let _ = self.stop_ap();
        let _ = self.run_nmcli(&["device", "disconnect", &self.iface]);
        if let Ok(list) = self.run_nmcli(&["-t", "-f", "UUID,TYPE", "connection", "show"]) {
            for line in list.lines() {
                let parts = split_nmcli_escaped(line);
                if parts.len() >= 2 && parts[1] == "802-11-wireless" && !parts[0].is_empty() {
                    let _ = self.run_nmcli(&["connection", "delete", "uuid", &parts[0]]);
                }
            }
        }
        Ok(())
    }
}

/// Reads the last 4 hex characters of the Raspberry Pi CPU serial number.
pub fn read_pi_uid() -> Option<String> {
    if let Ok(cpuinfo) = fs::read_to_string("/proc/cpuinfo") {
        for line in cpuinfo.lines() {
            if let Some(rest) = line.strip_prefix("Serial") {
                if let Some(serial) = rest.split(':').nth(1) {
                    let clean = serial.trim();
                    if clean.len() >= 4 {
                        return Some(clean[clean.len() - 4..].to_ascii_lowercase());
                    }
                }
            }
        }
    }
    if let Ok(mac) = fs::read_to_string("/sys/class/net/wlan0/address") {
        let hex_only: String = mac
            .trim()
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect();
        if hex_only.len() >= 4 {
            return Some(hex_only[hex_only.len() - 4..].to_ascii_lowercase());
        }
    }
    None
}

/// Splits a terse `nmcli -t` line while unescaping `\:` sequences.
pub fn split_nmcli_escaped(line: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(next) = chars.next() {
                cur.push(next);
            }
        } else if ch == ':' {
            parts.push(std::mem::take(&mut cur));
        } else {
            cur.push(ch);
        }
    }
    parts.push(cur);
    parts
}

pub fn parse_nmcli_wifi_list(output: &str, exclude_ssid: Option<&str>) -> Vec<WifiNetwork> {
    let mut best_by_ssid: HashMap<String, WifiNetwork> = HashMap::new();
    for line in output.lines() {
        let parts = split_nmcli_escaped(line);
        if parts.len() < 3 {
            continue;
        }
        let ssid = parts[0].trim();
        if ssid.is_empty() || ssid == "--" {
            continue;
        }
        if exclude_ssid == Some(ssid) {
            continue;
        }
        let signal: u8 = parts[1].trim().parse().unwrap_or(0);
        let security = parts[2].trim().to_string();
        let entry = WifiNetwork {
            ssid: ssid.to_string(),
            signal,
            security,
        };
        best_by_ssid
            .entry(entry.ssid.clone())
            .and_modify(|existing| {
                if entry.signal > existing.signal {
                    *existing = entry.clone();
                }
            })
            .or_insert(entry);
    }

    let mut list: Vec<WifiNetwork> = best_by_ssid.into_values().collect();
    list.sort_by(|a, b| b.signal.cmp(&a.signal).then_with(|| a.ssid.cmp(&b.ssid)));
    list
}

/// Mock Wi-Fi backend for macOS dev and automated integration testing.
pub struct MockWifiBackend {
    uid: String,
    expected_password: String,
    assigned_ip: String,
    state: Mutex<MockWifiState>,
}

struct MockWifiState {
    ap_ssid: Option<String>,
    connected: Option<(String, String)>,
}

impl MockWifiBackend {
    pub fn new(uid: String, expected_password: String, assigned_ip: String) -> Self {
        Self {
            uid,
            expected_password,
            assigned_ip,
            state: Mutex::new(MockWifiState {
                ap_ssid: None,
                connected: None,
            }),
        }
    }
}

impl WifiBackend for MockWifiBackend {
    fn device_uid(&self) -> String {
        self.uid.clone()
    }

    fn current_client_connection(&self) -> Option<(String, String)> {
        self.state.lock().unwrap().connected.clone()
    }

    fn scan_networks(&self, exclude_ssid: Option<&str>) -> Result<Vec<WifiNetwork>, String> {
        let mut list = vec![
            WifiNetwork {
                ssid: "HomeWiFi".into(),
                signal: 92,
                security: "WPA2".into(),
            },
            WifiNetwork {
                ssid: "Studio_5G".into(),
                signal: 76,
                security: "WPA3".into(),
            },
            WifiNetwork {
                ssid: "GuestNet".into(),
                signal: 48,
                security: "".into(),
            },
        ];
        if let Some(ex) = exclude_ssid {
            list.retain(|n| n.ssid != ex);
        }
        Ok(list)
    }

    fn start_ap(&self, ssid: &str, _ip: &str) -> Result<(), String> {
        let mut st = self.state.lock().unwrap();
        st.connected = None;
        st.ap_ssid = Some(ssid.to_string());
        Ok(())
    }

    fn stop_ap(&self) -> Result<(), String> {
        self.state.lock().unwrap().ap_ssid = None;
        Ok(())
    }

    fn connect(&self, ssid: &str, password: &str, _timeout: Duration) -> Result<String, String> {
        thread::sleep(Duration::from_millis(120));
        if password == self.expected_password || ssid == "GuestNet" {
            let mut st = self.state.lock().unwrap();
            st.ap_ssid = None;
            st.connected = Some((ssid.to_string(), self.assigned_ip.clone()));
            Ok(self.assigned_ip.clone())
        } else {
            Err(format!("Incorrect password for '{}'", ssid))
        }
    }

    fn forget_wifi(&self) -> Result<(), String> {
        let mut st = self.state.lock().unwrap();
        st.connected = None;
        st.ap_ssid = None;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_escaped_nmcli_output_and_deduplicates() {
        let raw = "\
My\\:Home:80:WPA2
My\\:Home:95:WPA2
pixelheart_a1b2:100:
:70:WPA2
OfficeNet:60:WPA2 WPA3
";
        let nets = parse_nmcli_wifi_list(raw, Some("pixelheart_a1b2"));
        assert_eq!(nets.len(), 2);
        assert_eq!(nets[0].ssid, "My:Home");
        assert_eq!(nets[0].signal, 95);
        assert_eq!(nets[1].ssid, "OfficeNet");
        assert_eq!(nets[1].signal, 60);
    }
}
