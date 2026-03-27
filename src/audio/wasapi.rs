use crate::audio::{AudioError, AudioFrame, SourceConfig, SourceControl};

#[cfg(windows)]
use crossbeam_channel::{bounded, Sender};
#[cfg(windows)]
use std::slice;
#[cfg(windows)]
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
#[cfg(windows)]
use std::thread;
#[cfg(windows)]
use std::time::{Duration, Instant};

#[cfg(windows)]
use windows::core::GUID;
#[cfg(windows)]
use windows::Win32::Media::Audio::{
    IAudioCaptureClient, IAudioClient, IMMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK,
    MMDeviceEnumerator, eConsole, eRender,
};
#[cfg(windows)]
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
};

#[cfg(windows)]
const WAVE_FORMAT_PCM: u16 = 0x0001;
#[cfg(windows)]
const WAVE_FORMAT_IEEE_FLOAT: u16 = 0x0003;
#[cfg(windows)]
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xfffe;

#[cfg(windows)]
const KSDATAFORMAT_SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
#[cfg(windows)]
const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: GUID =
    GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);

#[cfg(windows)]
pub fn start(config: SourceConfig) -> Result<SourceControl, AudioError> {
    let (tx, rx) = bounded::<AudioFrame>(8);
    let (ready_tx, ready_rx) = bounded::<Result<(), String>>(1);
    let running = Arc::new(AtomicBool::new(true));
    let thread_running = Arc::clone(&running);

    let join = thread::Builder::new()
        .name("wasapi-loopback".into())
        .spawn(move || {
            let _ = capture_loop(config, tx, thread_running, ready_tx);
        })
        .map_err(|err| AudioError::StartFailed(err.to_string()))?;

    let mut join = Some(join);

    match ready_rx.recv() {
        Ok(Ok(())) => Ok(SourceControl::new(rx, move || {
            running.store(false, Ordering::Relaxed);
            if let Some(join) = join.take() {
                let _ = join.join();
            }
        })),
        Ok(Err(err)) => {
            running.store(false, Ordering::Relaxed);
            if let Some(join) = join.take() {
                let _ = join.join();
            }
            Err(AudioError::StartFailed(err))
        }
        Err(err) => {
            running.store(false, Ordering::Relaxed);
            if let Some(join) = join.take() {
                let _ = join.join();
            }
            Err(AudioError::StartFailed(err.to_string()))
        }
    }
}

#[cfg(windows)]
fn capture_loop(
    config: SourceConfig,
    tx: Sender<AudioFrame>,
    running: Arc<AtomicBool>,
    ready_tx: Sender<Result<(), String>>,
) -> Result<(), AudioError> {
    unsafe {
        CoInitializeEx(None, COINIT_MULTITHREADED)
            .ok()
            .map_err(windows_error("failed to initialize COM"))?;
    }
    let _com_guard = ComGuard;

    let setup = (|| -> Result<(IAudioClient, IAudioCaptureClient, CaptureFormat, Duration), AudioError> {
        let enumerator: IMMDeviceEnumerator = unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(windows_error("failed to create MMDeviceEnumerator"))?
        };

        let device = unsafe {
            enumerator
                .GetDefaultAudioEndpoint(eRender, eConsole)
                .map_err(windows_error("failed to resolve the default output device"))?
        };

        let audio_client: IAudioClient = unsafe {
            device
                .Activate(CLSCTX_ALL, None)
                .map_err(windows_error("failed to activate the WASAPI audio client"))?
        };

        let mix_format_ptr = unsafe {
            audio_client
                .GetMixFormat()
                .map_err(windows_error("failed to query the device mix format"))?
        };
        let mix_format = unsafe { CaptureFormat::from_wave_format(mix_format_ptr) }?;

        let device_period = unsafe {
            let mut default_period = 0i64;
            let mut minimum_period = 0i64;
            audio_client
                .GetDevicePeriod(Some(&mut default_period), Some(&mut minimum_period))
                .map_err(windows_error("failed to query the device period"))?;
            default_period.max(100_000)
        };

        let initialize_result = unsafe {
            audio_client.Initialize(
                AUDCLNT_SHAREMODE_SHARED,
                AUDCLNT_STREAMFLAGS_LOOPBACK,
                device_period,
                0,
                mix_format_ptr,
                None,
            )
        };

        unsafe {
            CoTaskMemFree(Some(mix_format_ptr.cast()));
        }

        initialize_result.map_err(windows_error("failed to initialize loopback capture"))?;

        let capture_client = unsafe {
            audio_client
                .GetService::<IAudioCaptureClient>()
                .map_err(windows_error("failed to acquire IAudioCaptureClient"))?
        };

        unsafe {
            audio_client
                .Start()
                .map_err(windows_error("failed to start loopback capture"))?;
        }

        Ok((
            audio_client,
            capture_client,
            mix_format,
            hns_to_duration(device_period).max(Duration::from_millis(5)),
        ))
    })();

    let (audio_client, capture_client, mix_format, poll_sleep) = match setup {
        Ok(parts) => {
            let _ = ready_tx.send(Ok(()));
            parts
        }
        Err(err) => {
            let message = err.to_string();
            let _ = ready_tx.send(Err(message.clone()));
            return Err(AudioError::StartFailed(message));
        }
    };
    let _client_guard = AudioClientGuard(audio_client.clone());
    let mut left_block = Vec::with_capacity(config.stream.block_size);
    let mut right_block = Vec::with_capacity(config.stream.block_size);

    while running.load(Ordering::Relaxed) {
        let mut packet_frames = unsafe {
            capture_client
                .GetNextPacketSize()
                .map_err(windows_error("failed to read loopback packet size"))?
        };

        if packet_frames == 0 {
            thread::sleep(poll_sleep);
            continue;
        }

        while packet_frames > 0 {
            unsafe {
                pull_packet(
                    &capture_client,
                    &mix_format,
                    &mut left_block,
                    &mut right_block,
                    config.stream.block_size,
                    &tx,
                )?;
            }

            packet_frames = unsafe {
                capture_client
                    .GetNextPacketSize()
                    .map_err(windows_error("failed to read loopback packet size"))?
            };
        }
    }

    Ok(())
}

