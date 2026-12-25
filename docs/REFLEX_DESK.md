# Reflex Desk: dónde está cada cosa

Reflex Desk es el escritorio remoto. Vive en este mismo repositorio que Reflex (el que duplica el móvil), pero es otro programa, con su propio ejecutable, su propia versión y sus propias releases.

Todo está en la rama `main`. Para trabajar en algo, abre una rama desde `main` y bórrala al juntarla.

## Carpetas

| Qué | Dónde |
|---|---|
| La app | `src/desk/` (empieza en `src/desk/main.rs`) |
| Su versión | `src/desk/VERSION` |
| El servidor que presenta a los dos PC | `server/` (con su README) |
| Icono y manifiesto de Windows | `assets/desk*` |
| Datos de la app de Mac y su `.dmg` | `assets/mac/` |
| Módulos compartidos con Reflex | `src/app_id.rs`, `h264.rs`, `i18n.rs`, `mf_h264.rs`, `instance.rs`, `logs.rs`, `paths.rs`, `update.rs` (en Mac, también `update_mac.rs`) |
| Diseño y plan de partida | `docs/superpowers/` |
| Compilación y releases | `.github/workflows/ci.yml` (jobs `desk-cache`, `desk`, `desk-linux`, `desk-mac` y los que publican) |

`src/iphone/`, `src/android/`, `android/` e `installer/` son de Reflex, no de Reflex Desk.

## Qué hace cada archivo de `src/desk/`

| Archivo | Para qué |
|---|---|
| `app.rs` | La ventana: inicio, petición, sesión, panel, ajustes, marco y números de las pantallas |
| `ui.rs`, `theme.rs` | Botones, iconos e interruptores; colores de los temas claro, oscuro y grafito |
| `call.rs` | Estado de la llamada, sin interfaz: quién llama, quién acepta y cómo acaba |
| `signal.rs`, `protocol.rs` | Conexión con el servidor y sus mensajes (los mismos que `server/src/protocol.ts`) |
| `rtc.rs` | Conexión WebRTC directa entre los dos PC |
| `session_io.rs` | Lo que viaja durante la sesión: permisos, ratón, teclado, pantallas compartidas |
| `stream.rs`, `codec.rs` | Enviar y recibir la imagen; H.264 |
| `capture/` | Capturar la pantalla y saber qué monitores hay |
| `input.rs` | Formato de los eventos de ratón y teclado |
| `input_capture/` | Recoger el ratón y el teclado de quien ayuda |
| `input_inject/` | Aplicarlos en el PC ayudado |
| `local_mouse/` | Saber si la persona del PC ayudado mueve su ratón, que manda sobre el de quien ayuda |
| `overlay/` | Las ventanas que van encima de la pantalla (marco y números) |
| `platform/` | Arranque con el PC, acceso del menú, nombre del PC y permiso del sistema |
| `linux/` | Lo que solo usa Linux: portales del escritorio, GStreamer, teclado y ventana de Wayland |
| `mac/` | Lo que solo usa el Mac: permisos, teclado, puntero y VideoToolbox |
| `admin.rs` | Permiso de administrador (una copia elevada que solo aplica ratón y teclado) |
| `clipboard/`, `sound.rs` | Portapapeles y sonido |
| `identity.rs`, `secret/` | El código de 9 cifras y la clave del PC (cifrada en Windows; en Mac, en el llavero; en Linux, en un archivo que solo lee el usuario) |
| `store.rs`, `config.rs` | Lo que se recuerda entre aperturas; servidor y tiempos fijos |

En las carpetas, `mod.rs` tiene lo común y `win.rs`, `linux.rs` y `mac.rs` lo de cada sistema.

## Idiomas

Está en español e inglés. Sigue el idioma del sistema (español si empieza por «es», inglés con cualquier otro) y se puede cambiar en Ajustes. Los textos van en el código, los dos juntos: `tr("español", "inglés")` o `tf!` si llevan datos (ver `src/i18n.rs`). Los títulos internos de las ventanas de `overlay/` no se traducen, porque sirven para encontrarlas.

## Ubuntu (beta)

Está pensado para Ubuntu 24.04 o posterior con GNOME en Wayland. La pantalla, el ratón y el teclado pasan por los portales del escritorio, así que la persona tiene que confirmarlo también en el aviso de su sistema. La imagen y el sonido van por GStreamer, que se carga al usarlo.

Límites conocidos:

- El ratón de la persona manda cuando lo mueve, pero no si solo hace clic o usa la rueda. Fuera de GNOME no se detecta.
- No hay marco azul en la pantalla: el aviso lo pone el propio escritorio.
- Falta probarlo con varias pantallas, con escala y en más equipos.

## macOS (beta)

Para macOS 13 o posterior en Macs con chip de Apple. Es el mismo programa: las partes de Mac están en `mac.rs` dentro de cada carpeta y en `src/desk/mac/`.

| Parte | Con qué |
|---|---|
| `capture/`, y el sonido del Mac | ScreenCaptureKit |
| `mac/gpu_encode.rs` | VideoToolbox (el chip de Apple). Si falla, OpenH264 en el procesador, sin tocar nada |
| `input_inject/`, `input_capture/`, `local_mouse/` | `CGEvent` y `CGEventTap` |
| `mac/keymap.rs` | De los códigos de tecla de Windows, que son los que viajan, a los de Mac y al revés |
| `clipboard/` | `NSPasteboard` |
| `secret/` | El llavero |
| `overlay/` | Ventanas de AppKit por encima de la barra de menús, que `capture/` quita de la imagen |
| `platform/` | Arranque con un agente en `~/Library/LaunchAgents` |

