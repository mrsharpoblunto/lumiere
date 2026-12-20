import React from "react";
import { createRoot } from "react-dom/client";
import { MATRIX_HEIGHT, MATRIX_WIDTH } from "../shared/config.ts";
import { loadConnectVisualization } from "../shared/viz/index.ts";
import { IVisualization } from "../shared/viz/visualization-type.ts";
import { Visualization, useVisualizations } from "../www/visualizations.tsx";

const LONGPOLL_TIMEOUT = 30000;

type RemoteState = {
  on: boolean;
  visualization: number;
  volume: number;
};

type DeviceStatus =
  | {
      mode: "booting";
      uid: string;
      version: string;
    }
  | {
      mode: "setup_ap";
      ap_ssid: string;
      ip: string;
      last_error: string | null;
      uid: string;
      version: string;
    }
  | {
      mode: "connecting";
      ssid: string;
      uid: string;
      version: string;
    }
  | {
      mode: "connected_qr";
      ssid: string;
      ip: string;
      uid: string;
      version: string;
    }
  | {
      mode: "running";
      ssid: string | null;
      ip: string | null;
      uid: string;
      version: string;
    };

type WifiNetwork = {
  ssid: string;
  signal: number;
  security: string;
};

type WifiScanResponse = {
  scanning: boolean;
  networks: WifiNetwork[];
  last_error: string | null;
};

type UpdateStatusResponse = {
  version: string;
  backend: string;
  target: string;
  in_progress: boolean;
  auto_update?: boolean;
  ota_slot?: {
    active_slot: string;
    pending_verify: boolean;
    rollback_available: boolean;
  };
};

type UpdateCheckResponse = {
  current_version: string;
  latest_version: string;
  update_available: boolean;
};

type UpdatePhase =
  | "idle"
  | "checking"
  | "up_to_date"
  | "available"
  | "updating"
  | "error";

// ============================================================================
// Crisp pixel-art SVG icons matching the PixelHeart visual language
// ============================================================================

function PixelHeartIcon({ size = 24 }: { size?: number }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 9 8"
      shapeRendering="crispEdges"
      aria-hidden="true"
    >
      <path
        fill="#ef5350"
        d="M1 0h2v1h1v1h1V1h1V0h2v1h1v3H8v1H7v1H6v1H5v1H4V7H3V6H2V5H1V4H0V1h1V0z"
      />
      <rect x="2" y="1" width="1" height="1" fill="#ffcdd2" />
      <rect x="1" y="2" width="1" height="1" fill="#ffcdd2" />
    </svg>
  );
}

function PixelLockIcon() {
  return (
    <svg
      width="14"
      height="16"
      viewBox="0 0 7 8"
      shapeRendering="crispEdges"
      aria-label="Password protected"
    >
      <path
        fill="#bdbdbd"
        d="M2 0h3v1H2V0zm-1 1h1v2H1V1zm4 0h1v2H5V1zM0 3h7v5H0V3zm3 2v1h1V5H3z"
      />
    </svg>
  );
}

function PixelGearIcon() {
  return (
    <svg
      width="24"
      height="24"
      viewBox="0 0 11 11"
      shapeRendering="crispEdges"
      aria-hidden="true"
    >
      <path
        fill="#f5f5f5"
        d="M4 0h3v2h1V1h2v2H9v1h2v3H9v1h1v2H8V9H7v2H4V9H3v1H1V8h1V7H0V4h2V3H1V1h2v1h1V0zm0 4v3h3V4H4z"
      />
    </svg>
  );
}

function PixelRefreshIcon({ spinning = false }: { spinning?: boolean }) {
  return (
    <svg
      width="14"
      height="14"
      viewBox="0 0 9 9"
      shapeRendering="crispEdges"
      className={spinning ? "pixel-spin" : ""}
      aria-hidden="true"
    >
      <path
        fill="currentColor"
        d="M2 1h5v1h1v1H6V2H2v2H1V2h1V1zm5 4h1v2H7v1H2V7H1V6h2v1h4V5z"
      />
    </svg>
  );
}

function PixelCloseIcon() {
  return (
    <svg
      width="16"
      height="16"
      viewBox="0 0 8 8"
      shapeRendering="crispEdges"
      aria-hidden="true"
    >
      <rect x="0" y="0" width="2" height="1" fill="currentColor" />
      <rect x="6" y="0" width="2" height="1" fill="currentColor" />
      <rect x="1" y="1" width="2" height="1" fill="currentColor" />
      <rect x="5" y="1" width="2" height="1" fill="currentColor" />
      <rect x="2" y="2" width="4" height="1" fill="currentColor" />
      <rect x="3" y="3" width="2" height="2" fill="currentColor" />
      <rect x="2" y="5" width="4" height="1" fill="currentColor" />
      <rect x="1" y="6" width="2" height="1" fill="currentColor" />
      <rect x="5" y="6" width="2" height="1" fill="currentColor" />
      <rect x="0" y="7" width="2" height="1" fill="currentColor" />
      <rect x="6" y="7" width="2" height="1" fill="currentColor" />
    </svg>
  );
}

function SignalBars({ signal }: { signal: number }) {
  const bars = signal >= 75 ? 4 : signal >= 50 ? 3 : signal >= 25 ? 2 : 1;
  return (
    <span className="signal-bars" aria-label={`Signal ${signal}%`}>
      {[1, 2, 3, 4].map((level) => (
        <span
          key={level}
          className={`signal-bar ${level <= bars ? "active" : ""}`}
          style={{ height: `${level * 4}px` }}
        />
      ))}
    </span>
  );
}

function useDeviceStatus(): DeviceStatus | null {
  const [status, setStatus] = React.useState<DeviceStatus | null>(null);

  React.useEffect(() => {
    let cancelled = false;
    const load = () => {
      fetch("/api/1/status")
        .then((r) => r.json())
        .then((data: DeviceStatus) => {
          if (!cancelled) {
            setStatus(data);
            if (data.mode === "booting") {
              setTimeout(load, 500);
            }
          }
        })
        .catch(() => {
          // Fallback to normal running mode if status endpoint unavailable
          if (!cancelled) {
            setStatus((prev) =>
              prev ?? {
                mode: "running",
                ssid: null,
                ip: null,
                uid: "",
                version: "",
              }
            );
          }
        });
    };
    load();
    return () => {
      cancelled = true;
    };
  }, []);

  return status;
}

// ============================================================================
// Provisioning Wi-Fi Setup View (consistent with PixelHeart UI)
// ============================================================================

