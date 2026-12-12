//! Una sola instancia de Reflex. Con dos abiertas, la segunda no consigue el puerto
//! 7000 de AirPlay, abre otro y se anuncia también como «Reflex»: el iPhone ve dos.
//! Si ya hay una abierta, la nueva le pide que se muestre y se cierra.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use eframe::egui;

static SHOW: AtomicBool = AtomicBool::new(false);
static CTX: OnceLock<egui::Context> = OnceLock::new();

/// Argumento con el que se abre Reflex tras actualizarse: la versión anterior puede
/// estar terminando de cerrarse, así que se espera más por ella.
pub const AFTER_UPDATE: &str = "--actualizado";

/// `true` si esta es la única instancia (y lo seguirá siendo mientras viva el proceso).
pub fn acquire() -> bool {
    let wait = if std::env::args().any(|a| a == AFTER_UPDATE) { Duration::from_secs(20) } else { Duration::from_millis(1500) };
    imp::acquire(wait)
}

/// Para que la otra instancia pueda traer esta ventana al frente.
pub fn set_context(ctx: &egui::Context) {
    let _ = CTX.set(ctx.clone());
}

/// Otra instancia pidió que esta ventana se muestre.
pub fn take_show_request() -> bool {
    SHOW.swap(false, Ordering::Relaxed)
}

fn request_show() {
    SHOW.store(true, Ordering::Relaxed);
    if let Some(ctx) = CTX.get() {
        ctx.request_repaint();
    }
}

#[cfg(windows)]
mod imp {
    use std::time::Duration;

    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::{CreateEventW, CreateMutexW, INFINITE, SetEvent, WaitForSingleObject};

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }

    // Por usuario (Local\): cada sesión de Windows tiene su Reflex.
    const MUTEX: &str = "Local\\Reflex-2F3DBCE5-instancia";
    const EVENT: &str = "Local\\Reflex-2F3DBCE5-mostrar";

    pub fn acquire(wait: Duration) -> bool {
        unsafe {
            let mutex = CreateMutexW(std::ptr::null(), 0, wide(MUTEX).as_ptr());
            if mutex.is_null() {
                return true; // sin mutex no se puede saber: mejor abrir
            }
            let existed = GetLastError() == ERROR_ALREADY_EXISTS;
            let timeout = if existed { wait.as_millis() as u32 } else { 0 };
            let r = WaitForSingleObject(mutex, timeout);
            // El mutex se queda abierto y nuestro hasta que termine el proceso.
            let event = CreateEventW(std::ptr::null(), 0, 0, wide(EVENT).as_ptr());
            if r == WAIT_OBJECT_0 || r == WAIT_ABANDONED {
                if !event.is_null() {
                    let event = event as usize;
                    std::thread::spawn(move || {
                        loop {
                            if WaitForSingleObject(event as _, INFINITE) != WAIT_OBJECT_0 {
                                return;
                            }
                            super::request_show();
                        }
                    });
                }
                true
            } else {
                if !event.is_null() {
                    SetEvent(event);
                }
                false
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn acquire(_wait: std::time::Duration) -> bool {
        true
    }
}
