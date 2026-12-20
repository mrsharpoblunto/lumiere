//! Embedded ESP-IDF HTTP server exposing PixelHeart's `/api/1/*` control, provisioning,
//! OTA update, and factory-reset APIs plus the embedded offline web UI.

use crate::ota;
use crate::state::{DeviceMode, SharedState, VizState, WifiCommand};
use embedded_svc::http::Method;
use embedded_svc::io::Write as EmbeddedWrite;
use esp_idf_svc::http::server::{Configuration as HttpServerConfig, EspHttpConnection, EspHttpServer, Request};
use log::{info, warn};
use serde::{Deserialize, Serialize};
use std::sync::atomic::Ordering;
use std::sync::Arc;

const EMBEDDED_UI_HTML: &str = include_str!("ui.html");

fn read_body_string(req: &mut Request<&mut EspHttpConnection<'_>>) -> Result<String, String> {
    let mut body = Vec::new();
    let mut buf = [0u8; 512];
    loop {
        let n = req.read(&mut buf).map_err(|e| format!("read error: {:?}", e))?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&buf[..n]);
        if body.len() > 8192 {
            return Err("request body too large".into());
        }
    }
    String::from_utf8(body).map_err(|e| format!("invalid utf-8: {}", e))
}

fn send_json<T: Serialize>(
    req: Request<&mut EspHttpConnection<'_>>,
    status: u16,
    value: &T,
) -> Result<(), String> {
    let payload = serde_json::to_string(value).map_err(|e| e.to_string())?;
    let mut resp = req
        .into_response(status, None, &[("Content-Type", "application/json")])
        .map_err(|e| format!("{:?}", e))?;
    resp.write_all(payload.as_bytes())
        .map_err(|e| format!("{:?}", e))?;
    Ok(())
}

