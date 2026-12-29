//! Actualizaciones: al abrir (y luego cada pocas horas) mira en GitHub si hay una
//! versión publicada más nueva. Si la hay, la interfaz lo avisa y, al aceptar:
//!
//! - Instalado en Windows: el instalador deja que quien lo instaló cambie `ReflexMirror.exe`
//!   (solo ese archivo, no la carpeta), así que se actualiza solo y sin permiso de
//!   administrador: descarga el zip portable, saca el ejecutable nuevo a `updates\` y lo abre
//!   con `PUT_IN_PLACE`. Ese espera a que Reflex se cierre, se copia encima y lo vuelve a abrir.
//! - Instalado sin ese permiso (hasta la 0.1.9, o en la cuenta de otra persona): se pregunta,
//!   porque se descarga el instalador y Windows pide permiso de administrador.
//! - Hasta la 0.1.7 se buscaban `Reflex-{v}-setup.exe` y `Reflex-{v}-portable-win-x64.zip`: el CI
//!   publica también copias con esos nombres para que esas versiones encuentren la nueva.
//! - Portable: descarga el zip, comprueba su SHA-256 y cambia el ejecutable por el
//!   nuevo (Windows deja renombrar un ejecutable en uso), y se reabre.
//! - Reflex Desk, que es un exe suelto sin instalador ni portable: descarga `ReflexDesk.exe`
//!   de la release, comprueba su SHA-256, lo pone en lugar del actual y lo abre.
//! - Reflex Desk en Linux, también un ejecutable suelto: descarga `ReflexDesk-linux-x64`,
//!   comprueba su SHA-256, lo pone en lugar del actual y lo abre. Si no se puede escribir
//!   en su carpeta, como en el punto siguiente.
//! - Reflex en Linux, y macOS: abre la página de la versión para descargarla.
//!
//! Lo comparten Reflex, Reflex Desk y Reflex Webcam, que se publican en releases separadas: Reflex con
//! tags `v0.1.8`, Reflex Desk con `reflex-desk-v0.1.9` y Reflex Webcam con `reflex-webcam-v0.1.0` (en Windows,
//! un exe suelto como el de Desk), cada una con su versión. Cada app mira
//! la última release con su prefijo de tag y busca sus archivos según
//! `app_id::get().asset_prefix`:
//! `ReflexMirror-windows-x64-setup.exe` y `ReflexMirror-windows-x64-portable.zip` para Reflex
//! (sin la versión, para que el README enlace siempre a la última), y
//! `ReflexDesk.exe` y `ReflexDesk-linux-x64` para Reflex Desk, así que no se pisan. `app_id::set` tiene que llamarse antes de `Updater::start`.
//!
//! Cómo lo usa la interfaz de Reflex Desk (`apps/desk/app.rs`):
//!
//! - Al crear la app: `Updater::start(cc.egui_ctx.clone())`, como en `apps/mirror/app.rs`.
//! - Al pintar: `updater.stage()`. Con `Stage::Available(r)` se ofrece la versión
//!   `r.version`: «Actualizar» llama a `install` si `r.can_install()` y, si no, se abre
//!   `r.page`; «Ahora no» llama a `dismiss`. Con `Stage::Downloading` se enseña el
//!   progreso, con `Stage::Failed` el error, y con `Stage::Restarting` hay que cerrar la
//!   app (el instalador o el ejecutable nuevo ya están en marcha).
//! - Nunca se actualiza en mitad de una sesión de escritorio remoto: mientras haya una
//!   llamada en curso (pidiendo, conectando o conectados, en cualquiera de los dos
//!   lados) no se llama a `install`, y el aviso se guarda hasta que la sesión termine.
//!   Si el usuario pulsa «Actualizar» durante una sesión, se le dice que se hará al
//!   colgar. Si la sesión empieza con la descarga a medias, `set_idle(false)` hace que
//!   espere a que termine: solo entonces se cambia el ejecutable y se cierra la app.

use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use eframe::egui;
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::i18n::{t as tr, tf};
use crate::logs::log;

const RELEASES: &str = "https://api.github.com/repos/anxo0/reflex/releases?per_page=100";
const CHECK_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
/// `ReflexMirror.exe --poner <ruta>`: copiarse encima del Reflex Mirror instalado y abrirlo.
pub const PUT_IN_PLACE: &str = "--poner";
/// Final del nombre del ejecutable de Linux en la release.
const LINUX_SUFFIX: &str = "-linux-x64";

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    pub page: String,
    /// Lo que se descarga para actualizar sin salir de la app (según cómo esté
    /// instalada). `None`: solo se puede abrir la página.
    asset: Option<Asset>,
    /// Ya se intentó poner sola y se sigue en la versión anterior: esta vez se pregunta,
    /// para no reiniciar la app una y otra vez.
    tried: bool,
}

#[derive(Clone, Debug, PartialEq)]
struct Asset {
    name: String,
    url: String,
    size: u64,
    sha256: [u8; 32],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// Sin novedades (o aún mirando).
    Idle,
    Available(Release),
    Downloading { version: String, progress: f32 },
    /// El instalador o el ejecutable nuevo ya está en marcha: hay que cerrar la app.
    Restarting,
    Failed { release: Release, error: String },
}

