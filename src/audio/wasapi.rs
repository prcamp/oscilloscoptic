use crate::audio::{AudioError, SourceConfig, SourceControl};

#[cfg(windows)]
pub fn start(_config: SourceConfig) -> Result<SourceControl, AudioError> {
    Err(AudioError::StartFailed(
        "WASAPI loopback backend is not implemented yet in this scaffold".to_string(),
    ))
}

#[cfg(not(windows))]
pub fn start(_config: SourceConfig) -> Result<SourceControl, AudioError> {
    Err(AudioError::StartFailed(
        "WASAPI loopback is only available on Windows".to_string(),
    ))
}
