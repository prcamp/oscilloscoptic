mod synthetic;
mod wasapi;

use crossbeam_channel::Receiver;
use std::time::Instant;
use thiserror::Error;

pub use synthetic::SyntheticConfig;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioSourceKind {
    Synthetic,
    WasapiLoopback,
}

impl AudioSourceKind {
    pub const ALL: [AudioSourceKind; 2] = [AudioSourceKind::Synthetic, AudioSourceKind::WasapiLoopback];

    pub fn label(self) -> &'static str {
        match self {
            AudioSourceKind::Synthetic => "Synthetic",
            AudioSourceKind::WasapiLoopback => "WASAPI Loopback",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AudioFrame {
    pub timestamp: Instant,
    pub sample_rate: u32,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
}

#[derive(Debug, Clone)]
pub struct StreamConfig {
    pub sample_rate: u32,
    pub block_size: usize,
}

impl Default for StreamConfig {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            block_size: 512,
        }
    }
}

#[derive(Debug, Clone)]
pub struct SourceConfig {
    pub stream: StreamConfig,
    pub synthetic: SyntheticConfig,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            stream: StreamConfig::default(),
            synthetic: SyntheticConfig::default(),
        }
    }
}

#[derive(Debug, Error)]
pub enum AudioError {
    #[error("audio source is already running")]
    AlreadyRunning,
    #[error("audio source is not running")]
    NotRunning,
    #[error("failed to start source: {0}")]
    StartFailed(String),
}

pub struct AudioEngine {
    kind: AudioSourceKind,
    config: SourceConfig,
    control: Option<SourceControl>,
}

impl AudioEngine {
    pub fn new(kind: AudioSourceKind, config: SourceConfig) -> Self {
        Self {
            kind,
            config,
            control: None,
        }
    }

    pub fn source_kind(&self) -> AudioSourceKind {
        self.kind
    }

    pub fn set_source_kind(&mut self, kind: AudioSourceKind) -> Result<(), AudioError> {
        if self.is_running() {
            return Err(AudioError::AlreadyRunning);
        }
        self.kind = kind;
        Ok(())
    }

    pub fn start(&mut self) -> Result<Receiver<AudioFrame>, AudioError> {
        if self.control.is_some() {
            return Err(AudioError::AlreadyRunning);
        }

        let control = match self.kind {
            AudioSourceKind::Synthetic => synthetic::start(self.config.clone())?,
            AudioSourceKind::WasapiLoopback => wasapi::start(self.config.clone())?,
        };

        let receiver = control.receiver.clone();
        self.control = Some(control);
        Ok(receiver)
    }

    pub fn stop(&mut self) -> Result<(), AudioError> {
        let mut control = self.control.take().ok_or(AudioError::NotRunning)?;
        control.stop();
        Ok(())
    }

    pub fn is_running(&self) -> bool {
        self.control.is_some()
    }
}

pub struct SourceControl {
    receiver: Receiver<AudioFrame>,
    stop: Option<Box<dyn FnMut() + Send>>,
}

impl SourceControl {
    pub fn new(receiver: Receiver<AudioFrame>, stop: impl FnMut() + Send + 'static) -> Self {
        Self {
            receiver,
            stop: Some(Box::new(stop)),
        }
    }

    fn stop(&mut self) {
        if let Some(mut stop) = self.stop.take() {
            stop();
        }
    }
}