impl Stage {
    pub fn release(&self) -> Option<&Release> {
        match self {
            Stage::Available(r) | Stage::Failed { release: r, .. } => Some(r),
            _ => None,
        }
    }
}

impl Release {
    /// Se puede actualizar desde la app (si no, solo abrir la página).
    pub fn can_install(&self) -> bool {
        self.asset.is_some()
    }

    /// Se actualiza sin pedir nada (sin instalador ni permiso de administrador).
    pub fn installs_silently(&self) -> bool {
        !self.tried && self.asset.as_ref().is_some_and(|a| !a.name.ends_with("-setup.exe"))
    }
}

#[derive(Clone)]
pub struct Updater {
    stage: Arc<Mutex<Stage>>,
    /// Se puede cerrar la app: no hay nada en marcha que se vaya a cortar.
    idle: Arc<AtomicBool>,
}

impl Updater {
    /// Empieza a mirar en segundo plano. `REFLEX_NO_UPDATE=1` lo desactiva.
    pub fn start(ctx: egui::Context) -> Self {
        cleanup_old_exe();
        let stage = Arc::new(Mutex::new(Stage::Idle));
        let idle = Arc::new(AtomicBool::new(true));
        if std::env::var_os("REFLEX_NO_UPDATE").is_some_and(|v| !v.is_empty() && v != "0") {
            return Self { stage, idle };
        }
        let st = stage.clone();
        std::thread::spawn(move || {
            loop {
                // No se pisa una descarga en curso ni un error que el usuario aún ve.
                if matches!(*st.lock().unwrap(), Stage::Idle | Stage::Available(_)) {
                    match check() {
                        Ok(Some(r)) => {
                            let mut s = st.lock().unwrap();
                            if *s != Stage::Available(r.clone()) {
                                log(format!("Actualización disponible: {} {}", crate::app_id::get().name, r.version));
                                *s = Stage::Available(r);
                                ctx.request_repaint();
                            }
                        }
                        Ok(None) => {}
                        Err(e) => log(format!("No se pudo buscar actualizaciones: {e:#}")),
                    }
                }
                std::thread::sleep(CHECK_EVERY);
            }
        });
        Self { stage, idle }
    }

    /// Lo dice la interfaz en cada pasada. Con `false`, una actualización ya descargada
    /// espera en vez de cerrar la app.
    pub fn set_idle(&self, idle: bool) {
        self.idle.store(idle, Ordering::Relaxed);
    }

    pub fn stage(&self) -> Stage {
        self.stage.lock().unwrap().clone()
    }

    /// Descarta el aviso hasta la próxima comprobación.
    pub fn dismiss(&self) {
        *self.stage.lock().unwrap() = Stage::Idle;
    }

