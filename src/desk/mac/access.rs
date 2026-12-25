//! Los dos permisos de macOS: Accesibilidad (usar el ratón y el teclado) y Grabación de
//! pantalla. Los concede siempre la persona, a mano, en Ajustes del Sistema: aquí solo se
//! mira si están y se abre su página.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use objc2_core_foundation::{CFBoolean, CFDictionary, CFString};
use objc2_core_graphics::{CGPreflightScreenCaptureAccess, CGRequestScreenCaptureAccess};

use crate::logs::log;

#[link(name = "ApplicationServices", kind = "framework")]
unsafe extern "C" {
    static kAXTrustedCheckOptionPrompt: &'static CFString;
    fn AXIsProcessTrusted() -> u8;
    fn AXIsProcessTrustedWithOptions(options: *const c_void) -> u8;
}

/// Lo último que dijo macOS y cuándo: se pregunta muchas veces por segundo.
pub struct Known(Mutex<Option<(bool, Instant)>>);

impl Known {
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    pub fn get(&self, ask: impl Fn() -> bool) -> bool {
        let mut k = self.0.lock().unwrap();
        match *k {
            Some((v, t)) if t.elapsed() < Duration::from_millis(500) => v,
            _ => k.insert((ask(), Instant::now())).0,
        }
    }
}

pub fn accessibility() -> bool {
    static KNOWN: Known = Known::new();
    // SAFETY: no recibe nada.
    KNOWN.get(|| unsafe { AXIsProcessTrusted() != 0 })
}

/// Permiso de Grabación de pantalla. Dado con la app abierta, macOS no suele contarlo hasta
/// que se vuelve a abrir.
pub fn screen() -> bool {
    static KNOWN: Known = Known::new();
    KNOWN.get(|| CGPreflightScreenCaptureAccess())
}

/// La persona ha dejado de compartir desde la barra de menús de macOS.
static STOPPED: AtomicBool = AtomicBool::new(false);

pub fn stopped() -> bool {
    STOPPED.load(Ordering::Acquire)
}

pub fn set_stopped(on: bool) {
    STOPPED.store(on, Ordering::Release);
}

/// Apunta la app en la lista de Grabación de pantalla y abre esa página.
pub fn ask_screen() {
    if !CGRequestScreenCaptureAccess() {
        open_page("Privacy_ScreenCapture");
    }
}

fn open_page(name: &str) {
    let page = format!("x-apple.systempreferences:com.apple.preference.security?{name}");
    if let Err(e) = std::process::Command::new("/usr/bin/open").arg(page).status() {
        log(format!("No se pudo abrir Ajustes del Sistema: {e}"));
    }
}

/// La página donde se elige si la app puede leer lo que se copia.
pub fn open_clipboard_page() {
    open_page("Privacy_Pasteboard");
}

/// Apunta la app en la lista de Accesibilidad y abre esa página.
pub fn ask_accessibility() {
    // SAFETY: la opción es la que documenta Apple, un diccionario de texto a booleano.
    let trusted = unsafe {
        let options = CFDictionary::from_slices(&[kAXTrustedCheckOptionPrompt], &[CFBoolean::new(true)]);
        AXIsProcessTrustedWithOptions((&raw const *options).cast()) != 0
    };
    if !trusted {
        open_page("Privacy_Accessibility");
    }
}
