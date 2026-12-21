# Reflex Desk: especificación de interfaz para egui

Fecha: 2026-12-21. Rama: `reflex-desk`.

Este documento traslada a texto el diseño aprobado de Reflex Desk hecho en Satinbird (proyecto «ReflexDesk Design System»), para maquetarlo en egui sin abrir Satinbird. Las medidas salen del navegador (Chromium, escala 1) sobre las páginas del proyecto, así que son píxeles reales de la maqueta.

- Capturas de cada pantalla, en claro y en oscuro: carpeta [`reflex-desk-ui/`](reflex-desk-ui/).
- Diseño funcional (qué hace cada pantalla): [`2026-12-21-reflex-desk-design.md`](2026-12-21-reflex-desk-design.md).

## 0. Cómo leer las medidas

- Ventana de referencia: **1440 x 1040** (Ajustes: 1440 x 1440 con scroll). Inicio estrecho: **1000 x 700**.
- Coordenadas `x,y` en píxeles desde la esquina superior izquierda de la ventana, y tamaños `ancho x alto`. Se dan para la ventana de referencia; lo que es elástico se marca como «ocupa el resto», «centrado» o con porcentajes.
- 1 px de la maqueta = 1 punto de egui con `pixels_per_point = 1`. Con escalado de Windows, egui multiplica solo.
- Los colores se nombran por token (`--brand-screen`); la tabla de la sección 1 da el hex en claro y en oscuro. Cambiar de tema es cambiar la tabla de colores; las medidas no cambian.
- `pad a b c d` = relleno arriba, derecha, abajo, izquierda (como en CSS).
- Iconos: [Lucide](https://lucide.dev), trazo 2 px, extremos redondeados, color = color del texto del elemento. El nombre se da como `lucide:nombre`.

## 1. Tokens

### 1.1 Colores

Rol de cada color y su valor en cada tema. Los que no cambian en oscuro llevan el mismo valor en las dos columnas.

#### Superficies y texto

| Token | Rol | Claro | Oscuro |
|---|---|---|---|
| `--bg` | Fondo de la ventana | `#F6F8FC` | `#0B0E1A` |
| `--band` | Banda inferior de Inicio, barra de sesión, paneles de Ajustes, tarjetas flotantes, segmento elegido | `#FFFFFF` | `#11152A` |
| `--hover` | Fondo al pasar el ratón (filas, botones de ventana, elemento elegido de menú) | `#F1F4FA` | `#1A2038` |
| `--screen` | Pantalla blanca del monitor «Otro PC» | `#FFFFFF` | `#151A2E` |
| `--well` | Fondo de campos, segmentados, selector de pantallas y botón `quiet` | `#EEF1F8` | `#1C2240` |
| `--ink` | Texto principal | `#0B0E1A` | `#EEF2FF` |
| `--sub` | Texto secundario, iconos de la barra de título | `#4A5170` | `#A3ABC8` |
| `--bezel` | Marco de los monitores y pantallitas, cuello y pie | `#0B0E1A` | `#262D47` |
| `--focus` | Anillo de foco (2 px, separado 2 px) | `#7088FF` | `#7088FF` |

#### Marca

| Token | Rol | Claro | Oscuro |
|---|---|---|---|
| `--brand` | Enlaces de texto, interruptores encendidos, radio elegido, icono de las tarjetas de aviso | `#001489` | `#8FA3FF` |
| `--brand-screen` | Pantalla azul «Este PC», botón `primary`, texto del botón `on-brand`, pantallita «Este PC» | `#001489` | `#0F1F9E` |
| `--on-brand` | Texto sobre azul, fondo del botón `on-brand` | `#FFFFFF` | `#FFFFFF` |
| `--on-brand-soft` | Texto secundario sobre azul | `#DCE4FF` | `#DCE4FF` |
| `--on-brand-ghost` | Fondo del botón `ghost` sobre azul | `rgba(255,255,255,0.14)` | igual |
| `--ice` | Etiqueta «Tu código», cuenta atrás, línea «Directo y cifrado» | `#A9BFFF` | `#A9BFFF` |
| `--switch-on` | Interruptor encendido sobre azul (Permiso), escudo «clave comprobada» | `#6EE7A0` | `#6EE7A0` |
| `--switch-off` | Interruptor apagado sobre azul | `rgba(255,255,255,0.22)` | igual |
| `--calling` | Línea y punto «Llamando» | `#4FA673` | `#4FA673` |

#### Estados

| Token | Rol | Claro | Oscuro |
|---|---|---|---|
| `--live` | Punto «Encendido», latencia buena | `#1D7A46` | `#6EE7A0` |
| `--off` | Punto «Apagado», línea rota | `#8A92AC` | `#5A6386` |
| `--danger` | Botón Cortar, errores | `#B3261E` | `#FF8F86` |
| `--on-danger` | Texto del botón `danger` | `#FFFFFF` | `#2A0605` |
| `--danger-soft` | Fondo suave de error (reservado) | `#FCEBEA` | `#3A1517` |
| `--danger-on-brand` | Error sobre azul | `#FFB4AE` | `#FFB4AE` |
| `--warn` | Avisos, «Sin señal» | `#8A5A00` | `#F4C76B` |
| `--warn-soft` | Fondo suave de aviso (reservado) | `#FFF4DC` | `#33290F` |
| `--warn-on-brand` | Aviso sobre azul (icono «alguien nuevo») | `#FFD58A` | `#FFD58A` |

#### Controles

| Token | Rol | Claro | Oscuro |
|---|---|---|---|
| `--track-off` | Pista del interruptor apagado, borde del radio, pantallita no elegida | `#C9CFDF` | `#353C5C` |
| `--knob-on` | Bola del interruptor encendido | `#FFFFFF` | `#0B0E1A` |
| `--knob-off` | Bola del interruptor apagado | `#FFFFFF` | `#A3ABC8` |

#### Pantalla apagada, capas y avisos

| Token | Rol | Claro | Oscuro |
|---|---|---|---|
| `--screen-off` | Pantalla de un PC apagado | `#1B2033` | `#05060C` |
| `--on-screen-off` | Texto secundario en pantalla apagada | `#8A92AC` | `#7F89AB` |
| `--on-screen-off-strong` | Título en pantalla apagada | `#D5DAE8` | `#A3ABC8` |
| `--scrim` | Velo sobre la imagen remota | `rgba(11,14,26,0.55)` | `rgba(0,0,0,0.62)` |
| `--toast-bg` | Fondo del Aviso (toast) | `#0B0E1A` | `#EEF2FF` |
| `--toast-ink` | Texto del Aviso | `#F6F8FC` | `#0B0E1A` |
| `--toast-action` | Botón de acción e icono por defecto del Aviso | `#A9BFFF` | `#001489` |
| `--toast-ok` | Icono Aviso `ok` | `#6EE7A0` | `#1D7A46` |
| `--toast-error` | Icono Aviso `error` | `#FF8F86` | `#B3261E` |
| `--toast-warn` | Icono Aviso `warn`, contorno de ventana bloqueada | `#F4C76B` | `#8A5A00` |
| `--cursor` | Puntero remoto | `#0B0E1A` | `#0B0E1A` |

#### Colores de persona (iguales en los dos temas)

Cada equipo guardado tiene un color. Se usa en la miniatura, en la pantallita, en el escritorio remoto y en el marco de control.

| Persona | Fondo | Barra / texto oscuro | Suave | Medio | Tinta |
|---|---|---|---|---|---|
| Mamá (`mama`) | `#F2A67A` | `#7A3410` | `#FDEEE4` | `#F8CDB0` | |
| Alejandro (`ale`) | `#4FA673` | `#17482A` | `#EAF7EF` | `#B9E2C8` | `#0F3520` |
| El abuelo (`abu`) | `#E7C24A` | `#5E4A06` | | | |
| Trabajo / desconocido (`tra`) | `#8A93AE` | `#2E344B` | | | |
| Este PC (`me`) | `#8FA6F5` | `#0B1660` | `#F2F5FF` | `#D3DCFB` | |

Propuesta para el código: una paleta fija de 5 a 8 colores de persona y asignar uno a cada equipo guardado; `tra` es el gris para quien no está guardado.

### 1.2 Tipografía

Dos familias, las dos de Google Fonts (licencia OFL), que hay que incrustar en el ejecutable:

- **Sora** (500, 600, 700): títulos, código, cifras grandes, nombre de la app.
- **Inter** (400, 500, 600): todo el texto.
- Respaldo: Segoe UI.

Las cifras del código van con números tabulares (`tnum`). En egui, si la fuente no aplica `tnum`, la de Sora ya tiene cifras de ancho casi igual; basta con no animar el ancho.

| Token | Tamaño | Uso | Familia y peso | Interlineado | Espaciado entre letras |
|---|---|---|---|---|---|
| `--fs-code` | 68 | Tu código en el monitor | Sora 700 | 72 | -0,035 em (-2,38 px) |
| `--fs-request` | 46 | «X quiere entrar» | Sora 700 | 50 | -0,03 em (-1,38 px) |
| `--fs-input` | 46 | Campo del código | Sora 700 | una línea | -0,03 em |
| `--fs-state` | 36 | Título de estado en el monitor | Sora 700 | 42 | -0,025 em (-0,9 px) |
| `--fs-page` | 34 | Título de página (Ajustes) | Sora 700 | 40 | -0,025 em |
| `--fs-notice` | 22 | Título de tarjeta de aviso | Sora 600 | 28 | -0,015 em |
| `--fs-section` | 20 | Título de sección, código pequeño, letra de pantallita grande | Sora 600 | 25 | -0,015 em |
| `--fs-name` | 16 | Nombre de equipo, etiqueta del monitor, título del panel de conexión | Inter 600 / Sora 600 | 24 / 22 | |
| `--fs-body` | 15 | Texto normal, notas del monitor (22), filas | Inter 400/500 | 22,5 (22 en notas) | |
| `--fs-small` | 14 | Botones, textos de apoyo, estados, Aviso | Inter 400/500/600 | 21 | |
| `--fs-tiny` | 13 | Enlace Ajustes, latencia, fecha de conexión, pistas | Inter 400/500 | 19,5 | |
| `--fs-label` | 12 | Etiqueta de la línea, número de pantallita | Inter 400 / Sora 700 | 18 | |

Texto general del cuerpo: Inter 400, 16 px, interlineado 1,5.

egui no tiene `letter-spacing` en todas las versiones: si `TextFormat::extra_letter_spacing` está disponible, úsalo con los valores de la tabla; si no, se puede omitir sin romper el diseño.

### 1.3 Espaciado

| Token | Valor |
|---|---|
| `--space-xs` | 4 |
| `--space-s` | 8 |
| `--space-m` | 16 |
| `--space-l` | 24 |
| `--space-xl` | 40 |
| `--space-page` | 56 (margen lateral de página) |

### 1.4 Radios y bordes

| Token | Valor | Uso |
|---|---|---|
| `--radius-screen` | 18 | Pantalla de monitor |
| `--radius-panel` | 18 | Paneles de Ajustes, tarjeta de aviso, panel de conexión |
| `--radius-row` | 12 | Filas, segmentado, selector de pantallas, menú |
| `--radius-field` | 12 | Campo de texto |
| `--radius-pill` | 22 | Botones |
| `--bezel-width` | 12 | Marco del monitor grande |

Otros radios fijos: campo de código 14, Aviso 14, desplegable 10, botón de icono 10, segmento 9, botón de pantallita 9, ventana del escritorio remoto 10, miniatura de equipo 6, pantallita 5, interruptor 11 (pista) y 50 % (bola).

### 1.5 Sombras

En egui: `Shadow { offset, blur, spread, color }`. Si solo se puede una, usar la primera de cada fila.

| Token | Claro | Oscuro | Uso |
|---|---|---|---|
| `--shadow-float` | `0 14 36 rgba(11,14,26,0.16)` + `0 2 6 rgba(11,14,26,0.08)` | `0 14 36 rgba(0,0,0,0.5)` + `0 2 6 rgba(0,0,0,0.3)` | Tarjetas flotantes, Aviso, panel de conexión, menú |
| `--shadow-seg` | `0 1 3 rgba(11,14,26,0.14)` | `0 1 3 rgba(0,0,0,0.4)` | Segmento y pantallita elegidos |
| ventana remota | `0 10 28 rgba(0,0,0,0.18)` | igual | Ventanas dibujadas en el escritorio |
| punto de la línea | anillo de 6 px del color `--bg` | igual | Separa el punto de la línea |

### 1.6 Movimiento

- Botones: al pulsar, escala 0,97 durante 0,1 s.
- Hover de filas y botones: transición de fondo de 0,15 s.
- Spinner: anillo de 18 px, trazo 2,5 px del color del texto con el cuarto derecho transparente, una vuelta cada 0,9 s.

## 2. Componentes

Cada componente lleva su nombre en Satinbird entre comillas, para cruzarlo con las capturas.

### 2.1 «Barra de título»

Barra propia de la ventana (sin barra de Windows). Alto 44, fondo transparente (se ve `--bg`), pad izquierdo 16.

| Pieza | Medidas | Estilo |
|---|---|---|
| Logo | 18 x 18 en `16,13` | Cuadrado 22x22 de radio 5 relleno `#001489`; dentro, pantalla 13 x 8,5 con trazo blanco 1,8 y radio 1,2; debajo, raya de 6 de ancho con trazo `#A9BFFF` 1,8 y extremos redondos (viewBox 24). Igual en los dos temas |
| «Reflex Desk» | a 10 del logo | Sora 600, 14, `--ink` |
| Hueco | ocupa el resto | |
| «Ajustes» | 98 x 44, pad lateral 14, hueco 8 | Icono `lucide:sliders-horizontal` 16 a la izquierda; Inter 500, 13, `--sub`. Hover: fondo `--hover` |
| Minimizar, Maximizar, Cerrar | 46 x 44 cada uno, pegados a la derecha | Iconos `lucide:minus`, `lucide:square`, `lucide:x` de 13, `--sub`. Hover: `--hover` |

### 2.2 «Botón» (pill)

Alto 42, pad lateral 20, radio 22, hueco icono-texto 8, icono 17. Texto Inter 600, 14. Pulsado: escala 0,97. Desactivado: opacidad 0,45.

| Variante | Fondo | Texto | Cambios |
|---|---|---|---|
| (base) | `--well` | `--ink` | |
| `on-brand` | `--on-brand` | `--brand-screen` | Acción principal sobre la pantalla azul |
| `ghost` | `--on-brand-ghost` | `--on-brand` | Peso 500. Secundaria sobre azul o sobre pantalla apagada |
| `primary` | `--brand-screen` | `--on-brand` | Alto 44, pad 26, texto 15 |
| `quiet` | `--well` | `--ink` | Peso 500. Secundaria sobre fondo claro |
| `danger` | `--danger` | `--on-danger` | Cortar, con icono `lucide:unplug` |
| `wide` | | | Ancho 100 %, alto 50, centrado, texto 15 |

Dentro de la barra de sesión los botones miden 40 de alto.

### 2.3 Botón de icono

40 x 40, radio 10, sin fondo, icono 18 en `--ink`. Hover: `--hover`. Variante pequeña del panel de conexión: 32 x 32, icono en `--sub`.

### 2.4 «Permiso» (interruptor sobre azul)

Fila de alto 34, hueco 12, texto Inter 500, 15, `--on-brand`. Interruptor de 36 x 21, radio 11:

- Encendido: pista `--switch-on`, bola de 16 en `--brand-screen` con su borde izquierdo a 17 px (centrada en vertical, top 2,5).
- Apagado (`off`): pista `--switch-off`, bola `--on-brand` a 3 px.

Las filas van en columna con hueco 4.

### 2.5 «Interruptor» (sobre fondo claro)

Igual medida que Permiso. Encendido: pista `--brand`, bola `--knob-on` a 17 px. Apagado (`off`): pista `--track-off`, bola `--knob-off` a 3 px. Desactivado: opacidad 0,45. En Ajustes aparece suelto (solo el interruptor, sin texto, alineado a la derecha de la fila).

### 2.6 «Opción» (radio)

Fila con pad vertical 6, hueco 12, alineada arriba. Círculo de 20 con borde 2 `--track-off` (margen superior 1). Elegida (`on`): borde `--brand` y punto interior de 10 (inset 3) `--brand`. Texto en columna: título Inter 500, 15, `--ink`; nota Inter 400, 14, `--sub`. Las opciones van en columna con hueco 8.

### 2.7 «Segmentado»

Contenedor `--well`, radio 12, pad 4, hueco 2 entre segmentos; alto total 42. Segmento: alto 34, pad lateral 14, radio 9, Inter 500, 14, `--sub`. Elegido: fondo `--band`, texto `--ink` peso 600, sombra `--shadow-seg`. Hover del resto: texto `--ink`.

### 2.8 «Desplegable»

Alto 40, ancho mínimo 200, pad 0 12 0 14, radio 10, fondo `--well`. Texto Inter 500, 14, `--ink` a la izquierda; `lucide:chevron-down` de 16 en `--sub` a la derecha. Menú abierto: ancho 220, pad 6, radio 12, fondo `--band`, sombra `--shadow-float`; cada elemento alto 36, pad lateral 12, radio 8, Inter 14; el elegido con fondo `--hover`, peso 600 y `lucide:check` de 16 en `--brand` a la derecha.

### 2.9 «Campo»

Columna con hueco 6:

- Etiqueta: Inter 500, 14, `--sub`.
- Caja: alto 44, pad lateral 14, radio 12, fondo `--well`, sin borde, Inter 500, 15, `--ink`. Foco: anillo de 3 px `rgba(112,136,255,0.45)`.
- Pista: Inter 13, `--sub`.
- Variante `error`: anillo de 2 px `--danger` en la caja y pista en `--danger`.

### 2.10 Campo de código

Ancho 100 % de la pantalla, alto 80, margen superior 10, pad lateral 20, radio 14, fondo `--well`, sin borde. Texto Sora 700, 46, `--ink`, espaciado -0,03 em. Placeholder `000 000 000` en `--ink` al 30 %. Desactivado: opacidad 0,5. Foco: anillo de 3 px `rgba(112,136,255,0.45)`.

### 2.11 «Aviso» (toast)

Fila con hueco 12, ancho máximo 560, pad 12 14 12 16, radio 14, fondo `--toast-bg`, texto Inter 14 `--toast-ink`, sombra `--shadow-float`.

- Icono de 18: por defecto `--toast-action`; `ok` `--toast-ok`; `error` `--toast-error`; `warn` `--toast-warn`. Icono por defecto `lucide:info`.
- Texto: ocupa el resto; la primera frase en negrita (600).
- Acción opcional a la derecha: botón de texto Inter 600, 14, `--toast-action`, pad 6 8, radio 8.

### 2.12 «Equipo» (fila de equipo guardado)

Alto mínimo 60, pad lateral 12 con margen -12 (el hover sobresale), radio 12, hueco 16. Hover: `--hover`. Toda la fila se pulsa.

- Miniatura 56 x 36, borde 3 `--bezel`, radio 6, fondo color de persona; barra inferior de 5 px con el color «barra» de la persona.
- Texto (ocupa el resto): nombre Inter 600, 16, `--ink`, un espacio, lugar Inter 400, 14, `--sub`.
- Estado a la derecha: punto de 7 `--live` + hueco 6 + Inter 14 `--ink`.
- Variante `asleep` (apagado): fila al 55 % de opacidad, punto `--off`, texto `--sub`.

### 2.13 «Conexión» (fila del historial)

Alto mínimo 60, hueco 14, Inter 15.

- Muestra de 10 x 10, radio 3, color de persona.
- Texto: «**Quién** verbo **dónde**» (nombres en 600 `--ink`, verbo en `--sub`) y debajo la fecha en Inter 13 `--sub`.
- Duración a la derecha, Inter 15 `--ink`, cifras tabulares.

### 2.14 Monitor grande (estados de Inicio y Petición)

Columna: pantalla, cuello, pie y etiqueta.

- Pantalla: proporción 16:9,5 (580 x 344 en la ventana de referencia), borde 12 `--bezel`, radio 18, pad 34 36, contenido centrado en vertical.
- Cuello: 18 % del ancho (104 x 26), `--bezel`, centrado.
- Pie: 38 % del ancho (220 x 10), radio 6 6 3 3, `--bezel`, centrado.
- Etiqueta: margen superior 14, centrada, Inter 15: «**Nombre**» (600 `--ink`) + espacio + detalle (`--sub`).

Variantes de pantalla:

| Variante | Fondo | Texto | Uso |
|---|---|---|---|
| `mine` | `--brand-screen` | `--on-brand`; etiqueta `--ice`; nota `--on-brand-soft` | Este PC |
| `other` | `--screen` | `--ink`; etiqueta y nota `--sub` | Otro PC |
| `off-screen` | `--screen-off` | etiqueta y nota `--on-screen-off`; título `--on-screen-off-strong` | PC apagado |
| `ale-desk` / `unknown-desk` | color de persona (`--ale` / `--tra`) | | Dibujo del escritorio de quien llama |

Piezas de texto dentro de la pantalla (en este orden, alineadas a la izquierda):

- Etiqueta (`screen-label`): Inter 16/24.
- Código (`code`): Sora 700, 68/72, margen superior 6; variante `faded` al 30 %.
- Título de estado (`state-title`): Sora 700, 36/42, margen superior 6.
- Título de petición (`request-title`): Sora 700, 46/50, margen superior 6.
- Nota (`screen-note`): Inter 15/22, ancho máximo 400, margen superior 12.
- Acciones: fila con hueco 10, margen superior 22.
- Estado (`status`): fila de icono 18 o spinner + Inter 500, 14, hueco 8. `error` `--danger` (sobre azul: `--danger-on-brand`), `warn` `--warn`, `ok` `--live`, normal `--ink` (sobre azul: `--ice`).

Dibujo del escritorio de quien llama (dentro de la pantalla, posiciones relativas al interior):

- Ventana de atrás: izquierda 9 %, arriba 14 %, 46 % x 42 %, radio 6, color «suave» de la persona.
- Ventana de delante: izquierda 42 %, arriba 30 %, 44 % x 40 %, radio 6, color «medio».
- Barra de tareas: abajo, alto 11 %, color «barra».
- Inicial: Sora 700, 46, a 18 de la izquierda y 15 % del borde inferior, color «tinta» (o «barra» si no hay tinta).

### 2.15 Línea entre monitores

Ocupa la columna central de 120, centrada a la altura de la pantalla (margen superior -60 respecto a la fila, alto 40).

- Raya: de borde a borde de la columna, alto 4, radio 2, centrada en vertical.
- Punto: 14 x 14 en el centro, con anillo de 6 del color `--bg`.
- Etiqueta: centrada, 36 px por debajo de la parte de arriba, Inter 12, `--sub`.

| Variante | Raya y punto | Etiqueta |
|---|---|---|
| normal | `--ice` | «Directo y cifrado» |
| `calling` | `--calling` | «Llamando» |
| `failed` | `--danger` | «Rechazada» |
| `broken` | raya discontinua `--off` (10 lleno, 8 hueco), punto `--off` | «Sin respuesta», «No disponible», «Sin conexión» |

Por debajo de 1000 px de ancho la línea se oculta.

### 2.16 «Equipos y conexiones» (banda inferior de la composición de dos monitores)

Fondo `--band`, margen superior 28 desde el bloque de monitores, pad 40 56 44 56, ocupa hasta abajo. Dos columnas iguales con hueco 48 (640 + 640 en la ventana de referencia).

- Columna izquierda: cabecera «Tus equipos» (Sora 600, 20) + «3 encendidos de 4» (Inter 14 `--sub`, ocupa el resto) + enlace «Añadir» (Inter 600, 14, `--brand`, alto 32, pad lateral 8). Cabecera con hueco 12 y margen inferior 12. Debajo, filas «Equipo».
- Columna derecha: «Últimas conexiones» (Sora 600, 20, margen inferior 12) y filas «Conexión».

### 2.17 «Barra de sesión»

Alto 60, fondo `--band`, pad izquierdo 16, hueco 16, todo centrado en vertical. De izquierda a derecha:

1. **Pareja** (hueco 10, Inter 600, 14, `--ink`):
   - Pantallita «Este PC»: 32 x 22, borde 2,5 `--bezel`, radio 5, fondo `--brand-screen`.
   - «Este PC».
   - Latencia: raya 22 x 3 `--ice` + «18 ms» (Inter 500, 13, `--live`, cifras tabulares) + raya 22 x 3 `--ice`, hueco 8. Variante `slow`: texto «Sin señal» en `--warn`.
   - Pantallita del otro PC con su color de persona.
   - «PC de Mamá».
2. Hueco que ocupa el resto.
3. **Grupo de controles** (hueco 8):
   - **Selector de pantallas**: contenedor `--well`, radio 12, pad 4, hueco 2, margen derecho 8. Cada botón: pad 4 9 2 9, radio 9, columna con una pantallita de 34 x 22 (borde 2,5 `--bezel`, radio 5, número en Sora 700, 12) y debajo un pie de 8 x 3 `--bezel`. Elegido: fondo `--band`, sombra `--shadow-seg`, pantallita con el color de la persona y el número en su color «barra». No elegido: pantallita `--track-off`, número `--sub`. Hover: borde de la pantallita en `--ink`. Un botón por monitor del PC remoto.
   - **Calidad**: «Segmentado» con «Automática», «Más fluida», «Más nítida».
   - **Ctrl+Alt+Supr**: «Botón» `quiet`, alto 40.
   - **Pantalla completa**: botón de icono `lucide:maximize`.
   - **Cortar**: «Botón» `danger` con `lucide:unplug`, alto 40.
4. Botones de ventana (46 x 44) Minimizar, Maximizar, Cerrar, pegados a la derecha, a 16 del grupo.

Por debajo de 1000 px la barra puede partirse en dos líneas (pad vertical 8).

### 2.18 «Escritorio» (imagen remota de ejemplo)

Solo es el dibujo de relleno de la maqueta; en la app aquí va el vídeo remoto. Variantes `mama-desk` (escritorio de Mamá) y `me-desk` (tu escritorio). Se documenta para las capturas:

- Fondo: color de persona. Barra de tareas abajo, alto 48, color «barra».
- Ventana 1: izquierda 7 %, arriba 8 %, 44 % x 56 %. Ventana 2: izquierda 39 %, arriba 24 %, 48 % x 58 %. Radio 10, color «suave», sombra de ventana remota. Cabecera de 34 en color «medio»; cuerpo con pad 24 y hueco 14: tres rayas de 12 de alto (88 %, 70 %, 52 % de ancho, radio 6) y un bloque de 120 de alto (radio 8), en color «medio».
- Variante `locked` en una ventana: contorno de 3 px `--toast-warn` (ventana de administrador).
- Imagen congelada (`frozen`): escala de grises al 60 %.

### 2.19 Tarjeta de aviso (sobre la imagen remota)

Velo `--scrim` sobre toda la imagen remota, con la tarjeta centrada. Tarjeta: ancho 480, pad 28 32, radio 18, fondo `--band`, sombra `--shadow-float`.

- Icono de 28 en `--brand`.
- Título: Sora 600, 22/28, margen superior 12.
- Texto: Inter 15/22, `--sub`, margen superior 8.
- Acciones: margen superior 20, fila con hueco 10.

### 2.20 Panel de conexión (en tu PC)

Flota abajo a la derecha: a 32 del borde derecho y 76 del inferior (16 y 64 por debajo de 1000 px). Ancho 372, pad 8 20 20 20, radio 18, fondo `--band`, sombra `--shadow-float`.

- Cabecera: alto 36, hueco 8, margen inferior 8: logo 18, «Reflex Desk» (Sora 600, 13, ocupa el resto), botón de icono pequeño `lucide:minimize-2` (aria «Hacer más pequeño»).
- Quién: fila con hueco 14: pantallita grande (64 x 42, borde 3 `--bezel`, radio 7, color de persona, inicial Sora 700, 20, en su color «tinta»), y a su lado título Sora 600, 16/22 y hora Inter 14 `--sub`.
- Interruptores: dos «Interruptor» con texto, margen 16 arriba y 18 abajo.
- «Cortar»: «Botón» `danger wide` con `lucide:unplug`.

### 2.21 Marco de control

Cuando alguien está en tu PC: borde de 8 px del color de persona alrededor de toda la pantalla (no captura clics), y pestaña centrada arriba pegada al borde: pad 4 16 6 16, radio 0 0 12 12, fondo color de persona, texto Inter 600, 14, color «tinta».

Puntero de quien está conectado: icono `lucide:mouse-pointer-2` de 24 en color «barra» de la persona, y a su derecha (hueco 2, 18 más abajo) una etiqueta con el nombre: pad 2 8, radio 6, fondo color de persona, Inter 600, 13, color «tinta».

### 2.22 Ajustes: «Encabezado de sección» y «Texto de ajuste»

- **Sección**: rejilla de dos columnas, 280 fija + resto, hueco 48, pad vertical 26.
- **Encabezado de sección** (columna izquierda): título Sora 600, 20 (margen inferior 6) y texto de apoyo Inter 14/20 `--sub`.
- **Panel** (columna derecha): fondo `--band`, radio 18, pad 8 24 (variante `padded`: pad 24).
- **Fila de ajuste**: alto mínimo 68, pad vertical 12, hueco 24, texto a la izquierda y control a la derecha.
- **Texto de ajuste**: título Inter 500, 15, `--ink` y nota Inter 14 `--sub` en columna.
- Por debajo de 1000 px la sección pasa a una columna con hueco 16.

### 2.23 Bloque azul (Inicio A)

Franja a todo lo ancho, fondo `--brand-screen`, texto `--on-brand`, pad 48 56 56 56. Rejilla de dos columnas 1,3 : 1 con hueco 64, centradas en vertical. La izquierda lleva las piezas de la pantalla `mine` (etiqueta `--ice`, nota `--on-brand-soft`, botones `on-brand` y `ghost`), pero el código va a **104 px** (Sora 700, interlineado 1,04 = 108). La derecha lleva la tarjeta «Conectar a otro PC».

### 2.24 Tarjeta «Conectar a otro PC»

Fondo `--screen`, radio 18, pad 28 28 24 28, texto `--ink`. Dentro: etiqueta Inter 16 `--sub`, campo de código (2.10) y fila de acciones (margen superior 22, hueco 10) con «Botón» `primary` y texto de apoyo Inter 14 `--sub`. Sin sombra: se separa del azul por el color.

### 2.25 «Monitor pequeño»

Equipo guardado dibujado como monitor (Inicio A). Columna centrada, se pulsa entera.

- Pantalla: ancho 100 % de la celda, proporción 16:10, borde 6 `--bezel`, radio 10, fondo color de persona y barra inferior del 13 % del alto en su color «barra». Hover: borde `--brand`.
- Cuello: 22 % del ancho x 12, `--bezel`. Pie: 46 % x 6, radio 4 4 2 2, `--bezel`.
- Nombre: margen superior 10, Inter 600, 16/24, `--ink`.
- Estado: punto de 7 `--live` + hueco 6 + Inter 14 `--sub` («Encendido»).
- Variante `asleep`: pantalla `--screen-off` sin barra, nombre en `--sub`, punto `--off`, «Apagado».
- Variantes de persona: `mama`, `ale`, `abu`, `tra`.

## 3. Pantallas

Coordenadas sobre 1440 x 1040. Todas las pantallas salvo Sesión y Tu PC en una conexión empiezan con la «Barra de título» (0,0, 1440 x 44) sobre fondo `--bg`.

### 3.1 Inicio (composición de dos monitores)

Capturas: `inicio-claro.png`, `inicio-oscuro.png`. Es la composición sobre la que se diseñaron los estados de Inicio y las peticiones. El Inicio que prefiere el usuario es el de 3.1 bis.

**Bloque de monitores**: pad 36 56 8 56 bajo la barra de título. Rejilla centrada de ancho máximo 1280 (en `80,80`) con columnas 580 / 120 / 580, alineadas al centro en vertical.

Monitor izquierdo «Este PC» (pantalla `mine`, en `80,80`, 580 x 344):

| Pieza | Posición y tamaño | Contenido |
|---|---|---|
| Etiqueta | `128,141` 484 x 24 | «Tu código» |
| Código | `128,171` 484 x 72 | «482 913 076» |
| Nota | `128,255` 400 x 44 | «Díctaselo a quien vaya a conectarse a tu PC. Nadie entra sin que lo aceptes.» |
| Botón `on-brand` | `128,321` 150 x 42 | «Copiar el código» |
| Botón `ghost` | `288,321` 133 x 42 | «Código nuevo» → Inicio código nuevo |
| Cuello / pie | `318,424` 104 x 26 / `260,450` 220 x 10 | |
| Etiqueta | `80,474` 580 x 23 | «**Este PC** PC de Anxo» |

Línea central (`660,238`, 120 x 40): normal, «Directo y cifrado».

Monitor derecho «Otro PC» (pantalla `other`, en `780,80`, 580 x 344):

| Pieza | Posición y tamaño | Contenido |
|---|---|---|
| Etiqueta | `828,162` 484 x 24 | «Escribe su código» |
| Campo de código | `828,196` 484 x 80 | placeholder «000 000 000» |
| Botón `primary` | `828,298` 119 x 44 | «Conectar» → Inicio llamando |
| Texto de apoyo | `957,310` | «La otra persona lo ve en su Reflex Desk.» (Inter 14 `--sub`) |
| Etiqueta | `780,474` | «**Otro PC** el que quieres ver» |

**Banda «Equipos y conexiones»**: en `0,533`, 1440 x 507. Columnas en `56` y `744`, de 640.

Tus equipos (cabecera en `56,573`; filas «Equipo» de 60 desde `y = 610`):

| Fila | Persona | Nombre | Lugar | Estado | Al pulsar |
|---|---|---|---|---|---|
| 1 | `mama` | Mamá | PC del salón | Encendido | Sesión |
| 2 | `ale` | Alejandro | Torre | Encendido | Inicio llamando |
| 3 | `abu` | El abuelo | Portátil | Encendido | |
| 4 | `tra`, `asleep` | Trabajo | Portátil | Apagado desde el jueves | Inicio apagado |

Últimas conexiones (título en `744,573`; filas «Conexión» de 60 desde `y = 610`):

| Persona | Texto | Fecha | Duración |
|---|---|---|---|
| `tra` | **Tú** entraste en **Trabajo** | Hoy, 10:47 | 6 min |
| `mama` | **Tú** entraste en **el PC de Mamá** | Ayer, 21:14 | 38 min |
| `ale` | **Alejandro** entró en **este PC** | Ayer, 18:02 | 1 h 12 min |
| `abu` | **Tú** entraste en **el portátil del abuelo** | Sábado, 12:30 | 21 min |

### 3.1 bis Inicio (Alternativa A)

Capturas: `inicio-a-claro.png`, `inicio-a-oscuro.png`. Es el Inicio elegido por el usuario («Alternativa A bloque azul» en Satinbird). Debajo de la barra de título hay dos franjas a todo lo ancho: el bloque azul arriba y la banda de equipos abajo.

**Bloque azul** (`0,44`, 1440 x 362): ver 2.23. Columnas de 714 y 550 con hueco 64, centradas en vertical.

Columna izquierda (`56,92`, 714 x 258), texto sobre azul:

| Pieza | Posición y tamaño | Contenido |
|---|---|---|
| Etiqueta | `56,92` 714 x 24 | «Tu código» (Inter 16/24, `--ice`) |
| Código | `56,122` 714 x 108 | «482 913 076» (Sora 700, 104/108, `--on-brand`, espaciado -0,035 em) |
| Nota | `56,242` 400 x 44 | «Díctaselo a quien vaya a conectarse a tu PC. Nadie entra sin que lo aceptes.» |
| Botón `on-brand` | `56,308` 150 x 42 | «Copiar el código» |
| Botón `ghost` | `216,308` 133 x 42 | «Código nuevo» → Inicio código nuevo |

Tarjeta «Conectar a otro PC» (`834,105`, 550 x 232), ver 2.24:

| Pieza | Posición y tamaño | Contenido |
|---|---|---|
| Etiqueta | `862,135` | «Conectar a otro PC» (Inter 16, `--sub`) |
| Campo de código | `862,167` 494 x 80 | placeholder «000 000 000» |
| Botón `primary` | `862,269` 119 x 44 | «Conectar» → Inicio llamando |
| Texto de apoyo | `991,281` | «La otra persona lo ve en su Reflex Desk.» (Inter 14 `--sub`) |

**Banda de equipos** (`0,406`, 1440 x 634, ocupa hasta abajo): fondo `--band`, pad 40 56, rejilla de dos columnas 1,4 : 1 con hueco 56 (742 y 530 en la ventana de referencia).

Tus equipos (`56,446`): cabecera como en 2.16 («Tus equipos», «3 encendidos de 4», «Añadir»), y debajo (`56,483`, margen superior 8) una rejilla de 4 columnas iguales con hueco 28 con un «Monitor pequeño» por equipo (165 x 176 cada uno):

| Posición | Persona | Nombre | Estado | Al pulsar |
|---|---|---|---|---|
| `56,483` | `mama` | Mamá | Encendido | Sesión |
| `249,483` | `ale` | Alejandro | Encendido | Inicio llamando |
| `441,483` | `abu` | El abuelo | Encendido | |
| `634,483` | `tra`, `asleep` | Trabajo | Apagado | Inicio apagado |

Con más de 4 equipos, la rejilla sigue en filas nuevas de 4 (hueco vertical 28).

Últimas conexiones (`854,446`): título «Últimas conexiones» y filas «Conexión» de 530 de ancho desde `y = 483`:

| Persona | Texto | Fecha | Duración |
|---|---|---|---|
| `tra` | **Tú** entraste en **Trabajo** | Hoy, 10:47 | 6 min |
| `mama` | **Tú** entraste en **el PC de Mamá** | Ayer, 21:14 | 38 min |
| `ale` | **Alejandro** entró en **este PC** | Ayer, 18:02 | 1 h 12 min |

#### Inicio A en oscuro

En Satinbird la A solo tiene marco en claro, pero usa los mismos tokens, así que en oscuro (captura `inicio-a-oscuro.png`, hecha cambiando el tema) toma:

| Pieza | Token | Oscuro |
|---|---|---|
| Fondo de la ventana y barra de título | `--bg` | `#0B0E1A` |
| Bloque azul | `--brand-screen` | `#0F1F9E` |
| Texto, código y botón `ghost` sobre azul | `--on-brand`, `--on-brand-ghost` | `#FFFFFF`, blanco al 14 % |
| Etiqueta «Tu código» | `--ice` | `#A9BFFF` |
| Botón «Copiar el código» | `--on-brand` / texto `--brand-screen` | `#FFFFFF` / `#0F1F9E` |
| Tarjeta «Conectar a otro PC» | `--screen` | `#151A2E` |
| Campo de código | `--well`, texto `--ink` | `#1C2240`, `#EEF2FF` |
| Botón «Conectar» | `--brand-screen` | `#0F1F9E` |
| Banda de equipos | `--band` | `#11152A` |
| Marco, cuello y pie de los monitores pequeños | `--bezel` | `#262D47` |
| Monitor apagado | `--screen-off` | `#05060C` |
| Punto «Encendido» / «Apagado» | `--live` / `--off` | `#6EE7A0` / `#5A6386` |
| Enlace «Añadir» | `--brand` | `#8FA3FF` |
| Textos secundarios | `--sub` | `#A3ABC8` |

Los colores de persona no cambian.

#### Inicio A estrecho (1000 x 700)

Capturas: `inicio-a-estrecho-*.png`. El Inicio A no tiene reglas propias para ventanas estrechas: a 1000 px las columnas se encogen en proporción (bloque azul 466 + 358, banda 485 + 347) y los monitores pequeños bajan a 100 x 136.

**Problema visible en la captura:** a 1000 px el código de 104 px no cabe en su columna de 466 y queda cortado («482 913 07…»), y el campo de código corta los ceros. Propuesta (no está en Satinbird, hay que confirmarla con el usuario):

- Por debajo de 1200 px de ancho: código a 72 px (token `--fs-hero-m`, interlineado 76) y campo de código a 36 px.
- Por debajo de 1000 px: el bloque azul pasa a una columna (código encima, tarjeta debajo, a todo el ancho) y la banda de equipos también (equipos encima, conexiones debajo, hueco 40).
- El contenido que no cabe en 700 de alto hace scroll vertical.

Tamaño mínimo de ventana recomendado: 1000 x 700.

### 3.2 Estados de Inicio

Los estados se diseñaron sobre la composición anterior de Inicio (dos monitores grandes unidos por una línea), y sus capturas la conservan. Sirven como referencia de **contenido**: textos, componentes, colores y orden de las piezas. En el Inicio A el contenido va así:

- Estados del otro PC (llamando, rechazado, sin respuesta, apagado): sustituyen el contenido de la tarjeta «Conectar a otro PC». Se mantiene la tarjeta (550 de ancho, pad 28 28 24) y dentro van el estado, el título, la nota y los botones de la pantalla derecha. En «apagado», la tarjeta toma los colores de la pantalla `off-screen`. La línea entre monitores no existe en A: su texto («Llamando», «Rechazada», etc.) puede ir como estado encima del título.
- Estados de este PC (sin servidor, código nuevo): sustituyen el contenido de la columna izquierda del bloque azul, con el mismo tamaño de código (104) cuando hay código y título de estado (36/42) cuando no.
- La banda de equipos no cambia.

Para estos estados en A no hay maqueta propia: si se quiere una, hay que pedirla en Satinbird. En las pantallas de dos monitores, las pantallas centran su contenido en vertical, así que la `y` exacta depende del alto del contenido; se da la que sale en la maqueta.

#### Inicio llamando

Capturas: `inicio-llamando-*.png`. Línea `calling`, «Llamando». Pantalla derecha `other`:

- Estado (`828,158`): spinner + «Esperando respuesta, quedan 24 s» (Inter 500, 14, `--ink`). La cifra baja cada segundo desde 30.
- Título (`828,185`): «Llamando a Alejandro».
- Nota (`828,239`): «Le aparece tu petición en su Reflex Desk. Si no contesta en 30 segundos, se cancela sola.»
- Botón `quiet` (`828,305`, 100 x 42): «Cancelar» → Inicio.
- Etiqueta del monitor: «**Alejandro** 615 204 839» (código con cifras tabulares).

#### Inicio rechazado

Capturas: `inicio-rechazado-*.png`. Línea `failed`, «Rechazada». Pantalla derecha `other`:

- Estado `error` (`828,157`): `lucide:circle-x` + «No ha aceptado la conexión».
- Título: «Alejandro ha dicho que no».
- Nota: «Lo ha rechazado desde su PC. Habla con él antes de volver a intentarlo.»
- Botones (`828,304`): `primary` «Volver a llamar» (159 x 44) → Inicio llamando; `quiet` «Cerrar» (83 x 42) → Inicio.
- Etiqueta: «**Alejandro** 615 204 839».

#### Inicio sin respuesta

Capturas: `inicio-sin-respuesta-*.png`. Línea `broken`, «Sin respuesta». Pantalla derecha `other`:

- Estado `warn` (`828,136`): `lucide:clock` + «Pasaron 30 segundos».
- Título (dos líneas, 484 x 84): «Alejandro no ha contestado».
- Nota: «Puede que no esté delante del PC. La petición se ha cancelado sola.»
- Botones (`828,325`): `primary` «Volver a llamar» → Inicio llamando; `quiet` «Cerrar» → Inicio.
- Etiqueta: «**Alejandro** 615 204 839».

#### Inicio apagado

Capturas: `inicio-apagado-*.png`. Línea `broken`, «No disponible». Pantalla derecha `off-screen`:

- Etiqueta (`828,156`): «Trabajo».
- Título: «Este PC está apagado».
- Nota: «O no tiene Reflex Desk abierto. Solo se puede entrar si la app está abierta y alguien acepta delante.»
- Botón `ghost` (`828,306`, 83 x 42): «Cerrar» → Inicio.
- Etiqueta del monitor: «**Trabajo** 508 771 290».

#### Inicio sin servidor

Capturas: `inicio-sin-servidor-*.png`. Línea `broken`, «Sin conexión». Cambian las dos pantallas.

Pantalla izquierda `mine`:

- Estado `error` sobre azul (`128,132`): `lucide:wifi-off` + «Sin conexión con el servidor» en `--danger-on-brand`.
- Código `faded` (opacidad 0,3): «482 913 076».
- Nota (tres líneas): «Tu código no funciona hasta que vuelva la conexión. Comprueba el wifi o el cable: lo intentamos de nuevo solos.»
- Acciones (`128,331`): `on-brand` «Reintentar ahora» (152 x 42) → Inicio, y estado con spinner «Otro intento en 8 s» en `--ice`.

Pantalla derecha `other`: igual que en Inicio, pero el campo de código desactivado (opacidad 0,5), «Conectar» desactivado (0,45) y el texto de apoyo «Para llamar hace falta conexión.»

#### Inicio código nuevo

Capturas: `inicio-codigo-nuevo-*.png`. Línea normal. Pantalla izquierda `mine`:

- Etiqueta (`128,156`): «Cambiar tu código».
- Título de estado: «¿Quieres un código nuevo?».
- Nota: «El 482 913 076 dejará de servir. Quien te tenga guardado en sus equipos tendrá que pedirte el nuevo.» (el número es el código actual).
- Botones (`128,306`): `on-brand` «Cambiar el código» (162 x 42) → Inicio; `ghost` «Dejarlo como está» (161 x 42) → Inicio.

Pantalla derecha igual que en Inicio.

### 3.3 Petición entrante

Misma composición de dos monitores que los estados de Inicio (barra de título, dos monitores, banda inferior); como en 3.2, sirve de referencia de contenido. En el Inicio A, la petición ocupa la columna izquierda del bloque azul y la tarjeta de la derecha muestra a quien llama (su dibujo de escritorio y su código). La pantalla izquierda `mine` muestra la petición; la derecha dibuja el escritorio de quien llama. Línea `calling`, «Llamando». La petición se rechaza sola a los 30 s.

#### Petición de un equipo guardado

Capturas: `peticion-equipo-guardado-*.png`.

Pantalla izquierda:

| Pieza | Posición y tamaño | Contenido |
|---|---|---|
| Cuenta atrás | `128,96` | «Se rechaza sola en **28 s**» (Inter 15 `--ice`; la cifra en 600 `--on-brand`) |
| Título | `128,124` 484 x 100 | «Alejandro quiere entrar» (dos líneas) |
| Confianza | `128,234` | `lucide:shield-check` 18 en `--switch-on` + «Equipo guardado, clave comprobada» (Inter 15 `--on-brand-soft`), hueco 8, margen superior 10 |
| Permisos | `128,273`, margen superior 16 | «Permiso» encendido «Puede usar tu ratón y teclado»; «Permiso» encendido «Puede usar tu portapapeles» |
| Botones | `128,367` | `on-brand` «Dejarle entrar» (132 x 42) → Tu PC en una conexión, controlando; `ghost` «Rechazar» (103 x 42) → Inicio |

Pantalla derecha `ale-desk` con la inicial «A». Etiqueta del monitor: «**Alejandro** 615 204 839».

#### Petición de alguien nuevo

Capturas: `peticion-alguien-nuevo-*.png`. Como la anterior, con estos cambios:

- Título en una línea: «Lucía quiere entrar».
- Confianza (`trust new`): `lucide:user-round-plus` en `--warn-on-brand` + «Es la primera vez: no está en tus equipos».
- Botones: «Dejarle entrar» → Tu PC en una conexión, controlando; «Rechazar» → Inicio.
- Pantalla derecha `unknown-desk` (gris `--tra`, barra `--tra-bar`) con la inicial «L» en `--tra-bar`. Etiqueta: «**Lucía** 739 118 402».

#### Petición con la clave cambiada

Capturas: `peticion-clave-cambiada-*.png`. Como la de equipo guardado, con estos cambios:

- Confianza (`trust changed`): `lucide:shield-alert` en `--danger-on-brand` + «Su clave ha cambiado. Si no esperabas la llamada, recházala.» en Inter 500 `--on-brand`.
- Los dos permisos vienen **apagados** (`off`).
- Botones invertidos: `on-brand` «Rechazar» (104 x 42) → Inicio, `ghost` «Dejarle entrar igualmente» (209 x 42) → Tu PC en una conexión, viendo.

### 3.4 Sesión (el que se conecta)

Capturas: `sesion-*.png`. Sin barra de título: la «Barra de sesión» hace de barra de la ventana.

| Pieza | Posición y tamaño | Contenido |
|---|---|---|
| Barra de sesión | `0,0` 1440 x 60 | Ver 2.17 |
| Pareja | `16,19` 340 x 22 | Pantallita azul, «Este PC», «18 ms», pantallita `mama`, «PC de Mamá» |
| Selector de pantallas | `508,11` 114 x 39 | Botones «1» (elegido, `52 x 31` en `512,15`) y «2» (en `566,15`) |
| Calidad | `638,9` 312 x 42 | «Automática» (106, elegido), «Más fluida» (97), «Más nítida» (97) |
| Ctrl+Alt+Supr | `958,10` 132 x 40 | Botón `quiet` |
| Pantalla completa | `1098,10` 40 x 40 | `lucide:maximize` |
| Cortar | `1146,10` 108 x 40 | `danger`, → Inicio |
| Botones de ventana | `1270,8`, `1332,8`, `1394,8` (46 x 44) | |
| Imagen remota | `0,60` 1440 x 980 | Ocupa todo lo que queda, sin marco ni márgenes. En la maqueta: «Escritorio» `mama-desk` |
| Puntero remoto | `835,570` 26 x 26 | `lucide:mouse-pointer-2` en `--cursor`, con sombra blanca de 1 px |

#### Sesión: pantalla protegida

Capturas: `sesion-pantalla-protegida-*.png`. Imagen congelada (`frozen`), sin puntero, y velo con tarjeta de aviso (480 x 273 en `480,414`):

- Icono `lucide:shield`.
- Título (dos líneas): «Mamá tiene que aceptar un aviso de Windows».
- Texto: «Windows ha abierto una pantalla protegida que no se puede ver ni usar desde fuera. Cuando Mamá la acepte o la cierre, seguirás viendo su PC.»
- Acciones: spinner + «Esperando a Mamá» (estado normal `--ink`).

#### Sesión: ventana de administrador

Capturas: `sesion-ventana-de-administrador-*.png`. La ventana 2 del escritorio lleva el contorno `locked`. Arriba, centrado a 20 px de la barra (`remote-notices top`, pad lateral 24), un «Aviso» `warn` de 560 x 66 en `440,80`:

- Icono `lucide:triangle-alert`.
- Texto: «**Esta ventana es de administrador.** Windows no deja usarla desde fuera: pídele a Mamá que la use ella.»
- Acción: «Entendido» (cierra el aviso).

#### Sesión: sin control

Capturas: `sesion-sin-control-*.png`. «Ctrl+Alt+Supr» desactivado (opacidad 0,45), sin puntero remoto. Abajo, centrado a 72 px del borde inferior (`remote-notices bottom`), un «Aviso» normal de 502 x 45 en `469,923`:

- Icono `lucide:eye` en `--toast-action`.
- Texto: «**Solo puedes ver.** Mamá no te ha dejado usar su ratón y su teclado.»

#### Sesión: reconectando

Capturas: `sesion-reconectando-*.png`. Latencia `slow`: «Sin señal» en `--warn`. Imagen congelada y velo con tarjeta (480 x 244 en `480,428`):

- Icono `lucide:wifi-off`.
- Título: «Se ha cortado la conexión».
- Texto: «Estamos volviendo a conectar con el PC de Mamá. Si en 30 segundos no vuelve, la sesión se cierra sola.»
- Acciones en los extremos: a la izquierda spinner + «Reconectando»; a la derecha `quiet` «Cerrar la sesión» (145 x 42) → Inicio.

### 3.5 Tu PC en una conexión

Esta pantalla no es la ventana normal de Reflex Desk: es lo que ve en su PC la persona que ha aceptado la conexión. La ventana principal se esconde y quedan el **marco de control** (ventana transparente a pantalla completa, sin clics, siempre encima) y el **panel de conexión** (ventana pequeña siempre encima). En la maqueta el fondo es «Escritorio» `me-desk`, que representa el escritorio de Windows del usuario.

#### Tu PC en una conexión, controlando

Capturas: `tu-pc-en-conexion-controlando-*.png`.

| Pieza | Posición y tamaño | Contenido |
|---|---|---|
| Marco | todo el borde, 8 px | `--ale` |
| Pestaña | `625,0` 190 x 31, centrada | «Alejandro está en tu PC» |
| Puntero de quien está conectado | `677,416` | Puntero + etiqueta «Alejandro» |
| Panel | `1036,671` 372 x 293 | Ver 2.20 |
| Cabecera | `1056,679` 344 x 36 | Logo, «Reflex Desk», `lucide:minimize-2` |
| Quién | `1056,723` | Pantallita grande `ale` con «A»; «Alejandro está controlando tu PC» (dos líneas); «Desde las 18:02, hace 12 min» |
| Interruptores | `1056,804` | «Puede usar tu ratón y teclado» encendido; «Puede usar tu portapapeles» encendido |
| Cortar | `1056,894` 332 x 50 | `danger wide` → Inicio |

#### Tu PC en una conexión, viendo

Capturas: `tu-pc-en-conexion-viendo-*.png`. Como la anterior, con estos cambios:

- Sin puntero de quien está conectado.
- Pestaña (253 x 31, centrada): «Alejandro está viendo tu pantalla».
- Título del panel: «Alejandro está viendo tu pantalla».
- Interruptor «Puede usar tu ratón y teclado» **apagado**; el del portapapeles sigue encendido.

### 3.6 Ajustes

Capturas: `ajustes-*.png` (1440 x 1440). Barra de título arriba. Contenido en una columna centrada de ancho máximo 1180 (`130,44`), pad 28 56 64 56; el contenido útil mide 1068 y empieza en `x = 186`. Hay scroll si no cabe.

**Cabecera** (`186,72`, hueco 16): botón volver (40 x 40, redondo, fondo `--band`, `lucide:arrow-left` de 18; aria «Volver al inicio») → Inicio; título «Ajustes» (Sora 700, 34/40). Margen inferior 24.

Secciones (columna izquierda de 280 en `x = 186`; panel de 740 en `x = 514`):

| Sección | Texto de apoyo | Filas del panel |
|---|---|---|
| **Este PC** | «Así te ven los demás cuando les pides entrar o te tienen guardado.» | 1) «Campo» de 420 de ancho: etiqueta «Nombre», valor «PC de Anxo», pista «Lo ve quien te llama y quien te tiene guardado.» 2) Texto «Tu código» con el código debajo en Sora 600, 20 («482 913 076») y botón `quiet` «Código nuevo» → Inicio código nuevo |
| **Cuando alguien quiera entrar** | «Nunca entra nadie sin que lo aceptes en ese momento.» | Panel `padded` con dos «Opción»: «Preguntarme siempre» (elegida), nota «Ves quién es y decides. Si no contestas en 30 segundos, se rechaza sola.»; «No aceptar conexiones», nota «Nadie puede pedirte entrar hasta que lo vuelvas a cambiar.» |
| **Imagen** | «Cómo ves el PC de los demás. En cada sesión lo puedes cambiar.» | 1) «Calidad por defecto» / «Automática se adapta a tu conexión.» + «Segmentado» Automática (elegida) · Más fluida · Más nítida. 2) «Usar la tarjeta gráfica para la imagen» / «Desactívalo si la imagen se ve con fallos o rayas.» + «Interruptor» encendido |
| **Portapapeles** | «Lo que viene marcado al aceptar a alguien. Lo puedes cambiar en cada conexión.» | «Dejar usar mi portapapeles» / «Solo texto, en los dos sentidos.» + «Interruptor» encendido |
| **General** | (sin texto) | 1) «Idioma» + «Desplegable» de 200 «Español». 2) «Tema» + «Segmentado» Claro (elegido) · Oscuro · El del sistema. 3) «Abrir Reflex Desk al iniciar Windows» + «Interruptor» apagado |
| **Acerca de** | (sin texto) | 1) «Reflex Desk 0.1.0» / «Libre, open source y sin límite de tiempo.» + enlace «Ver el código» con `lucide:arrow-up-right`. 2) «Diagnóstico» / «Datos técnicos por si algo falla. No incluye nada de tu pantalla.» + botón `quiet` «Copiar diagnóstico» |

