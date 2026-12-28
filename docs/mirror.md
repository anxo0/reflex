[← All Reflex apps](../README.md)

# Reflex Mirror

Mirror and control your phone's screen on your computer. Runs on Windows and macOS, and on Linux in beta: it is built and passes its tests on Ubuntu, but it has not been tried with a real phone there yet. Available in English and Spanish (it follows your system language and can be changed in Settings).

| You share | You see it on | What you can do |
|---|---|---|
| Android | Windows or Mac | See it, hear it and control it |
| iPhone or iPad | Windows or Mac | See it and hear it |
| Mac | Windows | See its screen |

| Way to connect | Status |
|---|---|
| Android with the Reflex Mirror app (APK), recommended | Available |
| Android over USB or Wi-Fi debugging | Available |
| Android with its own screen cast (Miracast, Windows only) | Beta |
| iPhone, iPad and Mac (AirPlay) | Experimental, see [docs/IPHONE.md](IPHONE.md) |

## Features (Android)

With the APK and with USB or Wi-Fi debugging:

- Real-time screen mirroring (H.264)
- **Phone audio on the PC** (Android 10+ with the APK, Android 11+ with debugging)
- The window is the phone itself, with a floating control bar you can hide
- Resize diagonally keeping the phone's shape, or with Ctrl + mouse wheel; the size is remembered
- **Screenshots** (PNG) and **recordings** (MP4, original quality, no re-encoding)
- Full screen (F11)

Only with USB or Wi-Fi debugging:

- **Control with the mouse**: tap and swipe, plus Back, Home, Recents, notifications and screen lock
- **Type with the PC keyboard** and scroll with the mouse wheel
- Shared clipboard: Ctrl+C / Ctrl+V between PC and phone
- Up to 120 fps
- Volume and rotate buttons, and waking the screen
- Turn off the phone's screen while you keep mirroring
- Audio on the PC and the phone at once (Android 13+)
- Nothing to install on the phone

## Getting started

1. Download Reflex Mirror for your system with the buttons on the [main page](../README.md) and open it. On Windows there is also a [portable version](https://github.com/anxo0/reflex/releases/latest/download/ReflexMirror-windows-x64-portable.zip), with nothing to install.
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

The APK sends the picture and the sound. To control the phone from the computer, connect it with **Wireless** or **With cable**, below.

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
2. On the iPhone: *Control Center, Screen Mirroring,* «Reflex Mirror».

The iPhone's sound plays on the PC and follows its volume. It can only be watched and heard: Apple does not allow controlling an iPhone from outside. Screenshots, recordings (video only for now) and full screen work as on Android.

You can also see a Mac's screen on a Windows PC, the same way: put both on the same Wi-Fi, open **iPhone / iPad** in Reflex Mirror and, on the Mac, choose *Control Center, Screen Mirroring,* «Reflex Mirror». You can only watch it, not control it.

If the sound stays on the iPhone, it chose another output: Bluetooth headphones, for example, or iOS 26's *Keep Audio with Headphones*. Apps with protected video (Netflix, Apple TV) show black: Apple does not send that video to any mirroring receiver.

## Updates

Reflex Mirror checks GitHub for a newer release when it opens and every 6 hours after that. On Windows it updates by itself: it downloads the new version, checks it against the SHA-256 that GitHub publishes for the file and opens again, never while you are mirroring a phone. If you update from 0.1.9 or earlier, that first time you click **Update** and Windows asks for permission. On Linux and macOS, Home shows the new version and opens the release page. Set `REFLEX_NO_UPDATE=1` to turn the check off.

The Android app checks when you open it. If there is a new version it asks you: **Update** downloads it, checks its SHA-256 and opens the Android installer, which asks you to confirm. The first time, Android also asks you to allow Reflex Mirror to install apps. Version 0.1.11 and earlier do not have this: install the next APK by hand once.

Only one Reflex Mirror runs at a time: opening it again brings the open window to the front. Otherwise two AirPlay receivers would show up on the iPhone.

## Controls

They need USB or Wi-Fi debugging, except the last two rows, which always work.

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
