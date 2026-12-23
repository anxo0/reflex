//! Lo que Reflex Desk le pide a Windows fuera de la imagen, el ratón y el teclado.

use super::AT_START;
use crate::i18n::t as tr;

/// Windows 11 pinta un borde de 1 px en las ventanas sin marco, que en pantalla completa
/// se ve como una raya clara arriba. Se quita (DWMWA_COLOR_NONE).
pub fn no_window_border(cc: &eframe::CreationContext<'_>) {
    {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_BORDER_COLOR};
        let Ok(handle) = cc.window_handle() else { return };
        let RawWindowHandle::Win32(w) = handle.as_raw() else { return };
        let none: u32 = 0xFFFF_FFFE;
        unsafe { DwmSetWindowAttribute(w.hwnd.get() as _, DWMWA_BORDER_COLOR as u32, &none as *const u32 as _, 4) };
        // Las teclas que lleguen a la ventana también van al otro PC (ver input_capture).
        crate::input_capture::attach_window(w.hwnd.get());
        crate::input_capture::set_window(w.hwnd.get());
    }
}

/// Versión de Windows, para el diagnóstico.
pub fn os_version() -> String {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("cmd").args(["/C", "ver"]).creation_flags(CREATE_NO_WINDOW).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

pub fn pc_name() -> String {
    std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| tr("Este PC", "This PC").into())
}

/// Nombre del valor en Run. Las copias de pruebas no tocan el de la app de verdad.
pub const AUTOSTART_NAME: &str = if cfg!(debug_assertions) { "Reflex Desk (pruebas)" } else { "Reflex Desk" };
/// «Iniciar con el PC»: un valor en Run del usuario.
pub fn set_autostart(name: &str, on: bool) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    // Aquí apunta el Administrador de tareas lo que se ha desactivado a mano: si queda,
    // Windows no lo abre aunque esté en Run.
    const APPROVED: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
    let reg = |args: &[&str]| std::process::Command::new("reg").args(args).creation_flags(CREATE_NO_WINDOW).output().map(|o| o.status.success());
    let _ = reg(&["delete", APPROVED, "/v", name, "/f"]);
    let done = if on {
        let exe = std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default();
        reg(&["add", KEY, "/v", name, "/t", "REG_SZ", "/d", &format!("\"{exe}\" {AT_START}"), "/f"])
    } else {
        reg(&["delete", KEY, "/v", name, "/f"])
    };
    match done {
        Ok(true) => crate::logs::log(format!("Iniciar con el PC: {}", if on { "activado" } else { "desactivado" })),
        Ok(false) => crate::logs::log("Iniciar con el PC: Windows no ha dejado cambiarlo"),
        Err(e) => crate::logs::log(format!("Iniciar con el PC: {e}")),
    }
}

/// Si está activado, apunta el sitio donde está ahora el exe, por si se ha movido, y el
/// arranque minimizado. No cambia lo que se haya desactivado en el Administrador de tareas.
pub fn refresh_autostart() {
    use std::os::windows::process::CommandExt;
    let Ok(exe) = std::env::current_exe() else { return };
    let value = format!("\"{}\" {AT_START}", exe.display());
    std::thread::spawn(move || {
        let _ = std::process::Command::new("reg")
            .args(["add", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", AUTOSTART_NAME, "/t", "REG_SZ", "/d", &value, "/f"])
            .creation_flags(0x0800_0000)
            .output();
    });
}

/// El exe suelto (ni instalado ni portable) se apunta en el menú Inicio, así sale al
/// buscar «Reflex Desk» en Windows esté donde esté. Se reescribe al abrir, por si el exe
/// se ha movido; la actualización cambia el exe en el mismo sitio.
pub fn start_menu_shortcut() {
    if cfg!(debug_assertions) || crate::paths::is_portable() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let Some(dir) = exe.parent().map(|d| d.to_path_buf()) else { return };
    if dir.join("unins000.exe").is_file() {
        return; // instalado: el acceso es del instalador
    }
    let Some(programs) = dirs::data_dir().map(|d| d.join(r"Microsoft\Windows\Start Menu\Programs")) else { return };
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile};
        use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
        use windows::core::{HSTRING, Interface as _};
        unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                return;
            }
            let r = (|| -> windows::core::Result<()> {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(exe.as_path()))?;
                link.SetWorkingDirectory(&HSTRING::from(dir.as_path()))?;
                link.SetDescription(&HSTRING::from(tr("Escritorio remoto de la familia Reflex", "Free remote desktop")))?;
                link.cast::<IPersistFile>()?.Save(&HSTRING::from(programs.join("Reflex Desk.lnk").as_path()), true)?;
                Ok(())
            })();
            if let Err(e) = r {
                crate::logs::log(format!("No se pudo crear el acceso del menú Inicio: {e}"));
            }
            CoUninitialize();
        }
    });
}

#[cfg(test)]
mod autostart_tests {
    /// Pone y quita de verdad un valor de pruebas en Run.
    #[test]
    fn iniciar_con_el_pc_se_apunta_y_se_quita() {
        let name = format!("Reflex Desk (test {})", std::process::id());
        let read = || {
            let o = std::process::Command::new("reg").args(["query", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", &name]).output().unwrap();
            o.status.success().then(|| String::from_utf8_lossy(&o.stdout).into_owned())
        };
        super::set_autostart(&name, true);
        let on = read();
        super::set_autostart(&name, false);
        let exe = std::env::current_exe().unwrap();
        let exe = exe.file_name().unwrap().to_string_lossy();
        assert!(on.is_some_and(|v| v.contains(&format!("{exe}\" --inicio"))));
        assert!(read().is_none());
    }
}
