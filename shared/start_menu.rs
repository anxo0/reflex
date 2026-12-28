//! El acceso en el menú Inicio de Windows de los programas que son un `.exe` suelto (Reflex Desk y Reflex Webcam). Así
//! salen al buscarlos, estén donde estén.

use std::path::{Path, PathBuf};

use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::core::{HSTRING, Interface as _};

fn file() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join(r"Microsoft\Windows\Start Menu\Programs").join(format!("{}.lnk", crate::app_id::get().name)))
}

/// Se reescribe al abrir, por si el exe se ha movido; la actualización cambia el exe en el mismo sitio.
pub fn add(description: &'static str) {
    if cfg!(debug_assertions) || crate::paths::is_portable() {
        return;
    }
    let (Ok(exe), Some(file)) = (std::env::current_exe(), file()) else { return };
    if exe.with_file_name("unins000.exe").is_file() {
        return; // instalado: el acceso es del instalador
    }
    std::thread::spawn(move || {
        if let Err(e) = write(&exe, description, &file) {
            crate::logs::log(format!("No se pudo crear el acceso del menú Inicio: {e}"));
        }
    });
}

#[allow(dead_code)] // solo lo usa Reflex Webcam
pub fn remove() {
    if !cfg!(debug_assertions)
        && let Some(file) = file()
    {
        let _ = std::fs::remove_file(file);
    }
}

fn write(exe: &Path, description: &str, file: &Path) -> windows::core::Result<()> {
    // SAFETY: COM se abre y se cierra en este hilo, y el acceso no sale de él.
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let done = (|| {
            let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
            link.SetPath(&HSTRING::from(exe))?;
            link.SetWorkingDirectory(&HSTRING::from(exe.parent().unwrap_or(exe)))?;
            link.SetDescription(&HSTRING::from(description))?;
            link.cast::<IPersistFile>()?.Save(&HSTRING::from(file), true)
        })();
        CoUninitialize();
        done
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn writes_a_shortcut() {
        let file = std::env::temp_dir().join(format!("reflex-acceso-{}.lnk", std::process::id()));
        super::write(&std::env::current_exe().unwrap(), "prueba", &file).unwrap();
        assert!(std::fs::metadata(&file).unwrap().len() > 100);
        std::fs::remove_file(&file).unwrap();
    }
}
