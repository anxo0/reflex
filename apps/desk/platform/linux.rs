//! Lo que Reflex Desk le pide a Linux fuera de la imagen, el ratón y el teclado.

use std::path::PathBuf;

use super::{APP_ID, AT_START};
use crate::i18n::{t as tr, tf};
use crate::logs::log;

/// Nombre del archivo de arranque. Las copias de pruebas no tocan el de la app de verdad.
pub const AUTOSTART_NAME: &str = if cfg!(debug_assertions) { "io.github.anxo0.ReflexDesk.pruebas" } else { APP_ID };

pub fn no_window_border(cc: &eframe::CreationContext<'_>) {
    // Aquí no hay borde que quitar; la ventana hace falta para leer el teclado.
    crate::input_capture::attach_window(cc);
}

pub fn os_version() -> String {
    let text = std::fs::read_to_string("/etc/os-release").unwrap_or_default();
    let name = text.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|v| v.trim_matches('"').to_string());
    let var = |k: &str| std::env::var(k).unwrap_or_default();
    format!("{} ({}, {})", name.unwrap_or_else(|| "Linux".into()), var("XDG_CURRENT_DESKTOP"), var("XDG_SESSION_TYPE"))
}

pub fn pc_name() -> String {
    let read = |p: &str| std::fs::read_to_string(p).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    read("/etc/hostname").or_else(|| read("/proc/sys/kernel/hostname")).unwrap_or_else(|| tr("Este PC", "This PC").into())
}

/// El programa que abrió la persona (ver `update::linux_program`).
fn program() -> Option<PathBuf> {
    crate::update::linux_program().map(Into::into)
}

/// Un acceso `.desktop`. La ruta va entre comillas, con lo que pide la especificación.
fn desktop_entry(program: &str, args: &str) -> String {
    let path: String = program.chars().flat_map(|c| if matches!(c, '"' | '`' | '$' | '\\') { vec!['\\', '\\', c] } else if c == '%' { vec!['%', '%'] } else { vec![c] }).collect();
    let exec = format!("\"{path}\" {args}");
    format!("[Desktop Entry]\nType=Application\nName=Reflex Desk\nComment=Free remote desktop\nComment[es]=Escritorio remoto de la familia Reflex\nExec={}\nIcon={APP_ID}\nTerminal=false\nCategories=Network;RemoteAccess;\nStartupWMClass={APP_ID}\n", exec.trim_end())
}

fn autostart_file(name: &str) -> Option<PathBuf> {
    Some(dirs::config_dir()?.join("autostart").join(format!("{name}.desktop")))
}

/// «Iniciar con el PC»: un acceso en la carpeta de arranque del usuario.
pub fn set_autostart(name: &str, on: bool) {
    let Some(file) = autostart_file(name) else { return };
    let r = if on { write(&file, program()) } else { std::fs::remove_file(&file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }) };
    match r {
        Ok(()) => log(format!("Iniciar con el PC: {}", if on { "activado" } else { "desactivado" })),
        Err(e) => log(format!("Iniciar con el PC: {e}")),
    }
}

fn write(file: &std::path::Path, program: Option<PathBuf>) -> std::io::Result<()> {
    let Some(p) = program else { return Err(std::io::ErrorKind::NotFound.into()) };
    if let Some(d) = file.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(file, desktop_entry(&p.to_string_lossy(), AT_START))
}

/// Si está activado, apunta el sitio donde está ahora el programa, por si se ha movido.
pub fn refresh_autostart() {
    if let Some(f) = autostart_file(AUTOSTART_NAME) {
        let _ = write(&f, program());
    }
}

/// Se apunta en el menú de aplicaciones, con su icono. Hace falta también para que el
/// escritorio sepa quién pide los permisos.
pub fn start_menu_shortcut() {
    // En depuración, solo si se pide con `REFLEX_DESK_ACCESO`.
    if cfg!(debug_assertions) && std::env::var_os("REFLEX_DESK_ACCESO").is_none() {
        return;
    }
    let (Some(data), Some(p)) = (dirs::data_dir(), program()) else { return };
    let r = (|| {
        let icon = data.join("icons/hicolor/256x256/apps").join(format!("{APP_ID}.png"));
        let entry = data.join("applications").join(format!("{APP_ID}.desktop"));
        for f in [&icon, &entry] {
            std::fs::create_dir_all(f.parent().unwrap())?;
        }
        std::fs::write(icon, include_bytes!("../../../assets/desk-icon-256.png"))?;
        let first = !entry.exists();
        std::fs::write(entry, desktop_entry(&p.to_string_lossy(), ""))?;
        if first {
            // El escritorio tarda un momento en verlo. Si la ventana sale antes, no la
            // relaciona con el acceso y no recuerda los permisos que se den esta vez.
            std::thread::sleep(std::time::Duration::from_millis(1500));
        }
        Ok::<_, std::io::Error>(())
    })();
    if let Err(e) = r {
        log(format!("No se pudo crear el acceso del menú: {e}"));
    }
}

/// El aviso de llamada que está a la vista: la conexión tiene que seguir abierta.
static NOTICE: std::sync::Mutex<Option<(zbus::blocking::Connection, u32)>> = std::sync::Mutex::new(None);

const NOTIFICATIONS: &str = "org.freedesktop.Notifications";

/// Avisa de que alguien quiere entrar. En Wayland una ventana no puede ponerse delante sola.
/// Al pulsar el aviso, el escritorio abre la app.
pub fn call_notice(who: &str) {
    // El nombre lo pone el otro PC: sin etiquetas, que el escritorio las interpreta.
    let who = who.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
    std::thread::spawn(move || {
        let r = (|| -> zbus::Result<()> {
            let conn = zbus::blocking::Connection::session()?;
            let hints = std::collections::HashMap::from([("urgency", zbus::zvariant::Value::from(2u8)), ("desktop-entry", APP_ID.into())]);
            let body = tf!("{who} quiere entrar en este PC. Ábrelo para aceptar o rechazar.", "{who} wants to connect to this PC. Open Reflex Desk to accept or decline.");
            let none: Vec<&str> = Vec::new();
            let msg = conn.call_method(Some(NOTIFICATIONS), "/org/freedesktop/Notifications", Some(NOTIFICATIONS), "Notify", &("Reflex Desk", 0u32, APP_ID, tr("Quieren conectarse", "Connection request"), body, none, hints, 0i32))?;
            *NOTICE.lock().unwrap() = Some((conn, msg.body().deserialize()?));
            Ok(())
        })();
        if let Err(e) = r {
            log(format!("Aviso de llamada: {e}"));
        }
    });
}

/// Quita el aviso cuando ya se ha contestado o han colgado.
pub fn clear_call_notice() {
    if let Some((conn, id)) = NOTICE.lock().unwrap().take() {
        std::thread::spawn(move || conn.call_method(Some(NOTIFICATIONS), "/org/freedesktop/Notifications", Some(NOTIFICATIONS), "CloseNotification", &(id,)).map(drop));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn el_acceso_lleva_la_ruta_entre_comillas() {
        let e = desktop_entry("/home/ana/Mis cosas/Reflex 100%.AppImage", "--inicio");
        assert!(e.contains("Exec=\"/home/ana/Mis cosas/Reflex 100%%.AppImage\" --inicio\n"), "{e}");
        assert!(desktop_entry("/usr/bin/x", "").contains("Exec=\"/usr/bin/x\"\n"));
    }
}