    /// Descarga e instala la versión avisada. Al terminar la app se tiene que cerrar, así
    /// que en Reflex Desk no se llama durante una sesión (ver el principio del módulo).
    pub fn install(&self, ctx: &egui::Context) {
        let Some(release) = self.stage().release().cloned() else { return };
        let Some(asset) = release.asset.clone() else { return };
        *self.stage.lock().unwrap() = Stage::Downloading { version: release.version.clone(), progress: 0.0 };
        let (st, idle) = (self.stage.clone(), self.idle.clone());
        let ctx = ctx.clone();
        let app = crate::app_id::get().name;
        std::thread::spawn(move || {
            let progress = |p: f32| {
                if let Stage::Downloading { progress, .. } = &mut *st.lock().unwrap() {
                    *progress = p;
                }
                ctx.request_repaint();
            };
            let r = download(&asset, progress).and_then(|file| {
                if !idle.load(Ordering::Relaxed) {
                    log("Actualización descargada: se pone al terminar lo que hay en marcha");
                    while !idle.load(Ordering::Relaxed) {
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
                let _ = std::fs::write(tried_path(), &release.version);
                apply(&asset, &file)
            });
            *st.lock().unwrap() = match r {
                Ok(()) => {
                    log(format!("Actualizando a {app} {}", release.version));
                    Stage::Restarting
                }
                Err(e) => {
                    log(format!("No se pudo actualizar a {app} {}: {e:#}", release.version));
                    Stage::Failed { release, error: format!("{e:#}") }
                }
            };
            ctx.request_repaint();
        });
    }
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Clone))]
struct GhRelease {
    tag_name: String,
    html_url: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
#[cfg_attr(test, derive(Clone))]
struct GhAsset {
    name: String,
    browser_download_url: String,
    size: u64,
    /// `sha256:<hex>`, calculado por GitHub al subir el archivo.
    digest: Option<String>,
}

/// De dónde se leen las releases. Solo en depuración, `REFLEX_RELEASES=http://127.0.0.1:...`
/// las lee de este PC, para probar una actualización entera sin publicar nada.
fn releases_url() -> String {
    std::env::var("REFLEX_RELEASES").ok().filter(|u| cfg!(debug_assertions) && u.starts_with("http://127.0.0.1:")).unwrap_or_else(|| RELEASES.into())
}

/// Solo se descarga de GitHub (o, en depuración, de este PC).
fn trusted(url: &str) -> bool {
    url.starts_with("https://github.com/") || cfg!(debug_assertions) && url.starts_with("http://127.0.0.1:")
}

/// La última versión publicada, si es más nueva que esta.
fn check() -> Result<Option<Release>> {
    let body = ureq::get(releases_url())
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", concat!("Reflex/", env!("CARGO_PKG_VERSION")))
        .call()
        .context(tr("GitHub no respondió", "GitHub didn't respond"))?
        .body_mut()
        .read_to_string()?;
    let all: Vec<GhRelease> = serde_json::from_str(&body).context(tr("respuesta de GitHub no válida", "invalid response from GitHub"))?;
    let app = crate::app_id::get();
    let mut release = latest_of(all, app.tag_prefix).and_then(|gh| newer_release(gh, app.version, Install::current(), app.asset_prefix, app.tag_prefix));
    if let Some(r) = &mut release {
        r.tried = std::fs::read_to_string(tried_path()).is_ok_and(|v| v.trim() == r.version);
    }
    Ok(release)
}

/// La última versión que se intentó poner sola.
fn tried_path() -> PathBuf {
    crate::paths::data_dir().join("actualizacion-intentada.txt")
}

/// La release más nueva de esta app (las de la otra se saltan). GitHub las da de la más
/// nueva a la más antigua; aun así se elige por versión.
fn latest_of(all: Vec<GhRelease>, tag_prefix: &str) -> Option<GhRelease> {
    all.into_iter()
        .filter(|r| !r.draft && !r.prerelease)
        .filter_map(|r| Some((parse_version(r.tag_name.strip_prefix(tag_prefix)?)?, r)))
        .max_by_key(|(v, _)| *v)
        .map(|(_, r)| r)
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Install {
    WindowsSetup,
    /// Instalado, y esta persona puede cambiar el ejecutable.
    WindowsInstalled,
    WindowsPortable,
    /// El ejecutable solo, abierto desde cualquier carpeta.
    WindowsExe,
    /// El ejecutable suelto de Reflex Desk o de Reflex Webcam, en una carpeta donde se puede escribir.
    LinuxExe,
    Other,
}

impl Install {
    fn current() -> Self {
        if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            // Reflex Mirror en Linux solo abre la página.
            let alone = crate::app_id::get().asset_prefix != crate::app_id::REFLEX.asset_prefix;
            if alone && linux_program().and_then(Path::parent).is_some_and(can_write) { Install::LinuxExe } else { Install::Other }
        } else if !cfg!(windows) {
            Install::Other
        } else if crate::app_id::get().asset_prefix == crate::app_id::DESK.asset_prefix {
            Install::WindowsExe
        } else if crate::paths::is_portable() {
            Install::WindowsPortable
        } else if installed_with_setup() {
            if std::env::current_exe().is_ok_and(|e| may_write(&e)) { Install::WindowsInstalled } else { Install::WindowsSetup }
        } else {
            Install::WindowsExe
        }
    }
}

/// Inno Setup deja su desinstalador junto al ejecutable.
fn installed_with_setup() -> bool {
    std::env::current_exe().ok().and_then(|e| e.parent().map(|d| d.join("unins000.exe").is_file())).unwrap_or(false)
}

/// Si se puede escribir en un ejecutable, aunque esté abierto: entonces Windows no dice
/// «acceso denegado», sino que está en uso.
fn may_write(exe: &Path) -> bool {
    const SHARING_VIOLATION: i32 = 32;
    match std::fs::OpenOptions::new().write(true).open(exe) {
        Ok(_) => true,
        Err(e) => cfg!(windows) && e.raw_os_error() == Some(SHARING_VIOLATION),
    }
}

/// El programa que abrió la persona, en Linux. Se mira una sola vez, al arrancar: después de
/// cambiar el archivo, `current_exe` da la ruta del antiguo acabada en ` (deleted)`.
pub fn linux_program() -> Option<&'static Path> {
    static PROGRAM: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
    PROGRAM
        .get_or_init(|| {
            let var = |k: &str| std::env::var_os(k).map(PathBuf::from);
            Some(program_from(std::env::current_exe().ok()?, var("APPIMAGE"), var("APPDIR")))
        })
        .as_deref()
}

/// Desde un AppImage, el archivo de verdad lo dice `APPIMAGE`. Solo cuenta si este programa
/// está dentro (`APPDIR`): la variable se hereda, y abierto desde la terminal de otro
/// AppImage se cambiaría el archivo de ese otro programa.
fn program_from(exe: PathBuf, appimage: Option<PathBuf>, appdir: Option<PathBuf>) -> PathBuf {
    match (appimage, appdir) {
        (Some(image), Some(dir)) if !dir.as_os_str().is_empty() && exe.starts_with(&dir) => image,
        _ => exe,
    }
}

