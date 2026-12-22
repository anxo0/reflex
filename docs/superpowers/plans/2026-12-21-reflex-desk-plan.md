# Reflex Desk: plan de construcción

> Documento de partida. El instalador y la versión portable que se mencionan aquí se descartaron: Reflex Desk es solo `ReflexDesk.exe`. Lo que hay ahora está en [docs/REFLEX_DESK.md](../../REFLEX_DESK.md).

Fecha: 21 de diciembre de 2026. Estado: pendiente de aprobación. Revisado por un revisor independiente; sus 12 correcciones ya están dentro.

Se basa en:
- el diseño, `docs/superpowers/specs/2026-12-21-reflex-desk-design.md`;
- la investigación previa, `docs/superpowers/research/2026-12-21-reflex-desk-research.md` (RustDesk, WebRTC en Rust, captura y entrada en Windows, Cloudflare);
- la maqueta aprobada: https://claude.ai/artifact/R6nB85HtoWRBYGubA14emS (Inicio «Dos pantallas», tema claro por defecto), también en Satinbird (proyecto «Untitled 2»: Inicio, Petición y Componentes).

RustDesk es AGPL: de él tomamos ideas y lecciones, nunca código copiado.

## Resumen en una página

Reflex Desk son tres piezas:

1. **Servidor** (`server/`, TypeScript en Cloudflare Workers): presenta a los dos PC, dice quién está encendido y protege los códigos. Nunca ve la imagen.
2. **App** (`ReflexDesk.exe`, Rust con eframe/egui, segundo ejecutable del crate actual): el mismo programa sirve para ayudar y para que te ayuden.
3. **Instalador y release** (Inno Setup a medida, versión portable, CI): se publica en las mismas releases que Reflex.

La conexión es WebRTC con la librería `str0m`. El vídeo es H.264 por Media Foundation (hardware) con openh264 de respaldo. La entrada viaja por un canal de datos y se aplica con `SendInput`.

El trabajo va en 14 fases. Cada fase termina en algo que se puede probar de verdad, y no se pasa a la siguiente sin que funcione. Las fases 1 y 2 pueden avanzar en paralelo; el resto va en orden.

## Reglas para todo el trabajo

- Commits en inglés, sin atribuciones a Claude ni a la IA, sin raya larga. No se ejecuta `cargo fmt`. No se toca `src/iphone/`.
- Todo texto visible, en español y en inglés desde el principio (`src/i18n.rs`).
- Sin servicios en segundo plano y sin acceso desatendido, nunca. Solo se entra en un PC con Reflex Desk abierto y tras aceptar en ese momento.
- Nada de `unwrap()` en caminos de red o de captura: cada error se registra en el log (`src/logs.rs`) y se muestra en lenguaje llano si afecta al usuario.
- Cada fase añade pruebas automáticas donde se pueda (`cargo test`, `vitest` en el servidor) y una lista de pruebas a mano.
- El CI (`.github/workflows/ci.yml`) tiene que pasar en cada commit.

## Fase 0: preparación y prueba de concepto de la red

Objetivo: comprobar antes de nada que `str0m` compila en Windows y que dos procesos se conectan entre sí, porque todo lo demás depende de ello.

1. Añadir el segundo ejecutable en `Cargo.toml`:
   ```toml
   [[bin]]
   name = "ReflexDesk"
   path = "src/desk/main.rs"
   ```
   con `src/desk/main.rs` mínimo (abre una ventana egui vacía con el título «Reflex Desk»).
2. Ver cómo reparte el crate el código compartido. `ReflexMirror` usa los módulos desde `src/main.rs`; para compartirlos hay dos caminos:
   - convertir el crate en librería (`src/lib.rs` que expone `mf_h264`, `video`, `i18n`, `logs`, `instance`, `paths`, `update`) y que los dos `main.rs` la usen;
   - o incluirlos con `#[path = "../mf_h264.rs"] mod mf_h264;`.
   Se elige el primero si no rompe nada de Reflex; si rompe, el segundo. Decisión de quien construye, comprobando que `ReflexMirror` sigue compilando y pasando sus pruebas.
   Ojo, porque estos módulos están atados a Reflex (revisión del plan):
   - `instance.rs` usa un mutex y un evento fijos (`Local\Reflex-2F3DBCE5-*`): con Reflex abierto, Desk creería que ya está abierto. `paths::data_dir()` devuelve `%LOCALAPPDATA%\Reflex`, y ahí irían el log y `idioma.txt` de Desk. `update.rs` lleva escritos a mano los nombres de archivo, el User-Agent y los textos del log.
   - Arreglo: un `AppId` estático que fija cada `main` al arrancar, y del que salen el nombre del mutex, la carpeta de datos, el nombre del log y los nombres de los archivos de la release.
   - `video.rs` depende de `android::session` y `recorder`, y `mf_h264.rs` de `h264.rs`. Se sacan `h264`, `mf_h264` y la conversión YUV a RGBA a un módulo `codec` sin nada de Android. Desk tendrá su propio sitio para dejar el fotograma; no se reutiliza `video.rs` tal cual.
