[← All Reflex apps](../README.md)

# Reflex Webcam

Free, open source app that turns your phone into your PC's webcam. No account, no watermark and no time limit. Discord, Chrome and the rest of your programs see it as one more camera, called "Reflex Webcam".

You need a PC with **Windows 11** (Windows 10 cannot add this kind of camera) and a phone with **Android 8 or newer**. The Ubuntu version is not ready yet, and there will be no Mac version.

## Getting started

1. **On the PC**, download [`ReflexWebcam.exe`](https://github.com/anxo0/reflex/releases/download/reflex-webcam-latest/ReflexWebcam.exe) and open it, nothing to install. Windows asks for permission once, to add the camera.
2. **On the phone**, install [`ReflexWebcam-android.apk`](https://github.com/anxo0/reflex/releases/download/reflex-webcam-latest/ReflexWebcam-android.apk) and open it on the same Wi-Fi as the PC.
3. Choose your PC on the phone. The first time, both show a 6-digit number: check that it is the same and accept on the PC. After that they connect on their own.
4. In your video call, choose the camera **Reflex Webcam**.

If the PC does not show up on the phone, check that both are on the same Wi-Fi. Guest networks often keep devices apart.

**With a cable:** you can also plug an Android phone in over USB, without the app. It needs USB debugging turned on.

## What it does

- **Cover the camera** from the PC or the phone: the others see a cover instead of you.
- **You know when you are being watched**: it says which program has the camera open.
- **Zoom, rotate, mirror and change camera** from the PC window. Use the mouse wheel to zoom and drag to choose what is shown.
- **Up to 1080p.** If the Wi-Fi can't keep up, it lowers the quality instead of adding delay.
- **Saves battery**: after a minute without touching it, the phone's screen goes dark and the camera keeps working.
- **Light, dark and graphite themes**, in English and Spanish.
- **Updates**: on Windows it updates itself when you are not using the camera. On Android it tells you when there is a new version, and you decide.

There is no sound yet: use your usual microphone.

## Without installing anything on the phone (iPhone, being tested)

Choose "iPhone or no app?" on the PC and scan the QR code. The phone opens [a web page](https://reflex-cam.vercel.app) that sends the camera straight to the PC. The first time, Windows may ask whether to allow Reflex Webcam on your network.

It works in Chrome on Android. **It has not been tested on an iPhone yet**, so it may not connect. The page has to stay open and in front, and each connection needs a new QR code.

## Privacy

The video goes encrypted from the phone to the PC over your own network (or through the cable), and never through a server of ours. The web page has no accounts, cookies or analytics, and what the QR code carries is not sent to the site that hosts it.

## Removing it

Open Windows Settings, Apps, Installed apps, and uninstall **Reflex Webcam**. That removes the camera and the Start menu entry; then delete `ReflexWebcam.exe`. You can also remove just the camera from the app's own settings.

## What has been tested

One Windows 11 PC and one Android 16 phone, over Wi-Fi and over USB. Not tested yet: other phone brands, several hours in a row, and PCs with Smart App Control turned on, which may block it because the app is not signed.

How the phone and the PC talk to each other: [Wi-Fi](reflex-cam/protocolo-wifi.md) and [web page](reflex-cam/web.md) (Spanish).
