//! Lo que Reflex Desk le pide al Mac fuera de la imagen, el ratón y el teclado.

use std::path::{Path, PathBuf};
use std::process::Command;

use super::AT_START;
use crate::i18n::t as tr;
use crate::logs::log;

/// Nombre del arranque. Las copias de pruebas no tocan el de la app de verdad.
pub const AUTOSTART_NAME: &str = if cfg!(debug_assertions) { "io.github.anxo0.ReflexDesk.pruebas" } else { super::APP_ID };

/// En Mac no hay borde que quitar.
pub fn no_window_border(_cc: &eframe::CreationContext<'_>) {}

/// En Mac el sitio de la app es Aplicaciones: no hace falta un acceso aparte.
pub fn start_menu_shortcut() {}

/// Lo que contesta un programa del sistema, si contesta algo.
fn output(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|s| !s.is_empty())
}

pub fn os_version() -> String {
    let version = output("/usr/bin/sw_vers", &["-productVersion"]).unwrap_or_default();
    format!("macOS {version} ({})", std::env::consts::ARCH)
}

/// El nombre que se ve en Ajustes del Sistema. Se mira una vez: Ajustes lo pide al pintar.
pub fn pc_name() -> String {
    static NAME: std::sync::OnceLock<Option<String>> = std::sync::OnceLock::new();
    NAME.get_or_init(|| output("/usr/sbin/scutil", &["--get", "ComputerName"])).clone().unwrap_or_else(|| tr("Este Mac", "This Mac").into())
}

/// La `.app` que contiene este programa, si está dentro de una.
fn bundle(exe: &Path) -> Option<&Path> {
    let contents = exe.parent().filter(|d| d.ends_with("Contents/MacOS"))?.parent()?;
    contents.parent().filter(|b| b.extension().is_some_and(|e| e == "app"))
}

/// Lo que se lanza al iniciar sesión. La `.app` se abre con `open`, como desde el Finder,
/// para que macOS la reconozca y valgan sus permisos.
fn start_command(exe: &Path) -> Vec<String> {
    match bundle(exe) {
        Some(app) => vec!["/usr/bin/open".into(), "-g".into(), app.to_string_lossy().into(), "--args".into(), AT_START.into()],
        None => vec![exe.to_string_lossy().into(), AT_START.into()],
    }
}

/// Vuelve a abrir la app en cuanto se cierre esta: un permiso de Grabación de pantalla recién
/// dado no vale hasta entonces.
pub fn reopen_after_exit() {
    let Ok(exe) = std::env::current_exe() else { return };
    let (program, first) = match bundle(&exe) {
        Some(app) => ("/usr/bin/open", vec![app.as_os_str().to_owned()]),
        None => ("/usr/bin/env", vec![exe.as_os_str().to_owned()]),
    };
    // La orden espera a que este proceso acabe; las rutas van como argumentos, sin interpretar.
    let wait = r#"pid=$1; shift; while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done; exec "$@""#;
    let r = Command::new("/bin/sh").args(["-c", wait, "sh"]).arg(std::process::id().to_string()).arg(program).args(first).spawn();
    if let Err(e) = r {
        log(format!("No se pudo preparar la reapertura: {e}"));
    }
}

fn agent_file(name: &str) -> Option<PathBuf> {
    Some(dirs::home_dir()?.join("Library/LaunchAgents").join(format!("{name}.plist")))
}

fn write_agent(file: &Path, name: &str, exe: &Path) -> anyhow::Result<()> {
    let mut d = plist::Dictionary::new();
    d.insert("Label".into(), name.into());
    d.insert("ProgramArguments".into(), plist::Value::Array(start_command(exe).into_iter().map(Into::into).collect()));
    d.insert("RunAtLoad".into(), true.into());
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir)?;
    }
    plist::Value::Dictionary(d).to_file_xml(file)?;
    Ok(())
}

/// «Iniciar con el PC»: un agente del usuario, que cuenta desde el próximo inicio de sesión.
pub fn set_autostart(name: &str, on: bool) {
    let Some(file) = agent_file(name) else { return };
    let r = if on {
        std::env::current_exe().map_err(Into::into).and_then(|exe| write_agent(&file, name, &exe))
    } else {
        std::fs::remove_file(&file).or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) }).map_err(Into::into)
    };
    match r {
        Ok(()) => log(format!("Iniciar con el PC: {}", if on { "activado" } else { "desactivado" })),
        Err(e) => log(format!("Iniciar con el PC: {e:#}")),
    }
}

/// Si está activado, apunta el sitio donde está ahora la app, por si se ha movido.
pub fn refresh_autostart() {
    if let (Some(f), Ok(exe)) = (agent_file(AUTOSTART_NAME), std::env::current_exe()) {
        if let Err(e) = write_agent(&f, AUTOSTART_NAME, &exe) {
            log(format!("Iniciar con el PC: {e:#}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn la_app_se_abre_como_desde_el_finder() {
        let exe = Path::new("/Applications/Reflex Desk.app/Contents/MacOS/ReflexDesk");
        assert_eq!(start_command(exe), ["/usr/bin/open", "-g", "/Applications/Reflex Desk.app", "--args", "--inicio"]);
        assert_eq!(start_command(Path::new("/tmp/ReflexDesk")), ["/tmp/ReflexDesk", "--inicio"]);
    }

    #[test]
    fn el_agente_lleva_la_orden_entera() {
        let file = std::env::temp_dir().join(format!("reflexdesk-agente-{}", std::process::id())).join("x.plist");
        write_agent(&file, "x", Path::new("/tmp/Mis cosas & más/ReflexDesk")).unwrap();
        let v = plist::Value::from_file(&file).unwrap();
        let args = v.as_dictionary().unwrap()["ProgramArguments"].as_array().unwrap();
        assert_eq!(args[0].as_string(), Some("/tmp/Mis cosas & más/ReflexDesk"));
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
