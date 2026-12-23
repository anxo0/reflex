//! Permiso de Accesibilidad de macOS. Lo concede siempre la persona, a mano, en Ajustes
//! del Sistema: aquí solo se mira si está y se abre su página.

use std::ffi::c_void;

use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};

use crate::logs::log;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: &'static CFString;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
}

pub fn accessibility() -> bool {
    // SAFETY: no recibe nada.
    unsafe { AXIsProcessTrusted() != 0 }
}

/// Apunta la app en la lista de Accesibilidad y abre esa página.
pub fn ask_accessibility() {
    // SAFETY: la opción es la que documenta Apple, un diccionario de texto a booleano.
    let trusted = unsafe {
        let options = CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions((&raw const *options).cast()) != 0
    };
    if trusted {
        return;
    }
    let page = "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility";
    if let Err(e) = std::process::Command::new("/usr/bin/open").arg(page).status() {
        log(format!("No se pudo abrir Ajustes del Sistema: {e}"));
    }
}
