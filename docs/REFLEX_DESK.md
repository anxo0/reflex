# Reflex Desk: dónde está cada cosa

Reflex Desk es el escritorio remoto. Vive en este mismo repositorio que Reflex Mirror (el que duplica el móvil), pero es otro programa, con su propio ejecutable, su propia versión y sus propias releases.

Todo está en la rama `main`. Para trabajar en algo, abre una rama desde `main` y bórrala al juntarla.

## Carpetas

| Qué | Dónde |
|---|---|
| La app | `apps/desk/` (empieza en `apps/desk/main.rs`) |
| Su versión | `apps/desk/VERSION` |
| El servidor que presenta a los dos PC | `apps/desk/server/` (con su README) |
| Icono y manifiesto de Windows | `assets/desk*` |
| Módulos compartidos con Reflex Mirror | `shared/app_id.rs`, `h264.rs`, `i18n.rs`, `mf_h264.rs`, `instance.rs`, `logs.rs`, `paths.rs`, `update.rs` |
| Diseño y plan de partida | `docs/superpowers/` |
| Compilación y releases | `.github/workflows/ci.yml` (jobs `desk-cache`, `desk`, `desk-linux` y `desk-linux-publish`) |

`src/iphone/`, `apps/mirror/android/`, `apps/mirror/android-app/` y `apps/mirror/installer/` son de Reflex Mirror, no de Reflex Desk.

## Qué hace cada archivo de `apps/desk/`

| Archivo | Para qué |
|---|---|
| `app.rs` | La ventana: inicio, petición, sesión, panel, ajustes, marco y números de las pantallas |
| `ui.rs`, `theme.rs` | Botones, iconos e interruptores; colores de los temas claro, oscuro y grafito |
| `call.rs` | Estado de la llamada, sin interfaz: quién llama, quién acepta y cómo acaba |
| `signal.rs`, `protocol.rs` | Conexión con el servidor y sus mensajes (los mismos que `apps/desk/server/src/protocol.ts`) |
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
| `admin.rs` | Permiso de administrador (una copia elevada que solo aplica ratón y teclado) |
| `clipboard/`, `sound.rs` | Portapapeles y sonido |
| `identity.rs`, `secret/` | El código de 9 cifras y la clave del PC (cifrada en Windows; en Linux, en un archivo que solo lee el usuario) |
| `store.rs`, `config.rs` | Lo que se recuerda entre aperturas; servidor y tiempos fijos |

En las carpetas, `mod.rs` tiene lo común y `win.rs` y `linux.rs` lo de cada sistema.

## Idiomas

Está en español e inglés. Sigue el idioma del sistema (español si empieza por «es», inglés con cualquier otro) y se puede cambiar en Ajustes. Los textos van en el código, los dos juntos: `tr("español", "inglés")` o `tf!` si llevan datos (ver `shared/i18n.rs`). Los títulos internos de las ventanas de `overlay/` no se traducen, porque sirven para encontrarlas.

## Ubuntu (beta)

Está pensado para Ubuntu 24.04 o posterior con GNOME en Wayland. La pantalla, el ratón y el teclado pasan por los portales del escritorio, así que la persona tiene que confirmarlo también en el aviso de su sistema. La imagen y el sonido van por GStreamer, que se carga al usarlo.

Límites conocidos:

- El ratón de la persona manda cuando lo mueve, pero no si solo hace clic o usa la rueda. Fuera de GNOME no se detecta.
- No hay marco azul en la pantalla: el aviso lo pone el propio escritorio.
- Falta probarlo con varias pantallas, con escala y en más equipos.

## Llevarlo a Mac

En Mac `ReflexDesk` se compila, pero solo muestra un aviso y se cierra: en `main.rs` los módulos llevan `#[cfg(any(windows, target_os = "linux"))]`, y sus librerías están en `Cargo.toml` en las secciones de cada sistema.

Hay que añadir un `mac.rs` en estas carpetas, con las mismas funciones que `win.rs` y `linux.rs`:

| Carpeta o archivo | En Windows usa | En Mac haría falta |
|---|---|---|
| `capture/` | DXGI y GDI | ScreenCaptureKit, con el permiso de grabar la pantalla |
| `input_inject/` | `SendInput` | `CGEvent`, con el permiso de accesibilidad |
| `input_capture/` | Gancho de teclado de Windows | Un `CGEventTap` |
| `local_mouse/` | Gancho de ratón de Windows | Un `CGEventTap` |
| `clipboard/` | Portapapeles de Windows | `NSPasteboard` |
| `sound.rs` | WASAPI | ScreenCaptureKit también da el sonido |
| `secret/` | DPAPI | El llavero |
| `overlay/`, `platform/` | Marco, números, arranque con el PC, borde de la ventana | Lo equivalente en AppKit |
| `admin.rs` | UAC | Nada: es algo propio de Windows |

Además, `str0m` usa el cifrado de Windows (`wincrypto`) o, en Linux, `rust-crypto`; en Mac hay que elegir uno de los que ofrece.

Dos cosas del protocolo que conviene tener en cuenta:

- **Teclas:** viajan como códigos de tecla de Windows (scancodes, ver `input.rs`). En Mac hay que traducirlos a los suyos.
- **Compatibilidad:** los mensajes entre los dos equipos y con el servidor tienen que seguir siendo los mismos, para que todos los sistemas se entiendan.

`call.rs`, `signal.rs`, `protocol.rs`, `rtc.rs`, `input.rs`, `store.rs`, `theme.rs` y `ui.rs` no llaman a Windows directamente.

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
| `REFLEX_DESK_TECLAS=1` | A los 5 segundos deja las teclas de Windows en el equipo de quien controla |
| `REFLEX_DESK_PANTALLAS=6` | Finge que hay 6 pantallas |
| `REFLEX_DESK_TEMA=oscuro` | Abre con ese tema (`oscuro` o `grafito`) |
| `REFLEX_NO_UPDATE=1` | No busca actualizaciones |

## Publicar una versión

No hay instalador ni versión portable: se publican `ReflexDesk.exe` y `ReflexDesk-linux-x64`, que se añaden al menú de aplicaciones y se actualizan solos.

1. Cambia `apps/desk/VERSION` y súbelo a `main`.
2. Espera a que terminen bien los jobs de Windows, `desk-cache` y `desk-linux`.
3. Crea el tag `reflex-desk-v` seguido de la versión, por ejemplo `reflex-desk-v0.2.0`. Tiene que coincidir con `apps/desk/VERSION`.

El CI crea la release y actualiza `reflex-desk-latest`, de donde descarga el botón del README. Los tags `v*` son de Reflex Mirror.