function WifiSetupView({ initialStatus }: { initialStatus: DeviceStatus }) {
  const [networks, setNetworks] = React.useState<WifiNetwork[]>([]);
  const [scanning, setScanning] = React.useState(false);
  const [lastError, setLastError] = React.useState<string | null>(
    initialStatus.mode === "setup_ap" ? initialStatus.last_error : null
  );
  const [selectedSsid, setSelectedSsid] = React.useState<string>("");
  const [customSsid, setCustomSsid] = React.useState<string>("");
  const [password, setPassword] = React.useState<string>("");
  const [showPassword, setShowPassword] = React.useState(false);
  const [connectingSsid, setConnectingSsid] = React.useState<string | null>(
    initialStatus.mode === "connecting" ? initialStatus.ssid : null
  );

  const apSsid =
    initialStatus.mode === "setup_ap"
      ? initialStatus.ap_ssid
      : initialStatus.uid
        ? `pixelheart_${initialStatus.uid}`
        : "pixelheart";

  const fetchNetworks = React.useCallback(() => {
    fetch("/api/1/wifi/networks")
      .then((r) => r.json())
      .then((data: WifiScanResponse) => {
        setNetworks(data.networks);
        setScanning(data.scanning);
        if (data.last_error) {
          setLastError(data.last_error);
        }
      })
      .catch(() => {});
  }, []);

  React.useEffect(() => {
    if (connectingSsid) return;
    fetchNetworks();
    const timer = setInterval(fetchNetworks, 4000);
    return () => clearInterval(timer);
  }, [connectingSsid, fetchNetworks]);

  const handleRescan = () => {
    setScanning(true);
    fetch("/api/1/wifi/rescan", { method: "POST" })
      .then(() => setTimeout(fetchNetworks, 1500))
      .catch(() => {});
  };

  const targetSsid =
    selectedSsid === "__custom__" ? customSsid.trim() : selectedSsid;
  const selectedNet = networks.find((n) => n.ssid === selectedSsid);
  const needsPassword =
    selectedSsid === "__custom__" ||
    (selectedNet !== undefined && selectedNet.security !== "");

  const handleConnect = (e: React.FormEvent) => {
    e.preventDefault();
    if (!targetSsid) return;
    setLastError(null);
    setConnectingSsid(targetSsid);
    fetch("/api/1/wifi/connect", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ ssid: targetSsid, password }),
    }).catch(() => {});
  };

  if (connectingSsid) {
    return (
      <div className="setup-container">
        <div className="pixel-card">
          <div className="brand-header">
            <div className="brand-left">
              <PixelHeartIcon size={26} />
              <h1 className="brand-title">PIXELHEART</h1>
            </div>
            <span className="status-badge connecting">CONNECTING</span>
          </div>

          <div className="pixel-loader" aria-hidden="true">
            <span className="pixel-loader-block" />
            <span className="pixel-loader-block" />
            <span className="pixel-loader-block" />
            <span className="pixel-loader-block" />
          </div>

          <p className="setup-lead">
            Joining <strong>{connectingSsid}</strong>...
          </p>

          <div className="step-list">
            <div className="step-row">
              <span className="step-num">1</span>
              <span>
                Watch your PixelHeart display. Once connected, scan the new QR
                code to open your controls.
              </span>
            </div>
            <div className="step-row">
              <span className="step-num">2</span>
              <span>
                If the password was incorrect, <strong>{apSsid}</strong> and the
                setup QR code will automatically reappear so you can try again.
              </span>
            </div>
          </div>
        </div>
      </div>
    );
  }

  return (
    <div className="setup-container">
      <div className="pixel-card">
        <div className="brand-header">
          <div className="brand-left">
            <PixelHeartIcon size={26} />
            <h1 className="brand-title">PIXELHEART</h1>
          </div>
          <span className="status-badge">SETUP</span>
        </div>

        <div className="device-strip">
          <span className="device-strip-label">AP</span>
          <span className="device-strip-value">{apSsid}</span>
          {initialStatus.version && (
            <span className="device-strip-ver">v{initialStatus.version}</span>
          )}
        </div>

        <p className="setup-lead">Select your home Wi-Fi network</p>

        {lastError && <div className="pixel-alert error">{lastError}</div>}

        <div className="wifi-header">
          <span>
            {scanning
              ? "Scanning nearby Wi-Fi..."
              : `${networks.length} ${networks.length === 1 ? "network" : "networks"} found`}
          </span>
          <button
            type="button"
            className="pixel-btn-secondary"
            onClick={handleRescan}
            disabled={scanning}
          >
            <PixelRefreshIcon spinning={scanning} />
            <span>Refresh</span>
          </button>
        </div>

        <div className="wifi-list" role="listbox" aria-label="Wi-Fi networks">
          {networks.map((net) => {
            const isSelected = selectedSsid === net.ssid;
            return (
              <button
                key={net.ssid}
                type="button"
                role="option"
                aria-selected={isSelected}
                className={`wifi-item ${isSelected ? "selected" : ""}`}
                onClick={() => {
                  setSelectedSsid(net.ssid);
                  setPassword("");
                  setShowPassword(false);
                }}
              >
                <span className="wifi-ssid">{net.ssid}</span>
                <span className="wifi-meta">
                  {net.security ? <PixelLockIcon /> : null}
                  <SignalBars signal={net.signal} />
                </span>
              </button>
            );
          })}
          <button
            type="button"
            role="option"
            aria-selected={selectedSsid === "__custom__"}
            className={`wifi-item ${selectedSsid === "__custom__" ? "selected" : ""}`}
            onClick={() => {
              setSelectedSsid("__custom__");
              setShowPassword(false);
            }}
          >
            <span className="wifi-ssid">Other network...</span>
          </button>
        </div>

        {selectedSsid && (
          <form className="setup-form" onSubmit={handleConnect}>
            {selectedSsid === "__custom__" && (
              <label className="field-label">
                <span>Network name (SSID)</span>
                <input
                  type="text"
                  className="pixel-input"
                  placeholder="Enter Wi-Fi name"
                  value={customSsid}
                  onChange={(e) => setCustomSsid(e.target.value)}
                  autoComplete="off"
                  required
                />
              </label>
            )}
            {needsPassword && (
              <label className="field-label">
                <span>
                  Password
                  {selectedSsid !== "__custom__" ? ` for ${selectedSsid}` : ""}
                </span>
                <div className="password-row">
                  <input
                    type={showPassword ? "text" : "password"}
                    className="pixel-input"
                    placeholder="Enter Wi-Fi password"
                    value={password}
                    onChange={(e) => setPassword(e.target.value)}
                    autoComplete="current-password"
                  />
                  <button
                    type="button"
                    className="pixel-btn-secondary password-toggle"
                    onClick={() => setShowPassword((v) => !v)}
                  >
                    {showPassword ? "HIDE" : "SHOW"}
                  </button>
                </div>
              </label>
            )}
            <button
              type="submit"
              className="pixel-btn-primary"
              disabled={!targetSsid}
            >
              CONNECT
            </button>
          </form>
        )}
      </div>
    </div>
  );
}

