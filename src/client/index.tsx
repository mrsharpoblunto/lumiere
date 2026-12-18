import React from "react";
import { createRoot } from "react-dom/client";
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

function WifiSetupView({ initialStatus }: { initialStatus: DeviceStatus }) {
  const [networks, setNetworks] = React.useState<WifiNetwork[]>([]);
  const [scanning, setScanning] = React.useState(false);
  const [lastError, setLastError] = React.useState<string | null>(
    initialStatus.mode === "setup_ap" ? initialStatus.last_error : null
  );
  const [selectedSsid, setSelectedSsid] = React.useState<string>("");
  const [customSsid, setCustomSsid] = React.useState<string>("");
  const [password, setPassword] = React.useState<string>("");
  const [connectingSsid, setConnectingSsid] = React.useState<string | null>(
    initialStatus.mode === "connecting" ? initialStatus.ssid : null
  );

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

  const targetSsid = selectedSsid === "__custom__" ? customSsid.trim() : selectedSsid;
  const selectedNet = networks.find((n) => n.ssid === selectedSsid);
  const needsPassword =
    selectedSsid === "__custom__" || (selectedNet && selectedNet.security !== "");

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
        <div className="setup-card">
          <h1 className="setup-title">PIXELHEART</h1>
          <p className="setup-subtitle">
            Connecting to <strong>{connectingSsid}</strong>...
          </p>
          <p className="setup-hint">
            Watch the PixelHeart display:
            <br />• If it connects, scan the new QR code to open the controls.
            <br />• If the password was wrong, the setup Wi-Fi and QR code will
            reappear so you can try again.
          </p>
        </div>
      </div>
    );
  }

  return (
    <div className="setup-container">
      <div className="setup-card">
        <h1 className="setup-title">PIXELHEART SETUP</h1>
        <p className="setup-subtitle">Choose your Wi-Fi network</p>

        {lastError && <div className="setup-error">{lastError}</div>}

        <div className="wifi-header">
          <span>
            {scanning ? "Scanning nearby Wi-Fi..." : `${networks.length} networks found`}
          </span>
          <button
            type="button"
            className="setup-btn-secondary"
            onClick={handleRescan}
            disabled={scanning}
          >
            Refresh
          </button>
        </div>

        <div className="wifi-list">
          {networks.map((net) => (
            <button
              key={net.ssid}
              type="button"
              className={`wifi-item ${selectedSsid === net.ssid ? "selected" : ""}`}
              onClick={() => {
                setSelectedSsid(net.ssid);
                setPassword("");
              }}
            >
              <span className="wifi-ssid">{net.ssid}</span>
              <span className="wifi-meta">
                {net.security ? <span className="wifi-lock">🔒</span> : null}
                <SignalBars signal={net.signal} />
              </span>
            </button>
          ))}
          <button
            type="button"
            className={`wifi-item ${selectedSsid === "__custom__" ? "selected" : ""}`}
            onClick={() => setSelectedSsid("__custom__")}
          >
            <span className="wifi-ssid">Other network...</span>
          </button>
        </div>

        {selectedSsid && (
          <form className="setup-form" onSubmit={handleConnect}>
            {selectedSsid === "__custom__" && (
              <input
                type="text"
                className="setup-input"
                placeholder="Network name (SSID)"
                value={customSsid}
                onChange={(e) => setCustomSsid(e.target.value)}
                autoComplete="off"
                required
              />
            )}
            {needsPassword && (
              <input
                type="password"
                className="setup-input"
                placeholder="Wi-Fi password"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                autoComplete="current-password"
              />
            )}
            <button
              type="submit"
              className="setup-btn-primary"
              disabled={!targetSsid}
            >
              Connect
            </button>
          </form>
        )}
      </div>
    </div>
  );
}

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
  const isDragging = React.useRef(false);
  const volumeRef = React.useRef<HTMLDivElement>(null);
  const volumeSliderRef = React.useRef<HTMLDivElement>(null);
  const volumeFillRef = React.useRef<HTMLDivElement>(null);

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
    const newVolume = 1 - Math.max(0, Math.min(1, x / rect.width));
    volumeSliderRef.current.style.left = `${(1 - newVolume) * 100}%`;
    volumeFillRef.current.style.width = `${newVolume * 100}%`;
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

  return (
    <div
      className="volume-control"
      ref={volumeRef}
      onPointerDown={handlePointerDown}
    >
      <div className="volume-triangle">
        <div
          className="volume-slider"
          ref={volumeSliderRef}
          style={{ left: `${(1 - volume) * 100}%` }}
        ></div>
        <div
          className="volume-fill"
          ref={volumeFillRef}
          style={{ width: `${volume * 100}%` }}
        ></div>
      </div>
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

function VisualizationList() {
  const [state, updateState] = useRemoteState();
  const visualizations = useVisualizations();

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
      <div className="volume-button">
        <VolumeControl volume={state.volume} onChange={handleVolumeChange} />
      </div>
      <div className="visualization-list">
        {visualizations.map((v, index) => (
          <VisualizationItem
            key={v.name}
            onClick={() => handleSelect(index)}
            selected={index === state.visualization}
            viz={v}
          />
        ))}
      </div>
    </>
  );
}

