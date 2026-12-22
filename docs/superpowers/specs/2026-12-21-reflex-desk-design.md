# Reflex Desk: diseño

> Documento de partida. El instalador y la versión portable que se mencionan aquí se descartaron: Reflex Desk es solo `ReflexDesk.exe`. Lo que hay ahora está en [docs/REFLEX_DESK.md](../../REFLEX_DESK.md).

Fecha: 21 de diciembre de 2026. Estado: pendiente de aprobación.

## Qué es y por qué

Reflex Desk es un escritorio remoto para Windows de la familia Reflex: ves y controlas otro PC con un código, como AnyDesk, pero libre, gratis y sin límite de tiempo. Sirve para ayudar a la familia o a amigos con su ordenador y para que te ayuden a ti. Lo puede usar cualquiera, también quien no sabe de informática.

La alternativa conocida es AnyDesk, que corta las sesiones largas o pide licencia; RustDesk existe, pero el usuario quiere una app propia dentro de la familia Reflex, con su diseño y su servidor.

## Objetivos de la primera versión

- Ver la pantalla del otro PC y controlarlo con ratón y teclado.
- Portapapeles compartido de texto en los dos sentidos.
- Conectarse con un código de 9 cifras; el otro PC siempre tiene que aceptar.
- Lista de equipos guardados con su estado (encendido o apagado) e historial de conexiones.
- Imagen directa entre los dos PC y cifrada de punta a punta.
- Español e inglés, tema claro por defecto y tema oscuro.
- Instalador propio y personalizado, y actualizador.

## Fuera de la primera versión

- Enviar archivos, sonido y chat.
- Controlar las ventanas de administrador y la pantalla de UAC del otro PC: necesitaría un servicio de Windows con permisos de sistema, y no se hará sin que el usuario lo decida expresamente. Si sale un aviso de UAC, el que ayuda lo ve congelado y el ayudado tiene que aceptarlo él.
- Reenvío por servidor (TURN) para routers que no dejan conexión directa. El diseño lo deja preparado.
- macOS, Linux y móviles.

## Lo que no puede pasar

- Que se pueda entrar en un PC que no tenga Reflex Desk abierto. Nada de servicios en segundo plano escuchando ni de acceso sin nadie delante, tampoco en versiones futuras. (Decisión del usuario.)

- Que alguien entre sin que la persona del otro PC lo acepte en ese momento.
- Que el que recibe ayuda no sepa que hay alguien conectado o no pueda cortar con un clic.
- Que el servidor vea la imagen, el teclado o el portapapeles.
- Que haga falta crear una cuenta.

## Enfoques considerados

1. **WebRTC (elegido).** Resuelve atravesar los routers (ICE con STUN), cifra (DTLS y SRTP) y da canales de datos. El servidor solo intercambia el «saludo». Permite añadir TURN más adelante sin tocar el resto. En contra: dependencia grande y menos rodada que la de C++.
2. **Basarse en el código de RustDesk.** Captura y protocolo probados, pero su red va unida a sus servidores hbbs/hbbr, arrastra mucho código y obliga a licencia AGPL.
3. **Protocolo propio sobre QUIC (`quinn`).** Ligero y nuestro, pero habría que programar a mano el paso por los routers y el reenvío.

El usuario eligió el 1. Tras investigar, la librería será `str0m` 0.26 (WebRTC en Rust puro, con control de ancho de banda GCC/TWCC, NACK y peticiones de fotograma clave de serie); `webrtc-rs` 0.21 queda como plan B. Detalles en `docs/superpowers/research/2026-12-21-reflex-desk-research.md`.

## Decisiones tomadas