2b. El CI compila en Linux y macOS (`ci.yml` hace `cargo build` y `cargo test` en los tres sistemas), así que `src/desk/main.rs` lleva un `main` de relleno con `#[cfg(not(windows))]` y las dependencias de Desk van solo para Windows (`[target.'cfg(windows)'.dependencies]`). Funciones nuevas del crate `windows`: `Win32_UI_Input_KeyboardAndMouse`, `Win32_System_DataExchange`, `Win32_Security_Cryptography` (DPAPI), `Win32_System_RemoteDesktop`, `Win32_System_StationsAndDesktops`, `Win32_UI_HiDpi`.
2c. `build.rs` no define ningún manifiesto de DPI y `winresource` pone el icono y la descripción de Reflex a todos los .exe. Se compila un recurso por ejecutable y `ReflexDesk.exe` lleva su icono, su descripción y un manifiesto `PerMonitorV2` (o llama a `SetProcessDpiAwarenessContext` al arrancar). Sin eso, `DuplicateOutput1` falla con `DXGI_ERROR_UNSUPPORTED`.
3. Dependencias nuevas, comprobando licencia (MIT, Apache o BSD) y que compilan en `x86_64-pc-windows-msvc`:
   - `str0m = "0.26"` con el backend criptográfico `wincrypto` (si da guerra, `aws-lc-rs`);
   - `tungstenite` (cliente WebSocket síncrono, con `rustls`) para el servidor de señalización;
   - `if-addrs` para enumerar las direcciones locales;
   - `arboard` para el portapapeles;
   `ed25519-dalek`, `serde`, `serde_json`, `getrandom` y `sha2` ya están.
4. Prueba de concepto `examples/desk_loopback.rs`: dos instancias de `str0m` en el mismo proceso, cada una con su socket UDP en `127.0.0.1`, intercambian oferta y respuesta en memoria, abren un canal de datos y se mandan un «hola». Después, la misma prueba entre dos PC de la misma red con el SDP copiado a mano.
5. Si `str0m` no compila o no conecta tras un día de intentos, se pasa al plan B (`webrtc` 0.21) y se avisa al usuario antes de seguir.

Hecho cuando: `cargo build --release` produce `ReflexMirror.exe` y `ReflexDesk.exe`, el ejemplo de loopback imprime el «hola» en los dos sentidos y la prueba entre dos PC funciona.

## Fase 1: servidor en Cloudflare (`server/`)

Objetivo: el Worker que presenta a los dos PC, probado en local y desplegado.

### Estructura

```
server/
  wrangler.jsonc
  package.json
  src/index.ts        (Worker: rutas y reparto a shards)
  src/shard.ts        (Durable Object Shard)
  src/protocol.ts     (tipos de mensajes)
  src/auth.ts         (reto y firma Ed25519)
  test/*.test.ts      (vitest con @cloudflare/vitest-plugin)
```

### Diseño

- **16 shards**: el código de 9 cifras módulo 16 decide el shard (`env.SHARD.getByName("shard-" + n)`). Un objeto por código no cabe en el plan gratuito al consultar estados.
- **Conexión**: `GET /ws` con `Upgrade: websocket`. El Worker no sabe aún el código; el cliente lo manda en el primer mensaje. Para no despertar dos objetos, el cliente pone el código en la URL (`/ws?code=482913076`) y el Worker lo pasa al shard que toca.
- **Hibernación**: `this.ctx.acceptWebSocket(server, [code])`, nunca `accept()`. Nada de `setTimeout`, `setInterval` ni alarmas. Latido con `setWebSocketAutoResponse(new WebSocketRequestResponsePair("ping", "pong"))`; el cliente manda «ping» cada 45 s.
- **Estado por socket**: `serializeAttachment({ code, pubkey, authed, nonce, nonceExp })`. El constructor del objeto ligero, porque se vuelve a ejecutar tras hibernar.
- **Sockets sin autenticar**: la etiqueta del código se pone al aceptar el socket, antes de autenticarse, así que alguien podría abrir `/ws?code=<de otro>` y recibir sus ofertas. Por eso `deliver` y `countOnline` solo cuentan sockets con `authed`, los sockets cuyo reto caducó se cierran en cuanto se ven, y hay un máximo de sockets por código. Las etiquetas no se pueden cambiar: «Código nuevo» obliga a reconectar.
- **Autenticación** (antes de cualquier otra cosa):
  1. Al abrir, el shard manda `{"t":"challenge","nonce":"<32 bytes base64>"}` que caduca a los 60 s.
  2. El cliente responde `{"t":"auth","code":"482913076","pubkey":"<32 bytes>","sig":"<firma de reflex-auth|code|nonce>"}`.
  3. El shard comprueba la firma con WebCrypto (`importKey("raw", pub, {name:"Ed25519"}, ...)` y `verify`). Hay que confirmar en `wrangler dev` el nombre exacto del algoritmo (`Ed25519` o el antiguo `NODE-ED25519`).
  4. Si el código no existe en la tabla `codes(code, pubkey, created)`, se registra (se confía en el primero que llega). Si existe con otra clave, se rechaza con `code_taken` y el cliente genera un código nuevo.
