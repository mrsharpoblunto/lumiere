use crate::config::AppConfig;
use crate::controller::{ChangeSource, VizController, VizState};
use crate::provisioning::{DeviceStatus, ProvisioningManager, WifiScanSnapshot};
use crate::updater::{self, UpdateStatus};
use crate::wifi::AP_GATEWAY_IP;
use axum::extract::{Path as AxumPath, Query, State};
use axum::http::{header, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::time::timeout;

#[derive(Clone)]
pub struct AppState {
    pub controller: Arc<VizController>,
    pub provisioning: Arc<ProvisioningManager>,
    pub config: AppConfig,
    pub update_in_progress: Arc<AtomicBool>,
    pub client_dir: PathBuf,
    pub production: bool,
}

pub fn build_router(state: AppState) -> Router {
    Router::new()
        .route("/api/1/status", get(get_status))
        .route("/api/1/update/status", get(get_update_status))
        .route("/api/1/update/check", post(check_update))
        .route("/api/1/update/apply", post(apply_update))
        .route("/api/1/update/settings", post(set_update_settings))
        .route("/api/1/wifi/networks", get(get_wifi_networks))
        .route("/api/1/wifi/rescan", post(trigger_wifi_rescan))
        .route("/api/1/wifi/connect", post(connect_wifi))
        .route("/api/1/factory-reset", post(factory_reset))
        .route("/api/1/poll-state", get(poll_state))
        .route("/api/1/report-error", post(report_error))
        .route("/api/1/toggle-on", post(toggle_on))
        .route("/api/1/set-visualization", post(set_visualization))
        .route("/api/1/volume", post(set_volume))
        // Captive portal probe endpoints (iOS, Android, Windows)
        .route("/hotspot-detect.html", get(captive_portal_redirect))
        .route("/generate_204", get(captive_portal_redirect))
        .route("/gen_204", get(captive_portal_redirect))
        .route("/connecttest.txt", get(captive_portal_redirect))
        .route("/ncsi.txt", get(captive_portal_redirect))
        .route("/", get(serve_index))
        .route("/{*path}", get(serve_static_or_index))
        .with_state(state)
}

async fn get_status(State(app): State<AppState>) -> Json<DeviceStatus> {
    Json(app.provisioning.status())
}

async fn get_update_status(State(app): State<AppState>) -> Json<UpdateStatus> {
    let in_progress = app.update_in_progress.load(Ordering::SeqCst);
    Json(updater::update_status(&app.config, in_progress))
}

#[derive(Deserialize)]
struct UpdateSettingsRequest {
    auto_update: bool,
}

#[derive(Serialize)]
struct UpdateSettingsResponse {
    success: bool,
    auto_update: bool,
}

async fn set_update_settings(
    State(app): State<AppState>,
    Json(body): Json<UpdateSettingsRequest>,
) -> Result<Json<UpdateSettingsResponse>, StatusCode> {
    let enabled = updater::set_auto_update_enabled(&app.config.persist_dir, body.auto_update)
        .map_err(|err| {
            eprintln!("Failed to persist update settings: {}", err);
            StatusCode::INTERNAL_SERVER_ERROR
        })?;
    eprintln!("Set automatic updates to {}", enabled);
    Ok(Json(UpdateSettingsResponse {
        success: true,
        auto_update: enabled,
    }))
}

#[derive(Serialize)]
struct UpdateErrorResponse {
    error: String,
}

async fn check_update(State(app): State<AppState>) -> Response {
    let cfg = app.config.clone();
    match tokio::task::spawn_blocking(move || updater::check_available_update(&cfg)).await {
        Ok(Ok(result)) => (StatusCode::OK, Json(result)).into_response(),
        Ok(Err(err)) => {
            eprintln!("Update check failed: {}", err);
            (StatusCode::BAD_GATEWAY, Json(UpdateErrorResponse { error: err })).into_response()
        }
        Err(err) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(UpdateErrorResponse {
                error: err.to_string(),
            }),
        )
            .into_response(),
    }
}

#[derive(Serialize)]
struct TriggerUpdateResponse {
    started: bool,
    backend: &'static str,
}

