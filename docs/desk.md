[← All Reflex apps](../README.md)

# Reflex Desk

Free, open source remote desktop for Windows and Ubuntu, and an alternative to AnyDesk: connect to someone else's PC with a code, with no account and no time limit. Windows and Ubuntu PCs can connect to each other.

- **Windows 10 and 11**: download [`ReflexDesk.exe`](https://github.com/anxo0/reflex/releases/download/reflex-desk-latest/ReflexDesk.exe) and open it, nothing to install. The first time it adds itself to the Start menu, and it updates itself.
- **Ubuntu (beta)**: Ubuntu 24.04 or newer with its default desktop (GNOME). Download [`ReflexDesk-linux-x64`](https://github.com/anxo0/reflex/releases/download/reflex-desk-latest/ReflexDesk-linux-x64), allow it to run the first time and open it:

  ```sh
  chmod +x ReflexDesk-linux-x64
  ./ReflexDesk-linux-x64
  ```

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
- **Full keyboard**: with the session window in front, every key goes to the other PC, Windows key and Alt+Tab included. The person on that PC can leave those shortcuts on yours.
- **Shared clipboard**: copy on one PC, paste on the other.
- **Sound**: hear what plays on the other PC, if they allow it, and mute it from the bar.
- **Administrator windows** (Windows only): the person in front can grant administrator rights from their panel (Windows asks them first), so installers and admin tools can be used too. Their panel can never be clicked from the other PC, except to minimise it.
- **Full screen** with a bar that slides down when you move the mouse to the top.
- **Saved PCs** with their last picture, to connect again in one click.

## What goes through the server

Reflex Desk uses a small server, hosted on Cloudflare, only to put the two PCs in touch. Its code is in [`apps/desk/server/`](../apps/desk/server).

- **What it does**: checks that each code belongs to its PC, says which PCs are online, passes on the connection request (with the name you show and the network addresses needed to connect) and limits abuse.
- **What it stores**: your 9-digit code, its public key, the date it was created and usage counters. Your IP address is used while you are connected, and kept for a while when a code is created, to limit abuse.
- **What never goes through it**: the image, sound, mouse, keyboard and clipboard. They travel encrypted, straight from one PC to the other, so the other PC can see your IP address.

There is no Mac version yet. Where everything is, how to test it and what a port needs: [docs/REFLEX_DESK.md](REFLEX_DESK.md) (Spanish).