#[cfg(target_os = "linux")]
fn can_write(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt as _;
    std::ffi::CString::new(dir.as_os_str().as_bytes()).is_ok_and(|d| unsafe { libc::access(d.as_ptr(), libc::W_OK | libc::X_OK) } == 0)
}

#[cfg(not(target_os = "linux"))]
fn can_write(_dir: &Path) -> bool {
    false
}

/// `prefix` es el de los archivos de la app en la release (`ReflexMirror`, `ReflexDesk`).
fn newer_release(gh: GhRelease, current: &str, install: Install, prefix: &str, tag_prefix: &str) -> Option<Release> {
    if gh.draft || gh.prerelease {
        return None;
    }
    let version = gh.tag_name.strip_prefix(tag_prefix)?.to_string();
    if parse_version(&version)? <= parse_version(current)? {
        return None;
    }
    let wanted = match install {
        Install::WindowsSetup => Some(format!("{prefix}-windows-x64-setup.exe")),
        Install::WindowsPortable | Install::WindowsInstalled => Some(format!("{prefix}-windows-x64-portable.zip")),
        Install::WindowsExe => Some(format!("{prefix}.exe")),
        Install::LinuxExe => Some(format!("{prefix}{LINUX_SUFFIX}")),
        Install::Other => None,
    };
    let asset = wanted.and_then(|name| {
        let a = gh.assets.into_iter().find(|a| a.name == name)?;
        // Solo de GitHub y con su SHA-256: sin él no hay cómo comprobar la descarga.
        if !trusted(&a.browser_download_url) {
            return None;
        }
        let sha256 = parse_digest(a.digest.as_deref()?)?;
        Some(Asset { name: a.name, url: a.browser_download_url, size: a.size, sha256 })
    });
    Some(Release { version, page: gh.html_url, asset, tried: false })
}

fn parse_version(v: &str) -> Option<(u32, u32, u32)> {
    let mut it = v.split('.').map(|p| p.parse::<u32>().ok());
    let r = (it.next()??, it.next()??, it.next()??);
    it.next().is_none().then_some(r)
}

fn parse_digest(d: &str) -> Option<[u8; 32]> {
    let hex = d.strip_prefix("sha256:")?;
    if hex.len() != 64 {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, b) in out.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

fn updates_dir() -> PathBuf {
    crate::paths::data_dir().join("updates")
}

/// Descarga el archivo, comprueba tamaño y SHA-256 y lo deja en `updates\`.
fn download(asset: &Asset, mut progress: impl FnMut(f32)) -> Result<PathBuf> {
    log(format!("Descargando {}", asset.url));
    let mut resp = ureq::get(&asset.url)
        .header("User-Agent", concat!("Reflex/", env!("CARGO_PKG_VERSION")))
        .call()
        .context(tr("no se pudo descargar la actualización", "couldn't download the update"))?;
    let mut reader = resp.body_mut().with_config().limit(asset.size + 1).reader();
    let mut data = Vec::with_capacity(asset.size as usize);
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        let n = reader.read(&mut buf)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        progress(data.len() as f32 / asset.size.max(1) as f32);
    }
    verify(&data, asset)?;
    let dir = updates_dir();
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir)?;
    let path = dir.join(&asset.name);
    std::fs::write(&path, &data)?;
    Ok(path)
}

fn verify(data: &[u8], asset: &Asset) -> Result<()> {
    if data.len() as u64 != asset.size {
        bail!("{}", tf!("descarga incompleta ({} de {} bytes)", "incomplete download ({} of {} bytes)", data.len(), asset.size));
    }
    if Sha256::digest(data).as_slice() != asset.sha256 {
        bail!("{}", tr("la descarga no coincide con la publicada (SHA-256 distinto)", "the download doesn't match the published file (SHA-256 mismatch)"));
    }
    Ok(())
}

/// Pone en marcha la versión nueva. Después hay que cerrar la app.
fn apply(asset: &Asset, file: &Path) -> Result<()> {
    if asset.name.ends_with("-setup.exe") {
        run_installer(file)
    } else if asset.name.ends_with(".exe") {
        // El exe suelto: el mismo nombre en cada release, la versión la da el tag.
        let exe = std::env::current_exe()?;
        let new = exe.with_file_name(format!("{}.nuevo", exe.file_name().context(tr("nombre del ejecutable", "couldn't read the app's file name"))?.to_string_lossy()));
        std::fs::copy(file, &new).context(tr("no se pudo copiar el ejecutable nuevo junto al actual", "couldn't copy the new version next to the current one"))?;
        swap_and_restart(&exe, &new)
    } else if asset.name.ends_with(LINUX_SUFFIX) {
        let exe = linux_program().context(tr("no se sabe dónde está el programa", "couldn't find where the app is"))?;
        replace_linux(exe, file)?;
        restart(exe)
    } else if Install::current() == Install::WindowsInstalled {
        replace_installed(file)
    } else {
        replace_portable(file)
    }
}

