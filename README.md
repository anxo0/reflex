<picture>
  <source media="(prefers-color-scheme: dark)" srcset="assets/banner-dark.svg">
  <img src="assets/banner-light.svg" alt="Reflex" width="1280">
</picture>

<p align="center">
  <a href="https://github.com/anxo0/reflex/releases/latest"><img src="assets/download-reflex-mirror.svg" alt="Download Reflex Mirror" height="64"></a>
</p>
<p align="center">
  <a href="https://github.com/anxo0/reflex/releases/latest/download/ReflexMirror-windows-x64-setup.exe"><img src="assets/download-windows.svg" alt="Reflex Mirror for Windows 10 and 11" height="40"></a>
  <a href="https://github.com/anxo0/reflex/releases/latest/download/ReflexMirror-macos-arm64"><img src="assets/download-macos.svg" alt="Reflex Mirror for macOS" height="40"></a>
  <a href="https://github.com/anxo0/reflex/releases/latest/download/ReflexMirror-linux-x64"><img src="assets/download-linux.svg" alt="Reflex Mirror for Linux (beta)" height="40"></a>
  <a href="https://github.com/anxo0/reflex/releases/latest/download/ReflexMirror-android.apk"><img src="assets/download-android.svg" alt="Reflex Mirror APK for Android" height="40"></a>
</p>

<p align="center">
  <a href="https://github.com/anxo0/reflex/releases/tag/reflex-desk-latest"><img src="assets/download-reflex-desk.svg" alt="Download Reflex Desk" height="64"></a>
</p>
<p align="center">
  <a href="https://github.com/anxo0/reflex/releases/download/reflex-desk-latest/ReflexDesk.exe"><img src="assets/download-windows.svg" alt="Reflex Desk for Windows 10 and 11" height="40"></a>
  <a href="https://github.com/anxo0/reflex/releases/download/reflex-desk-latest/ReflexDesk-linux-x64"><img src="assets/download-ubuntu.svg" alt="Reflex Desk for Ubuntu (beta)" height="40"></a>
</p>

<p align="center"><b>Reflex Mirror</b> mirrors and controls your phone on your PC. <b>Reflex Desk</b> is a remote desktop for Windows, Ubuntu and, in beta, macOS. It updates itself.</p>

**Free, open source, no time limits**: no accounts, no ads, no watermarks. Written in Rust.

