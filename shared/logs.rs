//! Registro de lo que pasa por dentro. Se guarda en `%LOCALAPPDATA%\Reflex\logs\reflex.log`
//! (el de la sesión anterior queda en `reflex.anterior.log`), para poder abrirlo o enviarlo
//! cuando algo falla.

use std::fs::File;
use std::io::Write as _;
use std::path::PathBuf;
use std::sync::Mutex;

static FILE: Mutex<Option<File>> = Mutex::new(None);

pub fn path() -> PathBuf {
    crate::paths::data_dir().join("logs").join(format!("{}.log", crate::app_id::get().log_name))
}

/// Empieza un archivo nuevo para esta sesión y guarda el anterior.
pub fn init() {
    let p = path();
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::rename(&p, p.with_file_name(format!("{}.anterior.log", crate::app_id::get().log_name)));
    if let Ok(f) = File::create(&p) {
        *FILE.lock().unwrap() = Some(f);
    }
    log(format!("{} {} en {}", crate::app_id::get().name, crate::app_id::get().version, std::env::consts::OS));
}

/// Deja en el registro los fallos que cierran Reflex: los `panic` de Rust (con hilo,
/// lugar y traza) y, en Windows, las excepciones nativas (por ejemplo en un driver).
/// Sin esto, en release no queda rastro: no hay consola.
pub fn install_crash_log() {
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("sin nombre");
        write_line(&format!("FALLO en el hilo «{name}»: {info}"));
        write_line(&format!("{}", std::backtrace::Backtrace::force_capture()));
    }));
    #[cfg(windows)]
    unsafe {
        windows_sys::Win32::System::Diagnostics::Debug::SetUnhandledExceptionFilter(Some(on_native_crash));
    }
}

#[cfg(windows)]
unsafe extern "system" fn on_native_crash(info: *const windows_sys::Win32::System::Diagnostics::Debug::EXCEPTION_POINTERS) -> i32 {
    unsafe {
        let base = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) as usize;
        if let Some(rec) = info.as_ref().and_then(|i| i.ExceptionRecord.as_ref()) {
            let addr = rec.ExceptionAddress as usize;
            write_line(&format!(
                "CIERRE INESPERADO: excepción 0x{:08x} en 0x{addr:x} (ejecutable +0x{:x})",
                rec.ExceptionCode as u32,
                addr.wrapping_sub(base)
            ));
        }
    }
    0 // EXCEPTION_CONTINUE_SEARCH: que Windows siga con lo suyo
}

/// Escribe sin esperar al cerrojo: quien falla podría tenerlo.
fn write_line(msg: &str) {
    let line = format!("[{}] {msg}", chrono::Local::now().format("%H:%M:%S"));
    eprintln!("{line}");
    if let Ok(mut f) = FILE.try_lock()
        && let Some(f) = f.as_mut()
    {
        let _ = writeln!(f, "{line}");
        let _ = f.flush();
    }
}

pub fn log(msg: impl AsRef<str>) {
    let line = format!("[{}] {}", chrono::Local::now().format("%H:%M:%S"), msg.as_ref());
    eprintln!("{line}");
    if let Ok(mut f) = FILE.lock()
        && let Some(f) = f.as_mut()
    {
        let _ = writeln!(f, "{line}");
    }
}

/// Abre la carpeta del registro con el archivo seleccionado.
pub fn reveal() {
    let p = path();
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // El Explorador quiere la ruta entre comillas justo tras la coma; con `arg` no llega así.
        let mut cmd = std::process::Command::new("explorer.exe");
        cmd.raw_arg(format!("/select,\"{}\"", p.display()));
        let _ = cmd.spawn();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open").arg("-R").arg(&p).spawn();
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(dir) = p.parent() {
            let _ = std::process::Command::new("xdg-open").arg(dir).spawn();
        }
    }
}