/// En la carpeta de programas solo se puede escribir en el ejecutable, y no mientras está
/// abierto: lo hace el nuevo, desde `updates\`, en cuanto este se cierre.
fn replace_installed(zip_path: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(zip_path)?)?;
    let name = "ReflexMirror.exe";
    let mut entry = zip.by_name(name).with_context(|| tf!("el zip no trae {}", "{} is missing from the downloaded zip", name))?;
    let new = updates_dir().join(name);
    std::io::copy(&mut entry, &mut std::fs::File::create(&new)?)?;
    std::process::Command::new(&new).arg(PUT_IN_PLACE).arg(&exe).spawn().context(tr("no se pudo abrir la versión nueva", "couldn't open the new version"))?;
    Ok(())
}

/// Lo que hace el ejecutable nuevo abierto con `PUT_IN_PLACE`: ponerse en `target` y abrirlo.
/// Si no puede, deja el que había, que al abrirse avisará de la versión en vez de repetirlo.
#[allow(dead_code)] // solo lo usa Reflex Mirror
pub fn put_in_place(target: &Path) -> Result<()> {
    let new = std::fs::read(std::env::current_exe()?)?;
    let done = overwrite(target, &new, Duration::from_secs(60));
    restart(target)?;
    done
}

/// Cambia el contenido de un ejecutable cuando se cierre. Si falla a medias, vuelve al de antes.
fn overwrite(target: &Path, new: &[u8], wait: Duration) -> Result<()> {
    use std::io::{Seek as _, Write as _};
    let since = std::time::Instant::now();
    let mut file = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(target) {
            Ok(f) => break f,
            Err(e) if since.elapsed() > wait => return Err(e).context("el ejecutable sigue en uso"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    let mut old = Vec::new();
    file.read_to_end(&mut old)?;
    let mut put = |data: &[u8]| -> std::io::Result<()> {
        file.rewind()?;
        file.write_all(data)?;
        file.set_len(data.len() as u64)?;
        file.sync_all()
    };
    if let Err(e) = put(new) {
        put(&old).context("no se pudo volver al ejecutable anterior")?;
        return Err(e).context("no se pudo escribir el ejecutable nuevo");
    }
    Ok(())
}

/// Instalador de Inno Setup en silencio. `/actualizar=1` hace que vuelva a abrir
/// la app al terminar y que no cree el acceso directo del escritorio si se quitó.
#[cfg(windows)]
fn run_installer(file: &Path) -> Result<()> {
    use std::os::windows::ffi::OsStrExt as _;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain([0]).collect::<Vec<u16>>();
    let verb = wide("open".as_ref());
    let path = wide(file.as_os_str());
    let args = wide("/VERYSILENT /SUPPRESSMSGBOXES /NORESTART /actualizar=1".as_ref());
    // ShellExecute (no CreateProcess) para que Windows pida permiso de administrador.
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), path.as_ptr(), args.as_ptr(), std::ptr::null(), SW_SHOWNORMAL) };
    if r as usize <= 32 {
        bail!("{}", tf!("no se pudo abrir el instalador (código {})", "couldn't open the installer (code {})", r as usize));
    }
    Ok(())
}

#[cfg(not(windows))]
fn run_installer(_file: &Path) -> Result<()> {
    bail!("{}", tr("solo en Windows", "Windows only"))
}

/// Cambia el ejecutable portable por el del zip y abre el nuevo.
fn replace_portable(zip_path: &Path) -> Result<()> {
    let exe = std::env::current_exe()?;
    let dir = exe.parent().context(tr("carpeta del ejecutable", "couldn't find the app's folder"))?;
    let mut zip = zip::ZipArchive::new(std::fs::File::open(zip_path)?)?;
    let name = exe.file_name().context(tr("nombre del ejecutable", "couldn't read the app's file name"))?.to_string_lossy().to_string();
    let mut entry = zip.by_name(&name).with_context(|| tf!("el zip no trae {}", "{} is missing from the downloaded zip", name))?;
    let new = dir.join(format!("{name}.nuevo"));
    std::io::copy(&mut entry, &mut std::fs::File::create(&new)?)?;
    drop(entry);
    // Los demás archivos (licencia, README...) se actualizan si se puede.
    for i in 0..zip.len() {
        let mut f = zip.by_index(i)?;
        let Some(rel) = f.enclosed_name() else { continue };
        if f.is_dir() || rel.as_os_str() == name.as_str() || rel.as_os_str() == "portable.txt" {
            continue;
        }
        if let Ok(mut out) = std::fs::File::create(dir.join(&rel)) {
            let _ = std::io::copy(&mut f, &mut out);
        }
    }
    swap_and_restart(&exe, &new)
}

/// Pone el ejecutable nuevo encima del actual de una vez: Linux deja hacerlo aunque esté en
/// uso, y en ningún momento falta el archivo. La copia va al lado porque `rename` no cruza discos.
fn replace_linux(exe: &Path, file: &Path) -> Result<()> {
    let name = exe.file_name().context(tr("nombre del ejecutable", "couldn't read the app's file name"))?.to_string_lossy();
    let new = exe.with_file_name(format!("{name}.nuevo"));
    let put = || -> std::io::Result<()> {
        std::fs::copy(file, &new)?;
        #[cfg(unix)]
        std::fs::set_permissions(&new, std::os::unix::fs::PermissionsExt::from_mode(0o755))?;
        std::fs::rename(&new, exe)
    };
    put().inspect_err(|_| _ = std::fs::remove_file(&new)).context(tr("no se pudo poner el ejecutable nuevo", "couldn't replace the app with the new version"))
}

