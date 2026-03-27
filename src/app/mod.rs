use crate::audio::{AudioEngine, AudioFrame, AudioSourceKind, SourceConfig};
use crossbeam_channel::Receiver;
use eframe::egui::{self, Color32, RichText};
use egui_plot::{Legend, Line, Plot, PlotPoints};
use realfft::RealFftPlanner;
use std::collections::VecDeque;
use std::time::{Duration, Instant};

const MAX_VISIBLE_SECONDS: f32 = 4.0;

pub struct OscilloscopticApp {
    engine: AudioEngine,
    frame_rx: Option<Receiver<AudioFrame>>,
    analysis: AnalysisBuffer,
    ui: UiState,
    last_error: Option<String>,
}

impl OscilloscopticApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let mut app = Self {
            engine: AudioEngine::new(Self::default_audio_source(), SourceConfig::default()),
            frame_rx: None,
            analysis: AnalysisBuffer::new(48_000, MAX_VISIBLE_SECONDS),
            ui: UiState::default(),
            last_error: None,
        };
        app.start_stream();
        app
    }

    fn start_stream(&mut self) {
        self.last_error = None;
        match self.engine.start() {
            Ok(rx) => {
                self.frame_rx = Some(rx);
            }
            Err(err) => {
                self.last_error = Some(err.to_string());
            }
        }
    }

    fn stop_stream(&mut self) {
        self.last_error = None;
        if let Err(err) = self.engine.stop() {
            self.last_error = Some(err.to_string());
        }
        self.frame_rx = None;
    }

    fn restart_stream(&mut self) {
        if self.engine.is_running() {
            self.stop_stream();
        }
        self.start_stream();
    }

    fn pump_audio(&mut self) {
        if self.ui.freeze {
            return;
        }

        if let Some(rx) = &self.frame_rx {
            while let Ok(frame) = rx.try_recv() {
                self.analysis.push_frame(frame);
            }
        }
    }

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.heading("Oscilloscoptic");
                ui.separator();

                egui::ComboBox::from_id_salt("source_kind")
                    .selected_text(self.engine.source_kind().label())
                    .show_ui(ui, |ui| {
                        for kind in AudioSourceKind::ALL {
                            let selected = kind == self.engine.source_kind();
                            if ui.selectable_label(selected, kind.label()).clicked() {
                                if let Err(err) = self.engine.set_source_kind(kind) {
                                    self.last_error = Some(err.to_string());
                                }
                            }
                        }
                    });

                let button_label = if self.engine.is_running() { "Stop" } else { "Start" };
                if ui.button(button_label).clicked() {
                    if self.engine.is_running() {
                        self.stop_stream();
                    } else {
                        self.start_stream();
                    }
                }

                if ui.button("Restart").clicked() {
                    self.restart_stream();
                }

                ui.checkbox(&mut self.ui.freeze, "Freeze");
                ui.separator();
                ui.label(format!("Source: {}", self.engine.source_kind().label()));
                ui.label(format!("Sample Rate: {} Hz", self.analysis.sample_rate));
                ui.label(format!("Buffered: {:.2} s", self.analysis.buffered_seconds()));
                ui.label(format!("Signal Age: {} ms", self.analysis.signal_age_ms()));

                if let Some(err) = &self.last_error {
                    ui.separator();
                    ui.colored_label(Color32::from_rgb(255, 120, 96), err);
                }
            });
            ui.add_space(4.0);
        });
    }

    fn controls_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(280.0)
            .show(ctx, |ui| {
                ui.heading("Controls");
                ui.add_space(8.0);

                ui.label("Waveform Gain");
                ui.add(egui::Slider::new(&mut self.ui.waveform_gain, 0.25..=4.0).logarithmic(true));

                ui.label("Timebase (ms)");
                ui.add(egui::Slider::new(&mut self.ui.time_window_ms, 10.0..=750.0));

                ui.label("FFT Size");
                egui::ComboBox::from_id_salt("fft_size")
                    .selected_text(self.ui.fft_size.to_string())
                    .show_ui(ui, |ui| {
                        for size in [512, 1024, 2048, 4096, 8192] {
                            ui.selectable_value(&mut self.ui.fft_size, size, size.to_string());
                        }
                    });

                ui.label("FFT Smoothing");
                ui.add(egui::Slider::new(&mut self.ui.fft_smoothing, 0.0..=0.98));

                ui.label("Channel View");
                egui::ComboBox::from_id_salt("channel_view")
                    .selected_text(self.ui.channel_mode.label())
                    .show_ui(ui, |ui| {
                        for mode in ChannelMode::ALL {
                            ui.selectable_value(&mut self.ui.channel_mode, mode, mode.label());
                        }
                    });

                ui.separator();
                ui.label(RichText::new("Development notes").strong());
                ui.label("WASAPI loopback captures the default Windows output device in shared mode.");
                ui.label("Synthetic remains available for deterministic testing and UI validation.");
                ui.label("FFT work happens on the UI thread from buffered samples, not in the audio callback.");
            });
    }

    fn default_audio_source() -> AudioSourceKind {
        #[cfg(windows)]
        {
            AudioSourceKind::WasapiLoopback
        }

        #[cfg(not(windows))]
        {
            AudioSourceKind::Synthetic
        }
    }

    fn waveform_panel(&self, ui: &mut egui::Ui) {
        let points = self
            .analysis
            .waveform_points(self.ui.time_window_ms / 1000.0, self.ui.waveform_gain, self.ui.channel_mode);

        Plot::new("waveform_plot")
            .legend(Legend::default())
            .height(260.0)
            .allow_scroll(false)
            .allow_zoom(false)
            .include_y(-1.1)
            .include_y(1.1)
            .show(ui, |plot_ui| {
                if let Some(left) = points.left {
                    plot_ui.line(Line::new(left).name("Left").color(Color32::from_rgb(121, 193, 255)));
                }
                if let Some(right) = points.right {
                    plot_ui.line(Line::new(right).name("Right").color(Color32::from_rgb(255, 168, 99)));
                }
                if let Some(mid) = points.mid {
                    plot_ui.line(Line::new(mid).name("Mid").color(Color32::from_rgb(171, 255, 163)));
                }
                if let Some(side) = points.side {
                    plot_ui.line(Line::new(side).name("Side").color(Color32::from_rgb(255, 120, 176)));
                }
            });
    }

    fn spectrum_panel(&mut self, ui: &mut egui::Ui) {
        let spectrum = self.analysis.compute_spectrum(self.ui.fft_size, self.ui.fft_smoothing, self.ui.channel_mode);

        Plot::new("spectrum_plot")
            .legend(Legend::default())
            .height(320.0)
            .allow_scroll(false)
            .allow_zoom(false)
            .show(ui, |plot_ui| {
                if let Some(left) = spectrum.left {
                    plot_ui.line(Line::new(left).name("Left").color(Color32::from_rgb(121, 193, 255)));
                }
                if let Some(right) = spectrum.right {
                    plot_ui.line(Line::new(right).name("Right").color(Color32::from_rgb(255, 168, 99)));
                }
                if let Some(mid) = spectrum.mid {
                    plot_ui.line(Line::new(mid).name("Mid").color(Color32::from_rgb(171, 255, 163)));
                }
                if let Some(side) = spectrum.side {
                    plot_ui.line(Line::new(side).name("Side").color(Color32::from_rgb(255, 120, 176)));
                }
            });
    }
}

