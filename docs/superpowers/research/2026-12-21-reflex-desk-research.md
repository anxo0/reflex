# Reflex Desk: investigación previa (21 de diciembre de 2026)

Resúmenes de cuatro investigaciones hechas antes de escribir el plan. Las cifras de terceros no las hemos medido nosotros.

## Investigación: lecciones de RustDesk (resumen)

RustDesk es AGPL: se toman ideas, no código.

Dato clave: RustDesk ya usa WebRTC (webrtc-rs) en carrera con TCP/relay (race_transports_prefer_webrtc, src/client.rs) y ata la huella DTLS a la identidad firmada (secure_connection, dtls_fingerprint_bound); si no coincide corta con "possible MITM".

Captura (libs/scrap/src/dxgi/mod.rs, src/server/video_service.rs): DXGI DuplicateOutput1/DuplicateOutput, respaldo GDI. ACCESS_LOST -> recrear; máx 3 recuperaciones DXGI cada 10 s, luego GDI; sin imagen tras ~4 WouldBlock -> GDI. Reinicia vídeo al cambiar de escritorio. Cursor aparte (GetIconInfo/GetDIBits + posición), dibujado en cliente. Revisar monitores cada segundo. PerMonitorV2.

Códecs (codec.rs, video_qos.rs): VP8/VP9/AV1/H.264/H.265, hardware por hwcodec o vram, vuelta a VP9 si falla. Calidad Best 1.5, Balanced 0.67, Low 0.5 sobre tasa base por resolución. QoS: empieza 15 fps, tope 30, suelo 5; mide retardo del flujo con umbral 150 ms; baja bitrate (x0.95 a x0.5) y luego fps; sube x1.05-1.15 en ventanas de 3 s. Arreglo nº 1 de pantalla negra: desactivar códec de hardware.

Entrada (input_service.rs): modos Map (scancode), Translate (VK/Unicode), Legacy (enigo). Sincroniza modificadores y Bloq Mayús/Num, release_pressed_keys al desconectar o por tiempo. Ctrl+Alt+Supr con SendSAS solo desde servicio. BlockInput. UIPI resuelto con servicio SYSTEM (launch_privileged_process) o portable service elevado. AltGr = LCtrl+RAlt.

Portapapeles (clipboard.rs): formato marcador propio para ignorar sus escrituras + GetClipboardSequenceNumber; comprime si conviene; 3 reintentos; sin límite de tamaño (problema).

Lado controlado (CM): proceso aparte por IPC; interruptores de permisos en vivo (SwitchPermission), al quitar teclado envía ReleaseKeys; Authorize/Close.

Seguridad: ID de MAC o aleatorio, Ed25519 sin cifrar en TOML; rendezvous firma (ID, clave). Anti fuerza bruta: >6 fallos/min espera, >30 bloquea, IPv6 por /64 /56 /48; máx 64 conexiones sin autenticar, 16 por IP, 180 s; rendezvous ~30 consultas por ventana y 300 IDs distintos/día por IP. CVE-2026-30792/30794 (MITM, validación TLS de su API). Sin auditoría independiente.

Problemas más reportados: "Waiting for image" #5609 (sin monitor, pantalla apagada, códec hardware NVIDIA, drivers), lentitud hwcodec #3434, teclado #406 #1892 (acentos teclado español) #3928 (Win, Alt+Tab), pantalla congelada #5108, instalación #6786, UAC portable #70.

Instalador: copia, clave Uninstall, accesos directos, reglas netsh; CI firma binarios y comprueba Get-AuthenticodeSignature. Malware que se hace pasar por RustDesk alimenta falsos positivos: firmar (Azure Trusted Signing), no UPX, publicar hashes.

Fuentes: github.com/rustdesk/rustdesk (libs/scrap/src/dxgi/mod.rs, libs/scrap/src/common/codec.rs, src/server/video_service.rs, video_qos.rs, input_service.rs, connection.rs, portable_service.rs, src/clipboard.rs, src/client.rs, src/platform/windows.rs), rustdesk/hbb_common src/config.rs, rustdesk-server src/rendezvous_server.rs, rustdesk.com/blog/rustdesk-connected-waiting-for-image, nvd CVE-2026-30792, tenable CVE-2026-30794, realvnc.com/en/blog/is-rustdesk-safe.

## Investigación: pila WebRTC en Rust (resumen)

Recomendación: str0m 0.26 (sans-IO, 22-11-2026, MIT/Apache), hilo propio UDP, cripto wincrypto o aws-lc-rs, H.264 MF por API de frames (Writer). Plan B: webrtc-rs 0.21.4 (14-12-2026, núcleo sans-IO nuevo, poco rodaje, sin GCC integrado; 0.17 tenía fugas y deadlocks). libwebrtc (LiveKit webrtc-sys): enorme. datachannel-rs: CMake+OpenSSL, MPL.