Teclas, de un Mac a un PC: Command izquierda es Ctrl, Option es Alt y AltGr, Command derecha es la tecla Windows y Command+Tab es Alt+Tab. De un PC a un Mac: Ctrl izquierda es Command, Ctrl derecha o Windows izquierda es Control y Alt es Option.

Apps a pantalla completa: cada una sale en el selector del otro equipo como una pantalla más, detrás de las de verdad, y al elegirla el Mac pasa a ella (`mac/spaces.rs`). Elegir la pantalla vuelve al escritorio. Solo salen las de las pantallas que se comparten, y solo si el otro puede usar el ratón y el teclado, porque también cambia lo que ve la persona del Mac. La lista de escritorios sale de dos funciones de macOS sin documentar: si faltan, no salen y lo demás sigue igual.

El Dock escondido y la barra de menús de una app a pantalla completa salen al llevar el ratón al borde: `input_inject/mac.rs` insiste medio segundo, que es lo que pide macOS.

Permisos, que da siempre la persona en Ajustes del Sistema:

- **Grabación de pantalla:** para enseñar la pantalla y su sonido. macOS puede pedir que se reabra la app.
- **Accesibilidad:** para que el otro use el ratón y el teclado, y para mandar atajos como Command+Tab.
- **Portapapeles** (macOS 15.4 o posterior): macOS pregunta al compartir lo que se copia. Si se dice que no, no se vuelve a preguntar en esa conexión.
- **Red local** (macOS 15 o posterior): para conectar directamente en la misma red.

Límites conocidos:

- Solo se comparte texto en el portapapeles. No se manda lo que los gestores de contraseñas marcan como secreto.
- Si el cortafuegos de macOS bloquea las conexiones entrantes de Reflex Desk, puede no conectar.
- Mientras alguien quiere entrar o está dentro, Reflex Desk no sale en el Dock: es lo que pide macOS para que el panel y el marco se vean también encima de una app a pantalla completa. Vuelve al cortar.
- Las apps a pantalla completa salen en el selector solo con su número: el nombre no va en los mensajes.
- Con el Mac bloqueado no se manda imagen. Vuelve sola al desbloquearlo.
- Hay que abrirla desde Aplicaciones: desde el `.dmg` ni se actualiza ni puede abrirse al iniciar sesión.
- Falta probarla entre dos Macs. Los Macs con Intel no tienen versión.

### El instalador de Mac

```sh
MACOSX_DEPLOYMENT_TARGET=13.0 cargo build --release --bin ReflexDesk
assets/mac/empaquetar.sh target/release/ReflexDesk salida
```

Deja `salida/ReflexDesk-macos-arm64.dmg`. Sin certificado lleva una firma local, que solo sirve para probar: macOS no deja abrirla sin permitirlo en Ajustes del Sistema y trata cada versión como otro programa, así que olvida los permisos. Las que se publican necesitan un certificado «Developer ID Application» y el visto bueno de Apple (ver `empaquetar.sh` y el job `desk-mac`).

El actualizador solo cambia la app si la nueva la firma el mismo equipo de Apple (`src/update_mac.rs`). Con firma local solo abre la página de la versión.

## Compilar y probar

```sh
cargo build --bin ReflexDesk
cargo test --bin ReflexDesk
```

Para probar una llamada en un solo PC se abren dos copias con perfiles distintos. Solo en compilaciones de depuración:

| Variable | Qué hace |
|---|---|
| `REFLEX_DESK_PERFIL=nombre` | Perfil aparte, con su propio código |
| `REFLEX_DESK_LLAMAR=código` | Llama a ese código al abrir |
| `REFLEX_DESK_ACEPTAR=1` | Acepta la llamada sola |
| `REFLEX_DESK_SOLO_VER=1` | Entra sin ratón ni teclado |
| `REFLEX_DESK_PANTALLAS=6` | Finge que hay 6 pantallas |
| `REFLEX_DESK_TEMA=oscuro` | Abre con ese tema (`oscuro` o `grafito`) |
| `REFLEX_NO_UPDATE=1` | No busca actualizaciones |

## Publicar una versión

En Windows y Linux no hay instalador ni versión portable: se publican `ReflexDesk.exe` y `ReflexDesk-linux-x64`, que se añaden al menú de aplicaciones y se actualizan solos. En Mac, `ReflexDesk-macos-arm64.dmg`, con la app para arrastrar a Aplicaciones; si su job falla, los otros dos salen igual.

1. Cambia `src/desk/VERSION` y súbelo a `main`.
2. Espera a que terminen bien los jobs de Windows, `desk-cache`, `desk-linux` y `desk-mac`.
3. Crea el tag `reflex-desk-v` seguido de la versión, por ejemplo `reflex-desk-v0.2.0`. Tiene que coincidir con `src/desk/VERSION`.

El CI crea la release y actualiza `reflex-desk-latest`, de donde descarga el botón del README. Los tags `v*` son de Reflex.
