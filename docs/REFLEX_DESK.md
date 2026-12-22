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
| Módulos compartidos con Reflex | `src/app_id.rs`, `h264.rs`, `mf_h264.rs`, `instance.rs`, `logs.rs`, `paths.rs`, `update.rs` |
| Diseño y plan de partida | `docs/superpowers/` |
| Compilación y releases | `.github/workflows/ci.yml` (jobs `desk-cache` y `desk`) |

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
| `capture.rs` | Capturar la pantalla y saber qué monitores hay |
| `input.rs` | Formato de los eventos de ratón y teclado |
| `input_capture.rs` | Recoger el ratón y el teclado de quien ayuda |
| `input_inject.rs` | Aplicarlos en el PC ayudado |
| `admin.rs` | Permiso de administrador (una copia elevada que solo aplica ratón y teclado) |
| `clipboard.rs`, `sound.rs` | Portapapeles y sonido |
| `identity.rs`, `dpapi.rs` | El código de 9 cifras y la clave del PC, cifrada |
| `store.rs`, `config.rs` | Lo que se recuerda entre aperturas; servidor y tiempos fijos |

## Llevarlo a Mac

Hoy solo funciona en Windows. En los demás sistemas `ReflexDesk` se compila, pero solo muestra un aviso y se cierra: en `main.rs` todos los módulos llevan `#[cfg(windows)]`, y sus librerías están en `Cargo.toml` dentro de `[target.'cfg(windows)'.dependencies]`.

Hay que escribir la parte de Mac de estos archivos:

| Archivo | En Windows usa | En Mac haría falta |
|---|---|---|
| `capture.rs` | DXGI y GDI | ScreenCaptureKit, con el permiso de grabar la pantalla |
| `input_inject.rs` | `SendInput` | `CGEvent`, con el permiso de accesibilidad |
| `input_capture.rs` | Gancho de teclado de Windows | Un `CGEventTap` |
| `clipboard.rs` | Portapapeles de Windows | `NSPasteboard` |
| `sound.rs` | WASAPI | ScreenCaptureKit también da el sonido |
| `dpapi.rs` | DPAPI | El llavero |
| `admin.rs` | UAC | Nada: es algo propio de Windows |
| `app.rs` | Marco, números, arranque con el PC, borde de la ventana | Lo equivalente en AppKit |

Además, `str0m` usa ahora el cifrado de Windows (`wincrypto`) y en Mac necesita otro de los que ofrece.

Dos cosas del protocolo que conviene tener en cuenta:

- **Teclas:** viajan como códigos de tecla de Windows (scancodes, ver `input.rs`). En Mac hay que traducirlos a los suyos.
- **Compatibilidad:** los mensajes entre los dos equipos y con el servidor tienen que seguir siendo los mismos, para que un Mac y un Windows se entiendan.

`call.rs`, `signal.rs`, `protocol.rs`, `rtc.rs`, `input.rs`, `store.rs`, `theme.rs` y `ui.rs` no llaman a Windows directamente.

Lo mejor es separar por sistema cada archivo (por ejemplo, `capture/windows.rs` y `capture/macos.rs`) sin cambiar lo que ya funciona en Windows.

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

No hay instalador ni versión portable: se publica solo `ReflexDesk.exe`, que se añade al menú Inicio y se actualiza solo.

1. Cambia `src/desk/VERSION` y súbelo a `main`.
2. Espera a que terminen bien los jobs de Windows y `desk-cache`.
3. Crea el tag `reflex-desk-v` seguido de la versión, por ejemplo `reflex-desk-v0.2.0`. Tiene que coincidir con `src/desk/VERSION`.

El CI crea la release y actualiza `reflex-desk-latest`, de donde descarga el botón del README. Los tags `v*` son de Reflex.