// ============================================================================
// Factory Resetting Screen (shown after confirming Factory Reset)
// ============================================================================

function FactoryResettingView({ apSsid }: { apSsid: string }) {
  return (
    <div className="setup-container">
      <div className="pixel-card">
        <div className="brand-header">
          <div className="brand-left">
            <PixelHeartIcon size={26} />
            <h1 className="brand-title">PIXELHEART</h1>
          </div>
          <span className="status-badge danger">RESETTING</span>
        </div>

        <div className="pixel-loader danger" aria-hidden="true">
          <span className="pixel-loader-block" />
          <span className="pixel-loader-block" />
          <span className="pixel-loader-block" />
          <span className="pixel-loader-block" />
        </div>

        <p className="setup-lead">Factory settings restored.</p>

        <div className="step-list">
          <div className="step-row">
            <span className="step-num">1</span>
            <span>
              Saved Wi-Fi credentials, scene state, and HomeKit pairings have
              been cleared.
            </span>
          </div>
          <div className="step-row">
            <span className="step-num">2</span>
            <span>
              Watch your PixelHeart display for the setup QR code, then join
              Wi-Fi <strong>{apSsid}</strong> to set it up again.
            </span>
          </div>
        </div>
      </div>
    </div>
  );
}

// ============================================================================
// Settings & Factory Reset Modal
// ============================================================================

