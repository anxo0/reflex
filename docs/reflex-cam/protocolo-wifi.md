# Conexión por wifi de Reflex Webcam

Cómo hablan el PC (`apps/webcam/wifi.rs` y `cable.rs`) y la app de Android (`Engine.kt` y `Secure.kt`). Si se cambia un lado, hay que cambiar el otro.

El PC nunca escucha: pregunta en la red y se conecta él al móvil. Así no hay que abrir nada en el cortafuegos de Windows.

## Encontrarse (UDP, puerto 27186 del móvil)

- Cada segundo, el PC pregunta a toda la red, y directamente a las últimas direcciones conocidas: `RWC?1`, su identificador y su nombre, separados por saltos de línea.
- El móvil contesta a quien pregunta: `RWC!1`, su identificador, su puerto TCP, el identificador del PC elegido (o `-`) y su nombre.
- El identificador son los 8 primeros bytes, en hexadecimal, del SHA-256 de la clave pública. Solo sirve para encontrarse: lo que se comprueba es la clave.

## Saludo cifrado (TCP)

1. PC: `RWC1` y el SHA-256 de su parte (la promesa).
2. Móvil: su parte, que es una clave P-256 de un solo uso (65 bytes) y 32 bytes al azar.
3. PC: su parte (97 bytes). El móvil comprueba que cumple la promesa.

Con eso, `all` = SHA-256(`reflex-webcam-1` | promesa | parte del móvil | parte del PC) y `root` = HMAC(`all`, secreto ECDH). De `root` salen las claves AES-256-GCM (`phone\x01` y `pc\x01`) y el número (`number\x01`, 8 primeros bytes, módulo un millón).

Gracias a la promesa, alguien en medio no puede buscar claves hasta que coincida el número: tiene una posibilidad entre un millón por intento.

Cada mensaje es su longitud (4 bytes) y el cifrado de un byte de tipo y el contenido, con un contador por sentido. Primero el móvil y luego el PC mandan el mensaje 0: su clave de siempre y su firma de `phone` o `pc` más `all`.

## Mensajes

| Del móvil | | Del PC | |
|---|---|---|---|
| 1 | Hola: nombre, marca y modelo (`make`, para dibujarlo), si conoce al PC y sus cámaras | 1 | Hola: nombre y si conoce al móvil |
| 2 | Cabecera del vídeo | 2 | Respuesta: 1 sí, 0 no |
| 3 | Imagen: tiempo, si es completa y datos | 3 | Abrir una cámara |
| 4 | Batería | 4 | Zoom de la cámara, linterna y lo que se enseña (`shown`, `x`, `y`): al mover la imagen, el móvil abre el zoom y el PC recorta |
| 5 | Lo que se pulsa en el móvil: tapar, zoom, frontal | 5 | Estado: tapada, si te ven, quién y desde cuándo |
| 6 | Cuartos de vuelta por cómo está puesto | 6 | Adiós |
| 7 | Adiós | 7 | Sigo aquí (cada segundo) |
| 8 | Problema con la cámara | | |
| 9 | Sigo aquí (cada segundo, solo después de la respuesta) | | |

## Quién puede entrar

- El móvil solo atiende al PC que se ha elegido en él, o a uno guardado.
- Si alguno de los dos no conoce al otro, sale el número en los dos y se acepta en el PC en 30 segundos.
- Si uno ha olvidado al otro, se vuelve a preguntar.

**Límite conocido:** el número se acepta en el PC. Quien esté en el mismo wifi y ponga un PC con el mismo nombre podría aceptar en el suyo si el usuario lo elige en el móvil. Por eso la app pide comprobar que el número sale en la pantalla del PC. El QR lo resolverá, porque llevará la clave del PC.

## Probarlo sin móvil

Con un emulador sin wifi simulado (`-feature -Wifi,-VirtioWifi`) y los puertos abiertos (`adb emu redir add udp:27186:27186` y `tcp:27187:27187`):

`REFLEX_WEBCAM_EMULADOR=carpeta cargo test --bin ReflexWebcam emulator -- --ignored --nocapture`

Para aceptar el número se escribe `si` en el archivo `orden` de esa carpeta.
