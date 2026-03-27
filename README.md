# Oscilloscoptic

`oscilloscoptic` is a local desktop oscilloscope and spectrum analyzer for Windows system audio. The app is designed around stereo loopback capture for real-world use and synthetic input for development in environments like this VM where audio hardware is unavailable.

## MVP Scope

- Stereo waveform visualization
- Stereo FFT / spectrum visualization
- Synthetic source for local development and deterministic testing
- Pluggable audio-source layer for Windows WASAPI loopback capture
- Windows `.exe` packaging path

## Development Model

This repository is intentionally structured so most of the product can be built and tested without live audio hardware.

- `Synthetic` source: default for VM development
- `WavFile` source: planned deterministic regression source
- `WasapiLoopback` source: planned Windows system-audio backend

The rendering and analysis pipeline is shared across all inputs.

## Stack

- Rust
- `eframe` / `egui`
- `realfft`
- `crossbeam-channel`

## Local Build

You need a Rust toolchain installed on the build machine.

```bash
cargo run
```

On the current VM, `cargo` is not installed and no audio devices are present, so this repository has only been statically scaffolded here.

## Windows Packaging

Portable build:

```bash
cargo build --release
```

Installer options once the app stabilizes:

- `cargo wix`
- `cargo bundle`
- NSIS or WiX in CI

For broad distribution, plan on code signing. Unsigned Windows desktop apps will trigger SmartScreen warnings.

## Recommended Next Steps

1. Build and run the synthetic source locally to validate the UI and FFT pipeline.
2. Implement the Windows WASAPI loopback backend on a native Windows machine.
3. Add config persistence, logging, and diagnostics before sharing builds widely.