function App() {
  const status = useDeviceStatus();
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
          font-family: 'Pixelify Sans', -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif;
          background-color: #121212;
          color: #f5f5f5;
          overflow-x: hidden;
          image-rendering: pixelated;
        }
        
        #app-container {
          height: 100vh;
          width: 100vw;
          position: relative;
          margin: 0 auto;
          scroll-snap-type: y proximity;
          overflow-y: scroll;
        }

        .setup-container {
          min-height: 100vh;
          display: flex;
          align-items: flex-start;
          justify-content: center;
          padding: 24px 16px;
        }

        .setup-card {
          width: 100%;
          max-width: 440px;
          border: 4px solid #f5f5f5;
          background: #1a1a1a;
          padding: 20px;
          display: flex;
          flex-direction: column;
          gap: 14px;
        }

        .setup-title {
          font-size: 28px;
          letter-spacing: 1px;
        }

        .setup-subtitle {
          font-size: 16px;
          color: #bdbdbd;
        }

        .setup-hint {
          font-size: 15px;
          line-height: 1.5;
          color: #cccccc;
        }

        .setup-error {
          border: 2px solid #ef5350;
          background: rgba(239, 83, 80, 0.15);
          color: #ff8a80;
          padding: 10px 12px;
          font-size: 14px;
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
          max-height: 280px;
          overflow-y: auto;
        }

        .wifi-item {
          appearance: none;
          width: 100%;
          display: flex;
          justify-content: space-between;
          align-items: center;
          padding: 12px;
          background: #121212;
          color: #f5f5f5;
          border: 2px solid #444;
          font-family: inherit;
          font-size: 16px;
          cursor: pointer;
          text-align: left;
        }

        .wifi-item.selected {
          border-color: #4CAF50;
          background: #1b2e1c;
        }

        .wifi-meta {
          display: flex;
          align-items: flex-end;
          gap: 8px;
        }

        .wifi-lock {
          font-size: 13px;
        }

        .signal-bars {
          display: inline-flex;
          align-items: flex-end;
          gap: 2px;
          height: 16px;
        }

        .signal-bar {
          width: 4px;
          background: #444;
        }

        .signal-bar.active {
          background: #4CAF50;
        }

        .setup-form {
          display: flex;
          flex-direction: column;
          gap: 10px;
          margin-top: 4px;
        }

        .setup-input {
          width: 100%;
          padding: 12px;
          background: #121212;
          color: #f5f5f5;
          border: 2px solid #f5f5f5;
          font-family: inherit;
          font-size: 16px;
        }

        .setup-btn-primary {
          appearance: none;
          padding: 12px;
          background: #4CAF50;
          color: #121212;
          border: 3px solid #f5f5f5;
          font-family: inherit;
          font-size: 18px;
          font-weight: bold;
          cursor: pointer;
        }

        .setup-btn-primary:disabled {
          opacity: 0.5;
          cursor: not-allowed;
        }

        .setup-btn-secondary {
          appearance: none;
          padding: 6px 10px;
          background: #121212;
          color: #f5f5f5;
          border: 2px solid #888;
          font-family: inherit;
          font-size: 13px;
          cursor: pointer;
        }
        
        .toggle-button {
          appearance: none;
          position: fixed;
          top: 8px;
          left: 8px;
          cursor: pointer;
          z-index: 100;
          border: none;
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
        
        .volume-button {
          position: fixed;
          top: 8px;
          right: calc(8px + env(scrollbar-width, 15px));
          z-index: 100;
        }
        
        .volume-control {
          width: 104px;
          height: 48px;
          cursor: pointer;
          position: relative;
        }
        
        .volume-control::before {
          content: '';
          position: absolute;
          top: 0;
          left: 0;
          width: 104px;
          height: 48px;
          background-color: #f5f5f5;
          clip-path: polygon(0% 0%, 100% 100%, 0% 100%);
          z-index: 0;
        }
        
        .volume-triangle {
          position: absolute;
          top: 7px;
          left: 4px;
          width: 83px;
          height: 37px;
          background-color: #121212;
          clip-path: polygon(0% 0%, 100% 100%, 0% 100%);
          overflow: hidden;
          z-index: 1;
        }
        
        .volume-fill {
          position: absolute;
          top: 0;
          right: 0;
          height: 100%;
          background-color: #4CAF50;
          clip-path: polygon(0% 0%, 100% 100%, 0% 100%);
          z-index: 2;
        }
        
        .volume-slider {
          position: absolute;
          top: 0px;
          width: 8px;
          height: 56px;
          background-color: #f5f5f5;
          transform: translateX(-4px);
          z-index: 3;
        }
        
        .visualization-list {
          width: 100%;
          max-width: 860px;
          display: flex;
          flex-direction: column;
          margin: 0 auto;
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
          bottom: 4px;
          left: 8px;
          font-family: 'Pixelify Sans', monospace;
          color: white;
          font-size: 24px;
          z-index: 10;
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
      {status === null ? null : inSetup ? (
        <WifiSetupView initialStatus={status} />
      ) : (
        <VisualizationList />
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