/// Aparta el ejecutable en uso (Windows deja renombrarlo), pone el nuevo en su sitio y lo abre.
fn swap_and_restart(exe: &Path, new: &Path) -> Result<()> {
    let dir = exe.parent().context(tr("carpeta del ejecutable", "couldn't find the app's folder"))?;
    let name = exe.file_name().context(tr("nombre del ejecutable", "couldn't read the app's file name"))?.to_string_lossy().to_string();
    let old = dir.join(format!("{name}.anterior"));
    let _ = std::fs::remove_file(&old);
    std::fs::rename(exe, &old).context(tr("no se pudo apartar el ejecutable actual", "couldn't move the current version out of the way"))?;
    if let Err(e) = std::fs::rename(new, exe) {
        let _ = std::fs::rename(&old, exe);
        return Err(e).context(tr("no se pudo poner el ejecutable nuevo", "couldn't replace the app with the new version"));
    }
    restart(exe)
}

/// Abre la versión nueva, que espera a que esta se cierre (ver `instance::acquire`).
fn restart(exe: &Path) -> Result<()> {
    let dir = exe.parent().context(tr("carpeta del ejecutable", "couldn't find the app's folder"))?;
    std::process::Command::new(exe).arg(crate::instance::AFTER_UPDATE).current_dir(dir).spawn().context(tr("no se pudo abrir la versión nueva", "couldn't open the new version"))?;
    Ok(())
}

