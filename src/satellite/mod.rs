#[cfg(unix)]
pub mod daemon;
#[cfg(unix)]
pub mod hardware;
pub mod jitter;
pub mod wakeword;

use std::path::Path;

use anyhow::Result;
#[cfg(unix)]
use tokio::sync::watch;
#[cfg(unix)]
use tracing::info;

use crate::config::AppConfig;
#[cfg(unix)]
use crate::satellite::daemon::SatelliteDaemon;
#[cfg(unix)]
use crate::satellite::hardware::{
    DEFAULT_EARCON_BINARY, MuteWatcher, find_input_device, find_playback_binary,
};
#[cfg(unix)]
use crate::satellite::wakeword::validate_sherpa_runtime;

#[cfg(unix)]
const REQUIRED_CHECKS: &[&str] = &[
    "auth_token",
    "call_mic_sock",
    "ring_control_fifo",
    "mute_state_file",
    "pipewire_runtime_dir",
    "playback_binary",
];

#[cfg(unix)]
pub fn run_satellite_check(
    config: &AppConfig,
    dotenv_path: Option<&Path>,
    strict: bool,
) -> Result<i32> {
    let sat = &config.satellite;
    let mut rows: Vec<(&str, &str, String)> = Vec::new();

    rows.push((
        "config",
        "OK",
        config
            .config_path
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|| "<in-memory>".to_string()),
    ));
    rows.push(("device_id", "OK", sat.device_id.clone()));
    rows.push(("bridge_url", "OK", sat.bridge_url.clone()));

    match config.resolve_satellite_token(dotenv_path) {
        Ok(_) => rows.push(("auth_token", "OK", format!("env:{}", sat.auth_token_env))),
        Err(_) => rows.push((
            "auth_token",
            "MISSING",
            format!("env:{} not set", sat.auth_token_env),
        )),
    }

    for (name, path) in [
        ("assistant_mic_sock", &sat.assistant_mic_sock),
        ("call_mic_sock", &sat.call_mic_sock),
        ("ring_control_fifo", &sat.ring_control_fifo),
        ("mute_state_file", &sat.mute_state_file),
        ("pipewire_runtime_dir", &sat.pipewire_runtime_dir),
    ] {
        if Path::new(path).exists() {
            if name == "mute_state_file" {
                let muted = MuteWatcher::new(path).read_muted();
                rows.push((name, "OK", format!("{path} (muted={muted})")));
            } else {
                rows.push((name, "OK", path.clone()));
            }
        } else {
            rows.push((name, "MISSING", path.clone()));
        }
    }

    if !sat.enable_action_button {
        rows.push((
            "action_button",
            "DISABLED",
            "enable_action_button=false".into(),
        ));
    } else if let Some(dev) = find_input_device(&sat.action_button_device_name) {
        rows.push((
            "action_button",
            "OK",
            format!("{} -> {}", sat.action_button_device_name, dev.display()),
        ));
    } else {
        rows.push((
            "action_button",
            "MISSING",
            format!(
                "no evdev device matching {:?}",
                sat.action_button_device_name
            ),
        ));
    }

    if let Some(bin) = find_playback_binary() {
        rows.push(("playback_binary", "OK", bin.path().display().to_string()));
    } else {
        rows.push((
            "playback_binary",
            "MISSING",
            "neither pw-cat nor pacat found".into(),
        ));
    }

    if !sat.play_earcons {
        rows.push(("earcon_binary", "DISABLED", "play_earcons=false".into()));
    } else if Path::new(DEFAULT_EARCON_BINARY).is_file() {
        rows.push(("earcon_binary", "OK", DEFAULT_EARCON_BINARY.to_string()));
    } else {
        rows.push((
            "earcon_binary",
            "MISSING",
            DEFAULT_EARCON_BINARY.to_string(),
        ));
    }

    if !sat.enable_wake_word {
        rows.push(("wake_word", "DISABLED", "enable_wake_word=false".into()));
    } else {
        match validate_sherpa_runtime(Path::new(&sat.wake_word_model), &sat.wake_word_phrase) {
            Ok(info) => rows.push((
                "wake_word",
                "OK",
                format!(
                    "sherpa-onnx ready (c-api v{}, phrase={:?}, model={}, threshold={})",
                    info.version,
                    sat.wake_word_phrase,
                    sat.wake_word_model,
                    sat.wake_word_threshold
                ),
            )),
            Err(err) => rows.push(("wake_word", "MISSING", err.to_string())),
        }
    }

    println!("{:<22} {:<10} DETAIL", "CHECK", "STATUS");
    println!(
        "{:<22} {:<10} {}",
        "-".repeat(22),
        "-".repeat(10),
        "-".repeat(40)
    );
    for (name, status, detail) in &rows {
        println!("{name:<22} {status:<10} {detail}");
    }

    if strict
        && rows
            .iter()
            .any(|(name, status, _)| REQUIRED_CHECKS.contains(name) && *status != "OK")
    {
        return Ok(1);
    }
    Ok(0)
}

#[cfg(unix)]
pub async fn run_satellite_daemon(config: AppConfig, dotenv_path: Option<&Path>) -> Result<()> {
    let token = config.resolve_satellite_token(dotenv_path)?;
    let (shutdown_tx, shutdown_rx) = watch::channel(false);

    tokio::spawn(async move {
        let ctrl_c = tokio::signal::ctrl_c();
        #[cfg(unix)]
        {
            let mut sigterm =
                tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                    .expect("install SIGTERM handler");
            tokio::select! {
                _ = ctrl_c => info!("Received SIGINT; shutting down satellite"),
                _ = sigterm.recv() => info!("Received SIGTERM; shutting down satellite"),
            }
        }
        #[cfg(not(unix))]
        {
            let _ = ctrl_c.await;
        }
        let _ = shutdown_tx.send(true);
    });

    SatelliteDaemon::new(config, token).run(shutdown_rx).await
}

#[cfg(not(unix))]
pub fn run_satellite_check(
    _config: &AppConfig,
    _dotenv_path: Option<&Path>,
    _strict: bool,
) -> Result<i32> {
    anyhow::bail!("`dotdot satellite check` only runs on Linux (Echo Dot / postmarketOS)")
}

#[cfg(not(unix))]
pub async fn run_satellite_daemon(_config: AppConfig, _dotenv_path: Option<&Path>) -> Result<()> {
    anyhow::bail!("`dotdot satellite run` only runs on Linux (Echo Dot / postmarketOS)")
}
