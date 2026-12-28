# Instalador de Reflex Mirror

Instalador de Windows hecho con [Inno Setup 6](https://jrsoftware.org/isinfo.php). Sustituye el asistente por una ventana propia sin bordes de 760 x 460 con tres pantallas: bienvenida, instalando y listo. El desinstalador usa la misma ventana con otras tres: confirmar, desinstalando y desinstalado.

## Qué hace

- Instala `ReflexMirror.exe`, `LICENSE`, `README.md` y `THIRD_PARTY.md` en `C:\Program Files\Reflex` (se puede cambiar) y pide permisos de administrador.
- Si Reflex Mirror ya está instalado, la bienvenida cambia a «Ya tienes Reflex Mirror» y ofrece **Actualizar** (por defecto: instala encima en la misma carpeta y conserva el acceso del escritorio si existía) o **Instalación limpia** (desinstala la anterior en silencio con su `UninstallString` y `/VERYSILENT`, espera a que termine y vuelve a instalar; con la casilla «Borrar también mis ajustes» borra además `%LOCALAPPDATA%\Reflex`). Una actualización silenciosa desde la app siempre es «Actualizar».
- Deja que quien instala pueda cambiar `ReflexMirror.exe` (solo ese archivo, con `icacls`): así la app se actualiza sola sin pedir permiso de administrador. Este instalador queda para instalar a mano y para actualizar desde la 0.1.9 o anteriores.
- Crea el acceso «Reflex Mirror» en el menú Inicio y, si se deja marcada la casilla, en el escritorio. Hasta la 0.1.8 se llamaban «Reflex»: al actualizar se borran los antiguos si apuntan a `ReflexMirror.exe`.
- Añade la regla de entrada «Reflex Mirror» al Firewall para redes privadas y públicas, después de borrar la que hubiera (también la antigua, «Reflex»).
- Si se marca «Pantalla inalámbrica» (desmarcada de serie), la añade con DISM y deja `%LOCALAPPDATA%\Reflex\pantalla_inalambrica_instalada.txt` en la carpeta del usuario que abrió el instalador, que la app lee en `apps/mirror/miracast.rs`. Si `netsh wlan show drivers` no encuentra un adaptador Wi-Fi que admita «Monitor inalámbrico», la casilla aparece desactivada con el aviso.
- Al desinstalar borra la regla del Firewall y conserva los datos de `%LOCALAPPDATA%\Reflex`.
- El desinstalador no puede leer las piezas de dentro del instalador, así que al instalar se copian las de esa escala e idioma a `{app}\desinstalar`. Windows lo abre con `/SILENT /REFLEX` (se reescribe `UninstallString` al terminar): `/SILENT` quita la confirmación y el mensaje final de Inno y `/REFLEX` muestra las pantallas propias. Si se abre `unins000.exe` a mano, confirma con la pantalla propia y se relanza así. `/SILENT` o `/VERYSILENT` sin `/REFLEX` no muestran nada.
- Español e inglés, según el idioma de Windows.

## Compilar

Necesita Inno Setup 6 (`winget install JRSoftware.InnoSetup`). Prepara una carpeta con lo que se instala y compila desde la raíz del repositorio:

```powershell
cargo build --release
New-Item -ItemType Directory -Force salida\origen | Out-Null
Copy-Item target\release\ReflexMirror.exe, LICENSE, README.md, THIRD_PARTY.md salida\origen
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" /DVersion=0.1.0 /DOrigen="$PWD\salida\origen" /O"$PWD\salida" apps\mirror\installer\reflex.iss
```

Sale `salida\ReflexMirror-windows-x64-setup.exe`. Si Inno Setup se instaló para todos los usuarios, `ISCC.exe` está en `C:\Program Files (x86)\Inno Setup 6\`. En GitHub Actions, con Inno Setup en el `PATH` (las imágenes de Windows de GitHub suelen traerlo; si no, `choco install innosetup -y`):

```powershell
iscc /DVersion=${{ env.VERSION }} /DOrigen="${{ github.workspace }}\salida\origen" /O"${{ github.workspace }}\salida" apps\mirror\installer\reflex.iss
```

`/DOrigen` tiene que ser una ruta absoluta o relativa a `apps\mirror\installer\`, porque Inno Setup resuelve las rutas desde la carpeta del `.iss`.

## Pantallas

Los fondos y las piezas (botones, casillas, barra) son BMP en `piezas/`, a 100, 125, 150 y 200 % de escala y en los dos idiomas, junto con `piezas/posiciones.iss`, que dice dónde va cada una. Están en el repositorio, así que compilar solo necesita Inno Setup.

Las pantallas muestran la versión, así que hay que volver a dibujarlas al cambiarla o al tocar el diseño. ISCC se niega a compilar si no coinciden.

```powershell
apps\mirror\installer\construir.ps1 -Version 0.1.0
```

Necesita Python, Node 22 o posterior, Microsoft Edge e internet (Sora e Inter se cargan de Google Fonts). `diseno/generar.py` escribe las pantallas en HTML con los colores y fuentes de `docs/marca` y `diseno/piezas.mjs` las captura con Edge sin ventana.

## Probar

```powershell
salida\ReflexMirror-windows-x64-setup.exe
netsh advfirewall firewall show rule name="Reflex Mirror"
```

La instalación deja su registro en `%TEMP%\Setup Log *.txt` si se abre con `/LOG`.

## Reflex Desk

Reflex Desk se publica solo como `ReflexDesk.exe`: se abre sin instalar, crea su acceso en el menú Inicio y se actualiza solo. No tiene instalador: el de esta carpeta es solo el de Reflex Mirror.