- **Código nuevo**: mensaje `{"t":"rename","new":"..."}` firmado; el shard del código viejo borra la fila y el del nuevo la crea. Si el nuevo está cogido, error y se prueba otro.
- **Presencia**: `{"t":"presence","codes":[...hasta 50]}` → el shard agrupa por shard destino, hace una sola llamada RPC por shard (`countOnline(codes)`) con `getWebSockets(code).length > 0` y devuelve `{"t":"presence","online":[...]}`. El cliente solo lo pide al abrir la ventana y cada 2 minutos mientras está visible. Cupo por cliente de códigos distintos consultados (por ejemplo 100 al día), para que no se pueda barrer qué PC están encendidos.
- **Llamada** (todo reenviado por RPC entre shards, `deliver(code, msg)`):
  - `offer`: del que ayuda al ayudado, con su nombre de PC, su código, su clave pública, el SDP y la firma de la huella DTLS (fase 3).
  - `accept` o `reject` del ayudado, con su SDP de respuesta y su firma.
  - `cancel` si el que ayuda se arrepiente; `busy` si el ayudado ya está en una sesión.
  - Los candidatos ICE van dentro del SDP (sin «trickle») para ahorrar mensajes; si las pruebas muestran que tarda demasiado, se añade `ice`.
  - Si el destino no está conectado: `{"t":"offline"}` al instante.
- **Límites contra abusos** (contadores en SQLite del shard, en una sola fila por clave que se actualiza, para no gastar escrituras):
  - por código llamante: 5 ofertas por minuto y 60 por día;
  - por código destino: tras 3 rechazos o caducidades seguidas del mismo llamante, bloqueo de 1, 5 y 30 minutos;
  - registros de códigos nuevos: 5 por IP (`CF-Connecting-IP`) y hora;
  - si el binding Rate Limiting está disponible en el plan gratuito, además 60 peticiones por IP y minuto en el Worker.
  - Solo un cliente autenticado puede pedir presencia o llamar.
- **Errores**: siempre `{"t":"error","code":"..."}` con códigos fijos (`bad_sig`, `code_taken`, `rate_limited`, `offline`, `busy`, `bad_msg`). El cliente traduce cada uno a una frase.
- **TURN**: endpoint preparado pero apagado (ver «Preguntas abiertas»).

### Pasos

1. `npm create cloudflare` o `package.json` a mano con `wrangler` 4.36 o superior, `typescript`, `vitest`, `@cloudflare/vitest-plugin`.
2. `wrangler.jsonc` con `workers_dev: true`, el binding `SHARD` a la clase `Shard` y la migración `v1` con `new_sqlite_classes: ["Shard"]`.
3. Programar `auth.ts` con sus pruebas (firma buena, firma mala, reto caducado).
4. Programar `shard.ts`: registro, presencia, reenvío, límites.
5. Pruebas con vitest: dos clientes falsos se registran, uno pide presencia, uno llama, el otro acepta; código cogido; límites; destino desconectado.
6. `npx wrangler dev` y prueba con `websocat` o un script.
7. Despliegue: el usuario inicia sesión (`npx wrangler login`) en su cuenta; `npx wrangler deploy`. La dirección (`reflex-desk.<subdominio>.workers.dev`) se apunta en `src/desk/config.rs` como constante, con `option_env!("REFLEX_DESK_SERVER")` para poder cambiarla al compilar.
8. `server/README.md` con cómo desplegar y cómo ver los logs (`npx wrangler tail`).

Hecho cuando: pasan las pruebas de vitest, el Worker está desplegado y un script se autentica, aparece «encendido» en la presencia y le llega una oferta de prueba.

## Fase 2: identidad, datos y conexión con el servidor (`src/desk/`)

Objetivo: la app tiene su código, sus claves y una conexión estable con el servidor.

1. `src/desk/identity.rs`:
   - Al primer arranque genera el código de 9 cifras (100 000 000 a 999 999 999, aleatorio con `getrandom`) y la clave ed25519.
   - Guarda la clave privada cifrada con DPAPI (`CryptProtectData`, de usuario) en `%LOCALAPPDATA%\Reflex Desk\identidad.bin`. El código y la clave pública, en claro.
   - Versión portable: si hay `portable.txt` junto al exe, todo va en `<exe>\datos` (igual que Reflex en `src/paths.rs`). Ahí también DPAPI, sabiendo que la portable no se puede llevar a otro PC con la misma identidad (es lo deseable).
2. `src/desk/store.rs`: `equipos.json` (nombre que le pones, código, clave pública fijada, color, última conexión), `historial.json` (últimas 50 conexiones: quién, hacia dónde, cuándo y cuánto) y `ajustes.json`. Escritura atómica (archivo temporal y renombrar).
3. `src/desk/signal.rs`: cliente WebSocket en un hilo propio:
   - conecta a `wss://.../ws?code=...`, responde al reto, mantiene el «ping» cada 45 s;
   - reconecta con espera exponencial (1, 2, 4... hasta 60 s) con algo de azar, porque cada despliegue del Worker corta todos los sockets a la vez;
   - expone un canal (`std::sync::mpsc`) de eventos hacia la interfaz: conectado, desconectado, presencia, llamada entrante, respuesta, error.
4. `src/desk/protocol.rs`: tipos `serde` de los mensajes del servidor, compartidos en forma con `server/src/protocol.ts`. Pruebas de ida y vuelta en JSON.
5. Indicador en la barra de título: «Listo para recibir» cuando está conectado, «Sin conexión, reintentando» si no.

Hecho cuando: al abrir `ReflexDesk.exe` se registra un código, al cerrarlo y abrirlo conserva el mismo, otro PC lo ve «Encendido» y, al cortar la red, reconecta solo.

