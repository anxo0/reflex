//! Poner y quitar la cámara en Windows. La DLL va dentro del `.exe`: para activarla, la app abre otra copia de sí misma
//! con permiso de administrador, que solo deja la DLL en Archivos de programa, la apunta en el registro y se cierra.
//! La ventana nunca corre como administrador.

use std::io::{Error, Result};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows_sys::Win32::Foundation::{CloseHandle, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_GEN_FAILURE, ERROR_MORE_DATA};
use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_DELAY_UNTIL_REBOOT, MoveFileExW};
use windows_sys::Win32::System::Registry::*;

use crate::shared::CLSID;

/// La mete `build.rs`. Vacía si la DLL no se había compilado antes que la app.
static DLL: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/camara.dll"));

pub const REGISTER: &str = "--registrar-camara";
pub const REMOVE: &str = "--quitar-camara";
/// Lo que abre «Desinstalar» en Aplicaciones instaladas de Windows.
pub const UNINSTALL: &str = "--desinstalar";
/// La copia de la app que se queda junto a la DLL para poder quitarla aunque se haya borrado el `.exe`.
const COPY: &str = "ReflexWebcam.exe";
/// La entrada de «Aplicaciones instaladas».
const ENTRY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\Reflex Webcam";

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Installed {
    No,
    /// La de otra versión de la app: sirve, pero hay una nueva.
    Old,
    Yes,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fail {
    /// Se ha dicho que no en el aviso de Windows, o se ha cerrado.
    Cancelled,
    /// El error de Windows, como lo enseña él.
    Code(u32),
}

impl From<Error> for Fail {
    fn from(e: Error) -> Self {
        Self::Code(code(&e))
    }
}

/// El número con el que Windows enseña un error: 0x80070005 en vez de 5.
fn code(e: &Error) -> u32 {
    match e.raw_os_error() {
        Some(n @ 1..=0xFFFF) => 0x8007_0000 | n as u32,
        Some(n) if n != 0 => n as u32,
        _ => 0x8007_0000 | ERROR_GEN_FAILURE,
    }
}

/// El nombre cambia con el código de la DLL (ver `build.rs`): una nueva se pone al lado de la que Windows tenga cargada.
pub fn dll_name() -> &'static str {
    concat!("camara-", env!("REFLEX_WEBCAM_CAMERA"), ".dll")
}

fn key() -> String {
    format!(r"SOFTWARE\Classes\CLSID\{{{:?}}}", windows::core::GUID::from_u128(CLSID))
}

/// Archivos de programa: el servicio de cámaras puede leerla y nadie sin permiso puede cambiarla. Se le pregunta a
/// Windows, porque una variable de entorno la puede cambiar cualquier programa del usuario.
fn folder() -> Result<PathBuf> {
    use windows::Win32::UI::Shell::{FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: el texto lo reserva Windows y se suelta aquí.
    unsafe {
        let text = SHGetKnownFolderPath(&FOLDERID_ProgramFiles, KF_FLAG_DEFAULT, None).map_err(|e| Error::from_raw_os_error(e.code().0))?;
        let path = text.to_string();
        windows::Win32::System::Com::CoTaskMemFree(Some(text.0.cast()));
        Ok(PathBuf::from(path.map_err(Error::other)?).join("Reflex Webcam"))
    }
}

fn wide(s: impl AsRef<std::ffi::OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn read(key: &str, name: &str) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut n = size_of_val(&text) as u32;
    // SAFETY: Windows no escribe más de `n` bytes.
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(key).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut n) };
    let len = text.iter().position(|&c| c == 0).unwrap_or(0);
    (r == 0 && len > 0).then(|| String::from_utf16_lossy(&text[..len]))
}

/// Todos los textos de una clave.
pub fn values(key: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut h: HKEY = std::ptr::null_mut();
    // SAFETY: la clave se cierra al acabar y Windows no escribe más de lo que miden los dos huecos.
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide(key).as_ptr(), 0, KEY_READ, &mut h) != 0 {
            return all;
        }
        let (mut name, mut text) = ([0u16; 1024], [0u16; 4096]);
        for i in 0.. {
            let (mut n, mut bytes, mut kind) = (name.len() as u32, size_of_val(&text) as u32, 0);
            match RegEnumValueW(h, i, name.as_mut_ptr(), &mut n, std::ptr::null(), &mut kind, text.as_mut_ptr().cast(), &mut bytes) {
                0 if kind == REG_SZ => all.push(String::from_utf16_lossy(&text[..bytes as usize / 2]).trim_end_matches('\0').to_string()),
                0 | ERROR_MORE_DATA => {}
                _ => break,
            }
        }
        RegCloseKey(h);
    }
    all
}