Posiciones `y` de cada sección en la maqueta: 136, 396, 615, 819, 962 y 1234 (las secciones van seguidas, cada una con pad vertical 26).

### 3.7 Inicio estrecho (1000 x 700)

Capturas: `inicio-estrecho-*.png` (composición de dos monitores). Para la alternativa A, ver 3.1 bis. Por debajo de 1000 px de ancho:

- Los monitores se apilan en una columna de ancho máximo 640, centrada (`180,80`), con hueco 32. Cada pantalla mide 640 x 380.
- La línea entre monitores desaparece.
- La banda inferior pasa a una columna: primero «Tus equipos» y debajo «Últimas conexiones» (hueco 48).
- El contenido no cabe en 700 de alto: la ventana tiene scroll vertical.
- Por debajo de 640 px: código y título de petición a 44/48, y márgenes laterales de 20.

Tamaño mínimo de ventana recomendado: 1000 x 700.

## 4. Navegación

| Desde | Elemento | Va a |
|---|---|---|
| Cualquier pantalla con barra de título | «Ajustes» | Ajustes |
| Inicio | «Código nuevo» | Inicio código nuevo |
| Inicio | «Conectar» | Inicio llamando |
| Inicio | fila o monitor Mamá | Sesión |
| Inicio | fila o monitor Alejandro | Inicio llamando |
| Inicio | fila o monitor Trabajo (apagado) | Inicio apagado |
| Inicio llamando | «Cancelar» | Inicio |
| Inicio rechazado / sin respuesta | «Volver a llamar» | Inicio llamando |
| Inicio rechazado / sin respuesta / apagado | «Cerrar» | Inicio |
| Inicio sin servidor | «Reintentar ahora» | Inicio |
| Inicio código nuevo | «Cambiar el código», «Dejarlo como está» | Inicio |
| Petición (guardado y nuevo) | «Dejarle entrar» | Tu PC en una conexión, controlando |
| Petición clave cambiada | «Dejarle entrar igualmente» | Tu PC en una conexión, viendo |
| Peticiones | «Rechazar» | Inicio |
| Sesión y sus estados | «Cortar» | Inicio |
| Sesión reconectando | «Cerrar la sesión» | Inicio |
| Tu PC en una conexión | «Cortar» | Inicio |
| Ajustes | Volver | Inicio |
| Ajustes | «Código nuevo» | Inicio código nuevo |