## Fase 3: conexión WebRTC entre los dos PC (`src/desk/rtc.rs`)

Objetivo: tras aceptar, los dos PC quedan unidos por WebRTC directo y verificado.

1. Hilo de red propio con el bucle de `str0m` (`poll_output` hasta `Timeout`, recibir UDP, `handle_input`). Un socket UDP por interfaz útil (`if-addrs`, sin las de bucle local ni las de enlace local) más el candidato reflexivo de `stun:stun.cloudflare.com:3478` (petición STUN Binding propia o con la utilidad de `str0m`).
2. Certificado DTLS nuevo en cada sesión (el que genera `str0m`). No hace falta que sea fijo, porque la huella va firmada con la clave ed25519 del equipo.
3. **Vinculación de identidad** (como hace RustDesk con `dtls_fingerprint_bound`):
   - cada lado firma con ed25519 `reflex-dtls|<huella>|<ice-ufrag>|<id de sesión>|<hora>` y lo manda junto al SDP;
   - el otro comprueba la firma con la clave pública que viene en la oferta. Si ese código ya estaba en «Tus equipos» con otra clave, aviso claro antes de seguir («La identidad de este PC ha cambiado»);
   - `str0m` ya comprueba que la huella del SDP coincide con la del apretón de manos DTLS; además, tras conectar, se compara `remote_dtls_fingerprint()` con la firmada y, si no coincide, se corta con «Posible intercepción».
   - Primera conexión: se confía y se guarda la clave (decidido en el diseño).
4. Medios negociados:
   - del ayudado al que ayuda: una pista de vídeo H.264 (`enable_h264`, `packetization-mode=1`);
   - un canal de datos fiable y ordenado `ctl` (teclas, clics, portapapeles, avisos);
   - un segundo canal sin orden y sin reenvíos (`maxRetransmits=0`) `pos` para el movimiento del ratón y la posición del cursor, para que no se queden atrás detrás de un paquete perdido;
   - `enable_bwe` para la estimación de ancho de banda.
5. Tiempo máximo de conexión ICE: 15 s. Si no hay par válido, mensaje: «No se ha podido conectar directamente con ese PC. Puede que su red lo impida.» y el tipo de fallo al log (sin candidatos, sin respuesta STUN, etc.) para medir cuántas veces pasa.
6. **Mínimo de seguridad desde esta fase**, antes de que exista nada de control (revisión del plan): aceptar o rechazar en el PC ayudado, un aviso visible de que hay alguien conectado, el botón «Cortar» y los permisos. Los permisos se comprueban siempre en el PC ayudado; nunca se fía de lo que diga el otro lado. La interfaz bonita llega en la fase 10, pero estas cuatro cosas existen desde aquí.
7. Al acabar: cerrar DTLS, sockets e hilos sin dejar nada colgado, y registrar la duración en el historial.

Hecho cuando: entre dos PC de redes distintas (por ejemplo casa y datos del móvil), tras aceptar, se abre el canal de datos y viajan mensajes en los dos sentidos; y si se manipula la huella, se corta con el aviso.

## Fase 4: captura de pantalla en el PC ayudado (`src/desk/capture/`)

1. `dxgi.rs`:
   - Enumerar adaptadores (`IDXGIFactory1::EnumAdapters1`) y crear un dispositivo D3D11 por adaptador con salidas, con `D3D11_CREATE_DEVICE_VIDEO_SUPPORT` y `ID3D10Multithread::SetMultithreadProtected(TRUE)`. Así funcionan los portátiles con dos tarjetas.
   - `IDXGIOutput5::DuplicateOutput1` con `DXGI_FORMAT_B8G8R8A8_UNORM`, y `DuplicateOutput` si falla.
   - `AcquireNextFrame` con 16 ms de espera; `ReleaseFrame` en cuanto se ha copiado.
   - Usar los rectángulos sucios para no codificar si no cambia nada; aun así, mandar un fotograma cada segundo como mínimo para que el otro lado no crea que se ha colgado.
   - Leer la rotación (`DXGI_OUTDUPL_DESC.Rotation`) y rotar en la conversión.
2. `gdi.rs`: respaldo con `BitBlt` desde el DC de la pantalla. Se usa si DXGI no arranca, si falla más de 3 veces en 10 s, o si no llega imagen tras 4 intentos (lecciones de RustDesk en `video_service.rs`).
3. `cursor.rs`: posición y forma del puntero (de DXGI con `GetFramePointerShape`, o `GetCursorInfo` + `GetIconInfo` + `GetDIBits` en GDI). Se mandan por el canal de datos: la forma solo cuando cambia (con un identificador), la posición a cada movimiento.
4. `monitors.rs`: lista de monitores con nombre, tamaño y posición en el escritorio virtual; se revisa cada segundo y se avisa al otro lado si cambia.
5. Manifiesto de la aplicación con DPI `PerMonitorV2` (en `build.rs`, como Reflex), imprescindible para que coordenadas y capturas cuadren.
6. Escritorio seguro y bloqueo (`secure.rs`): `OpenInputDesktop` + nombre del escritorio, `WTSRegisterSessionNotification` para bloqueo y desbloqueo, y `DXGI_ERROR_ACCESS_LOST`. En esos casos: pausar captura, soltar teclas, mandar el aviso «El otro PC muestra una pantalla protegida (bloqueo o permiso de administrador). Espera a que la persona la acepte.» y recrear la captura al volver.