function SettingsModal({
  status,
  volume,
  onVolumeChange,
  onClose,
  onFactoryResetStarted,
}: {
  status: DeviceStatus;
  volume: number;
  onVolumeChange: (volume: number) => void;
  onClose: () => void;
  onFactoryResetStarted: (apSsid: string) => void;
}) {
  const [confirmReset, setConfirmReset] = React.useState(false);
  const [resetting, setResetting] = React.useState(false);
  const [updateInfo, setUpdateInfo] =
    React.useState<UpdateStatusResponse | null>(null);
  const [autoUpdate, setAutoUpdate] = React.useState(true);
  const [savingAutoUpdate, setSavingAutoUpdate] = React.useState(false);
  const [updatePhase, setUpdatePhase] = React.useState<UpdatePhase>("idle");
  const [availableVersion, setAvailableVersion] = React.useState<string | null>(
    null
  );
  const pollTimerRef = React.useRef<number | null>(null);
  const startingVersionRef = React.useRef<string>(status.version || "");

  const stopUpdatePolling = React.useCallback(() => {
    if (pollTimerRef.current !== null) {
      window.clearInterval(pollTimerRef.current);
      pollTimerRef.current = null;
    }
  }, []);

  const startUpdatePolling = React.useCallback(
    (startingVersion: string, targetVersion: string | null) => {
      stopUpdatePolling();
      const startedAt = Date.now();
      let sawDisconnect = false;

      const pollOnce = () => {
        fetch(`/api/1/status?_t=${Date.now()}`, { cache: "no-store" })
          .then((r) => (r.ok ? r.json() : null))
          .then((data: DeviceStatus | null) => {
            if (!data || !data.version) {
              sawDisconnect = true;
              return;
            }
            const versionChanged =
              (startingVersion !== "" && data.version !== startingVersion) ||
              (targetVersion !== null && data.version === targetVersion);
            if (versionChanged) {
              stopUpdatePolling();
              window.location.reload();
              return;
            }
            // If we never saw a restart after 25s, check if background update finished/failed.
            if (!sawDisconnect && Date.now() - startedAt > 25000) {
              fetch(`/api/1/update/status?_t=${Date.now()}`, {
                cache: "no-store",
              })
                .then((r) => (r.ok ? r.json() : null))
                .then((upd: UpdateStatusResponse | null) => {
                  if (upd && !upd.in_progress) {
                    stopUpdatePolling();
                    setUpdatePhase("error");
                  }
                })
                .catch(() => {});
            }
          })
          .catch(() => {
            sawDisconnect = true;
          });
      };

      pollTimerRef.current = window.setInterval(pollOnce, 1500);
    },
    [stopUpdatePolling]
  );

  React.useEffect(() => {
    return () => stopUpdatePolling();
  }, [stopUpdatePolling]);

  React.useEffect(() => {
    fetch(`/api/1/update/status?_t=${Date.now()}`, { cache: "no-store" })
      .then((r) => (r.ok ? r.json() : null))
      .then((data: UpdateStatusResponse | null) => {
        if (data) {
          setUpdateInfo(data);
          if (typeof data.auto_update === "boolean") {
            setAutoUpdate(data.auto_update);
          }
          startingVersionRef.current = data.version || status.version || "";
          if (data.in_progress) {
            setUpdatePhase("updating");
            startUpdatePolling(startingVersionRef.current, null);
          }
        }
      })
      .catch(() => {});
  }, [startUpdatePolling, status.version]);

  React.useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const handleToggleAutoUpdate = (checked: boolean) => {
    const prev = autoUpdate;
    setAutoUpdate(checked);
    setSavingAutoUpdate(true);
    fetch("/api/1/update/settings", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ auto_update: checked }),
    })
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error("save failed"))))
      .then((data: { auto_update?: boolean }) => {
        if (typeof data.auto_update === "boolean") {
          setAutoUpdate(data.auto_update);
        }
      })
      .catch(() => {
        setAutoUpdate(prev);
      })
      .finally(() => {
        setSavingAutoUpdate(false);
      });
  };

  const handleCheckUpdate = () => {
    setUpdatePhase("checking");
    fetch("/api/1/update/check", { method: "POST", cache: "no-store" })
      .then((r) => (r.ok ? r.json() : Promise.reject(new Error("check failed"))))
      .then((data: UpdateCheckResponse) => {
        startingVersionRef.current =
          data.current_version || updateInfo?.version || status.version || "";
        if (data.update_available) {
          setAvailableVersion(data.latest_version);
          setUpdatePhase("available");
        } else {
          setAvailableVersion(null);
          setUpdatePhase("up_to_date");
        }
      })
      .catch(() => {
        setUpdatePhase("error");
      });
  };

  const handleApplyUpdate = () => {
    const startingVersion =
      startingVersionRef.current || updateInfo?.version || status.version || "";
    setUpdatePhase("updating");
    fetch("/api/1/update/apply", { method: "POST", cache: "no-store" })
      .then((r) => {
        if (r.ok || r.status === 409) {
          startUpdatePolling(startingVersion, availableVersion);
        } else {
          setUpdatePhase("error");
        }
      })
      .catch(() => {
        // Server may have already begun restarting; poll until the new version answers.
        startUpdatePolling(startingVersion, availableVersion);
      });
  };

  const handleConfirmReset = () => {
    setResetting(true);
    fetch("/api/1/factory-reset", { method: "POST" })
      .then((r) => r.json())
      .then((data: { ap_ssid?: string }) => {
        const fallbackAp = status.uid
          ? `pixelheart_${status.uid}`
          : "pixelheart";
        onFactoryResetStarted(data.ap_ssid || fallbackAp);
      })
      .catch(() => {
        const fallbackAp = status.uid
          ? `pixelheart_${status.uid}`
          : "pixelheart";
        onFactoryResetStarted(fallbackAp);
      });
  };

  const wifiSsid =
    status.mode === "running" || status.mode === "connected_qr"
      ? status.ssid
      : null;
  const wifiIp =
    status.mode === "running" || status.mode === "connected_qr"
      ? status.ip
      : null;

  return (
    <div
      className="modal-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="PixelHeart Settings"
      onClick={onClose}
    >
      <div
        className="pixel-card modal-card"
        onClick={(e) => e.stopPropagation()}
      >
        <div className="brand-header">
          <div className="brand-left">
            <PixelHeartIcon size={22} />
            <h2 className="brand-title modal-title">SETTINGS</h2>
          </div>
          <button
            type="button"
            className="modal-close"
            onClick={onClose}
            aria-label="Close settings"
          >
            <PixelCloseIcon />
          </button>
        </div>

        <div className="settings-section">
          <div className="section-label">VOLUME</div>
          <div className="volume-row">
            <VolumeControl volume={volume} onChange={onVolumeChange} />
            <span className="volume-percent">{Math.round(volume * 100)}%</span>
          </div>
        </div>

        <div className="settings-divider" />

        <div className="settings-section">
          <div className="section-label">DEVICE</div>
          <div className="info-grid">
            <span className="info-key">ID</span>
            <span className="info-val">
              {status.uid ? `pixelheart_${status.uid}` : "pixelheart"}
            </span>
            <span className="info-key">Wi-Fi</span>
            <span className="info-val">
              {wifiSsid ? `${wifiSsid}${wifiIp ? ` (${wifiIp})` : ""}` : "Connected"}
            </span>
            <span className="info-key">Firmware</span>
            <span className="info-val">
              v{updateInfo?.version || status.version || "1.0.0"}
              {updateInfo?.ota_slot
                ? ` (${updateInfo.ota_slot.active_slot})`
                : ""}
            </span>
          </div>
          <label className="pixel-checkbox-row">
            <input
              type="checkbox"
              className="pixel-checkbox-input"
              checked={autoUpdate}
              disabled={savingAutoUpdate}
              onChange={(e) => handleToggleAutoUpdate(e.target.checked)}
            />
            <span
              className={`pixel-checkbox-box ${autoUpdate ? "checked" : ""}`}
              aria-hidden="true"
            >
              {autoUpdate && (
                <svg
                  width="14"
                  height="14"
                  viewBox="0 0 7 7"
                  shapeRendering="crispEdges"
                >
                  <path
                    fill="#121212"
                    d="M6 1h1v1H6V1zM5 2h1v1H5V2zM4 3h1v1H4V3zM3 4h1v1H3V4zM2 5h1v1H2V5zM1 4h1v1H1V4zM0 3h1v1H0V3z"
                  />
                </svg>
              )}
            </span>
            <span className="pixel-checkbox-label">Automatic updates</span>
          </label>
          {updatePhase === "available" ? (
            <button
              type="button"
              className="pixel-btn-primary update-action-btn"
              onClick={handleApplyUpdate}
            >
              <span>
                UPDATE NOW{availableVersion ? ` (v${availableVersion})` : ""}
              </span>
            </button>
          ) : updatePhase === "updating" ? (
            <button
              type="button"
              className="pixel-btn-primary update-action-btn"
              disabled
            >
              <PixelRefreshIcon spinning />
              <span>UPDATING...</span>
            </button>
          ) : (
            <button
              type="button"
              className="pixel-btn-secondary full-width"
              onClick={handleCheckUpdate}
              disabled={updatePhase === "checking"}
            >
              {updatePhase === "checking" && <PixelRefreshIcon spinning />}
              <span>
                {updatePhase === "checking"
                  ? "CHECKING..."
                  : updatePhase === "up_to_date"
                    ? "UP TO DATE"
                    : updatePhase === "error"
                      ? "UPDATE FAILED — RETRY"
                      : "CHECK FOR SOFTWARE UPDATE"}
              </span>
            </button>
          )}
        </div>

        <div className="settings-divider" />

        <div className="settings-section">
          <div className="section-label danger-text">FACTORY RESET</div>
          <p className="settings-desc">
            Forgets saved Wi-Fi credentials, clears scene &amp; HomeKit
            settings, and restarts Wi-Fi setup mode.
          </p>

          {!confirmReset ? (
            <button
              type="button"
              className="pixel-btn-danger-outline"
              onClick={() => setConfirmReset(true)}
            >
              RESET SETTINGS &amp; FORGET WI-FI
            </button>
          ) : (
            <div className="confirm-box">
              <p className="confirm-text">
                Forget Wi-Fi and revert all settings to factory defaults?
              </p>
              <div className="confirm-actions">
                <button
                  type="button"
                  className="pixel-btn-secondary"
                  onClick={() => setConfirmReset(false)}
                  disabled={resetting}
                >
                  CANCEL
                </button>
                <button
                  type="button"
                  className="pixel-btn-danger"
                  onClick={handleConfirmReset}
                  disabled={resetting}
                >
                  {resetting ? "RESETTING..." : "CONFIRM RESET"}
                </button>
              </div>
            </div>
          )}
        </div>
      </div>
    </div>
  );
}

// ============================================================================
// Main PixelHeart Control UI
// ============================================================================

