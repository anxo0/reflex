"""Builds the Reflex Desk installer screens (760x460) as one HTML page; piezas.mjs renders them.

Same technique as generar.py (Reflex), in the light theme of the Reflex Desk app: the blue panel
shows the two screens of the "Dos pantallas" home, yours with your code and the other one with
the field for theirs, joined by a line. Elements marked data-pieza become separate images laid
over the background by desk.iss; data-texto marks where the installer writes live text.

Usage: python generar_desk.py <version>
"""
import re
import sys
from pathlib import Path

version = sys.argv[1]

aqui = Path(__file__).parent
raiz = aqui.parent.parent
salida = aqui / 'construido-desk'
salida.mkdir(exist_ok=True)

icono = (raiz / 'docs' / 'marca' / 'logos' / 'reflex-icono.svg').read_text(encoding='utf-8')
icono = re.sub(r'<\?xml[^>]*>', '', icono)
icono = re.sub(r'<!--.*?-->', '', icono, flags=re.S)
icono = re.sub(r'<svg ', '<svg class="icono" aria-hidden="true" ', icono, count=1)

TEXTOS = {
    'es': {
        'bienvenida_h1': 'Ayuda a distancia.',
        'bienvenida_sub': 'Ve y controla otro PC con Windows, o deja que alguien de confianza vea el tuyo. Libre y sin límite.',
        'carpeta': 'Se instala en',
        'cambiar': 'Cambiar',
        'escritorio': 'Acceso directo en el escritorio',
        'inicio': 'Abrir Reflex Desk al iniciar Windows',
        'inicio_detalle': 'Así tus equipos te ven encendido sin que lo abras tú',
        'version': f'Versión {version}',
        'cancelar': 'Cancelar',
        'instalar': 'Instalar',
        'instalando_h1': 'Instalando Reflex Desk',
        'instalando_sub': 'Tarda menos de un minuto.',
        'listo_h1': 'Reflex Desk está listo.',
        'listo_sub': 'Lo tienes en el menú Inicio. Dale tu código a quien te vaya a ayudar, o escribe el suyo para ayudarle tú.',
        'abrir': 'Abrir Reflex Desk',
        'terminar': 'Terminar',
        'existente_h1': 'Ya tienes Reflex Desk.',
        'existente_sub': 'Actualízalo encima o empieza de cero. Tus equipos e historial se quedan salvo que los borres.',
        'actualizar_t': 'Actualizar',
        'actualizar_d': 'Instala la versión nueva encima, sin tocar nada más',
        'limpia_t': 'Instalación limpia',
        'limpia_d': 'Quita la versión anterior y la instala de nuevo',
        'borrar': 'Borrar también mis equipos e historial',
        'previa': 'Tienes la 0.1.2',
        'actualizar': 'Actualizar',
        'desinstalar_h1': '¿Desinstalar Reflex Desk?',
        'desinstalar_sub': 'Se quitará de este PC con sus accesos directos y su regla del Firewall.',
        'desinstalar': 'Desinstalar',
        'desinstalando_h1': 'Quitando Reflex Desk',
        'desinstalando_sub': 'Solo tarda unos segundos.',
        'desinstalado_h1': 'Reflex Desk se ha desinstalado.',
        'desinstalado_sub': 'Gracias por usarlo. Puedes volver a instalarlo cuando quieras.',
    },
    'en': {
        'bienvenida_h1': 'Help, from anywhere.',
        'bienvenida_sub': 'See and control another Windows PC, or let someone you trust see yours. Free and with no time limit.',
        'carpeta': 'Installs to',
        'cambiar': 'Change',
        'escritorio': 'Desktop shortcut',
        'inicio': 'Open Reflex Desk when Windows starts',
        'inicio_detalle': 'So your computers see you online without opening it',
        'version': f'Version {version}',
        'cancelar': 'Cancel',
        'instalar': 'Install',
        'instalando_h1': 'Installing Reflex Desk',
        'instalando_sub': 'It takes under a minute.',
        'listo_h1': 'Reflex Desk is ready.',
        'listo_sub': 'You will find it in the Start menu. Give your code to whoever is helping you, or type theirs to help them.',
        'abrir': 'Open Reflex Desk',
        'terminar': 'Finish',
        'existente_h1': 'You have Reflex Desk.',
        'existente_sub': 'Update it in place or start over. Your computers and history stay unless you delete them.',
        'actualizar_t': 'Update',
        'actualizar_d': 'Installs the new version on top and leaves the rest as it is',
        'limpia_t': 'Clean install',
        'limpia_d': 'Removes the previous version and installs it again',
        'borrar': 'Also delete my computers and history',
        'previa': 'You have 0.1.2',
        'actualizar': 'Update',
        'desinstalar_h1': 'Uninstall Reflex Desk?',
        'desinstalar_sub': 'It will be removed from this PC with its shortcuts and its Firewall rule.',
        'desinstalar': 'Uninstall',
        'desinstalando_h1': 'Removing Reflex Desk',
        'desinstalando_sub': 'It only takes a few seconds.',
        'desinstalado_h1': 'Reflex Desk has been uninstalled.',
        'desinstalado_sub': 'Thanks for using it. You can install it again whenever you like.',
    },
}