Hecho cuando: un programa de prueba captura 60 segundos a 30 fps sin fugas de memoria (Administrador de tareas estable), sobrevive a cambiar la resolución, a un aviso de UAC y a bloquear con Win+L, y funciona en un portátil con dos gráficas.

## Fase 5: codificación H.264 (`src/desk/encode/`)

1. `convert.rs`: BGRA a NV12 en la GPU con `ID3D11VideoProcessor` (`CreateVideoProcessorEnumerator`, `VideoProcessorBlt`) sobre un grupo de 3 texturas NV12. Escalado en el mismo paso si se baja la resolución.
2. `mf.rs` (hardware):
   - `MFTEnumEx(MFT_CATEGORY_VIDEO_ENCODER, HARDWARE | SORTANDFILTER, NV12 → H264)` y elegir el que tenga el mismo LUID que el adaptador de captura (`MFT_ENUM_ADAPTER_LUID`).
   - `MF_TRANSFORM_ASYNC_UNLOCK`, `IMFDXGIDeviceManager` con `MFT_MESSAGE_SET_D3D_MANAGER`, tipo de salida antes que el de entrada, `BEGIN_STREAMING` y `START_OF_STREAM`.
   - Hilo propio con `GetEvent` bloqueante: `ProcessInput` solo tras `METransformNeedInput` y `ProcessOutput` solo tras `METransformHaveOutput`.
   - `ICodecAPI`: `AVLowLatencyMode = 1`, `AVEncMPVDefaultBPictureCount = 0`, GOP largo (sin fotogramas clave periódicos), CBR o `LowDelayVBR`, `AVEncCommonMeanBitRate` según la estimación, perfil Constrained Baseline. Fotograma clave bajo demanda con `AVEncVideoForceKeyFrame`.
   - Se comprueba en cada marca de gráfica (NVIDIA, Intel, AMD) que los ajustes se respetan: algunos fabricantes ignoran parte. La investigación avisa de que algunos drivers recientes de NVIDIA podrían no registrar el codificador H.264 de Media Foundation; si es así, se usa openh264 en esos equipos (y se valora NVENC directo en una versión posterior).
3. `soft.rs` (respaldo): `openh264` con `UsageType::ScreenContentRealTime`, control por bitrate y sin B. Conversión a I420 en CPU desde una textura de copia (crate `yuv`).
4. Elección: hardware si arranca y produce el primer fotograma en menos de 2 s; si falla en cualquier momento, cambio en caliente a software con un fotograma clave. Ajuste «Usar la tarjeta gráfica para la imagen» para desactivarlo a mano, que es el arreglo más común de la pantalla negra en RustDesk.
5. Cada fotograma clave lleva SPS y PPS.

Hecho cuando: un ejemplo captura y codifica a un `.h264` que se reproduce con `ffplay`, el decodificador de Reflex (`src/mf_h264.rs`) lo abre, el retardo de codificar está por debajo de 10 ms por fotograma a 1080p con hardware, y la vuelta a software funciona forzando un fallo.

## Fase 6: envío y control de calidad

1. Pasar cada fotograma a `str0m` por la API de fotogramas (`Writer`) con su marca de tiempo.
2. Sin colas: si el codificador va atrasado, se descarta el fotograma viejo y se captura el siguiente.
3. `Event::KeyframeRequest` (PLI o FIR del otro lado): forzar fotograma clave, como mucho uno cada 500 ms.
4. Calidad automática con `Event::EgressBitrateEstimate`:
   - tasa objetivo según resolución (orientativo: 2-4 Mbps a 1080p y 30 fps en ofimática, hasta 8 Mbps con mucho movimiento; mínimo útil unos 500 kbps);
   - se reconfigura el codificador como mucho una vez por segundo, con margen para no oscilar;
   - con poco ancho de banda se bajan primero los fps (30 → 15 → 5) y después la resolución (como RustDesk en `video_qos.rs`);
   - opciones en la barra de la sesión: «Automática», «Más fluida» (prima fps) y «Más nítida» (prima calidad).
5. Estadísticas para el diagnóstico: fps enviados, tasa, retardo de ida y vuelta, tipo de conexión (directa en la misma red, directa a través de internet, reenviada).

Hecho cuando: entre dos PC de redes distintas se ve el escritorio fluido, al limitar el ancho de banda (por ejemplo con un programa de límite de red o compartiendo datos del móvil) baja la calidad sin cortarse, y vuelve a subir al quitar el límite.

## Fase 7: recepción y vista en el PC que ayuda

0. Decodificador: el de Media Foundation ya se quedó sin imagen en Reflex con flujos sin fotogramas B (por eso Android usa OpenH264). En Desk se empieza con OpenH264 y se prueba Media Foundation como opción, o se vuelve a OpenH264 solo si no hay imagen en unos 500 ms. Se prueba con lo que sacan los codificadores de NVIDIA, Intel y AMD. La conversión YUV a RGBA va por CPU y sube la textura entera en cada fotograma, así que se limita la resolución que se envía (por ejemplo 1920 de ancho como mucho al principio).
1. `Event::MediaData` de `str0m` (ya reordena; `set_reordering_size_video` pequeño). Decodificar en cuanto el fotograma está completo, con el decodificador de `src/mf_h264.rs`.
2. Si falta un fotograma de referencia: pedir fotograma clave (`request_keyframe`) y congelar la última imagen buena en vez de mostrar imagen rota.
3. Dibujar con el camino de `src/video.rs` (textura egui), ajustando a la ventana con bandas y manteniendo la proporción. Cursor dibujado encima con la forma y la posición recibidas.
4. Modos de vista: ajustar a la ventana, tamaño real con desplazamiento, pantalla completa (F11 y botón).
5. Varias pantallas: selector «Pantalla 1 de 2» que pide al otro lado cambiar de monitor.

