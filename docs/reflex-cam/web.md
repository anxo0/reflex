# La web: iPhone y Android sin instalar nada

28/12/2026. Una página estática en `apps/webcam/web/`, hecha con Astro y publicada en https://reflex-cam.vercel.app. El lado del PC es `apps/webcam/web.rs`; el QR sale con «¿iPhone o sin app?» en Reflex Webcam.

## Cómo conecta

1. El PC abre un puerto UDP y enseña un QR con la dirección de la página y, detrás de `#`: su IP y puerto, una clave de conexión, la huella de su certificado, un secreto de un solo uso y el nombre del PC. Lo que va detrás de `#` no se le manda al servidor de la página.
2. La página se fabrica ella misma la respuesta de WebRTC con esos datos y llama al PC. No hay servidor de señalización, ni STUN, ni TURN.
3. La huella del QR impide que otro se haga pasar por el PC. El PC todavía no sabe quién llama: lo reconoce porque el móvil le manda el secreto por el canal ya cifrado. Sin secreto correcto, corta antes de aceptar vídeo.
4. Por ese mismo canal se acuerda el vídeo (H.264).

Después, el canal sigue abierto en los dos sentidos. El móvil cuenta qué cámara tiene puesta (`front`) y pide cambios (`wish`: tapar, zoom, espejo, girar); el PC cuenta cómo está todo (`status`, también quién mira) y pide cambiar de cámara (`set`). La página enseña solo lo que confirma el PC: nunca dice «tapada» antes de que lo esté. Con un PC que no manda `status`, la página no enseña los botones; con una página antigua, el PC no enseña «Frontal».

El zoom lo hace el PC recortando la imagen (hasta 5×), para que sirva en cualquier navegador. A cambio, cuanto más zoom, menos detalle.

La imagen va **siempre** directa del móvil al PC. No hay otro camino: si no se ven, no conecta.

## Probado

Con Chrome 159 de Windows sin ventana y su cámara simulada, un programa de prueba en Rust con str0m 0.26 (la biblioteca de Reflex Desk) y todo en el mismo PC:

- Conecta y cifra en menos de 0,1 s desde la primera llamada, solo con lo del QR.
- El servidor de la página solo recibe la petición de la página: nada de lo que va detrás de `#`.
- Con el secreto cambiado, el PC corta y no recibe vídeo.
- Con la página marcada como pública, como estaría en Vercel, funciona igual y Chrome no pide permiso de red local.
- Llega H.264, y llega a 1920x1080 desde el principio, porque el PC le pide al navegador que empiece alto (`x-google-start-bitrate`). Sin eso tardaba medio minuto en subir. Con la cámara simulada van unas 20 imágenes por segundo.
- En la primera de las pruebas conectó, pero Chrome no codificó ninguna imagen; en las repeticiones sí. Sin causa confirmada. En varias pasadas se cerró el proceso gráfico de Chrome. La página tiene que detectar que no salen imágenes y volver a empezar.

- Con un contador en la imagen: entre 0 y 100 ms desde el móvil simulado hasta el PC, con algún tirón al empezar. La versión de depuración es mucho más lenta y no sirve para medirlo.
- Con el móvil de verdad (28/12/2026) conecta y se ve bien. En nueve minutos hubo dos retrasos de más de 300 ms.
- Todos los botones del móvil y los de la ventana del PC, con dos cámaras simuladas.

## Sin probar

- **Safari en un iPhone.** No hay ninguna fuente que confirme que acepte esta forma de conectar. Es lo primero que hay que probar.
- Los botones del móvil y el cambio de cámara en un móvil de verdad, y una hora seguida.
- El cortafuegos de Windows: ver abajo.

Si Safari no acepta la conexión, haría falta un servidor mínimo para presentar al móvil y al PC. Vería las IP de los dos, la hora y los datos para conectar; el vídeo seguiría yendo directo.

## Cortafuegos

Con la APK es el PC quien llama y no hace falta nada. En la web es al revés: un navegador no puede quedarse a la escucha, así que el PC tiene que aceptar una llamada. Windows bloquea las entradas por defecto.

Ahora lo pregunta Windows la primera vez que se enseña el QR. Solo lo pregunta si el programa escucha por TCP, así que `web.rs` abre también un puerto TCP que no atiende a nadie; lo que se conteste vale para UDP. Si se dice que no, Windows no vuelve a preguntar: la app lo mira en las reglas y enseña cómo cambiarlo. El puerto solo está abierto con el QR en pantalla o un móvil conectado. Falta decidir si lo hará el instalador.

Tampoco conecta si el router aísla a los dispositivos entre sí, como en muchos wifis de invitados.

## Seguridad del QR

- Sirve para una sola conexión y caduca a los dos minutos; el PC enseña uno nuevo solo.
- Con eso, escanearlo vale como permiso y no hace falta la pregunta ni el número.
- Al conectar, el PC le da a la página otro secreto, que solo vive en la memoria de esa página, para volver a conectar si se corta. Muere al cerrar la página o Reflex Webcam, o al desconectar desde el PC.

## Qué pierde frente a la APK

| | APK | Web |
|---|---|---|
| Conectarse sola | Sí | No: un QR cada vez |
| Seguir con la pantalla apagada o en otra app | Sí | No, se para |
| Bajar el brillo al mínimo | Sí | No: solo fondo negro |
| Abrirse sin internet | Sí | No |
| Cable | Sí | No |
| Pantalla encendida | Sí | Sí: [Wake Lock](https://developer.mozilla.org/docs/Web/API/WakeLock) en Chrome y en Safari desde iOS 16.4 |
| Zoom | Sí, el de la cámara | Sí, recortando: pierde detalle |
| Linterna | Sí | No está. Sin confirmar en iPhone: las fuentes se contradicen |
| 1080p | Sí | Se pide, pero no está garantizado |

En segundo plano: en Safari [el vídeo se corta](https://bugs.webkit.org/show_bug.cgi?id=208516). Chrome de Android también deja de mandar imagen.

## Volver a permitir la cámara

- **Chrome en Android** ([Google](https://support.google.com/chrome/answer/114662?hl=es&co=GENIE.Platform%3DAndroid)): con la página abierta, Más, «Controles del sitio», «Permisos», cámara.
- **Safari en iPhone** ([Apple](https://support.apple.com/es-es/guide/iphone/iphb01fc3c85/ios)): Ajustes, Apps, Safari, Cámara, «Preguntar» o «Permitir». El camino corto desde la barra de direcciones no está confirmado.

## Permiso de red local

- Safari está exento del permiso de red local de iOS ([Apple TN3179](https://developer.apple.com/documentation/technotes/tn3179-understanding-local-network-privacy)).
- Chrome quiere pedir permiso para esto en WebRTC, pero sigue [sin versión asignada](https://chromestatus.com/feature/5065884686876672). Si llega, saldrá un aviso más.
