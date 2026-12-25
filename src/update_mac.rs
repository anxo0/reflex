//! Actualizar una app de Mac: se saca del `.dmg` publicado, se comprueba que la firma el mismo
//! equipo que esta y se cambia una por otra. Sin ese equipo (una copia compilada en casa) no se
//! cambia nada: solo se abre la página de la versión.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use anyhow::{Context as _, Result, bail};

use crate::i18n::t as tr;

/// La `.app` abierta. Se mira al arrancar, antes de que se pueda cambiar.
pub fn app() -> Option<&'static Path> {
    static APP: OnceLock<Option<PathBuf>> = OnceLock::new();
    APP.get_or_init(|| {
        let exe = std::env::current_exe().ok()?;
        let app = exe.parent().filter(|d| d.ends_with("Contents/MacOS"))?.parent()?.parent()?;
        app.extension().is_some_and(|e| e == "app").then(|| app.to_path_buf())
    })
    .as_deref()
}

/// Si se ha abierto desde el `.dmg` o sin llevarla a su sitio. Entonces macOS la ejecuta desde
/// una carpeta de solo lectura que cambia cada vez: ni se actualiza ni puede abrirse sola.
#[allow(dead_code)] // solo lo usa Reflex Desk
pub fn misplaced() -> bool {
    app().is_some_and(out_of_place)
}

fn out_of_place(app: &Path) -> bool {
    app.starts_with("/Volumes") || app.components().any(|c| c.as_os_str() == "AppTranslocation")
}

/// Quién ha firmado una app: su identificador y su equipo de Apple.
#[derive(Clone, Debug, PartialEq)]
struct Signer {
    id: String,
    team: String,
}

/// El de esta app, si la firma un equipo.
fn signer() -> Option<&'static Signer> {
    static SIGNER: OnceLock<Option<Signer>> = OnceLock::new();
    SIGNER
        .get_or_init(|| {
            let out = Command::new("/usr/bin/codesign").args(["-d", "-v"]).arg(app()?).output().ok()?;
            signer_in(&String::from_utf8_lossy(&out.stderr))
        })
        .as_ref()
}

fn signer_in(text: &str) -> Option<Signer> {
    let field = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)).map(str::to_string);
    let team = field("TeamIdentifier=").filter(|t| t.len() == 10 && t.bytes().all(|b| b.is_ascii_alphanumeric()))?;
    let id = field("Identifier=").filter(|i| !i.is_empty() && i.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b)))?;
    Some(Signer { id, team })
}

/// Si se puede cambiar sin pedir nada.
pub fn can_replace() -> bool {
    app().is_some_and(|a| !out_of_place(a) && a.parent().is_some_and(super::can_write)) && signer().is_some()
}

pub fn install(dmg: &Path) -> Result<()> {
    let app = app().context(tr("no se sabe dónde está el programa", "couldn't find where the app is"))?;
    let signer = signer().context(tr("esta copia no está firmada", "this copy isn't signed"))?;
    replace(app, dmg, signer)?;
    // Con `open`, como desde el Finder, para que macOS la reconozca y valgan sus permisos.
    run(Command::new("/usr/bin/open").arg("-n").arg(app).args(["--args", crate::instance::AFTER_UPDATE])).context(tr("no se pudo abrir la versión nueva", "couldn't open the new version"))
}

fn run(c: &mut Command) -> Result<()> {
    let out = c.output()?;
    if !out.status.success() {
        bail!("{}", String::from_utf8_lossy(&out.stderr).trim());
    }
    Ok(())
}

/// Al lado de la app, porque `rename` no cruza discos, y oculta.
fn beside(app: &Path, what: &str) -> Option<PathBuf> {
    Some(app.with_file_name(format!(".{}.{what}", app.file_name()?.to_string_lossy())))
}

fn replace(app: &Path, dmg: &Path, signer: &Signer) -> Result<()> {
    let name = || tr("nombre del ejecutable", "couldn't read the app's file name");
    let (new, old) = (beside(app, "nueva").with_context(name)?, beside(app, "anterior").with_context(name)?);
    let _ = std::fs::remove_dir_all(&new);
    let _ = std::fs::remove_dir_all(&old);
    let r = unpack(dmg, &new).and_then(|_| verify(&new, signer)).and_then(|_| {
        std::fs::rename(app, &old).context(tr("no se pudo apartar el ejecutable actual", "couldn't move the current version out of the way"))?;
        std::fs::rename(&new, app).inspect_err(|_| _ = std::fs::rename(&old, app)).context(tr("no se pudo poner el ejecutable nuevo", "couldn't replace the app with the new version"))
    });
    if r.is_err() {
        let _ = std::fs::remove_dir_all(&new);
    }
    r
}

