# Reflex Webcam en Ubuntu

Ubuntu 24.04 o posterior con GNOME. **Beta desde la 0.1.1: la app se abre, activa la cámara y la quita en una máquina virtual. Falta un PC de verdad, y un móvil conectado.**

## Cómo funciona

| Pieza | Dónde |
|---|---|
| Cámara virtual | `apps/webcam/linux/camera.rs`. Escribe en un dispositivo de `v4l2loopback`, el módulo de Ubuntu |
| Activar y quitar | `apps/webcam/linux/install.rs` |
| Icono y acceso en el menú | `apps/webcam/linux/menu.rs`, en `~/.local/share` |

Tienen las mismas funciones que `camera.rs` e `install.rs` de Windows, para que la ventana sea la misma.

- **Una contraseña, una vez.** Se abre otra copia de la app con `pkexec`. La contraseña la pide el escritorio y la app no la ve.
- **Qué deja en el sistema:** `/etc/modprobe.d/reflex-webcam.conf` y `/etc/modules-load.d/reflex-webcam.conf`. «Quitar la cámara» borra los dos y descarga el módulo. El paquete de Ubuntu, si hubo que instalarlo, se queda.
- **Si falta el módulo**, se instala el paquete firmado de Ubuntu: `linux-modules-v4l2loopback-generic-hwe-24.04` o `linux-modules-v4l2loopback-generic`. Nunca el de DKMS, que el arranque seguro bloquea. El kernel 7.0.0-44 de 24.04 ya lo trae, firmado por Canonical.
- **Si otro programa ya usa el módulo** (OBS), no se toca su cámara: se explica y se para.
- **Colores:** la imagen se manda en BT.601, como una webcam corriente. Con BT.709 Firefox cambiaba los colores, aunque la cámara lo anunciase.

## Diferencias con Windows

- El vídeo del móvil lo descodifica el procesador (OpenH264), no la tarjeta gráfica.
- La clave de este PC se guarda en un archivo que solo lee el usuario, sin cifrar, como en Reflex Desk.
- El tamaño es fijo, 1080p a 30, para todos los programas: el módulo no deja que cada uno elija.
- Con la app cerrada, los navegadores no ven la cámara. En Windows ven la tapa.
- Solo la puede leer un programa a la vez, como muchas webcams. El segundo recibe «ocupada» (visto con el módulo 0.15.3).
- Los módulos antiguos no avisan de cuándo se lee la cámara. Entonces se mira qué programas del usuario la tienen abierta.

## Qué hay que probar en un Ubuntu de verdad

| # | Prueba | Está bien si |
|---|---|---|
| 1 | Pulsar «Activar la cámara» y cancelar la contraseña | Dice que no hay permiso y no queda ningún archivo |
| 2 | Activar de verdad | Pide la contraseña una vez. `cat /sys/class/video4linux/*/name` enseña «Reflex Webcam» |
| 3 | `cargo test --bin ReflexWebcam real_loopback -- --ignored --nocapture` | Pasa. Apuntar si dice «aviso de uso true» |
| 4 | Verla en Chrome, Firefox (snap), Zoom, Discord y OBS | Imagen con los colores bien, y la app dice qué programa la usa |
| 5 | Tapar, soltar el cable y volver a enchufar durante una llamada | Sale la tapa y vuelve la imagen, sin cortar la llamada |
| 6 | Reiniciar | La cámara está sin pedir nada |
| 7 | Quitar con una llamada abierta, y luego sin ella | Primero avisa de que está en uso. Después no queda ninguno de los dos archivos ni el módulo |
| 8 | Arranque seguro activado | Se activa igual |
| 9 | Kernel 7.0 en 24.04, y Ubuntu 26.04 | Instala el paquete y se activa, o pide reiniciar |
| 10 | OBS con su cámara virtual encendida antes | Explica que otro programa la usa, y la de OBS sigue |
| 11 | Un Android por cable, una hora | Sin cortes. Medir el retraso con un cronómetro en pantalla |

Una máquina virtual vale para la 1, 2, 3, 6, 7 y 10. El arranque seguro, el retraso y el móvil por cable necesitan un PC.

## Ya probado

Máquina virtual (VirtualBox) con Ubuntu 24.04.5, kernel 7.0.0-44 y módulo 0.15.3, el 28/12/2026, primero con un programa de prueba que usa `camera.rs` e `install.rs` tal cual, y después con la app:

- **1, bien.** Al cancelar, no queda nada.
- **2, bien, también desde la app.** Una contraseña y aparece «Reflex Webcam». La app manda la tapa a 1080p.
- **3, bien.** «Aviso de uso true».
- **4, solo Firefox (snap):** sale con su nombre, a 1080p y con los colores bien. Se sabe que la usa Firefox.
- **6, bien.** Tras reiniciar, la cámara está y la app la usa sin pedir nada.
- **7, bien.** En uso, se niega (error 17) y todo sigue como estaba. Sin uso, no quedan ni los archivos ni el módulo. Desde la app solo se ha probado sin uso.
- **10, sin OBS instalado.** Con el módulo cargado como lo carga OBS («OBS Virtual Camera»), la copia con permiso se niega (error 12), no deja archivos y no toca esa cámara, ni al activar ni al quitar. Falta con OBS de verdad.
- **Pantallas:** revisadas las de activar, contraseña, sin permiso, error, reiniciar, ajustes y quitar.
- **Icono:** sale en la barra de Ubuntu. Si al iniciar sesión el programa no está donde dice el acceso, sale uno genérico.

Una vez, al entrar tras reiniciar con la cámara puesta, la imagen de la máquina virtual se quedó parada en la pantalla de la contraseña, con la sesión ya abierta. Volvió al cambiar de consola. No hay errores de la cámara en el registro y parece cosa de VirtualBox, pero no está demostrado: hay que fijarse en un PC de verdad.

La fluidez no se puede medir ahí: la máquina virtual va a 3 o 4 imágenes por segundo en Firefox, sin tarjeta gráfica.