impl eframe::App for OscilloscopticApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.pump_audio();
        self.top_bar(ctx);
        self.controls_panel(ctx);

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Waveform");
            self.waveform_panel(ui);
            ui.add_space(12.0);
            ui.heading("Spectrum");
            self.spectrum_panel(ui);
        });

        ctx.request_repaint_after(Duration::from_millis(16));
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ChannelMode {
    Stereo,
    MidSide,
    Both,
}

impl ChannelMode {
    const ALL: [ChannelMode; 3] = [ChannelMode::Stereo, ChannelMode::MidSide, ChannelMode::Both];

    fn label(self) -> &'static str {
        match self {
            ChannelMode::Stereo => "Stereo",
            ChannelMode::MidSide => "Mid/Side",
            ChannelMode::Both => "Stereo + Mid/Side",
        }
    }
}

struct UiState {
    waveform_gain: f32,
    time_window_ms: f32,
    fft_size: usize,
    fft_smoothing: f32,
    channel_mode: ChannelMode,
    freeze: bool,
}

impl Default for UiState {
    fn default() -> Self {
        Self {
            waveform_gain: 1.0,
            time_window_ms: 120.0,
            fft_size: 2048,
            fft_smoothing: 0.75,
            channel_mode: ChannelMode::Both,
            freeze: false,
        }
    }
}

