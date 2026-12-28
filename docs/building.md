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

- `apps/mirror/adb.rs`: device list, Wi-Fi, pairing, network discovery and tunnel.
- `apps/mirror/android/`: server startup and binary protocol (video, audio and control).
- `apps/mirror/video.rs`: H.264 decoding (Windows Media Foundation, GPU first; OpenH264 as fallback).
- `shared/mf_h264.rs`: the Media Foundation decoder (Direct3D 11 when the GPU can, low latency).
- `apps/mirror/audio.rs`: audio playback with cpal.
- `apps/mirror/recorder.rs`: MP4 recording.
- `src/iphone/`: AirPlay receiver (mDNS, RTSP, pairing, FairPlay, encrypted video and AAC-ELD audio with its own decoder).
- `apps/mirror/app.rs`: user interface. `shared/i18n.rs`: languages. `apps/mirror/window.rs`: borderless window on Windows.
- `apps/desk/`: Reflex Desk, its own program (see [docs/REFLEX_DESK.md](REFLEX_DESK.md)). `apps/desk/server/`: the server that puts its two PCs in touch.
- `shared/update.rs`: update check and install. `shared/instance.rs`: single instance.

On the phone Reflex Mirror uses the [scrcpy](https://github.com/Genymobile/scrcpy) v5.0.1 server, downloaded from its official release and checked against its SHA-256. Everything on the PC side (interface, decoding, control, audio, recording) is Reflex Mirror's own code.