#[cfg(windows)]
unsafe fn pull_packet(
    capture_client: &IAudioCaptureClient,
    format: &CaptureFormat,
    left_block: &mut Vec<f32>,
    right_block: &mut Vec<f32>,
    block_size: usize,
    tx: &Sender<AudioFrame>,
) -> Result<(), AudioError> {
    let mut data = std::ptr::null_mut();
    let mut frames = 0u32;
    let mut flags = 0u32;

    capture_client
        .GetBuffer(&mut data, &mut frames, &mut flags, None, None)
        .map_err(windows_error("failed to read loopback audio buffer"))?;

    let release = BufferRelease {
        capture_client,
        frames,
    };

    if frames == 0 {
        drop(release);
        return Ok(());
    }

    if (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null() {
        for _ in 0..frames as usize {
            push_stereo_sample(left_block, right_block, 0.0, 0.0, block_size, format.sample_rate, tx)?;
        }
        drop(release);
        return Ok(());
    }

    let bytes = slice::from_raw_parts(data.cast::<u8>(), frames as usize * format.block_align);
    for frame_idx in 0..frames as usize {
        let frame_offset = frame_idx * format.block_align;
        let frame = &bytes[frame_offset..frame_offset + format.block_align];

        let left = format.decode_channel(frame, 0);
        let right = if format.channels > 1 {
            format.decode_channel(frame, 1)
        } else {
            left
        };

        push_stereo_sample(left_block, right_block, left, right, block_size, format.sample_rate, tx)?;
    }

    drop(release);
    Ok(())
}

#[cfg(windows)]
fn push_stereo_sample(
    left_block: &mut Vec<f32>,
    right_block: &mut Vec<f32>,
    left: f32,
    right: f32,
    block_size: usize,
    sample_rate: u32,
    tx: &Sender<AudioFrame>,
) -> Result<(), AudioError> {
    left_block.push(left);
    right_block.push(right);

    if left_block.len() >= block_size {
        let left = std::mem::take(left_block);
        let right = std::mem::take(right_block);

        tx.send(AudioFrame {
            timestamp: Instant::now(),
            sample_rate,
            left,
            right,
        })
        .map_err(|err| AudioError::StartFailed(err.to_string()))?;

        left_block.reserve(block_size);
        right_block.reserve(block_size);
    }

    Ok(())
}

#[cfg(windows)]
#[derive(Clone, Copy)]
struct CaptureFormat {
    sample_rate: u32,
    channels: usize,
    block_align: usize,
    sample: SampleKind,
}

#[cfg(windows)]
#[derive(Clone, Copy)]
enum SampleKind {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
}

#[cfg(windows)]
impl CaptureFormat {
    unsafe fn from_wave_format(ptr: *const WAVEFORMATEX) -> Result<Self, AudioError> {
        let format = ptr.read_unaligned();
        let sample = match format.wFormatTag {
            WAVE_FORMAT_IEEE_FLOAT => SampleKind::Float32,
            WAVE_FORMAT_PCM => pcm_kind(format.wBitsPerSample)?,
            WAVE_FORMAT_EXTENSIBLE => {
                let extensible = ptr.cast::<WAVEFORMATEXTENSIBLE>().read_unaligned();
                let sub_format = extensible.SubFormat;
                if sub_format == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT {
                    SampleKind::Float32
                } else if sub_format == KSDATAFORMAT_SUBTYPE_PCM {
                    pcm_kind(extensible.Format.wBitsPerSample)?
                } else {
                    return Err(AudioError::StartFailed(format!(
                        "unsupported loopback sample subtype: {:?}",
                        sub_format
                    )));
                }
            }
            other => {
                return Err(AudioError::StartFailed(format!(
                    "unsupported loopback format tag: {other:#06x}"
                )));
            }
        };

        let channels = format.nChannels.max(1) as usize;
        let block_align = usize::from(format.nBlockAlign.max(channels as u16));

        Ok(Self {
            sample_rate: format.nSamplesPerSec,
            channels,
            block_align,
            sample,
        })
    }

    fn decode_channel(&self, frame: &[u8], channel: usize) -> f32 {
        let channel = channel.min(self.channels.saturating_sub(1));
        let bytes_per_sample = self.block_align / self.channels.max(1);
        let start = channel * bytes_per_sample;
        let sample = &frame[start..start + bytes_per_sample];

        let value = match self.sample {
            SampleKind::Float32 => {
                let bytes: [u8; 4] = sample[..4].try_into().unwrap();
                f32::from_le_bytes(bytes)
            }
            SampleKind::Pcm16 => {
                let bytes: [u8; 2] = sample[..2].try_into().unwrap();
                i16::from_le_bytes(bytes) as f32 / i16::MAX as f32
            }
            SampleKind::Pcm24 => {
                let raw = ((sample[2] as i32) << 24)
                    | ((sample[1] as i32) << 16)
                    | ((sample[0] as i32) << 8);
                (raw >> 8) as f32 / 8_388_608.0
            }
            SampleKind::Pcm32 => {
                let bytes: [u8; 4] = sample[..4].try_into().unwrap();
                i32::from_le_bytes(bytes) as f32 / i32::MAX as f32
            }
        };

        value.clamp(-1.0, 1.0)
    }
}

#[cfg(windows)]
fn pcm_kind(bits_per_sample: u16) -> Result<SampleKind, AudioError> {
    match bits_per_sample {
        16 => Ok(SampleKind::Pcm16),
        24 => Ok(SampleKind::Pcm24),
        32 => Ok(SampleKind::Pcm32),
        other => Err(AudioError::StartFailed(format!(
            "unsupported PCM loopback bit depth: {other}"
        ))),
    }
}

#[cfg(windows)]
fn hns_to_duration(value: i64) -> Duration {
    if value <= 0 {
        Duration::from_millis(10)
    } else {
        Duration::from_nanos((value as u64) * 100)
    }
}

#[cfg(windows)]
fn windows_error(context: &'static str) -> impl FnOnce(windows::core::Error) -> AudioError {
    move |err| AudioError::StartFailed(format!("{context}: {err}"))
}

#[cfg(windows)]
struct ComGuard;

#[cfg(windows)]
impl Drop for ComGuard {
    fn drop(&mut self) {
        unsafe {
            CoUninitialize();
        }
    }
}

#[cfg(windows)]
struct AudioClientGuard(IAudioClient);

#[cfg(windows)]
impl Drop for AudioClientGuard {
    fn drop(&mut self) {
        unsafe {
            let _ = self.0.Stop();
        }
    }
}

#[cfg(windows)]
struct BufferRelease<'a> {
    capture_client: &'a IAudioCaptureClient,
    frames: u32,
}

#[cfg(windows)]
impl Drop for BufferRelease<'_> {
    fn drop(&mut self) {
        unsafe {
            let _ = self.capture_client.ReleaseBuffer(self.frames);
        }
    }
}

#[cfg(not(windows))]
pub fn start(_config: SourceConfig) -> Result<SourceControl, AudioError> {
    Err(AudioError::StartFailed(
        "WASAPI loopback is only available on Windows".to_string(),
    ))
}