CAJA = '<span class="caja"><svg viewBox="0 0 12 12"><path d="M2.4 6.3l2.3 2.3 4.9-5.2"/></svg></span>'


def unico(svg, sufijo):
    """Gives the SVG's gradients ids of their own: hidden windows would otherwise lend theirs to the rest."""
    for nombre in set(re.findall(r'id="([^"]+)"', svg)):
        svg = svg.replace(f'id="{nombre}"', f'id="{nombre}-{sufijo}"').replace(f'url(#{nombre})', f'url(#{nombre}-{sufijo})')
    return svg


def pantallas_dibujo(estado):
    """The two screens of the app's home at panel scale. estado: 'espera' (dashed line, waiting),
    'unidas' (solid line, connected) or 'apagadas' (dimmed, after uninstalling)."""
    digitos = ''.join(
        f'<circle cx="{x}" cy="172" r="3.2" fill="#FFFFFF"/>'
        for x in (76, 86, 96, 112, 122, 132, 148, 158, 168)
    )
    return f'''
<svg class="pantallas {estado}" viewBox="0 0 304 460" aria-hidden="true">
  <path class="union" d="M204 172 H222 Q234 172 234 184 V280" fill="none" stroke="#A9BFFF" stroke-width="2.5" stroke-linecap="round"/>
  <g class="tuya">
    <rect x="40" y="116" width="164" height="110" rx="12" fill="#FFFFFF"/>
    <rect x="58" y="158" width="128" height="28" rx="7" fill="#001489"/>
    {digitos}
    <rect x="72" y="134" width="40" height="8" rx="4" fill="#DCE2F0"/>
    <rect x="110" y="226" width="24" height="16" fill="#FFFFFF" opacity=".8"/>
    <rect x="88" y="242" width="68" height="7" rx="3.5" fill="#FFFFFF"/>
  </g>
  <g class="otra">
    <rect x="100" y="280" width="164" height="110" rx="12" fill="#A9BFFF"/>
    <rect x="118" y="322" width="128" height="28" rx="7" fill="#FFFFFF"/>
    <rect x="132" y="329" width="2" height="14" rx="1" fill="#001489"/>
    <rect x="132" y="298" width="40" height="8" rx="4" fill="#FFFFFF" opacity=".6"/>
    <rect x="170" y="390" width="24" height="16" fill="#A9BFFF" opacity=".8"/>
    <rect x="148" y="406" width="68" height="7" rx="3.5" fill="#A9BFFF"/>
  </g>
</svg>'''


def ventana(pantalla, lang, izquierda, estado='espera'):
    return f'''
<section class="ventana" id="{pantalla}-{lang}" data-pantalla="{pantalla}" data-lang="{lang}">
  <div class="izquierda">
    <header><span class="marca">{unico(icono, pantalla + lang)}Reflex Desk</span></header>
    {izquierda}
  </div>
  <div class="derecha">
    {pantallas_dibujo(estado)}
    <span class="cerrar" data-pieza="cerrar" data-comun data-variantes="hover"><svg viewBox="0 0 12 12"><path d="M2 2l8 8M10 2l-8 8"/></svg></span>
  </div>
</section>'''


