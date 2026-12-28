[← All Reflex apps](../README.md)

# Building Reflex

You need [Rust](https://rustup.rs) 1.88 or newer and a C/C++ compiler (on Windows, the Visual Studio Build Tools).

```sh
cargo build --release
```

The two programs (`ReflexMirror` and `ReflexDesk`) end up in `target/release/`. On Linux you also need the ALSA headers (`libasound2-dev`).

Tests: `cargo test` (some use `ffmpeg`, if installed, to generate real H.264 video).

## How it works

```
┌──────────── PC (Reflex Mirror, Rust) ─────┐        ┌────── Android ──────┐
│ egui  ←  OpenH264  ←  video socket  ←─────┼─ adb ──┼── scrcpy-server     │
│ cpal  ←  PCM 48 kHz ← audio socket  ←─────┼ tunnel ┼── (MediaCodec,      │
│ mouse/keyboard → control socket ──────────┼───────→┼──  AudioRecord,     │
└───────────────────────────────────────────┘        │    InputManager)    │
                                                     └─────────────────────┘
```

- `src/adb.rs`: device list, Wi-Fi, pairing, network discovery and tunnel.
- `src/android/`: server startup and binary protocol (video, audio and control).
- `src/video.rs`: H.264 decoding (Windows Media Foundation, GPU first; OpenH264 as fallback).
- `src/mf_h264.rs`: the Media Foundation decoder (Direct3D 11 when the GPU can, low latency).
- `src/audio.rs`: audio playback with cpal.
- `src/recorder.rs`: MP4 recording.
- `src/iphone/`: AirPlay receiver (mDNS, RTSP, pairing, FairPlay, encrypted video and AAC-ELD audio with its own decoder).
- `src/app.rs`: user interface. `src/i18n.rs`: languages. `src/window.rs`: borderless window on Windows.
- `src/desk/`: Reflex Desk, its own program (see [docs/REFLEX_DESK.md](REFLEX_DESK.md)). `server/`: the server that puts its two PCs in touch.
- `src/update.rs`: update check and install. `src/instance.rs`: single instance.

On the phone Reflex Mirror uses the [scrcpy](https://github.com/Genymobile/scrcpy) v5.0.1 server, downloaded from its official release and checked against its SHA-256. Everything on the PC side (interface, decoding, control, audio, recording) is Reflex Mirror's own code.