struct ChannelPlots {
    left: Option<PlotPoints<'static>>,
    right: Option<PlotPoints<'static>>,
    mid: Option<PlotPoints<'static>>,
    side: Option<PlotPoints<'static>>,
}

struct AnalysisBuffer {
    sample_rate: u32,
    max_samples: usize,
    left: VecDeque<f32>,
    right: VecDeque<f32>,
    last_frame_at: Option<Instant>,
    smoothed_left_fft: Vec<f32>,
    smoothed_right_fft: Vec<f32>,
    smoothed_mid_fft: Vec<f32>,
    smoothed_side_fft: Vec<f32>,
}

impl AnalysisBuffer {
    fn new(sample_rate: u32, max_seconds: f32) -> Self {
        let max_samples = (sample_rate as f32 * max_seconds).round() as usize;
        Self {
            sample_rate,
            max_samples,
            left: VecDeque::with_capacity(max_samples),
            right: VecDeque::with_capacity(max_samples),
            last_frame_at: None,
            smoothed_left_fft: Vec::new(),
            smoothed_right_fft: Vec::new(),
            smoothed_mid_fft: Vec::new(),
            smoothed_side_fft: Vec::new(),
        }
    }

    fn push_frame(&mut self, frame: AudioFrame) {
        if frame.sample_rate != self.sample_rate {
            self.sample_rate = frame.sample_rate;
            self.max_samples = (self.sample_rate as f32 * MAX_VISIBLE_SECONDS).round() as usize;
            self.left = VecDeque::with_capacity(self.max_samples);
            self.right = VecDeque::with_capacity(self.max_samples);
            self.smoothed_left_fft.clear();
            self.smoothed_right_fft.clear();
            self.smoothed_mid_fft.clear();
            self.smoothed_side_fft.clear();
        }

        self.last_frame_at = Some(frame.timestamp);
        for (l, r) in frame.left.into_iter().zip(frame.right.into_iter()) {
            if self.left.len() >= self.max_samples {
                self.left.pop_front();
            }
            if self.right.len() >= self.max_samples {
                self.right.pop_front();
            }
            self.left.push_back(l);
            self.right.push_back(r);
        }
    }

    fn buffered_seconds(&self) -> f32 {
        self.left.len() as f32 / self.sample_rate.max(1) as f32
    }

    fn signal_age_ms(&self) -> u128 {
        self.last_frame_at
            .map(|instant| instant.elapsed().as_millis())
            .unwrap_or(0)
    }

    fn waveform_points(&self, seconds: f32, gain: f32, mode: ChannelMode) -> ChannelPlots {
        let requested = (seconds * self.sample_rate as f32).round().max(64.0) as usize;
        let left = self.tail_samples(&self.left, requested);
        let right = self.tail_samples(&self.right, requested);
        let (mid, side) = mid_side(&left, &right);

        ChannelPlots {
            left: matches!(mode, ChannelMode::Stereo | ChannelMode::Both).then(|| to_time_plot(&left, self.sample_rate, gain)),
            right: matches!(mode, ChannelMode::Stereo | ChannelMode::Both).then(|| to_time_plot(&right, self.sample_rate, gain)),
            mid: matches!(mode, ChannelMode::MidSide | ChannelMode::Both).then(|| to_time_plot(&mid, self.sample_rate, gain)),
            side: matches!(mode, ChannelMode::MidSide | ChannelMode::Both).then(|| to_time_plot(&side, self.sample_rate, gain)),
        }
    }