def pantallas(lang):
    t = TEXTOS[lang]
    bienvenida = ventana('bienvenida', lang, f'''
    <h1>{t['bienvenida_h1']}</h1>
    <p class="sub">{t['bienvenida_sub']}</p>
    <p class="etiqueta">{t['carpeta']}</p>
    <div class="campo">
      <span class="ruta" data-texto="ruta">C:\\Program Files\\Reflex Desk</span>
      <span class="enlace" data-pieza="cambiar" data-variantes="hover">{t['cambiar']}</span>
    </div>
    <div class="casilla" data-pieza="escritorio" data-variantes="no">
      <span class="fila">{CAJA}<span class="rotulo">{t['escritorio']}</span></span>
    </div>
    <div class="casilla doble" data-pieza="inicio" data-variantes="no">
      <span class="fila">{CAJA}<span class="rotulo">{t['inicio']}</span></span>
      <span class="notas"><span class="detalle">{t['inicio_detalle']}</span></span>
    </div>
    <footer>
      <span class="version">{t['version']}</span>
      <span class="boton secundario" data-pieza="cancelar" data-variantes="hover">{t['cancelar']}</span>
      <span class="boton principal" data-pieza="instalar" data-variantes="hover">{t['instalar']}</span>
    </footer>''')

    instalando = ventana('instalando', lang, f'''
    <h1>{t['instalando_h1']}</h1>
    <p class="sub">{t['instalando_sub']}</p>
    <div class="progreso">
      <div class="linea"><span class="estado" data-texto="estado">Copiando archivos</span><span class="cifra" data-texto="cifra">62 %</span></div>
      <div class="pista"><div class="relleno" data-pieza="relleno" data-comun></div></div>
    </div>
    <footer>
      <span class="boton secundario solo" data-pieza="cancelar-instalando" data-imagen="cancelar">{t['cancelar']}</span>
    </footer>''')

    listo = ventana('listo', lang, f'''
    <h1>{t['listo_h1']}</h1>
    <p class="sub">{t['listo_sub']}</p>
    <footer>
      <div class="casilla pie" data-pieza="abrir" data-variantes="no">
        <span class="fila">{CAJA}<span class="rotulo">{t['abrir']}</span></span>
      </div>
      <span class="boton principal" data-pieza="terminar" data-variantes="hover">{t['terminar']}</span>
    </footer>''', estado='unidas')

    existente = ventana('existente', lang, f'''
    <h1>{t['existente_h1']}</h1>
    <p class="sub">{t['existente_sub']}</p>
    <div class="opciones">
      <div class="opcion" data-pieza="op-actualizar" data-variantes="no">
        <span class="radio"></span><span class="textos"><span class="titulo">{t['actualizar_t']}</span><span class="detalle">{t['actualizar_d']}</span></span>
      </div>
      <div class="opcion" data-pieza="op-limpia" data-variantes="no">
        <span class="radio"></span><span class="textos"><span class="titulo">{t['limpia_t']}</span><span class="detalle">{t['limpia_d']}</span></span>
      </div>
    </div>
    <div class="casilla borrar" data-pieza="borrar" data-variantes="no">
      <span class="fila">{CAJA}<span class="rotulo">{t['borrar']}</span></span>
    </div>
    <footer>
      <span class="version" data-texto="previa">{t['previa']}</span>
      <span class="boton secundario" data-pieza="cancelar" data-variantes="hover">{t['cancelar']}</span>
      <span class="boton principal" data-pieza="actualizar" data-variantes="hover">{t['actualizar']}</span>
    </footer>''')
    return bienvenida + existente + instalando + listo


def desinstalador(lang):
    """The uninstaller's three screens: same frame, same pieces where they repeat. The first one
    carries the box to delete the user's data too (unticked)."""
    t = TEXTOS[lang]
    desinstalar = ventana('desinstalar', lang, f'''
    <h1>{t['desinstalar_h1']}</h1>
    <p class="sub">{t['desinstalar_sub']}</p>
    <div class="casilla d-borrar" data-pieza="d-borrar" data-imagen="borrar" data-variantes="no">
      <span class="fila">{CAJA}<span class="rotulo">{t['borrar']}</span></span>
    </div>
    <footer>
      <span class="version">{t['version']}</span>
      <span class="boton secundario" data-pieza="cancelar" data-variantes="hover">{t['cancelar']}</span>
      <span class="boton principal" data-pieza="desinstalar" data-variantes="hover">{t['desinstalar']}</span>
    </footer>''')

    desinstalando = ventana('desinstalando', lang, f'''
    <h1>{t['desinstalando_h1']}</h1>
    <p class="sub">{t['desinstalando_sub']}</p>
    <div class="progreso">
      <div class="linea"><span class="estado" data-texto="d-estado">Quitando archivos</span><span class="cifra" data-texto="d-cifra">62 %</span></div>
      <div class="pista"><div class="relleno" data-pieza="d-relleno" data-imagen="relleno" data-comun></div></div>
    </div>''')

    desinstalado = ventana('desinstalado', lang, f'''
    <h1>{t['desinstalado_h1']}</h1>
    <p class="sub">{t['desinstalado_sub']}</p>
    <footer>
      <span class="boton principal solo" data-pieza="terminar" data-variantes="hover">{t['terminar']}</span>
    </footer>''', estado='apagadas')
    return desinstalar + desinstalando + desinstalado