function useRemoteState(): [
  RemoteState,
  (newState: Partial<RemoteState>) => void
] {
  const [remoteState, setRemoteState] = React.useState<RemoteState>({
    on: false,
    visualization: -1,
    volume: 0.5,
  });

  const polling = React.useRef(false);

  const pollState = (state: RemoteState) => {
    const startTime = new Date();
    const controller = new AbortController();
    const abortTimeout = setTimeout(
      () => controller.abort(),
      LONGPOLL_TIMEOUT + 5000
    );
    const visibilityChange = () => {
      if (document.hidden) {
        controller.abort();
      }
    };
    window.addEventListener("visibilitychange", visibilityChange);

    const pollNext = (state: RemoteState) =>
      setTimeout(
        () => pollState(state),
        new Date().getTime() - startTime.getTime() < 1000 ? 1000 : 0
      );

    fetch(
      `/api/1/poll-state?state=${JSON.stringify(
        state
      )}&timeout=${LONGPOLL_TIMEOUT}`,
      {
        signal: controller.signal,
      }
    )
      .then((res) => res.json())
      .then((res) => {
        if (res.success && res.change) {
          setRemoteState(res.state as RemoteState);
        }
        pollNext(res.state || state);
      })
      .catch((_err) => {
        pollNext(state);
      })
      .finally(() => {
        clearTimeout(abortTimeout);
        window.removeEventListener("visibilitychange", visibilityChange);
      });
  };

  if (!polling.current) {
    polling.current = true;
    pollState(remoteState);
  }

  const updateState = React.useCallback(
    (newState: Partial<RemoteState>) => {
      setRemoteState((prevState) => ({
        ...prevState,
        ...newState,
      }));
    },
    [setRemoteState]
  );

  return [remoteState, updateState];
}

function setOn(
  on: boolean,
  updateState: (newState: Partial<RemoteState>) => void
) {
  updateState({ on });
  fetch("/api/1/toggle-on", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({}),
  });
}

function selectVisualization(
  visualization: number,
  updateState: (newState: Partial<RemoteState>) => void
) {
  updateState({ visualization });
  fetch("/api/1/set-visualization", {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ visualization }),
  });
}

const setVolume = throttle(
  (volume: number, updateState: (newState: Partial<RemoteState>) => void) => {
    updateState({ volume });
    fetch("/api/1/volume", {
      method: "POST",
      headers: { "Content-Type": "application/json" },
      body: JSON.stringify({ volume }),
    });
  },
  500
);

function throttle<T extends (...args: any[]) => any>(
  func: T,
  delay: number
): (...args: Parameters<T>) => void {
  let timeoutId: NodeJS.Timeout | null = null;
  let queued: T | null = null;
  let queuedArgs: Parameters<T> | null = null;

  const throttleCall = (fn: T, args: Parameters<T>) => {
    queued = queuedArgs = null;
    fn(...args);
    timeoutId = setTimeout(() => {
      timeoutId = null;
      if (queued && queuedArgs) {
        throttleCall(queued, queuedArgs);
      }
    }, delay);
  };

  return (...args: Parameters<T>) => {
    if (timeoutId) {
      queued = func;
      queuedArgs = args;
    } else {
      throttleCall(func, args);
    }
  };
}

function ToggleSwitch({ isOn }: { isOn: boolean }) {
  return (
    <div className="toggle-switch">
      <div className={`toggle-slider ${isOn ? "on" : "off"}`}>
        <div className="toggle-knob"></div>
      </div>
    </div>
  );
}

function VolumeControl({
  volume,
  onChange,
}: {
  volume: number;
  onChange: (volume: number) => void;
}) {
  const clipId = React.useId();
  const isDragging = React.useRef(false);
  const volumeRef = React.useRef<HTMLDivElement>(null);
  const volumeSliderRef = React.useRef<SVGRectElement>(null);
  const volumeFillRef = React.useRef<SVGRectElement>(null);

  const updateVolume = (e: PointerEvent | React.PointerEvent) => {
    if (
      !volumeRef.current ||
      !volumeSliderRef.current ||
      !volumeFillRef.current
    ) {
      return;
    }

    const rect = volumeRef.current.getBoundingClientRect();
    const x = e.clientX - rect.left;
    const newVolume = Math.max(0, Math.min(1, x / rect.width));
    const fillW = newVolume * 232;
    volumeFillRef.current.setAttribute("width", String(fillW));
    volumeSliderRef.current.setAttribute("x", String(4 + fillW - 2.5));
    onChange(newVolume);
  };

  const handlePointerDown = (e: React.PointerEvent) => {
    isDragging.current = true;
    updateVolume(e);
    e.preventDefault();
  };

  React.useEffect(() => {
    const handlePointerMove = (e: PointerEvent) => {
      if (isDragging.current) {
        updateVolume(e);
      }
    };

    const handlePointerUp = () => {
      isDragging.current = false;
    };

    document.addEventListener("pointermove", handlePointerMove);
    document.addEventListener("pointerup", handlePointerUp);

    return () => {
      document.removeEventListener("pointermove", handlePointerMove);
      document.removeEventListener("pointerup", handlePointerUp);
    };
  }, [isDragging, updateVolume]);

  const fillW = volume * 232;

  return (
    <div
      className="volume-control"
      ref={volumeRef}
      onPointerDown={handlePointerDown}
      role="slider"
      aria-label="Volume"
      aria-valuemin={0}
      aria-valuemax={100}
      aria-valuenow={Math.round(volume * 100)}
    >
      <svg
        className="volume-svg"
        viewBox="0 0 240 48"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <defs>
          <clipPath id={clipId}>
            <polygon points="4,44 236,44 236,4" />
          </clipPath>
        </defs>
        <polygon points="4,44 236,44 236,4" fill="#121212" />
        <g clipPath={`url(#${clipId})`}>
          <rect
            ref={volumeFillRef}
            x="4"
            y="0"
            width={fillW}
            height="48"
            fill="#4CAF50"
          />
          <rect
            ref={volumeSliderRef}
            x={4 + fillW - 2.5}
            y="0"
            width="5"
            height="48"
            fill="#f5f5f5"
          />
        </g>
        <polygon
          points="4,44 236,44 236,4"
          fill="none"
          stroke="#f5f5f5"
          strokeWidth="4"
          vectorEffect="non-scaling-stroke"
          strokeLinejoin="miter"
        />
      </svg>
    </div>
  );
}

function VisualizationItem({
  viz,
  onClick,
  selected,
}: {
  viz: IVisualization;
  onClick: () => void;
  selected: boolean;
}) {
  return (
    <div className="visualization-item" onClick={onClick}>
      <Visualization viz={viz} className={selected ? "selected" : ""} />
      <div className="visualization-name">{viz.name}</div>
    </div>
  );
}

function resolveConnectUrl(status: DeviceStatus): string {
  const ip =
    status.mode === "running" || status.mode === "connected_qr"
      ? status.ip
      : null;
  if (ip) {
    const port = window.location.port;
    const isHttps = window.location.protocol === "https:";
    const defaultPort = isHttps ? "443" : "80";
    const portSuffix = port && port !== defaultPort ? `:${port}` : "";
    return `${window.location.protocol}//${ip}${portSuffix}`;
  }
  return window.location.origin;
}