/// Borra lo que dejó la actualización anterior (el ejecutable apartado y el instalador).
fn cleanup_old_exe() {
    if cfg!(target_os = "linux") {
        linux_program(); // se apunta ya, antes de que se pueda cambiar el archivo
    }
    if let Ok(exe) = std::env::current_exe()
        && let (Some(dir), Some(name)) = (exe.parent(), exe.file_name())
    {
        let _ = std::fs::remove_file(dir.join(format!("{}.anterior", name.to_string_lossy())));
    }
    let _ = std::fs::remove_dir_all(updates_dir());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gh(tag: &str, digest: Option<&str>) -> GhRelease {
        let asset = |name: &str| GhAsset {
            name: name.into(),
            browser_download_url: format!("https://github.com/anxo0/reflex/releases/download/{tag}/{name}"),
            size: 10,
            digest: digest.map(Into::into),
        };
        GhRelease {
            tag_name: tag.into(),
            html_url: format!("https://github.com/anxo0/reflex/releases/tag/{tag}"),
            draft: false,
            prerelease: false,
            // Como en la release de verdad: los de Reflex y los de Reflex Desk juntos.
            assets: vec![
                asset("ReflexMirror-windows-x64-setup.exe"),
                asset("ReflexMirror-windows-x64-portable.zip"),
                asset("ReflexDesk.exe"),
                asset("ReflexMirror-linux-x64"),
                asset("ReflexDesk-linux-x64"),
            ],
        }
    }

    const D: &str = "sha256:00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

    #[test]
    fn versions() {
        assert_eq!(parse_version("0.1.10"), Some((0, 1, 10)));
        assert_eq!(parse_version("1.2"), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("1.2.x"), None);
        assert!(parse_version("0.1.10") > parse_version("0.1.9"));
    }

    #[test]
    fn picks_the_right_file() {
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsSetup, "ReflexMirror", "v").unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.asset.as_ref().unwrap().name, "ReflexMirror-windows-x64-setup.exe");
        assert_eq!(r.asset.unwrap().sha256[1], 0x11);
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsPortable, "ReflexMirror", "v").unwrap();
        assert_eq!(r.asset.unwrap().name, "ReflexMirror-windows-x64-portable.zip");
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::Other, "ReflexMirror", "v").unwrap();
        assert!(!r.can_install());
    }

    #[test]
    fn installed_and_writable_updates_silently() {
        let mut r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsInstalled, "ReflexMirror", "v").unwrap();
        assert!(r.installs_silently());
        // Si ya se intentó y no salió, se pregunta.
        r.tried = true;
        assert!(!r.installs_silently() && r.can_install());
        assert_eq!(r.asset.unwrap().name, "ReflexMirror-windows-x64-portable.zip");
    }

    #[test]
    fn overwrites_when_it_is_closed() {
        let dir = std::env::temp_dir().join(format!("reflex-poner-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("ReflexMirror.exe");
        std::fs::write(&exe, "version vieja, mas larga").unwrap();
        overwrite(&exe, b"nueva", Duration::ZERO).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"nueva");
        assert!(may_write(&exe));
        assert!(overwrite(&dir.join("no-existe"), b"x", Duration::ZERO).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
        // El de esta prueba está abierto: se puede cambiar, pero no ahora.
        let me = std::env::current_exe().unwrap();
        #[cfg(windows)]
        assert!(may_write(&me) && overwrite(&me, b"x", Duration::ZERO).is_err());
        let _ = me;
    }

    #[test]
    fn desk_picks_its_own_files() {
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsExe, crate::app_id::DESK.asset_prefix, "v").unwrap();
        assert!(r.installs_silently());
        assert_eq!(r.asset.unwrap().name, "ReflexDesk.exe");
        // El instalador de Reflex sí pide permiso.
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsSetup, "ReflexMirror", "v").unwrap();
        assert!(!r.installs_silently());
        // Reflex no publica exe suelto: solo la página.
        assert!(!newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsExe, "ReflexMirror", "v").unwrap().can_install());
        // Y Reflex sigue con los suyos aunque la release traiga los de Desk.
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsSetup, crate::app_id::REFLEX.asset_prefix, "v").unwrap();
        assert_eq!(r.asset.unwrap().name, "ReflexMirror-windows-x64-setup.exe");
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::WindowsPortable, crate::app_id::REFLEX.asset_prefix, "v").unwrap();
        assert_eq!(r.asset.unwrap().name, "ReflexMirror-windows-x64-portable.zip");
    }

    #[test]
    fn desk_on_linux_picks_its_own_file() {
        let desk = crate::app_id::DESK.asset_prefix;
        let r = newer_release(gh("v0.2.0", Some(D)), "0.1.1", Install::LinuxExe, desk, "v").unwrap();
        assert!(r.installs_silently());
        assert_eq!(r.asset.unwrap().name, "ReflexDesk-linux-x64");
        // Una release solo con el exe de Windows, o sin SHA-256: solo la página.
        let mut windows = gh("v0.2.0", Some(D));
        windows.assets.retain(|a| a.name == "ReflexDesk.exe");
        assert!(!newer_release(windows, "0.1.1", Install::LinuxExe, desk, "v").unwrap().can_install());
        assert!(!newer_release(gh("v0.2.0", None), "0.1.1", Install::LinuxExe, desk, "v").unwrap().can_install());
    }

    #[test]
    fn appimage_only_counts_from_inside() {
        let from = |exe: &str, dir: Option<&str>| program_from(exe.into(), Some("/apps/Otro.AppImage".into()), dir.map(Into::into));
        assert_eq!(from("/tmp/.mount_x/usr/bin/ReflexDesk", Some("/tmp/.mount_x")), Path::new("/apps/Otro.AppImage"));
        // Abierto desde la terminal de otro AppImage, que deja sus variables.
        assert_eq!(from("/home/ana/ReflexDesk", Some("/tmp/.mount_x")), Path::new("/home/ana/ReflexDesk"));
        assert_eq!(from("/home/ana/ReflexDesk", None), Path::new("/home/ana/ReflexDesk"));
    }

    #[test]
    fn replaces_the_linux_program() {
        let dir = std::env::temp_dir().join(format!("reflex-update-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (exe, file) = (dir.join("ReflexDesk"), dir.join("descarga"));
        std::fs::write(&exe, "vieja").unwrap();
        std::fs::write(&file, "nueva").unwrap();
        replace_linux(&exe, &file).unwrap();
        assert_eq!(std::fs::read(&exe).unwrap(), b"nueva");
        assert!(!dir.join("ReflexDesk.nuevo").exists());
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&exe).unwrap().permissions()) & 0o777, 0o755);
        // Si falla, el programa sigue como estaba.
        assert!(replace_linux(&exe, &dir.join("no-existe")).is_err());
        assert_eq!(std::fs::read(&exe).unwrap(), b"nueva");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn desk_without_its_files_only_opens_the_page() {
        // Una release sin los archivos de Desk (por ejemplo, una antigua): se avisa, pero
        // no se descarga el de Reflex por error.
        let mut only_reflex = gh("v0.2.0", Some(D));
        only_reflex.assets.retain(|a| a.name != "ReflexDesk.exe");
        let r = newer_release(only_reflex, "0.1.1", Install::WindowsExe, crate::app_id::DESK.asset_prefix, "v").unwrap();
        assert!(!r.can_install());
        // Y al revés: el prefijo de Reflex no encuentra los de Desk.
        let mut only_desk = gh("v0.2.0", Some(D));
        only_desk.assets.retain(|a| a.name == "ReflexDesk.exe");
        let r = newer_release(only_desk, "0.1.1", Install::WindowsPortable, crate::app_id::REFLEX.asset_prefix, "v").unwrap();
        assert!(!r.can_install());
    }

    #[test]
    fn ignores_same_older_and_unverifiable() {
        assert!(newer_release(gh("v0.1.1", Some(D)), "0.1.1", Install::WindowsSetup, "ReflexMirror", "v").is_none());
        assert!(newer_release(gh("v0.1.0", Some(D)), "0.1.1", Install::WindowsSetup, "ReflexMirror", "v").is_none());
        let mut pre = gh("v0.3.0", Some(D));
        pre.prerelease = true;
        assert!(newer_release(pre, "0.1.1", Install::WindowsSetup, "ReflexMirror", "v").is_none());
        // Sin SHA-256 publicado se avisa, pero solo para abrir la página.
        let r = newer_release(gh("v0.2.0", None), "0.1.1", Install::WindowsSetup, "ReflexMirror", "v").unwrap();
        assert!(!r.can_install());
        let mut other_host = gh("v0.2.0", Some(D));
        other_host.assets[0].browser_download_url = "https://example.com/ReflexMirror-windows-x64-setup.exe".into();
        assert!(!newer_release(other_host, "0.1.1", Install::WindowsSetup, "ReflexMirror", "v").unwrap().can_install());
    }

    #[test]
    fn each_app_finds_its_own_releases() {
        let desk = |tag: &str| GhRelease { tag_name: tag.into(), html_url: String::new(), draft: false, prerelease: false, assets: vec![] };
        let all = vec![desk("reflex-desk-v0.1.9"), gh("v0.2.0", Some(D)), desk("reflex-desk-v0.1.10"), gh("v0.1.7", Some(D))];
        assert_eq!(latest_of(all, "reflex-desk-v").unwrap().tag_name, "reflex-desk-v0.1.10");
        let all = vec![desk("reflex-desk-v0.3.0"), gh("v0.2.0", Some(D)), gh("v0.1.7", Some(D))];
        assert_eq!(latest_of(all, "v").unwrap().tag_name, "v0.2.0");
        // Un tag de Desk nunca cuenta como versión de Reflex, ni al revés.
        assert!(newer_release(desk("reflex-desk-v9.0.0"), "0.1.0", Install::WindowsExe, "ReflexMirror", "v").is_none());
        assert!(newer_release(gh("v9.0.0", Some(D)), "0.1.0", Install::WindowsExe, "ReflexDesk", "reflex-desk-v").is_none());
        // Las de Webcam no las ve nadie más, y Webcam no ve las de las otras ni las fijas «-latest».
        let webcam = crate::app_id::WEBCAM;
        let all = || vec![desk("reflex-webcam-latest"), desk("reflex-webcam-v9.0.0"), desk("reflex-desk-latest"), desk("reflex-desk-v0.3.0"), gh("v0.2.0", Some(D))];
        assert_eq!(latest_of(all(), "v").unwrap().tag_name, "v0.2.0");
        assert_eq!(latest_of(all(), "reflex-desk-v").unwrap().tag_name, "reflex-desk-v0.3.0");
        assert_eq!(latest_of(all(), webcam.tag_prefix).unwrap().tag_name, "reflex-webcam-v9.0.0");
        let mut new = gh("reflex-webcam-v0.2.0", Some(D));
        new.assets.truncate(2);
        (new.assets[0].name, new.assets[1].name) = ("ReflexWebcam-linux-x64".into(), "ReflexWebcam.exe".into());
        for (install, name) in [(Install::WindowsExe, "ReflexWebcam.exe"), (Install::LinuxExe, "ReflexWebcam-linux-x64")] {
            let r = newer_release(new.clone(), "0.1.0", install, webcam.asset_prefix, webcam.tag_prefix).unwrap();
            assert!(r.installs_silently() && r.asset.unwrap().name == name);
        }
        // Mientras no está el de Ubuntu, que se sube después, no se pone el de Windows.
        new.assets.remove(0);
        assert!(!newer_release(new, "0.1.0", Install::LinuxExe, webcam.asset_prefix, webcam.tag_prefix).unwrap().can_install());
    }

    #[test]
    fn checks_size_and_hash() {
        let data = b"reflex!!!!";
        let asset = Asset { name: "x.exe".into(), url: String::new(), size: 10, sha256: Sha256::digest(data).into() };
        assert!(verify(data, &asset).is_ok());
        assert!(verify(b"reflex!!!?", &asset).is_err());
        assert!(verify(b"reflex", &asset).is_err());
    }

    /// La respuesta real de GitHub para la versión publicada trae lo que hace falta.
    /// `cargo test real_release -- --ignored` (necesita internet).
    #[test]
    #[ignore]
    fn real_release() {
        let body = ureq::get(RELEASES).header("User-Agent", "Reflex-test").call().unwrap().body_mut().read_to_string().unwrap();
        let gh: Vec<GhRelease> = serde_json::from_str(&body).unwrap();
        let gh = latest_of(gh, "v").unwrap();
        let r = newer_release(gh, "0.0.1", Install::WindowsSetup, "ReflexMirror", "v").unwrap();
        assert!(r.can_install(), "{r:?}");
        // Descarga de verdad el instalador y comprueba tamaño y SHA-256.
        let asset = r.asset.unwrap();
        let mut last = 0.0;
        let path = download(&asset, |p| last = p).unwrap();
        assert!((last - 1.0).abs() < 1e-3);
        assert_eq!(std::fs::metadata(&path).unwrap().len(), asset.size);
        // Con un SHA-256 distinto se rechaza.
        let mut bad = asset.clone();
        bad.sha256[0] ^= 1;
        assert!(verify(&std::fs::read(&path).unwrap(), &bad).is_err());
        let _ = std::fs::remove_dir_all(updates_dir());
    }
}