async fn apply_update(
    State(app): State<AppState>,
) -> (StatusCode, Json<TriggerUpdateResponse>) {
    let backend = if cfg!(feature = "esp-ota") {
        "esp-ota"
    } else {
        "linux-symlink"
    };
    if app.update_in_progress.swap(true, Ordering::SeqCst) {
        return (
            StatusCode::CONFLICT,
            Json(TriggerUpdateResponse {
                started: false,
                backend,
            }),
        );
    }

    let cfg = app.config.clone();
    let flag = Arc::clone(&app.update_in_progress);
    tokio::task::spawn_blocking(move || {
        let res = updater::cmd_check_update(&cfg, true);
        flag.store(false, Ordering::SeqCst);
        if let Err(err) = res {
            eprintln!("On-demand update apply failed: {}", err);
        }
    });

    (
        StatusCode::ACCEPTED,
        Json(TriggerUpdateResponse {
            started: true,
            backend,
        }),
    )
}

async fn get_wifi_networks(State(app): State<AppState>) -> Json<WifiScanSnapshot> {
    Json(app.provisioning.wifi_snapshot())
}

async fn trigger_wifi_rescan(State(app): State<AppState>) -> StatusCode {
    let prov = Arc::clone(&app.provisioning);
    tokio::spawn(async move {
        prov.scan_once().await;
    });
    StatusCode::ACCEPTED
}

#[derive(Deserialize)]
struct ConnectWifiRequest {
    ssid: String,
    #[serde(default)]
    password: String,
}

#[derive(Serialize)]
struct ConnectWifiResponse {
    success: bool,
    ssid: String,
}

async fn connect_wifi(
    State(app): State<AppState>,
    Json(body): Json<ConnectWifiRequest>,
) -> Result<(StatusCode, Json<ConnectWifiResponse>), StatusCode> {
    let ssid = body.ssid.trim().to_string();
    if ssid.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    app.provisioning.start_connect(ssid.clone(), body.password);
    Ok((
        StatusCode::ACCEPTED,
        Json(ConnectWifiResponse {
            success: true,
            ssid,
        }),
    ))
}

#[derive(Serialize)]
struct FactoryResetResponse {
    success: bool,
    ap_ssid: String,
}

async fn factory_reset(
    State(app): State<AppState>,
) -> (StatusCode, Json<FactoryResetResponse>) {
    let ap_ssid = app
        .provisioning
        .factory_reset(app.config.persist_dir.clone(), Arc::clone(&app.controller));
    (
        StatusCode::ACCEPTED,
        Json(FactoryResetResponse {
            success: true,
            ap_ssid,
        }),
    )
}

async fn captive_portal_redirect(State(app): State<AppState>) -> Response {
    if app.provisioning.is_setup_mode() {
        Redirect::temporary(&format!("http://{}/", AP_GATEWAY_IP)).into_response()
    } else {
        StatusCode::NO_CONTENT.into_response()
    }
}

#[derive(Deserialize)]
struct PollQuery {
    state: Option<String>,
    timeout: Option<u64>,
}

#[derive(Serialize)]
struct PollResponse {
    success: bool,
    change: bool,
    state: Option<VizState>,
}

async fn poll_state(
    State(app): State<AppState>,
    Query(query): Query<PollQuery>,
) -> Json<PollResponse> {
    let query_state: Option<serde_json::Value> = query
        .state
        .as_deref()
        .and_then(|s| serde_json::from_str(s).ok());

    let current = app.controller.get_state();
    let current_val = serde_json::to_value(current).ok();
    if query_state != current_val {
        return Json(PollResponse {
            success: true,
            change: true,
            state: Some(current),
        });
    }

    let wait_ms = query.timeout.unwrap_or(30_000).min(60_000);
    let mut rx = app.controller.subscribe();

    match timeout(Duration::from_millis(wait_ms), rx.recv()).await {
        Ok(Ok(event)) => {
            let new_val = serde_json::to_value(event.state).ok();
            Json(PollResponse {
                success: true,
                change: query_state != new_val,
                state: Some(event.state),
            })
        }
        _ => Json(PollResponse {
            success: true,
            change: false,
            state: None,
        }),
    }
}

#[derive(Deserialize)]
struct ErrorReport {
    source: Option<String>,
    lineno: Option<u64>,
    colno: Option<u64>,
    message: Option<serde_json::Value>,
    stack: Option<String>,
}

async fn report_error(Json(body): Json<ErrorReport>) -> StatusCode {
    eprintln!(
        "Client error: {}:{}:{} - {:?}\n{}",
        body.source.as_deref().unwrap_or(""),
        body.lineno.unwrap_or(0),
        body.colno.unwrap_or(0),
        body.message,
        body.stack.as_deref().unwrap_or("")
    );
    StatusCode::OK
}

