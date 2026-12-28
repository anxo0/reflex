# Reflex Webcam: web page

Lets a phone work as the camera of a Windows PC without installing an app. The PC shows a QR code, the phone opens this
page and the picture goes straight from the phone to the PC over the local network (WebRTC). There is no server in
between: no accounts, no cookies, no analytics, and the picture never passes through us.

The PC side is [Reflex Webcam](../../../docs/webcam.md): on its own, the page only says to start on the PC. It works in
Chrome on Android and has not been tested on an iPhone yet.

## Try it

Node 22.23 or later:

```
npm ci
npm run dev
```

`npm run build` writes the static site to `dist/`. Fonts and drawings come from `assets/`, at the root of the repository.

## How it works

- The QR code carries, after the `#`, the address of the PC, its connection keys and a one-time secret. Browsers never
  send that part to the server, and the page removes it from the address bar as soon as it reads it.
- `src/lib/link.ts` is the connection, `src/lib/page.ts` the screens and `src/lib/texts.ts` the texts in Spanish and English.

## Publishing

Vercel builds it from this folder. `vercel.json` sets the security headers: the page can only load its own files.
