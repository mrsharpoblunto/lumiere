use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

/// Converts a visualization's calibrated ceiling (`0..=100`) and master slider (`0.0..=1.0`)
/// into an `amixer`/`PipeWire` percentage (`0..=100`).
///
/// Preserves each visualization's `100%`-slider ceiling (`viz_vol`, e.g. `30%` for Fire,
/// `12%` for Snowy Cabin/Bonsai) while applying a gentle `sqrt` curve to the slider so
/// mid-range settings (`25%`–`75%`) stay smoothly audible under PipeWire's cubic volume
/// scale without making low slider values (`5%`–`10%`) loud.
pub fn compute_mixer_percent(viz_vol: f64, master: f64) -> u32 {
    let cap = viz_vol.clamp(0.0, 100.0);
    let slider = master.clamp(0.0, 1.0);
    if cap <= 0.0 || slider <= 0.0001 {
        return 0;
    }
    (cap * slider.sqrt()).round().clamp(1.0, 100.0) as u32
}

enum AudioCmd {
    Play(String),
    Queue(String),
    Stop,
    Volume(f64),
    MasterVolume(f64),
    Shutdown,
}

#[derive(Clone)]
pub struct AudioPlayer {
    tx: Sender<AudioCmd>,
}

impl AudioPlayer {
    pub fn new(
        master_volume: f64,
        audio_dir: PathBuf,
        audio_command: String,
        volume_command: String,
    ) -> Self {
        let (tx, rx) = mpsc::channel::<AudioCmd>();

        thread::Builder::new()
            .name("pixelheart-audio".into())
            .spawn(move || {
                let mut current_child: Option<Child> = None;
                let mut current_file: Option<String> = None;
                let mut queued_file: Option<String> = None;
                let mut current_volume: f64 = 100.0;
                let mut master_vol: f64 = master_volume.clamp(0.0, 1.0);

                let set_system_volume = |vol: f64, master: f64, vol_cmd: &str| {
                    let pct = compute_mixer_percent(vol, master);
                    let mut parts = vol_cmd.split_whitespace();
                    if let Some(program) = parts.next() {
                        let mut cmd = Command::new(program);
                        for arg in parts {
                            cmd.arg(arg);
                        }
                        cmd.arg(format!("{}%", pct));
                        cmd.stdout(Stdio::null()).stderr(Stdio::null());
                        if let Err(err) = cmd.spawn().and_then(|mut c| c.wait()) {
                            if err.kind() != std::io::ErrorKind::NotFound {
                                eprintln!("Audio volume command failed: {}", err);
                            }
                        }
                    }
                };

                let kill_child = |child_slot: &mut Option<Child>| {
                    if let Some(mut child) = child_slot.take() {
                        let _ = child.kill();
                        let _ = child.wait();
                    }
                };

                let start_file = |child_slot: &mut Option<Child>,
                                  cur_file: &mut Option<String>,
                                  q_file: &mut Option<String>| {
                    if let Some(next) = q_file.take() {
                        *cur_file = Some(next);
                    }
                    let Some(ref file) = *cur_file else {
                        return;
                    };
                    let path = audio_dir.join(file);
                    match Command::new(&audio_command)
                        .arg("-q")
                        .arg(&path)
                        .stdout(Stdio::null())
                        .stderr(Stdio::null())
                        .spawn()
                    {
                        Ok(child) => *child_slot = Some(child),
                        Err(err) => {
                            if err.kind() != std::io::ErrorKind::NotFound {
                                eprintln!(
                                    "Failed to start audio player ({} {}): {}",
                                    audio_command,
                                    path.display(),
                                    err
                                );
                            }
                            // Avoid busy-looping if mpg123 or audio file is missing.
                            *cur_file = None;
                        }
                    }
                };

                loop {
                    let timeout = if current_child.is_some() {
                        Duration::from_millis(100)
                    } else {
                        Duration::from_secs(60)
                    };

                    match rx.recv_timeout(timeout) {
                        Ok(AudioCmd::Play(file)) => {
                            kill_child(&mut current_child);
                            queued_file = Some(file);
                            start_file(&mut current_child, &mut current_file, &mut queued_file);
                        }
                        Ok(AudioCmd::Queue(file)) => {
                            queued_file = Some(file);
                            if current_child.is_none() {
                                start_file(&mut current_child, &mut current_file, &mut queued_file);
                            }
                        }
                        Ok(AudioCmd::Stop) => {
                            queued_file = None;
                            current_file = None;
                            kill_child(&mut current_child);
                        }
                        Ok(AudioCmd::Volume(v)) => {
                            current_volume = v;
                            set_system_volume(current_volume, master_vol, &volume_command);
                        }
                        Ok(AudioCmd::MasterVolume(m)) => {
                            master_vol = m.clamp(0.0, 1.0);
                            set_system_volume(current_volume, master_vol, &volume_command);
                        }
                        Ok(AudioCmd::Shutdown) | Err(RecvTimeoutError::Disconnected) => {
                            kill_child(&mut current_child);
                            break;
                        }
                        Err(RecvTimeoutError::Timeout) => {}
                    }

                    // Check if the running mpg123 track finished and loop/advance.
                    let exited = if let Some(child) = current_child.as_mut() {
                        matches!(child.try_wait(), Ok(Some(_)) | Err(_))
                    } else {
                        false
                    };
                    if exited {
                        current_child = None;
                        start_file(&mut current_child, &mut current_file, &mut queued_file);
                    }
                }
            })
            .expect("failed to spawn audio worker thread");

        Self { tx }
    }

    pub fn volume(&self, volume: u8) {
        let _ = self.tx.send(AudioCmd::Volume(volume as f64));
    }

    pub fn master_volume(&self, volume: f64) {
        let _ = self.tx.send(AudioCmd::MasterVolume(volume));
    }

    pub fn play(&self, file: &str) {
        let _ = self.tx.send(AudioCmd::Play(file.to_string()));
    }

    pub fn queue(&self, file: &str) {
        let _ = self.tx.send(AudioCmd::Queue(file.to_string()));
    }

    pub fn stop(&self) {
        let _ = self.tx.send(AudioCmd::Stop);
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(AudioCmd::Shutdown);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn perceptual_volume_curve_stays_audible_and_monotonic() {
        assert_eq!(compute_mixer_percent(30.0, 0.0), 0);
        assert_eq!(compute_mixer_percent(0.0, 1.0), 0);

        // Fire (30% ceiling): quiet at 8% (8%), smooth through 50% (21%), caps at 30%
        let f8 = compute_mixer_percent(30.0, 0.08);
        let f25 = compute_mixer_percent(30.0, 0.25);
        let f50 = compute_mixer_percent(30.0, 0.5);
        let f100 = compute_mixer_percent(30.0, 1.0);
        assert_eq!(f8, 8);
        assert_eq!(f25, 15);
        assert_eq!(f50, 21);
        assert_eq!(f100, 30);
        assert!(f8 < f25 && f25 < f50 && f50 < f100);

        // Snowy Cabin / Bonsai (12% ceiling): caps cleanly at 12%
        assert_eq!(compute_mixer_percent(12.0, 0.08), 3);
        assert_eq!(compute_mixer_percent(12.0, 0.5), 8);
        assert_eq!(compute_mixer_percent(12.0, 1.0), 12);

        // Clamping safety
        assert_eq!(compute_mixer_percent(100.0, 2.0), 100);
        assert_eq!(compute_mixer_percent(30.0, -0.5), 0);
    }
}