str0m: GCC/TWCC integrado (enable_bwe, Event::EgressBitrateEstimate, probing), NACK, Event::KeyframeRequest, request_keyframe, enable_h264, set_reordering_size_video, Event::MediaData. Contras: sin cliente TURN (Allocate/Refresh/ChannelBind propio o crate turn), sin enumerar interfaces (if-addrs), sin jitter buffer adaptativo, API de bucle poll_output hasta Timeout.

Latencia: Constrained Baseline o Main sin B, AVLowLatencyMode, GOP largo + IDR bajo demanda, intra refresh si hay, CBR/VBR con VBV 100-200 ms, packetization-mode=1, SPS/PPS en cada IDR. 1080p: 2-4 Mbps ofimática 30 fps, 6-10 Mbps movimiento 60 fps, mínimo ~500 kbps (bajar fps antes que resolución). Reconfigurar bitrate 1-2 veces/s con histéresis. Capturar solo con cambios, límite fps, no encolar (descartar viejo). IDR por KeyframeRequest máx 1 cada 500 ms. Receptor: decodificar al completar frame, si falta referencia pedir keyframe y congelar.

Identidad: certificado DTLS persistente por equipo (RtcConfig::set_dtls_cert), firmar con ed25519 fingerprint||ice-ufrag||id_sesión||timestamp (direct_api().local_dtls_fingerprint()), el otro verifica (TOFU), str0m verifica fingerprint del SDP contra handshake (fingerprint_verification) o set_remote_fingerprint(); comprobar remote_dtls_fingerprint() tras conectar.

ICE: stun:stun.cloudflare.com:3478 gratis. TURN Cloudflare Realtime: TURN key, Worker llama POST https://rtc.live.cloudflare.com/v1/turn/keys/{KEY_ID}/credentials/generate-ice-servers con Bearer y ttl; 1.000 GB/mes gratis, luego 0,05 USD/GB. 15-22 % de conexiones necesitan TURN (cifras antiguas). Recomienda TURN (TLS 443) ya en v1.

Fuentes: crates.io webrtc y str0m, webrtc.rs blog 2026-01-31 y 2026-03-01, github.com/algesten/str0m (docs/BWE.md, src/change/direct.rs), docs.rs goog_cc, developers.cloudflare.com/realtime/turn/faq y generate-credentials, webrtchacks usage-stats, bloggeek webrtc-turn.

## Investigación: captura, codificación, entrada y portapapeles en Windows (resumen)

Captura: DXGI Desktop Duplication principal (IDXGIOutput5::DuplicateOutput1, BGRA), WGC de reserva (IsBorderRequired=false, IsCursorCaptureEnabled). Cursor aparte (PointerPosition, GetFramePointerShape) mandado por canal de datos y dibujado en cliente. AcquireNextFrame ~16 ms. ACCESS_LOST -> recrear con backoff. Rotación de DXGI_OUTDUPL_DESC. Portátiles híbridos: dispositivo D3D11 por adaptador (EnumAdapters1), UNSUPPORTED si adaptador equivocado. Manifiesto PerMonitorV2. Posible regresión 24H2 (probar). Escritorio seguro: no capturable sin servicio.

Codificación MF: MFTEnumEx HARDWARE|SORTANDFILTER NV12->H264, emparejar MFT_ENUM_ADAPTER_LUID con adaptador. Aviso: drivers NVIDIA recientes quizá sin MFT H.264, Intel falló a un proyecto: probar en hardware real, caer a openh264. Async MFT: MF_TRANSFORM_ASYNC_UNLOCK, IMFDXGIDeviceManager + SET_D3D_MANAGER, D3D11 con VIDEO_SUPPORT y SetMultithreadProtected. Tipo salida antes que entrada. ProcessInput solo tras METransformNeedInput, ProcessOutput tras HaveOutput; hilo con GetEvent. BEGIN_STREAMING, START_OF_STREAM. ICodecAPI: AVLowLatencyMode, CBR o LowDelayVBR, MeanBitRate 2-15 Mbps adaptativo, GOP grande, B=0, Constrained Baseline/Main, ForceKeyFrame en PLI. BGRA->NV12 con ID3D11VideoProcessor a pool NV12, MFCreateDXGISurfaceBuffer. Software: openh264 ScreenContentRealTime, I420 vía staging + crate yuv. Referencias: windows-capture encoder.rs, win-native-media (revisar), gist KeloCube, GStreamer mfvideoenc MR 1520, RustDesk hwcodec.

Entrada: MOUSEEVENTF_ABSOLUTE|VIRTUALDESK, normalizar con SM_*VIRTUALSCREEN, (x-left)*65535/(w-1). Teclado por scancode KEYEVENTF_SCANCODE + EXTENDEDKEY para E0. KEYEVENTF_UNICODE para texto no mapeable. Cliente: WH_KEYBOARD_LL solo con foco para Win/Alt+Tab. Llevar cuenta de teclas pulsadas y soltarlas al perder foco/desconectar. UIPI: no inyecta en ventanas elevadas, en silencio. Ctrl+Alt+Supr: SendSAS solo servicio o uiAccess firmado. BlockInput exige elevación.

