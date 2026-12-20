mod audio;
mod config;
mod controller;
#[cfg(feature = "esp-ota")]
mod esp_ota;
mod homekit;
mod matrix;
mod privileges;
mod provisioning;
mod qr;
mod updater;
mod web;
mod wifi;

use audio::AudioPlayer;
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use config::AppConfig;
use controller::VizController;
use matrix::spawn_matrix_thread;
use provisioning::{DeviceMode, ProvisioningManager};
use std::net::{SocketAddr, TcpListener};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use web::{build_router, AppState};
use wifi::{MockWifiBackend, NetworkManagerBackend, WifiBackend};

fn main() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    let args: Vec<String> = std::env::args().collect();
    if let Some(cmd) = args.get(1).map(|s| s.as_str()) {
        match cmd {
            "check-update" => {
                let cfg = AppConfig::from_env();
                let no_restart = args.iter().any(|a| a == "--no-restart");
                let force = args.iter().any(|a| a == "--force");
                if !force && !updater::is_auto_update_enabled(&cfg.persist_dir) {
                    eprintln!("Automatic updates are disabled; skipping scheduled update check.");
                    return;
                }
                if let Err(err) = updater::cmd_check_update(&cfg, !no_restart) {
                    eprintln!("Update check failed: {}", err);
                    std::process::exit(1);
                }
                return;
            }
            "verify-boot" => {
                let cfg = AppConfig::from_env();
                if let Err(err) = updater::cmd_verify_boot(&cfg) {
                    eprintln!("Boot verification error: {}", err);
                    std::process::exit(1);
                }
                return;
            }
            "keygen" => {
                updater::cmd_keygen();
                return;
            }
            "sign" => {
                let Some(file) = args.get(2) else {
                    eprintln!("Usage: pixelheart sign <tarball-or-firmware-bin>");
                    std::process::exit(2);
                };
                if let Err(err) = updater::cmd_sign(Path::new(file)) {
                    eprintln!("Sign failed: {}", err);
                    std::process::exit(1);
                }
                return;
            }
            "--version" | "-V" => {
                println!("pixelheart {}", config::APP_VERSION);
                return;
            }
            _ => {}
        }
    }

    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to build tokio runtime");
    rt.block_on(run_server());
}

