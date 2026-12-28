# Componentes de terceros

## Descargados en tiempo de ejecución (no se incluyen en el repositorio)

| Componente | Licencia | Origen |
|---|---|---|
| scrcpy-server v5.0.1 | Apache License 2.0 | https://github.com/Genymobile/scrcpy (Copyright © 2018 Genymobile, © 2018-2026 Romain Vimont) |
| Android SDK Platform-Tools (adb) | Android Software Development Kit License | https://developer.android.com/tools/releases/platform-tools |

El servidor de scrcpy se descarga de la release oficial y se verifica con el SHA-256 publicado (`764eb6f79811d5211fe9df341120882ba9994c7a61b897d7bf3fb662e53bc536`).

## Código derivado incluido en el repositorio

| Componente | Licencia | Origen | Dónde |
|---|---|---|---|
| playfair (FairPlay SAP v3) | GPL-3.0 | https://github.com/EstebanKubata/playfair, vía [UxPlay](https://github.com/FDH2/UxPlay) | `src/iphone/fairplay/`: port a Rust; `tables.rs` se genera a partir de sus fuentes |
| Decodificador AAC de FFmpeg (perfil ELD) | LGPL-2.1+ (usado aquí bajo GPL-3.0, como permite su sección 3) | https://github.com/FFmpeg/FFmpeg (`libavcodec/aac/`, `aactab.c`) | `src/iphone/aac/`: port a Rust; `tables.rs` se genera a partir de `aactab.c` |
| `lenny-camera-win` (Lenny) | GPL-3.0 | https://github.com/spizganed/Lenny | `apps/webcam/windows-camera/`: la cámara virtual de Reflex Webcam, adaptada de su DLL |

El receptor AirPlay (`src/iphone/`) se ha escrito tomando como referencia el comportamiento de UxPlay (GPL-3.0), RPiPlay (GPL-3.0) y shairplay (LGPL-2.1+). Salvo los ports de playfair y del decodificador AAC de FFmpeg, el código es propio.

Las muestras de `src/iphone/aac/testdata/` son una señal de prueba sintética codificada y decodificada con [fdk-aac](https://github.com/mstorsjo/fdk-aac). fdk-aac solo se usó para generarlas: no se incluye ni se enlaza en Reflex.

## Letras incluidas en el repositorio

| Letra | Licencia (texto en `assets/fonts/OFL.txt`) | Origen | Dónde |
|---|---|---|---|
| Sora | SIL Open Font License 1.1 | https://github.com/sora-xor/sora-font | `assets/fonts/` |
| Inter | SIL Open Font License 1.1 | https://github.com/rsms/inter | `assets/fonts/` |
| JetBrains Mono | SIL Open Font License 1.1 | https://github.com/JetBrains/JetBrainsMono | `assets/fonts/` |

Los iconos de `assets/webcam/icons/` son de [Lucide](https://github.com/lucide-icons/lucide) (licencia ISC; los que vienen de Feather, MIT, © Cole Bemis).

## Bibliotecas enlazadas

| Biblioteca | Licencia |
|---|---|
| OpenH264 (vía crate `openh264`) | BSD 2-Clause, © Cisco Systems |
| egui / eframe | MIT o Apache-2.0 |
| cpal | Apache-2.0 |
| mp4 | MIT |
| plist | MIT |
| ed25519-dalek, x25519-dalek | BSD 3-Clause |
| image, ureq, zip, sha2, aes, ctr, getrandom, mdns-sd, dirs, chrono, anyhow, bytes | MIT o Apache-2.0 |

### Solo en Reflex Desk (`ReflexDesk.exe`)

| Biblioteca | Licencia |
|---|---|
| str0m, str0m-proto, str0m-wincrypto (WebRTC) y lo que arrastran: dimpl, sctp-proto, crc, crc-catalog, is, rand, rand_chacha, rand_core, chacha20, ppv-lite86, getrandom 0.3, sha1, base64ct | MIT o Apache-2.0 |
| nom, combine, slab, data-encoding (también de str0m y tungstenite) | MIT |
| tungstenite (WebSocket con el servidor) | MIT o Apache-2.0 |
| rustls | Apache-2.0, ISC o MIT |
| rustls-webpki, untrusted | ISC |
| ring | Apache-2.0 e ISC (incluye código de BoringSSL y OpenSSL bajo licencias tipo ISC y OpenSSL) |
| rustls-pki-types | MIT o Apache-2.0 |
| webpki-roots (certificados raíz de Mozilla) | CDLA-Permissive-2.0 |
| unsafe-libopus (libopus 1.3.1 traducida a Rust: el sonido en Opus) y lo que arrastra: arrayref, num-complex, num-traits | BSD-3-Clause (libopus, de Xiph.Org y otros); arrayref BSD-2-Clause; num-* MIT o Apache-2.0 |
| subtle | BSD 3-Clause |
| if-addrs | MIT o BSD 3-Clause |
| base64 | MIT o Apache-2.0 |
| Definiciones de NVENC (`nvEncodeAPI.h`), tomadas del crate `nvidia-video-codec-sdk` 0.4.0 | MIT, © NVIDIA Corporation y © 2023 Viliam Vadocz |

### Solo en Reflex Webcam

| Biblioteca | Dónde | Licencia |
|---|---|---|
| qrcode (el QR de la página) | `ReflexWebcam.exe` | MIT o Apache-2.0 |
| str0m y lo que arrastra, y ring: los mismos de la tabla de Reflex Desk | `ReflexWebcam.exe` | Ver arriba |
| AndroidX y Jetpack Compose, Kotlin | `ReflexWebcam-android.apk` | Apache-2.0 |
| Astro (solo para construir la página) | `apps/webcam/web/` | MIT |

rustls, rustls-webpki, ring, untrusted, subtle, webpki-roots y base64 también los usa Reflex Mirror a través de `ureq`, e if-addrs a través de `mdns-sd`; se listan aquí porque Reflex Desk depende de ellos directamente.

Nota sobre H.264: OpenH264 se compila desde el código fuente. La licencia de patentes de H.264 que paga Cisco solo cubre sus binarios oficiales; quien distribuya Reflex en países con patentes de software debe tenerlo en cuenta.

Los iconos de `assets/webcam/icons/` son de [Lucide](https://github.com/lucide-icons/lucide) (licencia ISC; los que vienen de Feather, MIT, © Cole Bemis).