# Light theme of docs/marca/tokens.json, as in the Reflex Desk app.
html = f'''<!doctype html>
<html lang="es"><head><meta charset="utf-8"><title>Instalador de Reflex Desk</title>
<link rel="stylesheet" href="https://fonts.googleapis.com/css2?family=Inter:wght@400;500;600&family=Sora:wght@600&display=block">
<style>
:root {{
  --surface: #F6F8FC; --raised: #FFFFFF; --line: #DCE2F0; --ink: #0B0E1A; --muted: #4A5170;
  --quiet: #6B7390; --box: #B3BCD6; --blue: #001489; --blue-bright: #2447E0; --tint: #E9EEFF; --ice: #A9BFFF;
}}
* {{ box-sizing: border-box; margin: 0; }}
body {{ background: #D5DBEA; font-family: Inter, sans-serif; color: var(--ink); display: grid; gap: 40px;
  padding: 40px; justify-content: center; -webkit-font-smoothing: antialiased; font-feature-settings: 'cv11', 'ss03'; }}
.ventana {{ width: 760px; height: 460px; display: grid; grid-template-columns: 456px 304px; background: var(--surface);
  border-radius: 8px; overflow: hidden; }}
.izquierda {{ position: relative; padding: 0 40px; }}
header {{ position: absolute; top: 24px; left: 40px; height: 24px; display: flex; align-items: center; }}
.marca {{ display: flex; align-items: center; gap: 9px; font-family: Sora, sans-serif; font-weight: 600; font-size: 15px; letter-spacing: -0.01em; }}
.icono {{ width: 22px; height: 22px; }}
h1 {{ margin-top: 84px; font-family: Sora, sans-serif; font-weight: 600; font-size: 29px; line-height: 36px; letter-spacing: -0.022em; }}
.sub {{ margin-top: 10px; font-size: 14.5px; line-height: 22px; color: var(--muted); max-width: 372px; }}
.etiqueta {{ margin-top: 22px; font-size: 12px; line-height: 16px; font-weight: 500; color: var(--quiet); }}
.campo {{ margin-top: 8px; height: 38px; display: flex; align-items: center; justify-content: space-between; gap: 12px;
  padding: 0 4px 0 14px; border-radius: 6px; background: var(--raised); box-shadow: inset 0 0 0 1px var(--line); }}
.ruta {{ flex: 1; font-family: 'Segoe UI Variable Text', 'Segoe UI', sans-serif; font-size: 13px; line-height: 20px;
  white-space: nowrap; overflow: hidden; }}
.enlace {{ display: grid; place-items: center; width: 72px; height: 30px; border-radius: 5px; font-size: 13px; font-weight: 600; color: var(--blue); }}
.enlace.hover {{ background: var(--tint); color: var(--blue-bright); }}
.casilla {{ width: 376px; }}
.campo + .casilla {{ margin-top: 18px; }}
.casilla + .casilla {{ margin-top: 10px; }}
.casilla .fila {{ display: flex; align-items: center; gap: 11px; height: 22px; font-size: 13.5px; font-weight: 500; }}
.casilla.doble {{ height: 42px; }}
.caja {{ flex: none; display: grid; place-items: center; width: 18px; height: 18px; border-radius: 5px; background: var(--blue); }}
.caja svg {{ width: 12px; height: 12px; fill: none; stroke: #FFFFFF; stroke-width: 1.9; stroke-linecap: round; stroke-linejoin: round; }}
.casilla.no .caja {{ background: var(--raised); box-shadow: inset 0 0 0 1.5px var(--box); }}
.casilla.no .caja svg {{ visibility: hidden; }}
.notas {{ display: grid; margin: 2px 0 0 29px; font-size: 12px; line-height: 16px; color: var(--muted); }}
footer {{ position: absolute; left: 40px; right: 40px; bottom: 28px; height: 40px; display: flex; align-items: center; gap: 8px; }}
.version[data-texto] {{ width: 128px; }}
.version {{ margin-right: auto; font-size: 12px; color: var(--quiet); font-variant-numeric: tabular-nums; }}
.boton {{ flex: none; display: grid; place-items: center; height: 40px; border-radius: 10px; font-size: 14px; font-weight: 600; }}
.principal {{ width: 128px; background: var(--blue); color: #FFFFFF; }}
.principal.hover {{ background: var(--blue-bright); }}
.secundario {{ width: 104px; color: var(--ink); background: var(--raised); box-shadow: inset 0 0 0 1px var(--line); }}
.secundario.hover {{ background: #EEF1F8; box-shadow: inset 0 0 0 1px var(--box); }}
.solo {{ margin-left: auto; }}
.casilla.pie {{ width: 200px; margin: 0 auto 0 0; }}
.progreso {{ margin-top: 34px; }}
.linea {{ display: flex; justify-content: space-between; align-items: baseline; height: 20px;
  font-family: 'Segoe UI Variable Text', 'Segoe UI', sans-serif; font-size: 13px; color: var(--muted); }}
.cifra {{ width: 60px; text-align: right; color: var(--ink); font-weight: 600; }}
.pista {{ margin-top: 10px; height: 6px; border-radius: 3px; background: var(--line); overflow: hidden; }}
.relleno {{ width: 62%; height: 100%; border-radius: 3px; background: var(--blue); }}
.derecha {{ position: relative; background: var(--blue); }}
.pantallas {{ position: absolute; inset: 0; width: 304px; height: 460px; }}
.pantallas.espera .union {{ stroke-dasharray: 2 7; opacity: .9; }}
.pantallas.espera .otra {{ opacity: .72; }}
.pantallas.apagadas .tuya, .pantallas.apagadas .otra {{ opacity: .22; }}
.pantallas.apagadas .union {{ opacity: .22; stroke-dasharray: 2 7; }}
.opciones {{ margin-top: 22px; display: grid; gap: 8px; width: 376px; }}
.opcion {{ height: 56px; display: flex; align-items: center; gap: 12px; padding: 0 14px; border-radius: 8px;
  background: var(--tint); box-shadow: inset 0 0 0 1.5px var(--blue); }}
.opcion.no {{ background: var(--raised); box-shadow: inset 0 0 0 1px var(--line); }}
.radio {{ flex: none; width: 18px; height: 18px; border-radius: 50%; box-shadow: inset 0 0 0 5px var(--blue); background: #FFFFFF; }}
.opcion.no .radio {{ background: var(--raised); box-shadow: inset 0 0 0 1.5px var(--box); }}
.textos {{ display: grid; gap: 2px; }}
.titulo {{ font-size: 13.5px; line-height: 18px; font-weight: 600; }}
.opcion .detalle {{ font-size: 12px; line-height: 16px; color: var(--muted); }}
.opcion.no .titulo {{ color: var(--muted); }}
.casilla.borrar {{ margin-top: 14px; }}
.casilla.d-borrar {{ margin-top: 24px; }}
.cerrar {{ position: absolute; top: 14px; right: 14px; display: grid; place-items: center; width: 32px; height: 32px; border-radius: 8px; }}
.cerrar svg {{ width: 11px; height: 11px; fill: none; stroke: var(--ice); stroke-width: 1.5; stroke-linecap: round; }}
.cerrar.hover {{ background: rgba(255,255,255,.12); }}
.cerrar.hover svg {{ stroke: #FFFFFF; }}
.fondo [data-pieza], .fondo [data-texto] {{ visibility: hidden !important; }}
.fondo .pista [data-pieza] {{ visibility: hidden !important; }}
.captura {{ padding: 0; display: block; background: var(--surface); }}
.captura .ventana {{ display: none; border-radius: 0; }}
.captura .ventana.activa {{ display: grid; }}
</style></head><body>
{pantallas('es')}
{pantallas('en')}
{desinstalador('es')}
{desinstalador('en')}
</body></html>'''
(salida / 'index.html').write_text(html, encoding='utf-8')
print('OK')