Hecho cuando: se ve el escritorio remoto nítido, el cursor va suave aunque el vídeo baje de fps, y cambiar de monitor y de modo funciona.

## Fase 8: ratón y teclado

En el PC que ayuda (`src/desk/input_capture.rs`):
1. Ratón: posición en coordenadas del monitor remoto normalizadas (0 a 1), botones, rueda vertical y horizontal. Solo cuando el puntero está sobre la imagen.
2. Teclado: se manda la tecla física (código de escaneo y si es extendida). Así se respeta la distribución del teclado del otro PC (modo «mapa» de RustDesk).
3. Para que Win, Alt+Tab, Ctrl+Esc y similares lleguen al otro PC: gancho `WH_KEYBOARD_LL` en un hilo propio con su bucle de mensajes (nunca en el hilo de egui: si un fotograma tarda más que `LowLevelHooksTimeout`, Windows quita el gancho sin avisar), que manda las teclas directamente al hilo de red. Activo solo mientras la ventana de la sesión tiene el foco y el puntero está dentro (o en pantalla completa). Al perder el foco, se manda soltar todas las teclas pulsadas.
4. Botón «Ctrl+Alt+Supr»: sin servicio no puede abrir la pantalla segura de Windows. Se manda la combinación y, si el otro lado detecta que no se pudo, se muestra «Ese atajo solo lo puede pulsar la persona del otro PC».

En el PC ayudado (`src/desk/input_inject.rs`):
5. Ratón con `SendInput` y `MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`, convirtiendo a 0..65535 sobre el escritorio virtual (`SM_XVIRTUALSCREEN` y compañía), teniendo en cuenta el monitor que se está viendo.
6. Teclado con `KEYEVENTF_SCANCODE` y `KEYEVENTF_EXTENDEDKEY` para las teclas con prefijo E0 (flechas, Insert, Supr, Inicio, Fin, RePág, AvPág, Ctrl y Alt derechos, Intro y «/» del teclado numérico, Win). AltGr se trata como Ctrl izquierdo + Alt derecho.
7. Registro de teclas pulsadas: se sueltan todas al cortar, al quitar el permiso de control y si llevan más de 30 s pulsadas sin noticias.
8. Ventanas de administrador (UIPI): `SendInput` falla en silencio. Detectar si la ventana en primer plano pertenece a un proceso elevado (`GetForegroundWindow`, `OpenProcessToken`, `TokenElevation`) y avisar al que ayuda: «Esa ventana es de administrador. Solo la puede usar la persona del otro PC.»
9. Si el permiso de control está quitado, no se aplica nada y el que ayuda ve un candado en la barra.

