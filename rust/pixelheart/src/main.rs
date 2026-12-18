mod audio;
mod config;
mod controller;
mod homekit;
mod matrix;
mod privileges;
mod web;

use audio::AudioPlayer;
use axum_server::tls_rustls::RustlsConfig;
use axum_server::Handle;
use config::AppConfig;
use controller::VizController;
use matrix::spawn_matrix_thread;
use std::net::{SocketAddr, TcpListener};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;
use web::{build_router, AppState};

#[tokio::main]
async fn main() {
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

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
        audio.clone(),
        Arc::clone(&identifying),
    )
    .unwrap_or_else(|err| {
        eprintln!("Failed to initialize LED matrix: {}", err);
        std::process::exit(1);
    });

    // 3. Drop root privileges (if configured) so audio (PipeWire), persist files, and HomeKit run as `pi`.
    if let Some(ref user) = cfg.drop_user {
        if let Err(err) = privileges::drop_privileges(user) {
            eprintln!("Failed to drop privileges to '{}': {}", user, err);
            std::process::exit(1);
        }
        eprintln!("Dropped privileges to user '{}'", user);
    }

    // 4. Create VizController & apply persisted initial state.
    let controller = Arc::new(VizController::new(
        initial_state,
        identifying,
        matrix_handle,
        audio,
        &cfg.persist_dir,
    ));

    // 5. Start HomeKit accessory server.
    if cfg.homekit_enabled {
        if let Err(err) = homekit::start_homekit(&cfg, Arc::clone(&controller)).await {
            eprintln!("HomeKit initialization failed (continuing without HomeKit): {}", err);
        }
    }

    // 6. Start HTTP/HTTPS web server with graceful shutdown on SIGINT / SIGTERM.
    let app = build_router(AppState {
        controller: Arc::clone(&controller),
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
