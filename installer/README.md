# Instalador de Reflex

Instalador de Windows hecho con [Inno Setup 6](https://jrsoftware.org/isinfo.php). Sustituye el asistente por una ventana propia sin bordes de 760 x 460 con tres pantallas: bienvenida, instalando y listo. El desinstalador usa la misma ventana con otras tres: confirmar, desinstalando y desinstalado.

## Qué hace

- Instala `ReflexMirror.exe`, `LICENSE`, `README.md` y `THIRD_PARTY.md` en `C:\Program Files\Reflex` (se puede cambiar) y pide permisos de administrador.
- Si Reflex ya está instalado, la bienvenida cambia a «Reflex ya está instalado» y ofrece **Actualizar** (por defecto: instala encima en la misma carpeta y conserva el acceso del escritorio si existía) o **Instalación limpia** (desinstala la anterior en silencio con su `UninstallString` y `/VERYSILENT`, espera a que termine y vuelve a instalar; con la casilla «Borrar también mis ajustes» borra además `%LOCALAPPDATA%\Reflex`). Una actualización silenciosa desde la app siempre es «Actualizar».
- Crea el acceso en el menú Inicio y, si se deja marcada la casilla, en el escritorio.
- Añade la regla de entrada «Reflex» al Firewall para redes privadas y públicas, después de borrar la que hubiera.
- Si se marca «Pantalla inalámbrica» (desmarcada de serie), la añade con DISM y deja `%LOCALAPPDATA%\Reflex\pantalla_inalambrica_instalada.txt` en la carpeta del usuario que abrió el instalador, que la app lee en `src/miracast.rs`. Si `netsh wlan show drivers` no encuentra un adaptador Wi-Fi que admita «Monitor inalámbrico», la casilla aparece desactivada con el aviso.
- Al desinstalar borra la regla del Firewall y conserva los datos de `%LOCALAPPDATA%\Reflex`.
- El desinstalador no puede leer las piezas de dentro del instalador, así que al instalar se copian las de esa escala e idioma a `{app}\desinstalar`. Windows lo abre con `/SILENT /REFLEX` (se reescribe `UninstallString` al terminar): `/SILENT` quita la confirmación y el mensaje final de Inno y `/REFLEX` muestra las pantallas propias. Si se abre `unins000.exe` a mano, confirma con la pantalla propia y se relanza así. `/SILENT` o `/VERYSILENT` sin `/REFLEX` no muestran nada.
- Español e inglés, según el idioma de Windows.

## Compilar

Necesita Inno Setup 6 (`winget install JRSoftware.InnoSetup`). Prepara una carpeta con lo que se instala y compila desde la raíz del repositorio:

```powershell
cargo build --release
New-Item -ItemType Directory -Force salida\origen | Out-Null
Copy-Item target\release\ReflexMirror.exe, LICENSE, README.md, THIRD_PARTY.md salida\origen
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" /DVersion=0.1.0 /DOrigen="$PWD\salida\origen" /O"$PWD\salida" installer\reflex.iss
```

Sale `salida\Reflex-0.1.0-setup.exe`. Si Inno Setup se instaló para todos los usuarios, `ISCC.exe` está en `C:\Program Files (x86)\Inno Setup 6\`. En GitHub Actions, con Inno Setup en el `PATH` (las imágenes de Windows de GitHub suelen traerlo; si no, `choco install innosetup -y`):

```powershell
iscc /DVersion=${{ env.VERSION }} /DOrigen="${{ github.workspace }}\salida\origen" /O"${{ github.workspace }}\salida" installer\reflex.iss
```

`/DOrigen` tiene que ser una ruta absoluta o relativa a `installer\`, porque Inno Setup resuelve las rutas desde la carpeta del `.iss`.

## Pantallas

Los fondos y las piezas (botones, casillas, barra) son BMP en `piezas/`, a 100, 125, 150 y 200 % de escala y en los dos idiomas, junto con `piezas/posiciones.iss`, que dice dónde va cada una. Están en el repositorio, así que compilar solo necesita Inno Setup.

Las pantallas muestran la versión, así que hay que volver a dibujarlas al cambiarla o al tocar el diseño. ISCC se niega a compilar si no coinciden.

```powershell
installer\construir.ps1 -Version 0.1.0
```

Necesita Python, Node 22 o posterior, Microsoft Edge e internet (Sora e Inter se cargan de Google Fonts). `diseno/generar.py` escribe las pantallas en HTML con los colores y fuentes de `docs/marca` y `diseno/piezas.mjs` las captura con Edge sin ventana.

## Probar

```powershell
salida\Reflex-0.1.0-setup.exe
netsh advfirewall firewall show rule name=Reflex
```

La instalación deja su registro en `%TEMP%\Setup Log *.txt` si se abre con `/LOG`.

## Reflex Desk (`desk.iss`)

`desk.iss` es el instalador de Reflex Desk, hecho con la misma técnica y el mismo código que `reflex.iss`, en el tema claro de la app. No comparte nada con el de Reflex al instalarse: tiene su propio `AppId`, su carpeta (`C:\Program Files\Reflex Desk`), sus piezas (`piezas-desk/`) y su regla del Firewall, así que los dos se instalan, actualizan y desinstalan por separado.

- Instala `ReflexDesk.exe`, `LICENSE`, `README.md` y `THIRD_PARTY.md`, con acceso en el menú Inicio y, si se deja marcada la casilla, en el escritorio.
- «Abrir Reflex Desk al iniciar Windows» viene desmarcada. Si se marca, escribe el valor `Reflex Desk` (la ruta de `ReflexDesk.exe` entre comillas) en `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` del usuario que abrió el instalador. El ajuste de la app tiene que usar ese mismo nombre. Al actualizar se conserva lo que hubiera.
- Añade la regla de entrada «Reflex Desk» al Firewall: UDP, solo para `ReflexDesk.exe` y solo en redes privadas, después de borrar la que hubiera. Tiene nombre propio porque el desinstalador de Reflex borra la suya por el nombre «Reflex».
- Si ya está instalado ofrece **Actualizar** o **Instalación limpia**, como el de Reflex; con «Borrar también mis equipos e historial» la limpia borra además `%LOCALAPPDATA%\Reflex Desk`.
- El desinstalador usa las mismas tres pantallas propias. La primera trae la casilla «Borrar también mis equipos e historial», desmarcada: si se marca, borra también `%LOCALAPPDATA%\Reflex Desk` (código, claves, equipos e historial). Sin marcarla, esos datos se quedan. Cierra Reflex Desk si está abierto y quita la regla del Firewall y el valor de `Run`. `/BORRARDATOS` hace lo mismo que la casilla en una desinstalación silenciosa.
- La app lo abre con `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /actualizar=1` al actualizarse (`src/update.rs`), y al terminar vuelve a abrir `ReflexDesk.exe --actualizado`.

Compilar, desde la raíz del repositorio:

```powershell
cargo build --release
New-Item -ItemType Directory -Force salida\origen-desk | Out-Null
Copy-Item target\release\ReflexDesk.exe, LICENSE, README.md, THIRD_PARTY.md salida\origen-desk
& "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe" /DVersion=0.1.0 /DOrigen="$PWD\salida\origen-desk" /O"$PWD\salida" installer\desk.iss
```

Sale `salida\ReflexDesk-0.1.0-setup.exe`. Las pantallas se dibujan con `diseno/generar_desk.py`:

```powershell
installer\construir.ps1 -Version 0.1.0 -App Desk
```

Para probar la regla: `netsh advfirewall firewall show rule name="Reflex Desk"`.

La versión portable (`ReflexDesk-X-portable-win-x64.zip`, con `portable.txt`) no lleva regla del Firewall: Windows pregunta la primera vez.