Pruebas obligatorias (los problemas más repetidos en RustDesk): teclas muertas del español (acentos y diéresis), «ñ», AltGr (@, #, €, [, ], {, }), «ç», Bloq Mayús y Bloq Num, Win, Alt+Tab, Ctrl+C/Ctrl+V, flechas, teclado numérico, con los dos PC en español y con uno en inglés.

Hecho cuando: todas las pruebas de la lista pasan y ninguna tecla se queda pulsada al cortar o al cambiar de ventana.

## Fase 9: portapapeles

1. Escucha con una ventana solo de mensajes (`HWND_MESSAGE`), `AddClipboardFormatListener` y `WM_CLIPBOARDUPDATE`. Lectura y escritura con `arboard` (o directo con `CF_UNICODETEXT`).
2. Solo texto Unicode en la primera versión, hasta 1 MB. Más grande: no se manda y el que lo copió ve «El texto copiado es demasiado grande para pasarlo».
3. Sin ecos: al escribir lo que llega del otro PC se guarda `GetClipboardSequenceNumber()` y se ignora ese aviso; además se compara un hash con lo último enviado o recibido, y se marca con un formato propio (`ReflexDeskOwner`).
4. Respetar a los gestores de contraseñas: no mandar nada que lleve los formatos `ExcludeClipboardContentFromMonitorProcessing` o `CanIncludeInClipboardHistory` a 0.
5. Reintentos (3, con 50 ms) si otra aplicación tiene el portapapeles abierto.
6. Solo funciona si el ayudado lo permitió; se puede quitar en mitad de la sesión.

Hecho cuando: copiar en un PC y pegar en el otro funciona en los dos sentidos, con acentos y emojis, sin bucles, y deja de funcionar al quitar el permiso.

## Fase 10: interfaz completa

Todo con eframe/egui, en el estilo de la maqueta B. Tokens de color y tipos de letra tomados de `docs/marca/tokens.json`; Sora, Inter y JetBrains Mono como en Reflex. Tema claro por defecto y oscuro en Ajustes. Responsive: la ventana funciona desde 900 x 600 hasta pantalla completa; por debajo de unos 1000 px de ancho los dos monitores se apilan.

1. **Inicio** (maqueta «Dos pantallas»):
   - Barra de título propia (como Reflex en `src/window.rs`), con «Listo para recibir», Ajustes y los botones de ventana.
   - Monitor «Este PC» en azul Reflex con el código grande, «Copiar el código» y «Código nuevo» (con confirmación: «Quien tenga tu código viejo ya no podrá llamarte»).
   - Monitor «Otro PC» con el campo de 9 cifras (acepta espacios y guiones al pegar), el botón Conectar y la línea «Directo y cifrado» entre los dos.
   - Debajo, «Tus equipos» (pantallita del color de cada uno, estado, clic para conectar, clic derecho para renombrar, cambiar color o quitar) y «Últimas conexiones».
   - Estados: conectando («Llamando al PC de Mamá...» con Cancelar), rechazado, sin respuesta (30 s), apagado, sin conexión al servidor.
2. **Petición entrante**: el nombre lo pone quien llama, así que debajo se muestra siempre su código y si es un equipo guardado con la clave comprobada («Alejandro, de tus equipos») o alguien nuevo («Alguien con el código 123 456 789, no está en tus equipos»). El monitor «Este PC» pasa a «Alejandro quiere entrar», con los interruptores «Puede usar tu ratón y teclado» y «Puede usar tu portapapeles», «Dejarle entrar» y «Rechazar», y la cuenta atrás de 30 s. La ventana se trae al frente y parpadea en la barra de tareas (`FlashWindowEx`). El otro monitor muestra el color del que llama y la línea se pone verde con «Llamando». Si llega otra petición mientras hay sesión: se responde «ocupado».
3. **Sesión (el que ayuda)**: barra arriba con «Este PC», una línea dibujada con «18 ms» y «PC de Mamá», pantalla, calidad, Ctrl+Alt+Supr, pantalla completa, ocultar la barra y Cortar. Avisos dentro de la imagen (pantalla protegida, ventana de administrador, sin control).
4. **Tu PC mientras te ayudan (el ayudado)**:
   - La ventana principal se minimiza y aparece un panel pequeño, siempre encima (`WS_EX_TOPMOST`), arrastrable, con la pantallita del color del otro, «Alejandro está controlando tu PC» o «está viendo tu pantalla», el tiempo, los dos interruptores y un botón grande «Cortar».
   - Marco de color alrededor de toda la pantalla (ventana transparente que no recibe clics, `WS_EX_LAYERED | WS_EX_TRANSPARENT`), para que siempre se sepa que hay alguien.
   - Ese panel y el marco no salen en la captura (`SetWindowDisplayAffinity(WDA_EXCLUDEFROMCAPTURE)`), así no estorban al que ayuda.
5. **Ajustes**, sin barra lateral, en columnas de etiqueta y panel:
   - Este PC: nombre que ven los demás.
   - Cuando alguien quiera entrar: «Preguntarme siempre» o «No aceptar conexiones».
   - Imagen: calidad por defecto y «Usar la tarjeta gráfica para la imagen».
   - Portapapeles compartido por defecto.
   - General: idioma, tema (Claro por defecto, Oscuro, el del sistema) y «Abrir Reflex Desk al iniciar Windows» (desactivado por defecto; clave `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`).
   - Acerca de: versión, «Libre, open source y sin límite de tiempo», enlace al código, y «Copiar diagnóstico» (versión, Windows, gráfica, codificador usado, último error).
6. Una sola instancia (`src/instance.rs`): abrir otra vez trae la ventana al frente.
7. Accesibilidad: todo usable con teclado, foco visible y textos con contraste suficiente en los dos temas.

Hecho cuando: todas las pantallas y estados existen en los dos temas y en los dos idiomas, se revisan con capturas a 1920 x 1080 y a 1000 x 650, y una persona que no conoce la app consigue recibir ayuda sin instrucciones.

## Fase 11: actualizador

1. Reutilizar `src/update.rs` con un parámetro para el nombre del archivo: `ReflexDesk-{versión}-setup.exe` y `ReflexDesk-{versión}-portable-win-x64.zip`. El de Reflex sigue buscando `Reflex-{versión}-setup.exe`, así que no se pisan. Pruebas nuevas en `update.rs` para los dos nombres.
2. Nunca se actualiza en mitad de una sesión: se espera a que termine.

## Fase 12: instalador personalizado y versión portable

1. `installer/desk.iss`, con la misma técnica que `installer/reflex.iss` (ventana sin bordes con esquinas redondeadas, asistente oculto, piezas BMP a 100/125/150/200 %, generadas desde HTML con `installer/diseno/`), pero con pantallas propias en el estilo de la maqueta B:
   - Bienvenida: carpeta (con «Cambiar»), «Acceso directo en el escritorio» y «Abrir Reflex Desk al iniciar Windows» (desmarcado).
   - Instalando: progreso.
   - Listo: «Abrir Reflex Desk».
   - Actualizar o instalar de cero si ya hay una versión, y desinstalador personalizado, como el de Reflex 0.1.6.
2. `desk.iss` con su propio `AppId`, su propia carpeta de origen y su propia regla del Firewall con nombre propio («Reflex Desk»), porque el desinstalador de Reflex borra la suya por el nombre «Reflex». Regla de entrada UDP para `ReflexDesk.exe` solo en redes privadas (para WebRTC la de públicas probablemente sobra); se quita al desinstalar. Al desinstalar se conservan los datos de `%LOCALAPPDATA%\Reflex Desk` salvo que se marque «Borrar también mis equipos e historial».
3. Portable: `ReflexDesk-{versión}-portable-win-x64.zip` con el exe, `portable.txt`, LICENSE, README y THIRD_PARTY. Sin regla de Firewall (Windows preguntará la primera vez).
4. `THIRD_PARTY.md` actualizado con las licencias nuevas (`str0m`, `tungstenite`, `if-addrs`, `arboard` y las que arrastren).
5. Sin empaquetar con UPX (dispara antivirus). Firma de código: ver «Preguntas abiertas».

Hecho cuando: el instalador funciona en un Windows limpio a 100 % y a 150 % de escala, actualiza sobre sí mismo, desinstala limpio y la portable arranca sin instalar.

## Fase 13: CI y release

1. `ci.yml`: compilar y probar los dos ejecutables; job del servidor con `npm ci` y `vitest`.
2. `release.yml` (o el flujo actual de releases): además de lo de Reflex, compila `ReflexDesk.exe`, el instalador `ReflexDesk-X-setup.exe` y el zip portable, y los sube a la misma release. Comprobar que los nombres de salida coinciden con los de subida.
3. En `softprops/action-gh-release`, `fail_on_unmatched_files: true`, para que la release falle si un nombre de Desk no coincide en vez de subirse sin él.
4. Publicar los SHA-256 de cada archivo en las notas de la release.
5. Notas de release en inglés con el formato de las de Reflex.
6. Antes de crear el tag y publicar, se pide confirmación al usuario.

## Fase 14: pruebas finales

Matriz mínima, a mano:

| Caso | Qué se comprueba |
| --- | --- |
| Misma red, dos PC | Conexión, imagen, control, portapapeles |
| Casa a casa (dos routers distintos) | Conexión directa por STUN |
| Uno con datos del móvil (CGNAT) | Si conecta o da el mensaje claro de que no se pudo |
| Portátil con dos gráficas | Captura y codificador |
| NVIDIA, Intel y AMD | Codificador por hardware o vuelta a software |
| Dos monitores, uno girado | Selector y coordenadas del ratón |
| Escala 100 %, 125 %, 150 % y 200 % | Coordenadas e imagen nítida |
| UAC y Win+L en el ayudado | Aviso y recuperación |
| Ventana de administrador | Aviso de que no se puede controlar |
| Teclado español en los dos, y español con inglés | Lista de teclas de la fase 8 |
| Cortar desde cada lado y cortar la red | Nada se queda colgado ni pulsado |
| Sesión de 2 horas | Memoria estable, sin cortes |
| Instalador, actualización, desinstalación y portable | Fase 12 |

Además, una prueba con alguien que no sepa de informática: tiene que poder dictar su código y aceptar sin ayuda.

## Riesgos y cómo los cubrimos

| Riesgo | Qué hacemos |
| --- | --- |
| `str0m` no encaja o falla con H.264 | Prueba de concepto en la fase 0; plan B `webrtc` 0.21 |
| Routers que no dejan conexión directa (en torno al 15-20 % según cifras antiguas) | Mensaje claro y registro del tipo de fallo para medirlo; TURN preparado como fase posterior |
| Codificador de hardware ausente o con pantalla negra (NVIDIA sobre todo) | Vuelta automática a openh264 y ajuste para desactivarlo |
| Plan gratuito de Cloudflare se queda corto | Shards, hibernación y presencia poco frecuente; vigilar el panel de uso; el diseño admite pasar a pago (5 USD al mes) sin cambios |
| Antivirus que marcan el exe como sospechoso | Sin UPX, firma de código si se decide, hashes publicados, envío a Microsoft para revisión |
| Teclas que se quedan pulsadas o distribuciones distintas | Registro de teclas pulsadas y pruebas de la fase 8 |
| Ventanas de administrador y UAC sin servicio | Aviso claro; es una limitación aceptada por diseño |
| Alguien intenta adivinar códigos | Aceptar siempre, límites por código e IP, solo clientes autenticados |

## Preguntas abiertas para el usuario

1. **Reenvío (TURN) en la primera versión o después.** Sin él, en torno a 1 de cada 5 conexiones entre redes complicadas puede fallar. Con TURN de Cloudflare son 1.000 GB al mes gratis y luego 0,05 USD por GB, y puede pedir tarjeta. Propuesta: después, cuando midamos cuántas fallan.
2. **Firma de código (Authenticode).** Evita avisos de SmartScreen y de antivirus, pero cuesta dinero (Azure Trusted Signing, unos 10 USD al mes, o un certificado). Propuesta: no en la primera versión, igual que Reflex hoy.
3. **Nombre del subdominio de Cloudflare** donde irá el servidor (sale de la cuenta del usuario).

## Lo que queda a criterio de quien construye

- El formato exacto de los mensajes del canal de datos (propuesta: JSON pequeño para control y binario para el cursor).
- El reparto fino de módulos dentro de `src/desk/`.
- Los valores concretos de bitrate, fps y tiempos de espera, partiendo de los de este plan.