- **Lenguaje e interfaz:** Rust con eframe/egui (renderizador glow), igual que Reflex.
- **Diseño visual:** el del artefacto «Reflex Desk: diseño de la app» (https://claude.ai/artifact/R6nB85HtoWRBYGubA14emS), propuesta B «Dos pantallas»: dos monitores dibujados, el tuyo con tu código en azul Reflex y el otro con el campo para escribir su código, unidos por una línea. Debajo, «Tus equipos» con una pantallita del color de cada persona y «Últimas conexiones». Sin barra lateral. Tema claro por defecto. Las pantallas de sesión, «tu PC mientras te ayudan» y ajustes se hacen en Rust con el mismo estilo, sin maqueta previa.
- **Servidor:** un Worker de Cloudflare en la cuenta del usuario, plan gratuito, sin tarjeta.
- **Repositorio y releases:** el mismo repositorio y las mismas releases que Reflex.
- **Instalador:** Inno Setup totalmente personalizado, con la técnica del de Reflex y pantallas propias.
- **Arranque con Windows:** opción en Ajustes, desactivada por defecto. Sin icono en la bandeja en la primera versión: con la app cerrada nadie puede conectarse a ese PC, y en «Tus equipos» sale como apagado. (Decisión del usuario.)
- **Primera conexión:** se confía en la clave del otro PC la primera vez, como AnyDesk o SSH, y se avisa si cambia después. Sin pasos extra de verificación. (Decisión de quien escribe el diseño; el usuario puede cambiarla.)
- **Identidad por usuario de Windows:** el código y las claves los crea la app la primera vez que se abre, no el instalador, en `%LOCALAPPDATA%\Reflex Desk`. Cada cuenta de Windows tiene su código. (Decisión de quien escribe el diseño.)
- **Versión portable:** sí, como la de Reflex, porque es muy útil para ayudar a alguien sin instalarle nada. (Decisión de quien escribe el diseño.)
- **Versión y releases:** número de versión compartido con Reflex en la misma release, como pidió el usuario. Consecuencia aceptada: el actualizador de Reflex puede avisar de una versión nueva aunque solo cambie Reflex Desk. (Decisión de quien escribe el diseño.)
- **Servidor desplegado a mano** con wrangler desde la cuenta del usuario; la dirección va como constante en el código y se puede cambiar al compilar con una variable de entorno. (Decisión de quien escribe el diseño.)

## Cómo funciona

### Piezas

```
PC que ayuda (ReflexDesk.exe)             PC ayudado (ReflexDesk.exe)
  egui: inicio, sesión                      egui: inicio, petición, aviso de control
  decodificador H.264 (Media Foundation)    captura (Desktop Duplication) + codificador H.264
  envía ratón, teclado, portapapeles        aplica ratón y teclado (SendInput), portapapeles
            \                                  /
             \---- WebRTC directo, cifrado ---/
              \                              /
               Worker de Cloudflare (solo el saludo y quién está encendido)
```

### Identidad y código

- Cada PC genera al instalar un código de 9 cifras y un par de claves ed25519, guardados en `%LOCALAPPDATA%\Reflex Desk`.
- El código es estable (así funcionan «Tus equipos»), pero «Código nuevo» lo cambia y el viejo deja de servir.
- El Worker reserva el código para la clave pública que lo registró primero; solo ese PC puede volver a usarlo. Así nadie puede suplantar el código de otro.

### Servidor (Worker de Cloudflare)

- Carpeta `server/` del repositorio, en TypeScript, desplegada con wrangler en un subdominio `workers.dev`.
- 16 Durable Objects «shard» (código módulo 16) con WebSockets en modo hibernación; cada socket lleva el código como etiqueta. Un objeto por código no cabría en el plan gratuito al consultar estados.
- Cada Reflex Desk abierto mantiene un WebSocket con el shard de su código, con latido ping/pong por respuesta automática (gratis). Eso da el estado «Encendido».
- Al conectar, el que ayuda manda al objeto del código destino su nombre, su código y su oferta SDP. El objeto la reenvía, el ayudado acepta o rechaza, y la respuesta SDP y los candidatos ICE vuelven por el mismo camino.
- Consulta de estado: el cliente pregunta por varios códigos a la vez para pintar «Tus equipos».
- Límites del plan gratuito (100.000 peticiones al día) de sobra para el uso previsto. Límite de intentos por IP para que no se puedan adivinar códigos a fuerza bruta.
- STUN: `stun.cloudflare.com`. TURN de Cloudflare queda para después.

### Seguridad

- Todo el tráfico entre PC va cifrado por WebRTC (DTLS y SRTP).
- Para que el servidor no pueda ponerse en medio, cada PC firma con su clave ed25519 la huella DTLS de su SDP, y el otro la comprueba. La clave del destino se guarda la primera vez (en «Tus equipos») y se avisa si cambia.
- Nada entra sin aceptar en el PC ayudado. La petición caduca a los 30 segundos.
- El ayudado elige al aceptar si el otro puede usar ratón y teclado y el portapapeles, y puede cambiarlo o cortar en cualquier momento.

### Imagen

- Captura: DXGI Desktop Duplication, con GDI de respaldo. El puntero va aparte por el canal de datos y lo dibuja el que ayuda.
- Codificación: H.264 con Media Foundation (hardware si lo hay); si falla, `openh264` por software, que ya es dependencia de Reflex.
- Envío: pista de vídeo WebRTC (RTP H.264). Calidad automática con la estimación de ancho de banda de str0m (baja primero los fotogramas por segundo y luego la calidad), con opciones «más fluida» y «más nítida» y un ajuste para desactivar el codificador por hardware.
- Recepción: el decodificador Media Foundation que ya existe en `src/mf_h264.rs` y el dibujado de `src/video.rs`.
- Varias pantallas: se elige cuál ver.

### Control y portapapeles

- Canal de datos fiable y ordenado con mensajes pequeños: movimiento y clics de ratón en coordenadas normalizadas, rueda, teclas por código de escaneo, combinación Ctrl+Alt+Supr (sin servicio, solo abre lo que Windows permita).
- En el ayudado se aplican con `SendInput`.
- Portapapeles de texto en los dos sentidos al cambiar, solo si el ayudado lo permitió.

### Estructura del código

- Un segundo ejecutable en el mismo crate: `[[bin]] name = "ReflexDesk"`, con su código en `src/desk/`.
- Comparte con Reflex `mf_h264.rs`, `video.rs`, `i18n.rs`, `logs.rs`, `instance.rs` y el actualizador.
- Datos en `%LOCALAPPDATA%\Reflex Desk`: identidad, equipos guardados, historial y ajustes.

### Instalador y releases

- `installer/desk.iss` con sus pantallas generadas desde HTML como el de Reflex (bienvenida con carpeta y acceso directo, instalando, listo) y su regla del Firewall para `ReflexDesk.exe`.
- En cada release se sube además `ReflexDesk-X-setup.exe`. El actualizador de Reflex ya busca el nombre exacto `Reflex-X-setup.exe`, así que no se pisan; el de Reflex Desk buscará `ReflexDesk-X-setup.exe`.
- Las dos apps comparten número de versión.

## Lo que queda a criterio de quien lo construya

- El formato exacto de los mensajes del canal de datos y del WebSocket.
- Cómo repartir `src/desk/` en módulos.
- Los valores concretos de bitrate y de fotogramas por segundo.
- Los textos del instalador, siempre en la voz de la marca.