function useConnectVisualization(url: string): IVisualization | null {
  const [connectViz, setConnectViz] = React.useState<IVisualization | null>(
    null
  );

  React.useEffect(() => {
    let cancelled = false;
    let created: IVisualization | null = null;

    loadConnectVisualization(url, MATRIX_WIDTH, MATRIX_HEIGHT)
      .then((viz) => {
        if (cancelled) {
          viz.free?.();
          return;
        }
        created = viz;
        setConnectViz(viz);
      })
      .catch((err) => {
        console.error("Failed to initialize Connect QR visualization:", err);
      });

    return () => {
      cancelled = true;
      created?.free?.();
    };
  }, [url]);

  return connectViz;
}

function VisualizationList({
  status,
  onFactoryResetStarted,
}: {
  status: DeviceStatus;
  onFactoryResetStarted: (apSsid: string) => void;
}) {
  const [state, updateState] = useRemoteState();
  const [settingsOpen, setSettingsOpen] = React.useState(false);
  const visualizations = useVisualizations();
  const connectUrl = resolveConnectUrl(status);
  const connectViz = useConnectVisualization(connectUrl);
  const allVisualizations = React.useMemo(
    () => (connectViz ? [...visualizations, connectViz] : visualizations),
    [visualizations, connectViz]
  );

  const handleToggleOn = () => setOn(!state.on, updateState);
  const handleSelect = (v: number) => selectVisualization(v, updateState);
  const handleVolumeChange = (newVolume: number) => {
    setVolume(newVolume, updateState);
  };

  return (
    <>
      <button
        className="toggle-button"
        onClick={handleToggleOn}
        aria-label="Toggle power"
      >
        <ToggleSwitch isOn={state.on} />
      </button>
      <button
        type="button"
        className="settings-button"
        onClick={() => setSettingsOpen(true)}
        aria-label="Settings"
        title="Settings"
      >
        <PixelGearIcon />
      </button>
      <div className="visualization-list">
        {allVisualizations.map((v, index) => (
          <VisualizationItem
            key={v.name}
            onClick={() => handleSelect(index)}
            selected={index === state.visualization}
            viz={v}
          />
        ))}
      </div>
      {settingsOpen && (
        <SettingsModal
          status={status}
          volume={state.volume}
          onVolumeChange={handleVolumeChange}
          onClose={() => setSettingsOpen(false)}
          onFactoryResetStarted={(apSsid) => {
            setSettingsOpen(false);
            onFactoryResetStarted(apSsid);
          }}
        />
      )}
    </>
  );
}

