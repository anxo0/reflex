//! En Mac la clave va en el llavero de la persona. En el archivo de la identidad solo
//! queda una marca que dice que está allí.
//!
//! Si el llavero no deja leerla (está bloqueado o se dijo que no), no se da por perdida:
//! con otra clave cambiaría también el código de este Mac. Se explica y se puede reintentar.

use std::io::Write as _;
use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use objc2::MainThreadMarker;
use objc2_app_kit::{NSAlert, NSAlertFirstButtonReturn};
use objc2_foundation::NSString;
use security_framework::passwords::{get_generic_password, set_generic_password};

use crate::i18n::t as tr;

const SERVICE: &str = "Reflex Desk";
const IN_KEYCHAIN: &[u8] = b"llavero";
/// `errSecItemNotFound`: no hay ninguna clave guardada.
const NOT_FOUND: i32 = -25300;

/// Cada perfil de pruebas tiene la suya.
fn account() -> &'static str {
    crate::app_id::get().data_folder
}

/// Los perfiles de pruebas guardan la clave en su archivo: el llavero pregunta otra vez
/// cada vez que se compila, porque para él es otro programa.
fn test_profile() -> bool {
    cfg!(debug_assertions) && account() != crate::app_id::DESK.data_folder
}

pub fn protect(data: &[u8]) -> Result<Vec<u8>> {
    if test_profile() {
        return Ok(data.to_vec());
    }
    set_generic_password(SERVICE, account(), data).context("no se pudo guardar la clave en el llavero")?;
    Ok(IN_KEYCHAIN.to_vec())
}

pub fn unprotect(data: &[u8]) -> Result<Vec<u8>> {
    if test_profile() {
        return Ok(data.to_vec());
    }
    if data != IN_KEYCHAIN {
        bail!("la clave no está en el llavero");
    }
    loop {
        match get_generic_password(SERVICE, account()) {
            Ok(key) => return Ok(key),
            Err(e) if e.code() == NOT_FOUND => return Err(e).context("el llavero no tiene la clave"),
            Err(e) => {
                crate::logs::log(format!("Llavero: no deja leer la clave ({})", e.code()));
                if !ask_again() {
                    std::process::exit(0);
                }
            }
        }
    }
}

/// Explica que hace falta el llavero. `false` si se prefiere salir.
fn ask_again() -> bool {
    let Some(main) = MainThreadMarker::new() else { return false };
    let alert = NSAlert::new(main);
    alert.setMessageText(&NSString::from_str(tr("Reflex Desk necesita su clave del llavero", "Reflex Desk needs its key from your keychain")));
    alert.setInformativeText(&NSString::from_str(tr(
        "Con ella se demuestra que este Mac es el tuyo. Vuelve a intentarlo y pulsa «Permitir siempre» en el aviso del llavero.",
        "It proves that this Mac is yours. Try again and click Always Allow in the keychain prompt.",
    )));
    alert.addButtonWithTitle(&NSString::from_str(tr("Reintentar", "Try Again")));
    alert.addButtonWithTitle(&NSString::from_str(tr("Salir", "Quit")));
    alert.runModal() == NSAlertFirstButtonReturn
}

/// Escribe un archivo que solo puede leer este usuario, de una vez: si falla a mitad,
/// queda el de antes.
pub fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("nuevo");
    let mut f = std::fs::OpenOptions::new().write(true).create(true).truncate(true).mode(0o600).open(&tmp)?;
    f.set_permissions(std::fs::Permissions::from_mode(0o600))?;
    f.write_all(data)?;
    f.sync_all()?;
    std::fs::rename(tmp, path)
}