async fn run_server() {
    let cfg = AppConfig::from_env();

    // 1. Bind the web server socket BEFORE dropping privileges (required for ports 80/443).
    let addr = SocketAddr::from(([0, 0, 0, 0], cfg.port));
    let std_listener = TcpListener::bind(addr).unwrap_or_else(|err| {
        eprintln!("Unable to bind port {}: {}", cfg.port, err);
        std::process::exit(1);
    });
    std_listener
        .set_nonblocking(true)
        .expect("failed to set listener non-blocking");

    // Load TLS certificates BEFORE dropping privileges (Let's Encrypt keys may need root/group).
    let tls_config = if cfg.https {
        if cfg.ssl_cert.exists() && cfg.ssl_key.exists() {
            match RustlsConfig::from_pem_file(&cfg.ssl_cert, &cfg.ssl_key).await {
                Ok(c) => Some(c),
                Err(err) => {
                    eprintln!(
                        "Failed to load TLS cert/key ({}, {}): {}",
                        cfg.ssl_cert.display(),
                        cfg.ssl_key.display(),
                        err
                    );
                    std::process::exit(1);
                }
            }
        } else {
            eprintln!(
                "HTTPS requested but SSL cert/key not found ({}, {}); falling back to HTTP",
                cfg.ssl_cert.display(),
                cfg.ssl_key.display()
            );
            None
        }
    } else {
        None
    };

    // 2. Initialize the LED matrix hardware thread BEFORE dropping root privileges.
    let initial_state = VizController::load_persisted_state(&cfg.persist_dir);
    let audio = AudioPlayer::new(
        initial_state.volume,
        cfg.audio_dir.clone(),
        cfg.audio_command.clone(),
        cfg.volume_command.clone(),
    );
    let identifying = Arc::new(AtomicBool::new(false));
    let (matrix_handle, matrix_join) = spawn_matrix_thread(
        cfg.headless,
        cfg.production,
        cfg.latitude,
        cfg.longitude,
        cfg.fps,
        cfg.port,
        audio.clone(),
        Arc::clone(&identifying),
    )
    .unwrap_or_else(|err| {
        eprintln!("Failed to initialize LED matrix: {}", err);
        std::process::exit(1);
    });

    // 3. Drop root privileges (if configured) so PipeWire audio, persist files, and HomeKit run as `pi`.
    if let Some(ref user) = cfg.drop_user {
        if let Err(err) = privileges::drop_privileges(user) {
            eprintln!("Failed to drop privileges to '{}': {}", user, err);
            std::process::exit(1);
        }
        eprintln!("Dropped privileges to user '{}'", user);
    }

    // 4. Create VizController & ProvisioningManager.
    let controller = Arc::new(VizController::new(
        initial_state,
        identifying,
        matrix_handle.clone(),
        audio,
        &cfg.persist_dir,
    ));

    let wifi_backend: Arc<dyn WifiBackend> = if cfg.mock_wifi {
        Arc::new(MockWifiBackend::new(
            "demo".into(),
            cfg.mock_wifi_password.clone(),
            cfg.mock_wifi_ip.clone(),
        ))
    } else {
        Arc::new(NetworkManagerBackend::new(cfg.wifi_iface.clone()))
    };

    let provisioning = ProvisioningManager::new(
        wifi_backend,
        matrix_handle,
        &cfg.persist_dir,
        cfg.port,
        cfg.provisioning_enabled,
    );

    // 5. Start HomeKit once on LAN (immediately if not provisioning, or when Wi-Fi connects).
    let homekit_started = Arc::new(AtomicBool::new(false));
    if cfg.homekit_enabled {
        let hk_cfg = cfg.clone();
        let hk_ctrl = Arc::clone(&controller);
        let hk_flag = Arc::clone(&homekit_started);
        let rt_handle = tokio::runtime::Handle::current();

        let launch_homekit = move || {
            if hk_flag.swap(true, Ordering::SeqCst) {
                return;
            }
            let c = hk_cfg.clone();
            let ctrl = Arc::clone(&hk_ctrl);
            rt_handle.spawn(async move {
                if let Err(err) = homekit::start_homekit(&c, ctrl).await {
                    eprintln!(
                        "HomeKit initialization failed (continuing without HomeKit): {}",
                        err
                    );
                }
            });
        };

        if !cfg.provisioning_enabled {
            launch_homekit();
        } else {
            provisioning.set_on_connected_hook(Box::new(launch_homekit));
        }
    }

    // Kick off Wi-Fi boot / AP provisioning state machine in background.
    {
        let prov = Arc::clone(&provisioning);
        let enabled = cfg.provisioning_enabled;
        tokio::spawn(async move {
            prov.start_boot_flow(enabled).await;
        });
    }

    // Commit any pending auto-update once the server has stayed healthy for 30 seconds
    // (marks ESP OTA slot valid via `esp_ota_mark_app_valid_cancel_rollback` when built
    // with `--features esp-ota`, or clears Linux `pending_update.json` otherwise).
    let update_in_progress = Arc::new(AtomicBool::new(false));
    {
        let commit_cfg = cfg.clone();
        let prov = Arc::clone(&provisioning);
        let upd_flag = Arc::clone(&update_in_progress);
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(30)).await;
            updater::commit_healthy_boot(&commit_cfg);

            // Periodic in-process OTA polling (enabled by default under `--features esp-ota`
            // where there is no systemd timer, or whenever PIXELHEART_UPDATE_INTERVAL_SECS > 0).
            if commit_cfg.update_interval_secs > 0 {
                let interval = Duration::from_secs(commit_cfg.update_interval_secs);
                loop {
                    let online = matches!(
                        prov.status().mode,
                        DeviceMode::ConnectedQr { .. } | DeviceMode::Running { .. }
                    );
                    if online
                        && updater::is_auto_update_enabled(&commit_cfg.persist_dir)
                        && !upd_flag.swap(true, Ordering::SeqCst)
                    {
                        let check_cfg = commit_cfg.clone();
                        let flag_clone = Arc::clone(&upd_flag);
                        let _ = tokio::task::spawn_blocking(move || {
                            if let Err(err) = updater::cmd_check_update(&check_cfg, true) {
                                eprintln!("Background OTA check failed: {}", err);
                            }
                            flag_clone.store(false, Ordering::SeqCst);
                        })
                        .await;
                    }
                    tokio::time::sleep(interval).await;
                }
            }
        });
    }

    // 6. Start HTTP/HTTPS web server with graceful shutdown on SIGINT / SIGTERM.
    let app = build_router(AppState {
        controller: Arc::clone(&controller),
        provisioning: Arc::clone(&provisioning),
        config: cfg.clone(),
        update_in_progress: Arc::clone(&update_in_progress),
        client_dir: cfg.client_dir.clone(),
        production: cfg.production,
    });

    let server_handle = Handle::new();
    let shutdown_handle = server_handle.clone();
    tokio::spawn(async move {
        wait_for_shutdown_signal().await;
        eprintln!("Shutdown signal received, stopping PixelHeart...");
        shutdown_handle.graceful_shutdown(Some(Duration::from_secs(2)));
    });

    let scheme = if tls_config.is_some() { "HTTPS" } else { "HTTP" };
    eprintln!("PixelHeart {} server listening on {}", scheme, addr);

    let serve_result = if let Some(tls) = tls_config {
        match axum_server::from_tcp_rustls(std_listener, tls) {
            Ok(srv) => srv
                .handle(server_handle)
                .serve(app.into_make_service())
                .await,
            Err(err) => Err(err),
        }
    } else {
        match axum_server::from_tcp(std_listener) {
            Ok(srv) => srv
                .handle(server_handle)
                .serve(app.into_make_service())
                .await,
            Err(err) => Err(err),
        }
    };

    if let Err(err) = serve_result {
        eprintln!("Web server exited with error: {}", err);
    }

    controller.shutdown();
    let _ = matrix_join.join();
}

async fn wait_for_shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