pub fn start_http_server(state: Arc<SharedState>) -> anyhow::Result<EspHttpServer<'static>> {
    let cfg = HttpServerConfig {
        stack_size: 14 * 1024,
        max_uri_handlers: 24,
        ..Default::default()
    };
    let mut server = EspHttpServer::new(&cfg)?;

    // GET / -> embedded UI (also dismisses post-connect QR code)
    {
        let st = Arc::clone(&state);
        server.fn_handler("/", Method::Get, move |req| -> Result<(), String> {
            st.dismiss_connected_qr();
            let mut resp = req
                .into_ok_response()
                .map_err(|e| format!("{:?}", e))?;
            resp.write_all(EMBEDDED_UI_HTML.as_bytes())
                .map_err(|e| format!("{:?}", e))?;
            Ok(())
        })?;
    }

    // GET /api/1/status
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/status", Method::Get, move |req| {
            send_json(req, 200, &st.status())
        })?;
    }

    // GET /api/1/poll-state
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/poll-state", Method::Get, move |req| {
            let cur = *st.viz.lock().unwrap();
            #[derive(Serialize)]
            struct PollResp {
                success: bool,
                change: bool,
                state: VizState,
            }
            send_json(
                req,
                200,
                &PollResp {
                    success: true,
                    change: true,
                    state: cur,
                },
            )
        })?;
    }

    // POST /api/1/toggle-on
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/toggle-on", Method::Post, move |req| {
            st.dismiss_connected_qr();
            let new_state = {
                let mut g = st.viz.lock().unwrap();
                g.on = !g.on;
                *g
            };
            st.save_viz_state(new_state);
            #[derive(Serialize)]
            struct ToggleResp {
                success: bool,
                on: bool,
            }
            send_json(
                req,
                200,
                &ToggleResp {
                    success: true,
                    on: new_state.on,
                },
            )
        })?;
    }

    // POST /api/1/set-visualization
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/set-visualization", Method::Post, move |mut req| {
            #[derive(Deserialize)]
            struct SetVizReq {
                visualization: usize,
            }
            let raw = read_body_string(&mut req)?;
            let body: SetVizReq = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            st.dismiss_connected_qr();
            let new_state = {
                let mut g = st.viz.lock().unwrap();
                // Indices 0..=3 are pixelheart-core scenes; index 4 is the "Connect" QR view.
                g.visualization = body.visualization.min(4);
                *g
            };
            st.save_viz_state(new_state);
            #[derive(Serialize)]
            struct SetVizResp {
                success: bool,
                visualization: usize,
            }
            send_json(
                req,
                200,
                &SetVizResp {
                    success: true,
                    visualization: new_state.visualization,
                },
            )
        })?;
    }

    // POST /api/1/volume
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/volume", Method::Post, move |mut req| {
            #[derive(Deserialize)]
            struct VolReq {
                volume: f64,
            }
            let raw = read_body_string(&mut req)?;
            let body: VolReq = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let new_state = {
                let mut g = st.viz.lock().unwrap();
                g.volume = body.volume.clamp(0.0, 1.0);
                *g
            };
            st.save_viz_state(new_state);
            #[derive(Serialize)]
            struct VolResp {
                success: bool,
                volume: f64,
            }
            send_json(
                req,
                200,
                &VolResp {
                    success: true,
                    volume: new_state.volume,
                },
            )
        })?;
    }

    // GET /api/1/wifi/networks
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/wifi/networks", Method::Get, move |req| {
            let snap = st.networks.lock().unwrap().clone();
            send_json(req, 200, &snap)
        })?;
    }

    // POST /api/1/wifi/rescan
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/wifi/rescan", Method::Post, move |req| {
            st.send_wifi_cmd(WifiCommand::Rescan);
            send_json(req, 202, &serde_json::json!({ "started": true }))
        })?;
    }

    // POST /api/1/wifi/connect
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/wifi/connect", Method::Post, move |mut req| {
            #[derive(Deserialize)]
            struct ConnectReq {
                ssid: String,
                #[serde(default)]
                password: String,
            }
            let raw = read_body_string(&mut req)?;
            let body: ConnectReq = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            let ssid = body.ssid.trim().to_string();
            if ssid.is_empty() {
                return send_json(req, 400, &serde_json::json!({ "error": "empty ssid" }));
            }
            *st.mode.lock().unwrap() = DeviceMode::Connecting { ssid: ssid.clone() };
            st.send_wifi_cmd(WifiCommand::Connect {
                ssid: ssid.clone(),
                password: body.password,
            });
            send_json(req, 202, &serde_json::json!({ "success": true, "ssid": ssid }))
        })?;
    }

    // GET /api/1/update/status
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/update/status", Method::Get, move |req| {
            let busy = st.update_in_progress.load(Ordering::SeqCst);
            let auto_upd = st.is_auto_update_enabled();
            send_json(req, 200, &ota::update_status(busy, auto_upd))
        })?;
    }

    // POST /api/1/update/settings
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/update/settings", Method::Post, move |mut req| {
            #[derive(Deserialize)]
            struct UpdSettingsReq {
                auto_update: bool,
            }
            let raw = read_body_string(&mut req)?;
            let body: UpdSettingsReq = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
            st.set_auto_update_enabled(body.auto_update);
            send_json(
                req,
                200,
                &serde_json::json!({ "success": true, "auto_update": body.auto_update }),
            )
        })?;
    }

    // POST /api/1/update/check (read-only manifest check)
    {
        server.fn_handler("/api/1/update/check", Method::Post, move |req| {
            match ota::check_available_update() {
                Ok(res) => send_json(req, 200, &res),
                Err(err) => {
                    warn!("ESP OTA check failed: {}", err);
                    send_json(req, 502, &serde_json::json!({ "error": err }))
                }
            }
        })?;
    }

    // POST /api/1/update/apply (downloads, verifies, flashes inactive OTA slot, and reboots)
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/update/apply", Method::Post, move |req| {
            if st.update_in_progress.swap(true, Ordering::SeqCst) {
                return send_json(
                    req,
                    409,
                    &serde_json::json!({ "started": false, "backend": "esp-ota" }),
                );
            }
            let flag = Arc::clone(&st.update_in_progress);
            let _ = std::thread::Builder::new()
                .name("ph-ota-now".into())
                .stack_size(12 * 1024)
                .spawn(move || {
                    if let Err(err) = ota::check_and_apply_update() {
                        warn!("On-demand ESP OTA apply failed: {}", err);
                    }
                    flag.store(false, Ordering::SeqCst);
                });
            send_json(
                req,
                202,
                &serde_json::json!({ "started": true, "backend": "esp-ota" }),
            )
        })?;
    }

    // POST /api/1/factory-reset
    {
        let st = Arc::clone(&state);
        server.fn_handler("/api/1/factory-reset", Method::Post, move |req| {
            *st.viz.lock().unwrap() = VizState::default();
            st.clear_nvs_factory();
            st.send_wifi_cmd(WifiCommand::FactoryReset);
            send_json(
                req,
                202,
                &serde_json::json!({ "success": true, "ap_ssid": st.ap_ssid }),
            )
        })?;
    }

    // Captive portal probes
    for path in [
        "/hotspot-detect.html",
        "/generate_204",
        "/gen_204",
        "/connecttest.txt",
        "/ncsi.txt",
    ] {
        let st = Arc::clone(&state);
        server.fn_handler(path, Method::Get, move |req| -> Result<(), String> {
            let ap_ip = match &*st.mode.lock().unwrap() {
                DeviceMode::SetupAp { ip, .. } => Some(ip.clone()),
                _ => None,
            };
            if let Some(ip) = ap_ip {
                let loc = format!("http://{}/", ip);
                let _ = req.into_response(302, None, &[("Location", loc.as_str())]);
            } else {
                let _ = req.into_status_response(204);
            }
            Ok(())
        })?;
    }

    info!("PixelHeart ESP32-S3 HTTP server listening on port 80");
    Ok(server)
}
