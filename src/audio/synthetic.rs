use crate::audio::{AudioError, AudioFrame, SourceConfig, SourceControl};
use crossbeam_channel::bounded;
use std::f32::consts::TAU;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::thread;
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct SyntheticConfig {
    pub left_hz: f32,
    pub right_hz: f32,
    pub modulation_hz: f32,
    pub amplitude: f32,
}

impl Default for SyntheticConfig {
    fn default() -> Self {
        Self {
            left_hz: 220.0,
            right_hz: 330.0,
            modulation_hz: 0.18,
            amplitude: 0.8,
        }
    }
}

pub fn start(config: SourceConfig) -> Result<SourceControl, AudioError> {
    let (tx, rx) = bounded::<AudioFrame>(8);
    let running = Arc::new(AtomicBool::new(true));
    let thread_running = Arc::clone(&running);

    thread::Builder::new()
        .name("synthetic-audio".into())
        .spawn(move || {
            let sample_rate = config.stream.sample_rate;
            let block_size = config.stream.block_size;
            let base_dt = block_size as f64 / sample_rate as f64;
            let sleep_time = Duration::from_secs_f64(base_dt.max(0.001));

            let mut left_phase = 0.0f32;
            let mut right_phase = 0.0f32;
            let mut mod_phase = 0.0f32;

            while thread_running.load(Ordering::Relaxed) {
                let mut left = Vec::with_capacity(block_size);
                let mut right = Vec::with_capacity(block_size);

                for _ in 0..block_size {
                    let modulation = 0.55 + 0.45 * (mod_phase.sin() * 0.5 + 0.5);
                    let amp = config.synthetic.amplitude * modulation;
                    let left_sample = (left_phase.sin() * amp) + ((left_phase * 0.5).sin() * 0.18);
                    let right_sample = (right_phase.sin() * amp) + ((right_phase * 1.5).sin() * 0.12);

                    left.push(left_sample.clamp(-1.0, 1.0));
                    right.push(right_sample.clamp(-1.0, 1.0));

                    left_phase += TAU * config.synthetic.left_hz / sample_rate as f32;
                    right_phase += TAU * config.synthetic.right_hz / sample_rate as f32;
                    mod_phase += TAU * config.synthetic.modulation_hz / sample_rate as f32;

                    if left_phase > TAU {
                        left_phase -= TAU;
                    }
                    if right_phase > TAU {
                        right_phase -= TAU;
                    }
                    if mod_phase > TAU {
                        mod_phase -= TAU;
                    }
                }

                if tx
                    .send(AudioFrame {
                        timestamp: Instant::now(),
                        sample_rate,
                        left,
                        right,
                    })
                    .is_err()
                {
                    break;
                }

                thread::sleep(sleep_time);
            }
        })
        .map_err(|err| AudioError::StartFailed(err.to_string()))?;

    Ok(SourceControl::new(rx, move || {
        running.store(false, Ordering::Relaxed);
    }))
}