/// La que está apuntada, si el archivo sigue en su sitio.
pub fn installed() -> Installed {
    match read(&(key() + r"\InprocServer32"), "").map(PathBuf::from).filter(|p| p.is_file()) {
        None => Installed::No,
        Some(p) if DLL.is_empty() || p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(dll_name())) => Installed::Yes,
        Some(_) => Installed::Old,
    }
}

/// El número de compilación de Windows. Las cámaras virtuales son de Windows 11: desde la 22000.
pub fn windows_build() -> u32 {
    read(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion", "CurrentBuildNumber").and_then(|v| v.parse().ok()).unwrap_or(0)
}

/// Abre otra copia con permiso de administrador y espera a que acabe. `accepted` se llama en cuanto se da el permiso.
/// `window` es la ventana de la app: sin ella, el aviso puede salir escondido en la barra de tareas.
pub fn elevated(order: &str, window: isize, accepted: impl FnOnce()) -> std::result::Result<(), Fail> {
    use windows_sys::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
    use windows_sys::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
    let (verb, exe, args) = (wide("runas"), wide(std::env::current_exe()?), wide(order));
    // SAFETY: los textos viven hasta el final de la función y el identificador se cierra aquí.
    unsafe {
        let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
        info.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        // Sin NOASYNC, Windows puede seguir trabajando en este hilo cuando ya se ha acabado.
        info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
        info.hwnd = window as _;
        info.lpVerb = verb.as_ptr();
        info.lpFile = exe.as_ptr();
        info.lpParameters = args.as_ptr();
        // Lo piden las extensiones del Explorador que se cargan al abrir un programa.
        let com = CoInitializeEx(std::ptr::null(), (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32) >= 0;
        let opened = ShellExecuteExW(&mut info) != 0;
        let e = Error::last_os_error();
        if com {
            CoUninitialize();
        }
        if !opened {
            return Err(if e.raw_os_error() == Some(ERROR_CANCELLED as i32) { Fail::Cancelled } else { e.into() });
        }
        accepted();
        if info.hProcess.is_null() {
            return Err(Fail::Code(0x8007_0000 | ERROR_GEN_FAILURE));
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut exit = 1;
        GetExitCodeProcess(info.hProcess, &mut exit);
        CloseHandle(info.hProcess);
        if exit == 0 { Ok(()) } else { Err(Fail::Code(exit)) }
    }
}

/// Lo que hace la copia con permiso. Devuelve con qué código se cierra: 0 si ha ido bien.
pub fn run(order: &str) -> Option<u32> {
    let done = match order {
        REGISTER => register(),
        REMOVE => remove(),
        _ => return None,
    };
    Some(done.map_or_else(|e| code(&e), |()| 0))
}

fn register() -> Result<()> {
    let dir = folder()?;
    let before = installed();
    let path = put(&dir, DLL)?;
    let copy = dir.join(COPY);
    let server = key() + r"\InprocServer32";
    let written = set(&key(), "", crate::shared::CAMERA_NAME).and_then(|()| set(&server, "ThreadingModel", "Both")).and_then(|()| set(&server, "", &path.display().to_string())).and_then(|()| entry(&copy));
    if let Err(e) = written {
        // Nada a medias: si no había ninguna, se queda como estaba.
        if before == Installed::No {
            let _ = remove();
        }
        return Err(e);
    }
    clear(&dir, &[dll_name(), COPY]);
    Ok(())
}

/// Deja la copia de la app y la apunta en «Aplicaciones instaladas».
fn entry(copy: &Path) -> Result<()> {
    let me = std::env::current_exe()?;
    if !std::fs::canonicalize(&me).is_ok_and(|me| std::fs::canonicalize(copy).is_ok_and(|c| c == me)) {
        if copy.exists() && std::fs::remove_file(copy).is_err() {
            aside(copy, 0);
        }
        std::fs::copy(&me, copy)?;
    }
    let path = copy.display().to_string();
    set(ENTRY, "DisplayName", crate::app_id::WEBCAM.name)?;
    set(ENTRY, "Publisher", "Reflex Project")?;
    set(ENTRY, "DisplayIcon", &path)?;
    set(ENTRY, "UninstallString", &format!("\"{path}\" {UNINSTALL}"))?;
    let one = 1u32;
    for name in ["NoModify", "NoRepair"] {
        // SAFETY: el valor mide 4 bytes.
        unsafe { RegSetKeyValueW(HKEY_LOCAL_MACHINE, wide(ENTRY).as_ptr(), wide(name).as_ptr(), REG_DWORD, (&raw const one).cast(), 4) };
    }
    Ok(())
}

fn remove() -> Result<()> {
    for key in [key().as_str(), ENTRY] {
        // SAFETY: texto terminado en cero.
        let r = unsafe { RegDeleteTreeW(HKEY_LOCAL_MACHINE, wide(key).as_ptr()) };
        if r != 0 && r != ERROR_FILE_NOT_FOUND {
            return Err(Error::from_raw_os_error(r as i32));
        }
    }
    let dir = folder()?;
    clear(&dir, &[]);
    if dir.exists() && std::fs::remove_dir(&dir).is_err() {
        at_restart(&dir); // Windows solo la borra si para entonces está vacía
    }
    Ok(())
}

/// Deja la DLL en la carpeta. Si ya está la misma, no la toca: Windows puede tenerla cargada.
fn put(dir: &Path, dll: &[u8]) -> Result<PathBuf> {
    if dll.is_empty() {
        return Err(Error::from_raw_os_error(ERROR_FILE_NOT_FOUND as i32));
    }
    std::fs::create_dir_all(dir)?;
    let path = dir.join(dll_name());
    if std::fs::read(&path).is_ok_and(|old| old == dll) {
        return Ok(path);
    }
    // La misma cámara compilada otra vez, o una a medias.
    if path.exists() && std::fs::remove_file(&path).is_err() {
        aside(&path, 0);
    }
    if let Err(e) = std::fs::write(&path, dll) {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok(path)
}

/// Borra las DLL y la copia de la app de la carpeta, menos `keep`.
fn clear(dir: &Path, keep: &[&str]) {
    let Ok(files) = std::fs::read_dir(dir) else { return };
    for (i, path) in files.flatten().map(|f| f.path()).enumerate() {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        if keep.iter().any(|k| name.eq_ignore_ascii_case(k)) || !(name.ends_with(".dll") || name == COPY) || std::fs::remove_file(&path).is_ok() {
            continue;
        }
        aside(&path, i);
    }
}

/// Lo que está en uso se aparta con otro nombre y se borra al reiniciar: con el suyo, Windows borraría también lo que se
/// pusiera después.
fn aside(path: &Path, i: usize) {
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    let aside = path.with_file_name(format!("quitada-{stamp}-{i}.dll"));
    at_restart(if std::fs::rename(path, &aside).is_ok() { &aside } else { path });
}

fn at_restart(path: &Path) {
    // SAFETY: texto terminado en cero, y sin destino significa «borrar».
    unsafe { MoveFileExW(wide(path).as_ptr(), std::ptr::null(), MOVEFILE_DELAY_UNTIL_REBOOT) };
}

fn set(key: &str, name: &str, value: &str) -> Result<()> {
    let value = wide(value);
    // SAFETY: el tamaño es el del valor, con su cero final.
    let r = unsafe { RegSetKeyValueW(HKEY_LOCAL_MACHINE, wide(key).as_ptr(), wide(name).as_ptr(), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32) };
    if r == 0 { Ok(()) } else { Err(Error::from_raw_os_error(r as i32)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_look_like_windows_ones() {
        assert_eq!(code(&Error::from_raw_os_error(5)), 0x8007_0005);
        assert_eq!(code(&Error::from_raw_os_error(0x8007_0005_u32 as i32)), 0x8007_0005);
        assert_eq!(code(&Error::other("otra cosa")), 0x8007_001F);
        assert_eq!(run("--otra-cosa"), None);
        assert!(windows_build() > 10_000);
        assert!(folder().unwrap().ends_with("Reflex Webcam"));
    }

    #[test]
    fn puts_the_dll_and_clears_the_old_ones() {
        let dir = std::env::temp_dir().join(format!("reflex-webcam-prueba-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("camara-vieja.dll"), b"vieja").unwrap();
        std::fs::write(dir.join("notas.txt"), b"de otro").unwrap();
        assert!(put(&dir, b"").is_err());
        let path = put(&dir, b"nueva").unwrap();
        assert_eq!(put(&dir, b"nueva").unwrap(), path);
        // Compilada otra vez: el mismo nombre con otro contenido.
        assert_eq!(put(&dir, b"otra vez").unwrap(), path);
        put(&dir, b"nueva").unwrap();
        std::fs::write(dir.join(COPY), b"app").unwrap();
        clear(&dir, &[dll_name(), COPY]);
        assert!(dir.join(COPY).exists());
        assert_eq!(std::fs::read(&path).unwrap(), b"nueva");
        assert!(!dir.join("camara-vieja.dll").exists());
        clear(&dir, &[]);
        assert!(!path.exists() && !dir.join(COPY).exists() && dir.join("notas.txt").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