En la maqueta del Inicio A los botones aún no llevan enlaces; la tabla aplica los del Inicio anterior, que tenía las mismas piezas.

Eventos que no salen de un botón: una petición entrante abre Petición sobre cualquier pantalla de Inicio; si pasan 30 s sin contestar, vuelve sola a Inicio; si al llamar pasan 30 s, Inicio llamando pasa a Inicio sin respuesta; si el otro rechaza, a Inicio rechazado; si el otro acepta, a Sesión.

## 5. Capturas

Todas en [`reflex-desk-ui/`](reflex-desk-ui/), con sufijo `-claro` y `-oscuro`. Las de `inicio-a-*` son la Alternativa A; el resto usa la composición de dos monitores (ver 3.2):

| Pantalla | Archivos | Tamaño |
|---|---|---|
| Inicio (dos monitores) | `inicio-claro.png`, `inicio-oscuro.png` | 1440 x 1040 |
| Inicio (Alternativa A) | `inicio-a-claro.png`, `inicio-a-oscuro.png` | 1440 x 1040 |
| Inicio llamando | `inicio-llamando-*.png` | 1440 x 1040 |
| Inicio rechazado | `inicio-rechazado-*.png` | 1440 x 1040 |
| Inicio sin respuesta | `inicio-sin-respuesta-*.png` | 1440 x 1040 |
| Inicio apagado | `inicio-apagado-*.png` | 1440 x 1040 |
| Inicio sin servidor | `inicio-sin-servidor-*.png` | 1440 x 1040 |
| Inicio código nuevo | `inicio-codigo-nuevo-*.png` | 1440 x 1040 |
| Petición de un equipo guardado | `peticion-equipo-guardado-*.png` | 1440 x 1040 |
| Petición de alguien nuevo | `peticion-alguien-nuevo-*.png` | 1440 x 1040 |
| Petición con la clave cambiada | `peticion-clave-cambiada-*.png` | 1440 x 1040 |
| Sesión | `sesion-*.png` | 1440 x 1040 |
| Sesión pantalla protegida | `sesion-pantalla-protegida-*.png` | 1440 x 1040 |
| Sesión ventana de administrador | `sesion-ventana-de-administrador-*.png` | 1440 x 1040 |
| Sesión sin control | `sesion-sin-control-*.png` | 1440 x 1040 |
| Sesión reconectando | `sesion-reconectando-*.png` | 1440 x 1040 |
| Tu PC en una conexión, controlando | `tu-pc-en-conexion-controlando-*.png` | 1440 x 1040 |
| Tu PC en una conexión, viendo | `tu-pc-en-conexion-viendo-*.png` | 1440 x 1040 |
| Ajustes | `ajustes-*.png` | 1440 x 1440 |
| Inicio estrecho (dos monitores) | `inicio-estrecho-*.png` | 1000 x 700 |
| Inicio A estrecho (sin reglas propias: ver 3.1 bis) | `inicio-a-estrecho-*.png` | 1000 x 700 |

