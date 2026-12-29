//! El acceso en el menú de aplicaciones de Ubuntu. Sin él, el escritorio enseña la ventana con un icono cualquiera.

use std::io::Result;
use std::path::Path;

use crate::logs::log;

/// El de la ventana y el del acceso tienen que ser el mismo.
pub const APP_ID: &str = "io.github.anxo0.ReflexWebcam";

/// Lo crea, o lo pone al día si el programa ha cambiado de sitio.
pub fn add() {
    // En depuración, solo si se pide.
    if cfg!(debug_assertions) && std::env::var_os("REFLEX_WEBCAM_ACCESO").is_none() {
        return;
    }
    let (Some(data), Ok(program)) = (dirs::data_dir(), std::env::current_exe()) else { return };
    match write(&data, &program) {
        // El escritorio tarda un momento en verlo. Si la ventana sale antes, se queda con el icono genérico.
        Ok(true) => std::thread::sleep(std::time::Duration::from_millis(1500)),
        Ok(false) => {}
        Err(e) => log(format!("No se pudo crear el acceso del menú: {e}")),
    }
}

/// `true` si no estaba.
fn write(data: &Path, program: &Path) -> Result<bool> {
    let icons = data.join("icons/hicolor");
    let icon = icons.join("256x256/apps").join(format!("{APP_ID}.png"));
    let file = data.join("applications").join(format!("{APP_ID}.desktop"));
    for f in [&icon, &file] {
        std::fs::create_dir_all(f.parent().expect("con carpeta"))?;
    }
    if !icon.exists() {
        std::fs::write(icon, include_bytes!("../../../assets/webcam/icon-256.png"))?;
        // GNOME solo busca iconos nuevos si cambia la fecha de esta carpeta, y con las de dentro ya creadas no cambia sola.
        // Si no se puede, el acceso se crea igual.
        let _ = std::fs::File::open(&icons).and_then(|d| d.set_modified(std::time::SystemTime::now()));
    }
    let text = entry(&program.to_string_lossy());
    let before = std::fs::read_to_string(&file);
    if before.as_ref().is_ok_and(|now| *now == text) {
        return Ok(false);
    }
    std::fs::write(file, text)?;
    Ok(before.is_err())
}

/// Con `TryExec`, si se borra el programa el acceso deja de verse.
fn entry(program: &str) -> String {
    let plain = program.replace('\\', "\\\\");
    // Dentro de las comillas, lo especial lleva una barra, y las barras cuentan doble en el archivo.
    let mut quoted = String::new();
    for c in program.chars() {
        match c {
            '"' | '`' | '$' => quoted.extend(["\\\\", &c.to_string()]),
            '\\' => quoted.push_str("\\\\\\\\"),
            '%' => quoted.push_str("%%"),
            c => quoted.push(c),
        }
    }
    format!("[Desktop Entry]\nType=Application\nName=Reflex Webcam\nComment=Use your phone as a webcam\nComment[es]=El móvil como cámara del PC\nTryExec={plain}\nExec=\"{quoted}\"\nIcon={APP_ID}\nTerminal=false\nCategories=AudioVideo;Video;\nStartupWMClass={APP_ID}\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strange_folders_still_open() {
        let e = entry("/home/ana/Mis cosas/100% $x/ReflexWebcam");
        assert!(e.contains("\nTryExec=/home/ana/Mis cosas/100% $x/ReflexWebcam\n"));
        assert!(e.contains("\nExec=\"/home/ana/Mis cosas/100%% \\\\$x/ReflexWebcam\"\n"), "{e}");
    }

    #[test]
    fn a_new_icon_is_noticed() {
        use std::time::{Duration, SystemTime};
        let data = std::env::temp_dir().join(format!("reflex-webcam-icono-{}", std::process::id()));
        let icons = data.join("icons/hicolor");
        std::fs::create_dir_all(icons.join("256x256/apps")).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        std::fs::File::open(&icons).unwrap().set_modified(old).unwrap();
        write(&data, Path::new("/a/ReflexWebcam")).unwrap();
        assert!(std::fs::metadata(&icons).unwrap().modified().unwrap() > old + Duration::from_secs(1800));
        std::fs::remove_dir_all(&data).unwrap();
    }

    #[test]
    fn follows_the_program() {
        let data = std::env::temp_dir().join(format!("reflex-webcam-menu-{}", std::process::id()));
        let file = data.join("applications").join(format!("{APP_ID}.desktop"));
        for (program, new) in [("/a/ReflexWebcam", true), ("/b/ReflexWebcam", false)] {
            assert_eq!(write(&data, Path::new(program)).unwrap(), new);
            assert!(std::fs::read_to_string(&file).unwrap().contains(program));
        }
        std::fs::remove_dir_all(&data).unwrap();
    }
}