- [Reflex Mirror](#reflex-mirror): your phone's screen on your PC
- [Reflex Desk](#reflex-desk): another PC's screen on yours

Website: [Reflex Desk, free remote desktop](https://www.soyjulian.dev/en/reflex-desk) · [Reflex Mirror, your phone on your PC](https://www.soyjulian.dev/en/reflex-mirror)  
En español: [Reflex Desk, escritorio remoto gratis](https://www.soyjulian.dev/reflex-desk) · [Reflex Mirror, el móvil en el PC](https://www.soyjulian.dev/reflex-mirror)

## Reflex Mirror

Mirror and control your phone's screen on your computer. Runs on Windows and macOS, and on Linux in beta: it is built and passes its tests on Ubuntu, but it has not been tried with a real phone there yet. Available in English and Spanish (it follows your system language and can be changed in Settings).

| You share | You see it on | What you can do |
|---|---|---|
| Android | Windows or Mac | See it, hear it and control it |
| iPhone or iPad | Windows or Mac | See it and hear it |
| Mac | Windows | See its screen |

| Way to connect | Status |
|---|---|
| Android with the Reflex app (APK), recommended | Available |
| Android over USB or Wi-Fi debugging | Available |
| Android with its own screen cast (Miracast, Windows only) | Beta |
| iPhone, iPad and Mac (AirPlay) | Experimental, see [docs/IPHONE.md](docs/IPHONE.md) |

### Features (Android)

With the APK and with USB or Wi-Fi debugging:

- Real-time screen mirroring (H.264)
- **Control with the mouse**: tap and swipe, plus Back, Home, Recents, notifications and screen lock
- **Phone audio on the PC** (Android 10+ with the APK, Android 11+ with debugging)
- The window is the phone itself, with a floating control bar you can hide
- Resize diagonally keeping the phone's shape, or with Ctrl + mouse wheel; the size is remembered
- **Screenshots** (PNG) and **recordings** (MP4, original quality, no re-encoding)
- Full screen (F11)

Only with USB or Wi-Fi debugging:

- **Type with the PC keyboard** and scroll with the mouse wheel
- Shared clipboard: Ctrl+C / Ctrl+V between PC and phone
- Up to 120 fps
- Volume and rotate buttons, and waking the screen
- Turn off the phone's screen while you keep mirroring
- Audio on the PC and the phone at once (Android 13+)
- Nothing to install on the phone

## Getting started with Reflex Mirror

1. Download Reflex Mirror for your system with the buttons above and open it. On Windows there is also a [portable version](https://github.com/anxo0/reflex/releases/latest/download/ReflexMirror-windows-x64-portable.zip), with nothing to install.
2. The first time, click **Download and start** (Google's adb and the scrcpy server, about 15 MB).
3. Connect the phone. On Android, the APK is the easiest way.

On macOS (Apple silicon) and Linux (x64) the download is the program itself, so it has to be allowed to run once. In a terminal, from the folder where it was saved:

```sh
chmod +x ReflexMirror-*
xattr -d com.apple.quarantine ReflexMirror-macos-arm64   # macOS only
```

### Android with the APK (recommended)

The easiest way, because you do not have to turn on the developer options. It works on Android 8 or newer.

1. Install the [APK](https://github.com/anxo0/reflex/releases/latest/download/ReflexMirror-android.apk) on the phone and open it, on the same Wi-Fi as your computer.
2. In Reflex Mirror, on the computer, open **From the phone**.
3. On the phone, pick your computer from the list, scan the QR code or type the code, and accept the prompt.

To control the phone from the computer, give the app the accessibility permission it asks for.

If you would rather not install anything on the phone, use Wi-Fi debugging or a cable. Both need the **Developer options**: on the phone, go to *Settings, About phone* and tap *Build number* 7 times.

### Wireless (Android 11+)

1. Connect the phone to the same Wi-Fi as your PC.
2. In *Developer options*, turn on *Wireless debugging*, open it and tap **Pair device with pairing code**.
3. In Reflex Mirror choose **Wireless** and type the 6-digit code. Done.

### With a cable

1. In *Developer options*, turn on *USB debugging*.
2. Plug in the cable, accept the prompt on the phone and click **Mirror**.

On Xiaomi, Redmi and POCO also enable *USB debugging (Security settings)* or touches will not work.

### iPhone, iPad and Mac

1. Connect the iPhone to the same Wi-Fi as your PC and open **iPhone / iPad** on Reflex Mirror's home screen: the AirPlay receiver starts (Windows asks for network access the first time).
2. On the iPhone: *Control Center, Screen Mirroring,* «Reflex».

The iPhone's sound plays on the PC and follows its volume. It can only be watched and heard: Apple does not allow controlling an iPhone from outside. Screenshots, recordings (video only for now) and full screen work as on Android.

You can also see a Mac's screen on a Windows PC, the same way: put both on the same Wi-Fi, open **iPhone / iPad** in Reflex Mirror and, on the Mac, choose *Control Center, Screen Mirroring,* «Reflex». You can only watch it, not control it.

If the sound stays on the iPhone, it chose another output: Bluetooth headphones, for example, or iOS 26's *Keep Audio with Headphones*. Apps with protected video (Netflix, Apple TV) show black: Apple does not send that video to any mirroring receiver.

### Updates

Reflex Mirror checks GitHub for a newer release when it opens and every 6 hours after that. When there is one, Home shows it. **Update** downloads the installer (or the portable zip), checks it against the SHA-256 that GitHub publishes for the file, installs it silently and opens Reflex Mirror again. On Linux and macOS it opens the release page instead. Set `REFLEX_NO_UPDATE=1` to turn the check off.

Only one Reflex Mirror runs at a time: opening it again brings the open window to the front. Otherwise two AirPlay receivers would show up on the iPhone.

### Controls

With the APK only the clicks and drags of this table reach the phone. The rest need USB or Wi-Fi debugging, except the last two rows, which always work.

| On the PC | On the phone |
|---|---|
| Left click / drag | Tap / swipe |
| Right click | Back (or wake the screen) |
| Middle click | Home |
| Mouse wheel | Scroll |
| Keyboard | Type (click the screen first) |
| Ctrl+V | Paste the PC clipboard on the phone |
| Ctrl+C | Copy the phone selection to the PC |
| Ctrl + mouse wheel | Make the phone bigger or smaller |
| F11 / Esc | Full screen / exit |

Screenshots are saved to `Pictures/Reflex` and recordings to `Videos/Reflex`.

## Reflex Desk

Free, open source remote desktop for Windows, Ubuntu and macOS (beta), and an alternative to AnyDesk: connect to someone else's PC with a code, with no account and no time limit. Windows, Ubuntu and macOS can connect to each other.

- **Windows 10 and 11**: download [`ReflexDesk.exe`](https://github.com/anxo0/reflex/releases/download/reflex-desk-latest/ReflexDesk.exe) and open it, nothing to install. The first time it adds itself to the Start menu, and it updates itself.
- **Ubuntu (beta)**: Ubuntu 24.04 or newer with its default desktop (GNOME). Download [`ReflexDesk-linux-x64`](https://github.com/anxo0/reflex/releases/download/reflex-desk-latest/ReflexDesk-linux-x64), allow it to run the first time and open it:

  ```sh
  chmod +x ReflexDesk-linux-x64
  ./ReflexDesk-linux-x64
  ```
- **macOS (beta)**: macOS 13 or newer on a Mac with Apple silicon. Download [`ReflexDesk-macos-arm64.dmg`](https://github.com/anxo0/reflex/releases/download/reflex-desk-latest/ReflexDesk-macos-arm64.dmg), open it and drag Reflex Desk to Applications. It updates itself. To let someone see or use your Mac, macOS asks you to allow *Screen Recording* and *Accessibility* in System Settings, and Reflex Desk takes you there.

  *En español:* macOS 13 o posterior en un Mac con chip de Apple. Descarga el `.dmg`, ábrelo y arrastra Reflex Desk a Aplicaciones. Se actualiza solo. Para que alguien vea o use tu Mac, macOS te pide permitir *Grabación de pantalla* y *Accesibilidad* en Ajustes del Sistema, y Reflex Desk te lleva hasta ahí.

What it does:

- **Your code**: every PC has a 9-digit code. Give it to whoever will connect.
- **Nobody gets in without you**: each connection asks first, and you decide whether they can use your mouse and keyboard and your clipboard. You can change it or cut at any time from the small panel that stays in a corner.
- **Your mouse comes first**: move yours and theirs stops working until yours has been still for 1.5 seconds.
- **English and Spanish**: it follows your system language, and you can change it in Settings.
- **You always know**: while someone is on your PC, a coloured frame around the screen says who. It is not sent in the image, so it does not get in their way. On Ubuntu there is no frame: the desktop itself shows that the screen is being shared.
- **Direct between the two PCs**: the image, mouse, keyboard and clipboard travel encrypted (WebRTC) from one PC to the other. The server only puts them in touch.
- **Low delay** (Windows): the graphics card handles the image at up to 60 frames per second (NVIDIA, Intel or AMD; not tested on AMD yet). If it can't, the processor takes over on its own.
- **Graphics card on Ubuntu** (experimental, off by default): sharing your screen can use the graphics card too, but this has not been tested on a real one yet. Turn it on in Settings, Display. It needs `gstreamer1.0-plugins-bad` and, on Intel or AMD, the video driver: if something is missing, that same page gives you the command to install it. If the card can't do it, the processor does the work.
- **Games** (Windows): when a game on the other PC captures the mouse, yours adapts by itself. Ctrl+Alt+Z releases it.
- **Sharp image**: H.264 that adapts to your connection, up to 2K without scaling down.
- **Several screens**: if the other PC has more than one, choose which one you see from the bar. The person in front decides which ones you can see, and can change it at any time.
- **Full keyboard**: with the session window in front, every key goes to the other PC, Windows key and Alt+Tab included. From a Mac, Command works as Ctrl and Command+Tab as Alt+Tab.
- **Shared clipboard**: copy on one PC, paste on the other.
- **Sound**: hear what plays on the other PC, if they allow it, and mute it from the bar.
- **Administrator windows** (Windows only): the person in front can grant administrator rights from their panel (Windows asks them first), so installers and admin tools can be used too. Their panel can never be clicked from the other PC, except to minimise it.
- **Full screen** with a bar that slides down when you move the mouse to the top.
- **Saved PCs** with their last picture, to connect again in one click.

### What goes through the server

Reflex Desk uses a small server, hosted on Cloudflare, only to put the two PCs in touch. Its code is in [`server/`](server).

- **What it does**: checks that each code belongs to its PC, says which PCs are online, passes on the connection request (with the name you show and the network addresses needed to connect) and limits abuse.
- **What it stores**: your 9-digit code, its public key, the date it was created and usage counters. Your IP address is used while you are connected, and kept for a while when a code is created, to limit abuse.
- **What never goes through it**: the image, sound, mouse, keyboard and clipboard. They travel encrypted, straight from one PC to the other, so the other PC can see your IP address.

Reflex Mirror has no server: your phone's screen goes straight to your PC.

Where everything is, how to test it and the known limits on each system: [docs/REFLEX_DESK.md](docs/REFLEX_DESK.md) (Spanish).

## Building

You need [Rust](https://rustup.rs) 1.88 or newer and a C/C++ compiler (on Windows, the Visual Studio Build Tools).

```sh
cargo build --release
```

The executable (`ReflexMirror`) ends up in `target/release/`. On Linux you also need the ALSA headers (`libasound2-dev`).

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
- `src/desk/`: Reflex Desk, its own program (see [docs/REFLEX_DESK.md](docs/REFLEX_DESK.md)). `server/`: the server that puts its two PCs in touch.
- `src/update.rs`: update check and install. `src/instance.rs`: single instance.

On the phone Reflex Mirror uses the [scrcpy](https://github.com/Genymobile/scrcpy) v5.0.1 server, downloaded from its official release and checked against its SHA-256. Everything on the PC side (interface, decoding, control, audio, recording) is Reflex Mirror's own code.

## Brand

Icon, colours, typography and voice are in the [brand manual](docs/marca/README.md) (Spanish).

## License

Copyright (C) 2026 anxo0.

[GPL-3.0-or-later](LICENSE): you can use, study, modify and share Reflex, as long as you keep the author's credit and any version you distribute stays open source under the same license. Third-party components are listed in [THIRD_PARTY.md](THIRD_PARTY.md).

Reflex is an independent project, not affiliated with Apowersoft, Apple, Google or Genymobile.
