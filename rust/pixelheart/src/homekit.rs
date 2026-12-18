use crate::config::AppConfig;
use crate::controller::{ChangeSource, VizController};
use hap::accessory::lightbulb::LightbulbAccessory;
use hap::accessory::{AccessoryCategory, AccessoryInformation};
use hap::characteristic::CharacteristicCallbacks;
use hap::serde_json::Value;
use hap::server::{IpServer, Server};
use hap::storage::{FileStorage, Storage};
use hap::{Config as HapConfig, HapType, MacAddress, Pin};
use std::sync::Arc;

pub async fn start_homekit(
    app_config: &AppConfig,
    controller: Arc<VizController>,
) -> Result<(), String> {
    let mut lightbulb = LightbulbAccessory::new(
        1,
        AccessoryInformation {
            name: "PixelHeart".into(),
            manufacturer: "Glenn Conner".into(),
            model: "Rev 1".into(),
            serial_number: "0001".into(),
            ..Default::default()
        },
    )
    .map_err(|e| format!("failed to create lightbulb accessory: {}", e))?;

    // Expose a clean on/off lightbulb matching the previous hap-nodejs accessory.
    lightbulb.lightbulb.brightness = None;
    lightbulb.lightbulb.hue = None;
    lightbulb.lightbulb.saturation = None;
    lightbulb.lightbulb.color_temperature = None;

    {
        let ctrl = Arc::clone(&controller);
        lightbulb
            .accessory_information
            .identify
            .on_update(Some(move |_cur: &bool, _new: &bool| {
                ctrl.identify();
                Ok(())
            }));
    }

    {
        let ctrl = Arc::clone(&controller);
        lightbulb
            .lightbulb
            .power_state
            .on_read(Some(move || Ok(Some(ctrl.get_state().on))));
    }

    {
        let ctrl = Arc::clone(&controller);
        lightbulb
            .lightbulb
            .power_state
            .on_update(Some(move |_cur: &bool, new_val: &bool| {
                ctrl.set_on(*new_val, ChangeSource::HomeKit);
                Ok(())
            }));
    }

    let hap_dir = app_config.persist_dir.join("homekit");
    let mut storage = FileStorage::new(&hap_dir)
        .await
        .map_err(|e| format!("failed to init HomeKit storage: {}", e))?;

    let pin = Pin::new(app_config.homekit_pin)
        .map_err(|e| format!("invalid HomeKit PIN: {}", e))?;
    let device_id = MacAddress::from(app_config.homekit_mac);

    let config = match storage.load_config().await {
        Ok(mut cfg) => {
            cfg.redetermine_local_ip();
            cfg.port = app_config.homekit_port;
            cfg.pin = pin;
            cfg.device_id = device_id;
            storage
                .save_config(&cfg)
                .await
                .map_err(|e| format!("failed to save HomeKit config: {}", e))?;
            cfg
        }
        Err(_) => {
            let cfg = HapConfig {
                port: app_config.homekit_port,
                pin,
                name: "PixelHeart".into(),
                device_id,
                category: AccessoryCategory::Lightbulb,
                ..Default::default()
            };
            storage
                .save_config(&cfg)
                .await
                .map_err(|e| format!("failed to save HomeKit config: {}", e))?;
            cfg
        }
    };

    let server = IpServer::new(config, storage)
        .await
        .map_err(|e| format!("failed to start HomeKit IP server: {}", e))?;

    let accessory_ptr = server
        .add_accessory(lightbulb)
        .await
        .map_err(|e| format!("failed to add HomeKit accessory: {}", e))?;

    // Push Web UI state changes back to HomeKit subscribers.
    let mut rx = controller.subscribe();
    tokio::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(event) if event.source != ChangeSource::HomeKit => {
                    let mut acc = accessory_ptr.lock().await;
                    if let Some(svc) = acc.get_mut_service(HapType::Lightbulb) {
                        if let Some(ch) = svc.get_mut_characteristic(HapType::PowerState) {
                            let _ = ch.set_value(Value::Bool(event.state.on)).await;
                        }
                    }
                }
                Ok(_) => {}
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
            }
        }
    });

    tokio::spawn(async move {
        if let Err(err) = server.run_handle().await {
            eprintln!("HomeKit server stopped with error: {}", err);
        }
    });

    eprintln!(
        "Published HomeKit Accessory Info on port {}",
        app_config.homekit_port
    );
    Ok(())
}