/// Copia a `to` la app que trae la imagen.
fn unpack(dmg: &Path, to: &Path) -> Result<()> {
    let at = dmg.with_extension("abierto");
    std::fs::create_dir_all(&at)?;
    run(Command::new("/usr/bin/hdiutil").args(["attach", "-quiet", "-nobrowse", "-readonly", "-mountpoint"]).arg(&at).arg(dmg)).context(tr("no se pudo abrir la descarga", "couldn't open the download"))?;
    let copied = std::fs::read_dir(&at)
        .ok()
        .and_then(|d| d.flatten().map(|f| f.path()).find(|p| p.extension().is_some_and(|e| e == "app")))
        .context(tr("la descarga no trae la app", "the app is missing from the download"))
        .and_then(|from| run(Command::new("/usr/bin/ditto").arg(from).arg(to)).context(tr("no se pudo copiar el ejecutable nuevo junto al actual", "couldn't copy the new version next to the current one")));
    let _ = run(Command::new("/usr/bin/hdiutil").args(["detach", "-quiet", "-force"]).arg(&at));
    copied
}

/// La app entera, sin cambios, y firmada por el mismo equipo con un certificado de Apple.
fn verify(app: &Path, signer: &Signer) -> Result<()> {
    let rule = format!("=identifier \"{}\" and anchor apple generic and certificate leaf[subject.OU] = \"{}\"", signer.id, signer.team);
    run(Command::new("/usr/bin/codesign").args(["--verify", "--strict", "--deep", "-R"]).arg(rule).arg(app)).context(tr("la descarga no está firmada por quien firma Reflex Desk", "the download isn't signed by the makers of Reflex Desk"))
}

/// Borra la versión anterior. Se llama al arrancar.
pub fn cleanup() {
    if let Some(old) = app().filter(|a| !out_of_place(a)).and_then(|a| beside(a, "anterior")) {
        let _ = std::fs::remove_dir_all(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_signed() {
        let text = "Executable=/x\nIdentifier=io.github.anxo0.ReflexDesk\nFormat=app bundle\nTeamIdentifier=ABCDE12345\n";
        assert_eq!(signer_in(text), Some(Signer { id: "io.github.anxo0.ReflexDesk".into(), team: "ABCDE12345".into() }));
        assert_eq!(signer_in(&text.replace("ABCDE12345", "not set")), None);
        assert_eq!(signer_in(&text.replace("ReflexDesk", "x\" or true")), None);
    }

    #[test]
    fn where_it_is_open() {
        assert!(out_of_place(Path::new("/Volumes/Reflex Desk/Reflex Desk.app")));
        assert!(out_of_place(Path::new("/private/var/folders/a/b/T/AppTranslocation/0A/d/Reflex Desk.app")));
        assert!(!out_of_place(Path::new("/Applications/Reflex Desk.app")));
    }

    /// `REFLEX_APP` y `REFLEX_DMG`: una app firmada y la imagen con la que se cambia.
    #[test]
    #[ignore = "necesita una app firmada y su imagen"]
    fn replaces_the_app() {
        let var = |k: &str| PathBuf::from(std::env::var_os(k).unwrap());
        let (app, dmg) = (var("REFLEX_APP"), var("REFLEX_DMG"));
        let out = Command::new("/usr/bin/codesign").args(["-d", "-v"]).arg(&app).output().unwrap();
        let signer = signer_in(&String::from_utf8_lossy(&out.stderr)).unwrap();
        // De otro equipo no se cambia, y la app sigue en su sitio.
        let other = Signer { team: "ZZZZZ99999".into(), ..signer.clone() };
        println!("{:#}", replace(&app, &dmg, &other).unwrap_err());
        assert!(app.join("Contents/MacOS").is_dir() && !beside(&app, "nueva").unwrap().exists());
        replace(&app, &dmg, &signer).unwrap();
        verify(&app, &signer).unwrap();
        assert!(beside(&app, "anterior").unwrap().is_dir());
    }
}