Portapapeles: ventana HWND_MESSAGE + AddClipboardFormatListener / WM_CLIPBOARDUPDATE; arboard para leer/escribir. Anti-eco: GetClipboardSequenceNumber tras escribir + hash. CF_UNICODETEXT. Respetar ExcludeClipboardContentFromMonitorProcessing y CanIncludeInClipboardHistory. Límite de tamaño.

Escritorio seguro: OpenInputDesktop + UOI_NAME "Winlogon", EVENT_SYSTEM_DESKTOPSWITCH, WTSRegisterSessionNotification. Sin servicio: pausar, avisar al cliente, soltar teclas, recrear al volver.

Fuentes: learn.microsoft.com (IsBorderRequired, codecapi-avlowlatencymode, mf-low-latency, hardware-mfts, h-264-video-encoder, SendSAS, OpenInputDesktop, desktops), github.com/Blinue/Magpie/wiki/Comparison-of-capture-methods, robmikh/Win32CaptureSample#82, gist KeloCube/0e56ba7f2c5729223483147eb35d9cc7, gitlab gstreamer MR 1520, docs.rs/windows-capture encoder.rs, rustdesk#5255.

## Investigación: servidor en Cloudflare (resumen)

Límites Free: Workers 100.000 pet/día (reinicio 00:00 UTC, error 1027), 10 ms CPU, 50 subpeticiones. DO: 100.000 pet/día, 13.000 GB-s/día (128 MB por objeto, ~104.000 s despierto), SQLite 5 M filas leídas, 100.000 escritas/día, 5 GB; solo DO SQLite; 32.768 sockets por DO. WebSocket: entrantes 20:1, salientes gratis, pings de protocolo y setWebSocketAutoResponse gratis y sin duración; abrir conexión = 1 petición. Hibernación: no pagar duración; impiden hibernar setTimeout/setInterval, alarmas, WS salientes; accept() clásico paga toda la conexión (1.000 usuarios x 4 h no cabe).

Diseño para Free: shards (código mod 16) con acceptWebSocket(ws,[code]); presencia getWebSockets(code).length; reenvío dentro del shard gratis; entre shards una RPC agrupada. Presencia por el socket, refresco al abrir ventana y cada 1-5 min si visible. Latido ping/pong 30-60 s por autorrespuesta. Reconexión exponencial con jitter (un deploy corta todos los sockets). RPC DO a DO: env.SHARD.getByName("shard-7").deliver(code,payload). Estado por socket serializeAttachment (16 KB). Constructor ligero (se reejecuta). Cierre: devolver mismo código salvo 1004/1005/1006/1015.

Anti fuerza bruta: binding Rate Limiting (GA 19/09/2025, periodo 10 o 60 s, wrangler >= 4.36, aproximado por ubicación; no confirmado en Free). Contadores en SQLite del shard sin una fila por intento: 5 ofertas/min por par, bloqueo exponencial por destino, pocos registros de clave por IP/hora (CF-Connecting-IP). Solo clientes autenticados consultan presencia. Ed25519 en WebCrypto: importKey raw {name:"Ed25519"}, verify; comprobar en wrangler dev (variante NODE-ED25519). Reto: nonce 32 bytes caduca 60 s, firma "reflex-auth|code|nonce". TOFU de la clave por código en SQLite.

STUN stun.cloudflare.com:3478 gratis sin auth. TURN: 1.000 GB/mes gratis compartidos, 0,05 $/GB; docs incoherentes; tarjeta sin confirmar. Credenciales: POST rtc.live.cloudflare.com/v1/turn/keys/$ID/credentials/generate-ice-servers, Bearer, {"ttl":3600,"customIdentifier":code}, ttl 60-172.800 s, revoke. Token con wrangler secret put; solo tras sesión aceptada. 5 Mbps = 2,25 GB/h: cuota por usuario, TURN último recurso.

Despliegue: wrangler.jsonc con name, main, compatibility_date, workers_dev true, durable_objects bindings SHARD/Shard, migrations v1 new_sqlite_classes. wrangler dev / deploy. Pruebas con @cloudflare/vitest-plugin.

Fuentes: developers.cloudflare.com workers/platform/limits, durable-objects/platform/pricing y limits, durable-objects/best-practices/websockets, durable-objects/api/state, workers/runtime-apis/bindings/rate-limit, changelog 2025-09-19-ratelimit-workers-ga, workers/runtime-apis/web-crypto, realtime/turn/faq, realtime/pricing, realtime/turn/generate-credentials, durable-objects/get-started, workers/testing/vitest-integration.
