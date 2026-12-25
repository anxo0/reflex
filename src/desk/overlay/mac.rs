//! Ventanas que van encima de la pantalla en Mac: el marco y los números. Van en puntos,
//! como las pantallas (ver `capture`).
//!
//! macOS ya no hace caso a una ventana que pide no salir en las capturas: es `capture` quien
//! las quita de la imagen, con la lista de `windows`.

use std::sync::Mutex;
use std::time::Duration;

use dispatch2::DispatchQueue;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSScreen, NSWindow, NSWindowCollectionBehavior};
use objc2_core_graphics::{CGDisplayBounds, CGMainDisplayID};
use objc2_foundation::{NSPoint, NSRect, NSSize};

use super::FRAME_TITLE;
use crate::capture::Monitor;

/// Por encima de la barra de menús (24), y por debajo de los menús abiertos. Por este nivel las
/// distingue también `input_inject` del panel, que sí para los clics.
pub const LEVEL: isize = 25;

/// Los números de las que se han enseñado y siguen puestas.
static SHOWN: Mutex<Vec<u32>> = Mutex::new(Vec::new());

/// Las que no tienen que salir en la imagen que recibe el otro.
pub fn windows() -> Vec<u32> {
    if cfg!(debug_assertions) && std::env::var_os("REFLEX_DESK_CAPTURABLE").is_some() {
        return Vec::new();
    }
    SHOWN.lock().unwrap().clone()
}

fn find(mtm: MainThreadMarker, title: &str) -> Option<Retained<NSWindow>> {
    NSApplication::sharedApplication(mtm).windows().iter().find(|w| w.title().to_string() == title)
}

/// Hace `f` con esa ventana, si existe, en el hilo principal y al acabar lo que esté haciendo:
/// tocarla mientras se pinta otra volvería a entrar en egui.
fn with_window(title: &str, f: impl FnOnce(MainThreadMarker, &NSWindow) + Send + 'static) {
    let title = title.to_string();
    DispatchQueue::main().exec_async(move || {
        let Some(mtm) = MainThreadMarker::new() else { return };
        if let Some(w) = find(mtm, &title) {
            f(mtm, &w);
        }
    });
}

/// Se puede llamar desde cualquier hilo.
pub fn place_frame(m: &Monitor) {
    place_overlay(FRAME_TITLE, m.left, m.top, m.width as i32, m.height as i32);
}

/// De 0 a 1. Nacen invisibles.
pub fn fade_overlay(title: &str, level: f32) {
    let want = level.clamp(0.0, 1.0) as f64;
    with_window(title, move |_, w| {
        if (w.alphaValue() - want).abs() > 0.001 {
            w.setAlphaValue(want);
        }
    });
}

pub fn hide_overlay(title: &str) {
    with_window(title, |_, w| w.orderOut(None));
}

/// Enseña sin activarla la que `hide_overlay` escondió o la que acaba de nacer oculta. Dice si
/// estaba escondida.
pub fn show_overlay(title: &str) -> bool {
    let hidden = MainThreadMarker::new().and_then(|mtm| find(mtm, title)).is_some_and(|w| !w.isVisible());
    if hidden {
        with_window(title, |mtm, w| {
            w.setAlphaValue(0.0);
            w.setLevel(LEVEL);
            w.setIgnoresMouseEvents(true);
            w.setHasShadow(false);
            // En todos los escritorios, y también sobre las apps a pantalla completa.
            w.setCollectionBehavior(NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::Stationary | NSWindowCollectionBehavior::IgnoresCycle | NSWindowCollectionBehavior::FullScreenAuxiliary);
            // Antes de que se vea, para que `capture` tenga tiempo de quitarla.
            let mut shown = SHOWN.lock().unwrap();
            let alive: Vec<u32> = NSApplication::sharedApplication(mtm).windows().iter().map(|w| w.windowNumber() as u32).collect();
            let n = w.windowNumber() as u32;
            shown.retain(|s| *s != n && alive.contains(s));
            shown.push(n);
            drop(shown);
            w.orderFrontRegardless();
        });
    }
    hidden
}

pub fn place_overlay(title: &str, x: i32, y: i32, w: i32, h: i32) {
    with_window(title, move |_, win| {
        let want = flipped(x as f64, y as f64, w as f64, h as f64);
        if win.frame() != want {
            win.setFrame_display(want, true);
        }
    });
}

/// AppKit cuenta desde abajo de la pantalla principal, y las pantallas, desde arriba.
fn flipped(x: f64, y: f64, w: f64, h: f64) -> NSRect {
    let main = CGDisplayBounds(CGMainDisplayID()).size.height;
    NSRect::new(NSPoint::new(x, main - y - h), NSSize::new(w, h))
}

/// Lo que ocupan arriba la barra de menús y la muesca de la cámara, que taparían la pestaña.
pub fn top_gap(m: &Monitor) -> f32 {
    let Some(mtm) = MainThreadMarker::new() else { return 0.0 };
    let want = flipped(m.left as f64, m.top as f64, m.width as f64, m.height as f64);
    let Some(s) = NSScreen::screens(mtm).iter().find(|s| s.frame() == want) else { return 0.0 };
    let (all, free) = (s.frame(), s.visibleFrame());
    (all.origin.y + all.size.height - free.origin.y - free.size.height).max(s.safeAreaInsets().top) as f32
}

/// Pone la ventana de la app delante de las demás y en todos los escritorios, aunque se esté
/// usando otra app: mientras alguien quiere entrar o está dentro. Con `false`, como estaba.
///
/// Mientras tanto la app no sale en el Dock: macOS solo deja poner ventanas encima de otra app a
/// pantalla completa a los programas que no salen. Sin esto, ahí no se vería ni que hay alguien
/// dentro ni cómo cortar.
pub fn keep_in_front(on: bool) {
    static NOW: Mutex<bool> = Mutex::new(false);
    /// Lo que tarda macOS en enterarse de que ya no sale en el Dock. Lo que se pida antes no cuenta.
    const SETTLE: Duration = Duration::from_millis(400);
    if std::mem::replace(&mut *NOW.lock().unwrap(), on) == on {
        return;
    }
    with_window("Reflex Desk", move |mtm, w| {
        let app = NSApplication::sharedApplication(mtm);
        let everywhere = NSWindowCollectionBehavior::CanJoinAllSpaces | NSWindowCollectionBehavior::FullScreenAuxiliary;
        if on {
            app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);
            w.setLevel(3);
            if w.isMiniaturized() {
                w.deminiaturize(None);
            }
            w.orderFrontRegardless();
            std::thread::spawn(move || {
                std::thread::sleep(SETTLE);
                with_window("Reflex Desk", move |_, w| {
                    if *NOW.lock().unwrap() {
                        w.setCollectionBehavior((w.collectionBehavior() & !NSWindowCollectionBehavior::FullScreenPrimary) | everywhere);
                        w.orderFrontRegardless();
                    }
                });
            });
        } else {
            w.setCollectionBehavior((w.collectionBehavior() & !everywhere) | NSWindowCollectionBehavior::FullScreenPrimary);
            w.setLevel(0);
            app.setActivationPolicy(NSApplicationActivationPolicy::Regular);
        }
    });
}