#[derive(Serialize)]
struct ToggleOnResponse {
    success: bool,
    on: bool,
}

async fn toggle_on(State(app): State<AppState>) -> Json<ToggleOnResponse> {
    app.provisioning.dismiss_connected_qr();
    let state = app.controller.toggle_on(ChangeSource::Web);
    eprintln!("Set on state to {}", state.on);
    Json(ToggleOnResponse {
        success: true,
        on: state.on,
    })
}

#[derive(Deserialize)]
struct SetVizRequest {
    visualization: serde_json::Value,
}

#[derive(Serialize)]
struct SetVizResponse {
    success: bool,
    visualization: usize,
}

async fn set_visualization(
    State(app): State<AppState>,
    Json(body): Json<SetVizRequest>,
) -> Result<Json<SetVizResponse>, StatusCode> {
    let viz_idx = match &body.visualization {
        serde_json::Value::Number(n) => n.as_u64().map(|v| v as usize),
        serde_json::Value::String(s) => s.parse::<usize>().ok(),
        _ => None,
    }
    .ok_or(StatusCode::BAD_REQUEST)?;

    app.provisioning.dismiss_connected_qr();
    let state = app
        .controller
        .set_visualization(viz_idx, ChangeSource::Web);
    eprintln!("Set viz to {}", state.visualization);
    Ok(Json(SetVizResponse {
        success: true,
        visualization: state.visualization,
    }))
}

#[derive(Deserialize)]
struct SetVolumeRequest {
    volume: serde_json::Value,
}

#[derive(Serialize)]
struct SetVolumeResponse {
    success: bool,
    volume: f64,
}

async fn set_volume(
    State(app): State<AppState>,
    Json(body): Json<SetVolumeRequest>,
) -> Result<Json<SetVolumeResponse>, StatusCode> {
    let vol = match &body.volume {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::String(s) => s.parse::<f64>().ok(),
        _ => None,
    }
    .ok_or(StatusCode::BAD_REQUEST)?;

    let state = app.controller.set_volume(vol, ChangeSource::Web);
    eprintln!("Set volume to {}", state.volume);
    Ok(Json(SetVolumeResponse {
        success: true,
        volume: state.volume,
    }))
}

async fn serve_index(State(app): State<AppState>) -> Response {
    // Opening the control page after Wi-Fi provisioning dismisses the Connected QR code.
    app.provisioning.dismiss_connected_qr();
    serve_file(&app.client_dir.join("index.html"), true, app.production).await
}

async fn serve_static_or_index(
    State(app): State<AppState>,
    AxumPath(req_path): AxumPath<String>,
) -> Response {
    if let Some(rel) = sanitize_relative_path(&req_path) {
        let candidate = app.client_dir.join(&rel);
        if candidate.is_file() {
            let is_html = candidate
                .extension()
                .and_then(|s| s.to_str())
                .map(|e| e.eq_ignore_ascii_case("html"))
                .unwrap_or(false);
            return serve_file(&candidate, is_html, app.production).await;
        }
    }

    serve_file(&app.client_dir.join("index.html"), true, app.production).await
}

fn sanitize_relative_path(raw: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for comp in Path::new(raw).components() {
        match comp {
            Component::Normal(part) => out.push(part),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

async fn serve_file(path: &Path, is_html: bool, production: bool) -> Response {
    let bytes = match tokio::fs::read(path).await {
        Ok(b) => b,
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };

    let content_type = content_type_for(path);
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type);

    if production {
        let cache = if is_html {
            "no-cache"
        } else {
            "public, max-age=31536000"
        };
        builder = builder.header(header::CACHE_CONTROL, cache);
    }

    builder.body(axum::body::Body::from(bytes)).unwrap()
}

fn content_type_for(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("html") => "text/html; charset=utf-8",
        Some("js") | Some("mjs") => "application/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("json") => "application/json; charset=utf-8",
        Some("png") => "image/png",
        Some("jpg") | Some("jpeg") => "image/jpeg",
        Some("svg") => "image/svg+xml",
        Some("ico") => "image/x-icon",
        Some("mp3") => "audio/mpeg",
        Some("map") => "application/json; charset=utf-8",
        _ => "application/octet-stream",
    }
}