## 6. Notas para egui

- **Ventana sin marco**: `ViewportBuilder::with_decorations(false)`; la barra de título y la de sesión se arrastran con `ViewportCommand::StartDrag` y los tres botones usan `Minimized`, `Maximized` y `Close`.
- **Tema**: dos structs de colores (claro y oscuro) con los nombres de la sección 1.1; el selector «Tema» de Ajustes elige uno o sigue al sistema (`ctx.system_theme()`).
- **Fuentes**: cargar Sora e Inter con `FontDefinitions` y crear familias con nombre (`FontFamily::Name("sora")`) para poder elegir peso; egui no sintetiza pesos, así que cada peso usado es un archivo: Sora 600 y 700, Inter 400, 500 y 600.
- **Monitores**: la pantalla es un `Frame` con `stroke` de 12 y `corner_radius` 18; cuello y pie se pintan con el `Painter` debajo.
- **Línea discontinua**: `Painter::add(Shape::dashed_line(...))` con 10 de trazo y 8 de hueco.
- **Marco de control y panel de conexión**: viewports aparte (`show_viewport_immediate`), siempre encima (`with_always_on_top`), el marco transparente (`with_transparent(true)`) y sin clics (`with_mouse_passthrough(true)`).
- Los colores de persona, los textos de ejemplo y los nombres (Mamá, Alejandro, Lucía, PC de Anxo) son datos de muestra: en la app salen de los equipos guardados y de la identidad local.