    fn compute_spectrum(&mut self, fft_size: usize, smoothing: f32, mode: ChannelMode) -> ChannelPlots {
        let left = self.tail_samples(&self.left, fft_size);
        let right = self.tail_samples(&self.right, fft_size);
        let (mid, side) = mid_side(&left, &right);

        let left_fft = smooth_into(&mut self.smoothed_left_fft, compute_fft_db(&left, self.sample_rate), smoothing);
        let right_fft = smooth_into(&mut self.smoothed_right_fft, compute_fft_db(&right, self.sample_rate), smoothing);
        let mid_fft = smooth_into(&mut self.smoothed_mid_fft, compute_fft_db(&mid, self.sample_rate), smoothing);
        let side_fft = smooth_into(&mut self.smoothed_side_fft, compute_fft_db(&side, self.sample_rate), smoothing);

        ChannelPlots {
            left: matches!(mode, ChannelMode::Stereo | ChannelMode::Both).then(|| to_freq_plot(&left_fft)),
            right: matches!(mode, ChannelMode::Stereo | ChannelMode::Both).then(|| to_freq_plot(&right_fft)),
            mid: matches!(mode, ChannelMode::MidSide | ChannelMode::Both).then(|| to_freq_plot(&mid_fft)),
            side: matches!(mode, ChannelMode::MidSide | ChannelMode::Both).then(|| to_freq_plot(&side_fft)),
        }
    }

    fn tail_samples(&self, data: &VecDeque<f32>, count: usize) -> Vec<f32> {
        let len = data.len();
        let start = len.saturating_sub(count);
        data.iter().skip(start).copied().collect()
    }
}

fn mid_side(left: &[f32], right: &[f32]) -> (Vec<f32>, Vec<f32>) {
    let mut mid = Vec::with_capacity(left.len().min(right.len()));
    let mut side = Vec::with_capacity(left.len().min(right.len()));

    for (l, r) in left.iter().zip(right.iter()) {
        mid.push((l + r) * 0.5);
        side.push((l - r) * 0.5);
    }

    (mid, side)
}

fn to_time_plot(samples: &[f32], sample_rate: u32, gain: f32) -> PlotPoints<'static> {
    let mut points = Vec::with_capacity(samples.len());
    for (idx, sample) in samples.iter().enumerate() {
        let t = idx as f64 / sample_rate.max(1) as f64;
        points.push([t, (*sample * gain).clamp(-1.2, 1.2) as f64]);
    }
    PlotPoints::new(points)
}

fn compute_fft_db(samples: &[f32], sample_rate: u32) -> Vec<[f64; 2]> {
    if samples.is_empty() {
        return Vec::new();
    }

    let size = samples.len().next_power_of_two().max(64);
    let mut planner = RealFftPlanner::<f32>::new();
    let r2c = planner.plan_fft_forward(size);
    let mut input = vec![0.0f32; size];

    for (idx, sample) in samples.iter().enumerate().take(size) {
        let window = 0.5 - 0.5 * ((2.0 * std::f32::consts::PI * idx as f32) / size as f32).cos();
        input[idx] = sample * window;
    }

    let mut spectrum = r2c.make_output_vec();
    if r2c.process(&mut input, &mut spectrum).is_err() {
        return Vec::new();
    }

    spectrum
        .into_iter()
        .enumerate()
        .map(|(idx, bin)| {
            let frequency = idx as f64 * sample_rate as f64 / size as f64;
            let magnitude = (bin.norm() / size as f32).max(1e-6);
            let db = 20.0 * magnitude.log10();
            [frequency, db as f64]
        })
        .collect()
}

fn smooth_into(target: &mut Vec<f32>, points: Vec<[f64; 2]>, smoothing: f32) -> Vec<[f64; 2]> {
    if target.len() != points.len() {
        target.clear();
        target.resize(points.len(), -120.0);
    }

    points
        .into_iter()
        .enumerate()
        .map(|(idx, [freq, db])| {
            let current = db as f32;
            target[idx] = (target[idx] * smoothing) + (current * (1.0 - smoothing));
            [freq, target[idx] as f64]
        })
        .collect()
}

fn to_freq_plot(points: &[[f64; 2]]) -> PlotPoints<'static> {
    PlotPoints::new(points.to_vec())
}