function App() {
  const status = useDeviceStatus();
  const [resetApSsid, setResetApSsid] = React.useState<string | null>(null);
  const inSetup =
    status?.mode === "setup_ap" || status?.mode === "connecting";

  return (
    <>
      <style>{`
        * {
          box-sizing: border-box;
          margin: 0;
          padding: 0;
        }
        
        body {
          font-family: 'Pixelify Sans', ui-monospace, 'SFMono-Regular', Menlo, monospace;
          background-color: #121212;
          color: #f5f5f5;
          overflow-x: hidden;
          image-rendering: pixelated;
        }
        
        #app-container {
          height: 100vh;
          height: 100dvh;
          width: 100vw;
          position: relative;
          margin: 0 auto;
          scroll-snap-type: y proximity;
          scroll-padding-top: env(safe-area-inset-top);
          overflow-y: scroll;
        }

        /* Solid status-bar shield for iOS standalone PWA so content never blurs behind the notch/Dynamic Island */
        #app-container::before {
          content: "";
          position: fixed;
          top: 0;
          left: 0;
          right: 0;
          height: env(safe-area-inset-top);
          background: #121212;
          z-index: 90;
          pointer-events: none;
        }

        /* ---- Shared PixelHeart Cards & Provisioning UI ---- */

        .setup-container {
          min-height: 100vh;
          min-height: 100dvh;
          display: flex;
          align-items: flex-start;
          justify-content: center;
          padding: calc(env(safe-area-inset-top) + 20px)
            calc(env(safe-area-inset-right) + 16px)
            calc(env(safe-area-inset-bottom) + 32px)
            calc(env(safe-area-inset-left) + 16px);
          background-color: #121212;
        }

        .pixel-card {
          width: 100%;
          max-width: 460px;
          border: 4px solid #f5f5f5;
          background: #121212;
          padding: 20px;
          display: flex;
          flex-direction: column;
          gap: 16px;
        }

        .brand-header {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: 12px;
          padding-bottom: 12px;
          border-bottom: 4px solid #2a2a2a;
        }

        .brand-left {
          display: flex;
          align-items: center;
          gap: 10px;
        }

        .brand-title {
          font-size: 26px;
          font-weight: 700;
          letter-spacing: 1px;
          line-height: 1;
          color: #ffffff;
        }

        .modal-title {
          font-size: 22px;
        }

        .status-badge {
          padding: 4px 8px;
          border: 3px solid #4CAF50;
          background: rgba(76, 175, 80, 0.16);
          color: #4CAF50;
          font-size: 13px;
          font-weight: 700;
          letter-spacing: 1px;
        }

        .status-badge.connecting {
          border-color: #f5f5f5;
          background: rgba(245, 245, 245, 0.12);
          color: #f5f5f5;
        }

        .status-badge.danger {
          border-color: #ef5350;
          background: rgba(239, 83, 80, 0.16);
          color: #ff8a80;
        }

        .device-strip {
          display: flex;
          align-items: center;
          gap: 8px;
          padding: 8px 10px;
          background: #1a1a1a;
          border: 2px solid #2e2e2e;
          font-size: 14px;
        }

        .device-strip-label {
          color: #888;
          font-weight: 700;
        }

        .device-strip-value {
          color: #f5f5f5;
          flex: 1;
        }

        .device-strip-ver {
          color: #888;
          font-size: 13px;
        }

        .setup-lead {
          font-size: 18px;
          color: #f5f5f5;
        }

        .pixel-alert {
          border: 4px solid #ef5350;
          background: rgba(239, 83, 80, 0.14);
          color: #ff8a80;
          padding: 10px 12px;
          font-size: 15px;
          line-height: 1.4;
        }

        .wifi-header {
          display: flex;
          justify-content: space-between;
          align-items: center;
          font-size: 14px;
          color: #aaaaaa;
        }

        .wifi-list {
          display: flex;
          flex-direction: column;
          gap: 8px;
          max-height: 290px;
          overflow-y: auto;
        }

        .wifi-item {
          appearance: none;
          width: 100%;
          display: flex;
          justify-content: space-between;
          align-items: center;
          padding: 12px 14px;
          background: #181818;
          color: #f5f5f5;
          border: 4px solid #333333;
          font-family: inherit;
          font-size: 17px;
          cursor: pointer;
          text-align: left;
          transition: border-color 0.1s ease, background-color 0.1s ease;
        }

        .wifi-item:hover {
          border-color: #888888;
        }

        .wifi-item.selected {
          border-color: #ffffff;
          background: #1a2d1b;
          box-shadow: inset 6px 0 0 #4CAF50;
        }

        .wifi-ssid {
          overflow: hidden;
          text-overflow: ellipsis;
          white-space: nowrap;
          padding-right: 10px;
        }

        .wifi-meta {
          display: flex;
          align-items: center;
          gap: 10px;
          flex-shrink: 0;
        }

        .signal-bars {
          display: inline-flex;
          align-items: flex-end;
          gap: 2px;
          height: 16px;
        }

        .signal-bar {
          width: 4px;
          background: #3a3a3a;
        }

        .signal-bar.active {
          background: #4CAF50;
        }

        .setup-form {
          display: flex;
          flex-direction: column;
          gap: 12px;
          padding-top: 8px;
          border-top: 4px solid #2a2a2a;
        }

        .field-label {
          display: flex;
          flex-direction: column;
          gap: 6px;
          font-size: 14px;
          color: #bdbdbd;
        }

        .password-row {
          display: flex;
          gap: 8px;
        }

        .pixel-input {
          width: 100%;
          padding: 12px;
          background: #121212;
          color: #ffffff;
          border: 4px solid #f5f5f5;
          font-family: inherit;
          font-size: 17px;
          outline: none;
        }

        .pixel-input:focus {
          border-color: #4CAF50;
        }

        .password-toggle {
          flex-shrink: 0;
          padding: 0 12px;
        }

        .pixel-btn-primary {
          appearance: none;
          display: inline-flex;
          align-items: center;
          justify-content: center;
          gap: 8px;
          width: 100%;
          padding: 13px 16px;
          background: #4CAF50;
          color: #121212;
          border: 4px solid #f5f5f5;
          font-family: inherit;
          font-size: 20px;
          font-weight: 700;
          letter-spacing: 1px;
          cursor: pointer;
        }

        .pixel-btn-primary.update-action-btn {
          padding: 10px 12px;
          border-width: 3px;
          font-size: 14px;
          letter-spacing: 0.5px;
        }

        .pixel-btn-primary:hover:not(:disabled) {
          background: #5ec262;
        }

        .pixel-btn-primary:disabled {
          opacity: 0.45;
          cursor: not-allowed;
        }

        .pixel-btn-secondary {
          appearance: none;
          display: inline-flex;
          align-items: center;
          justify-content: center;
          gap: 6px;
          padding: 8px 12px;
          background: #121212;
          color: #f5f5f5;
          border: 3px solid #f5f5f5;
          font-family: inherit;
          font-size: 14px;
          font-weight: 600;
          cursor: pointer;
        }

        .pixel-btn-secondary:hover:not(:disabled) {
          background: #242424;
        }

        .pixel-btn-secondary:disabled {
          opacity: 0.5;
          cursor: not-allowed;
        }

        .pixel-btn-secondary.full-width {
          width: 100%;
          padding: 10px 12px;
        }

        .pixel-btn-danger-outline {
          appearance: none;
          width: 100%;
          padding: 12px 14px;
          background: #121212;
          color: #ff8a80;
          border: 4px solid #ef5350;
          font-family: inherit;
          font-size: 16px;
          font-weight: 700;
          letter-spacing: 0.5px;
          cursor: pointer;
        }

        .pixel-btn-danger-outline:hover {
          background: rgba(239, 83, 80, 0.16);
        }

        .pixel-btn-danger {
          appearance: none;
          flex: 1;
          padding: 10px 14px;
          background: #ef5350;
          color: #121212;
          border: 3px solid #f5f5f5;
          font-family: inherit;
          font-size: 15px;
          font-weight: 700;
          cursor: pointer;
        }

        .pixel-btn-danger:disabled {
          opacity: 0.6;
          cursor: not-allowed;
        }

        .pixel-loader {
          display: flex;
          gap: 8px;
          padding: 4px 0;
        }

        .pixel-loader-block {
          width: 16px;
          height: 16px;
          background: #4CAF50;
          border: 2px solid #f5f5f5;
          animation: pixel-pulse 1.2s steps(2, end) infinite;
        }

        .pixel-loader.danger .pixel-loader-block {
          background: #ef5350;
        }

        .pixel-loader-block:nth-child(2) { animation-delay: 0.2s; }
        .pixel-loader-block:nth-child(3) { animation-delay: 0.4s; }
        .pixel-loader-block:nth-child(4) { animation-delay: 0.6s; }

        @keyframes pixel-pulse {
          0%, 100% { opacity: 1; }
          50% { opacity: 0.25; }
        }

        .pixel-spin {
          animation: spin 0.9s steps(4, end) infinite;
        }

        @keyframes spin {
          to { transform: rotate(360deg); }
        }

        .step-list {
          display: flex;
          flex-direction: column;
          gap: 10px;
        }

        .step-row {
          display: flex;
          align-items: flex-start;
          gap: 10px;
          font-size: 15px;
          line-height: 1.45;
          color: #d4d4d4;
        }

        .step-num {
          flex-shrink: 0;
          width: 24px;
          height: 24px;
          display: inline-flex;
          align-items: center;
          justify-content: center;
          border: 2px solid #f5f5f5;
          background: #1a1a1a;
          color: #4CAF50;
          font-weight: 700;
          font-size: 14px;
        }

        /* ---- Main Control Top Bar ---- */

        .toggle-button {
          appearance: none;
          position: fixed;
          top: calc(env(safe-area-inset-top) + 8px);
          left: calc(env(safe-area-inset-left) + 8px);
          cursor: pointer;
          z-index: 100;
          border: none;
          background: transparent;
        }
        
        .toggle-switch {
          width: 96px;
          height: 48px;
          display: flex;
          align-items: center;
          justify-content: center;
        }
        
        .toggle-slider {
          width: 96px;
          height: 48px;
          background-color: #121212;
          border: 4px solid #f5f5f5;
          position: relative;
          transition: all 0.2s ease;
        }
        
        .toggle-slider.on {
          background-color: #4CAF50;
        }
        
        .toggle-knob {
          position: absolute;
          left: 4px;
          top: 4px;
          width: 32px;
          height: 32px;
          background-color: #f5f5f5;
          transition: transform 0.2s ease;
        }
        
        .toggle-slider.on .toggle-knob {
          transform: translateX(48px);
        }

        .settings-button {
          appearance: none;
          position: fixed;
          top: calc(env(safe-area-inset-top) + 8px);
          right: calc(env(safe-area-inset-right) + 8px);
          z-index: 100;
          width: 48px;
          height: 48px;
          background: #121212;
          border: 4px solid #f5f5f5;
          display: flex;
          align-items: center;
          justify-content: center;
          cursor: pointer;
        }

        .settings-button:hover {
          background: #242424;
        }

        .volume-row {
          display: flex;
          align-items: center;
          justify-content: space-between;
          gap: 12px;
          padding: 10px 12px;
          background: #181818;
          border: 2px solid #2e2e2e;
        }

        .volume-control {
          flex: 1;
          min-width: 0;
          height: 48px;
          cursor: pointer;
          position: relative;
          touch-action: none;
        }

        .volume-svg {
          width: 100%;
          height: 100%;
          display: block;
          overflow: visible;
        }

        .volume-percent {
          font-size: 20px;
          font-weight: 700;
          color: #f5f5f5;
          font-variant-numeric: tabular-nums;
          min-width: 56px;
          text-align: right;
        }

        /* ---- Settings Modal ---- */

        .modal-backdrop {
          position: fixed;
          inset: 0;
          background: rgba(0, 0, 0, 0.8);
          z-index: 200;
          display: flex;
          align-items: center;
          justify-content: center;
          padding: calc(env(safe-area-inset-top) + 16px)
            calc(env(safe-area-inset-right) + 16px)
            calc(env(safe-area-inset-bottom) + 16px)
            calc(env(safe-area-inset-left) + 16px);
        }

        .modal-card {
          max-width: 420px;
          max-height: calc(100dvh - env(safe-area-inset-top) - env(safe-area-inset-bottom) - 32px);
          overflow-y: auto;
        }

        .modal-close {
          appearance: none;
          width: 36px;
          height: 36px;
          padding: 0;
          background: #121212;
          border: 3px solid #f5f5f5;
          color: #f5f5f5;
          cursor: pointer;
          display: flex;
          align-items: center;
          justify-content: center;
        }

        .modal-close:hover {
          background: #242424;
        }

        .settings-section {
          display: flex;
          flex-direction: column;
          gap: 10px;
        }

        .section-label {
          font-size: 13px;
          font-weight: 700;
          letter-spacing: 1px;
          color: #888888;
        }

        .danger-text {
          color: #ff8a80;
        }

        .info-grid {
          display: grid;
          grid-template-columns: 88px 1fr;
          gap: 6px 10px;
          padding: 10px 12px;
          background: #181818;
          border: 2px solid #2e2e2e;
          font-size: 15px;
        }

        .info-key {
          color: #888888;
        }

        .info-val {
          color: #f5f5f5;
          word-break: break-all;
        }

        .settings-note {
          font-size: 14px;
          color: #4CAF50;
        }

        .pixel-checkbox-row {
          display: flex;
          align-items: center;
          gap: 10px;
          padding: 10px 12px;
          background: #181818;
          border: 2px solid #2e2e2e;
          cursor: pointer;
          user-select: none;
          position: relative;
        }

        .pixel-checkbox-input {
          position: absolute;
          opacity: 0;
          width: 22px;
          height: 22px;
          margin: 0;
          cursor: pointer;
        }

        .pixel-checkbox-box {
          width: 22px;
          height: 22px;
          flex-shrink: 0;
          background: #121212;
          border: 3px solid #f5f5f5;
          display: inline-flex;
          align-items: center;
          justify-content: center;
          transition: background-color 0.1s ease;
        }

        .pixel-checkbox-box.checked {
          background: #4CAF50;
        }

        .pixel-checkbox-input:focus-visible + .pixel-checkbox-box {
          outline: 2px solid #4CAF50;
          outline-offset: 2px;
        }

        .pixel-checkbox-label {
          font-size: 15px;
          color: #f5f5f5;
        }

        .settings-divider {
          height: 4px;
          background: #2a2a2a;
        }

        .settings-desc {
          font-size: 14px;
          line-height: 1.45;
          color: #bdbdbd;
        }

        .confirm-box {
          border: 4px solid #ef5350;
          background: rgba(239, 83, 80, 0.1);
          padding: 12px;
          display: flex;
          flex-direction: column;
          gap: 12px;
        }

        .confirm-text {
          font-size: 15px;
          color: #ffcdd2;
          line-height: 1.4;
        }

        .confirm-actions {
          display: flex;
          gap: 10px;
        }
        
        /* ---- Visualization List ---- */

        .visualization-list {
          width: 100%;
          max-width: 860px;
          display: flex;
          flex-direction: column;
          margin: 0 auto;
          padding-top: env(safe-area-inset-top);
          padding-right: env(safe-area-inset-right);
          padding-bottom: env(safe-area-inset-bottom);
          padding-left: env(safe-area-inset-left);
        }
        
        .visualization-item {
          width: 100%;
          scroll-snap-align: start;
          cursor: pointer;
          display: flex;
          position: relative;
          aspect-ratio: 2/1;
        }
        
        .visualization-name {
          position: absolute;
          bottom: 6px;
          left: calc(env(safe-area-inset-left) + 12px);
          font-family: 'Pixelify Sans', monospace;
          color: white;
          font-size: 24px;
          z-index: 10;
        }

        @media (display-mode: standalone) {
          .visualization-list {
            padding-top: env(safe-area-inset-top);
            padding-bottom: max(env(safe-area-inset-bottom), 34px);
          }

          .visualization-name {
            bottom: 8px;
            left: calc(env(safe-area-inset-left) + 16px);
          }
        }
        
        .visualization-canvas {
          width: 100%;
          height: auto;
          display: block;
          transition: all 0.1s ease;
          border: 0px solid #ffffff;
        }

        .visualization-canvas.selected {
          border: 4px solid #ffffff;
        }
      `}</style>
      {resetApSsid ? (
        <FactoryResettingView apSsid={resetApSsid} />
      ) : status === null ? null : inSetup ? (
        <WifiSetupView initialStatus={status} />
      ) : (
        <VisualizationList
          status={status}
          onFactoryResetStarted={(apSsid) => setResetApSsid(apSsid)}
        />
      )}
    </>
  );
}

window.onerror = function (message, source, lineno, colno, error) {
  fetch(`/api/1/report-error`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({
      message,
      source,
      lineno,
      colno,
      stack: error?.stack,
    }),
  });
  return false;
};

const container = document.getElementById("app-container");
if (container) {
  const root = createRoot(container);
  root.render(<App />);
}
