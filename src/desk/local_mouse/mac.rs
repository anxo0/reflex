//! El ratón de la persona en Mac: un `CGEventTap` que solo escucha, en su propio hilo.
//! Necesita el permiso de Accesibilidad, que se puede dar en plena sesión: se espera a él.

use std::cell::Cell;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::time::{Duration, Instant};

use anyhow::Result;
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopDefaultMode};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType};

use super::Activity;
use crate::input_inject::OURS;
use crate::logs::log;
use crate::mac::access;

/// Un temblor (una mesa que vibra) no es mover el ratón: tiene que recorrer estos puntos
/// en este tiempo.
const MIN_TRAVEL: i64 = 3;
const TRAVEL_TIME: Duration = Duration::from_millis(500);

struct Watched {
    activity: Arc<Activity>,
    /// Lo recorrido y desde cuándo.
    travel: Cell<(i64, i64, Option<Instant>)>,
    tap: AtomicPtr<CFMachPort>,
}

impl Watched {
    fn moved(&self, dx: i64, dy: i64, now: Instant) -> bool {
        let (x, y, since) = match self.travel.get() {
            (x, y, Some(t)) if now.saturating_duration_since(t) <= TRAVEL_TIME => (x + dx, y + dy, t),
            _ => (dx, dy, now),
        };
        let moved = x.abs().max(y.abs()) >= MIN_TRAVEL;
        self.travel.set(if moved { (0, 0, None) } else { (x, y, Some(since)) });
        moved
    }

    fn event(&self, kind: CGEventType, event: &CGEvent) {
        let field = |f| CGEvent::integer_value_field(Some(event), f);
        // Ni lo nuestro ni lo que mandan otros programas: solo el ratón de verdad.
        if field(CGEventField::EventSourceUserData) == OURS || field(CGEventField::EventSourceUnixProcessID) != 0 {
            return;
        }
        let used = match kind {
            CGEventType::MouseMoved => self.moved(field(CGEventField::MouseEventDeltaX), field(CGEventField::MouseEventDeltaY), Instant::now()),
            _ => true,
        };
        if used {
            self.activity.note();
        }
    }
}

/// Vigila el ratón de la persona mientras exista.
pub struct MouseWatch(Arc<AtomicBool>);

impl MouseWatch {
    pub fn start(activity: Arc<Activity>) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let s = stop.clone();
        std::thread::Builder::new().name("desk-raton".into()).spawn(move || {
            while !s.load(Ordering::Relaxed) {
                if access::accessibility() && watch(activity.clone(), &s).is_none() {
                    log("Ratón: macOS no deja vigilarlo, se vuelve a probar");
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        })?;
        Ok(Self(stop))
    }
}

impl Drop for MouseWatch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}

/// Escucha hasta que se pida parar o se quite el permiso. `None` si no se ha podido poner.
fn watch(activity: Arc<Activity>, stop: &AtomicBool) -> Option<()> {
    use CGEventType as T;
    let kinds = [T::MouseMoved, T::LeftMouseDown, T::RightMouseDown, T::OtherMouseDown, T::LeftMouseDragged, T::RightMouseDragged, T::OtherMouseDragged, T::ScrollWheel];
    let mask = kinds.iter().fold(0u64, |m, t| m | 1 << t.0);
    let watched = Watched { activity, travel: Cell::new((0, 0, None)), tap: AtomicPtr::default() };
    // SAFETY: `watched` vive hasta después de quitar el tap, y todo pasa en este hilo.
    unsafe {
        let port = CGEvent::tap_create(CGEventTapLocation::SessionEventTap, CGEventTapPlacement::HeadInsertEventTap, CGEventTapOptions::ListenOnly, mask, Some(heard), (&raw const watched) as *mut c_void)?;
        let source = CFMachPort::new_run_loop_source(None, Some(&port), 0)?;
        watched.tap.store(CFRetained::as_ptr(&port).as_ptr(), Ordering::Release);
        CFRunLoop::current()?.add_source(Some(&source), kCFRunLoopDefaultMode);
        while !stop.load(Ordering::Relaxed) && access::accessibility() {
            CFRunLoop::run_in_mode(kCFRunLoopDefaultMode, 0.25, false);
        }
        port.invalidate();
    }
    Some(())
}

unsafe extern "C-unwind" fn heard(_: CGEventTapProxy, kind: CGEventType, event: NonNull<CGEvent>, info: *mut c_void) -> *mut CGEvent {
    // SAFETY: es el `Watched` de `watch`, que sigue vivo mientras el tap exista.
    let w = unsafe { &*(info as *const Watched) };
    if kind == CGEventType::TapDisabledByTimeout || kind == CGEventType::TapDisabledByUserInput {
        // SAFETY: el puerto vive mientras el tap exista.
        if let Some(tap) = unsafe { w.tap.load(Ordering::Acquire).as_ref() } {
            CGEvent::tap_enable(tap, true);
        }
    } else {
        // SAFETY: macOS da un evento válido durante la llamada.
        w.event(kind, unsafe { event.as_ref() });
    }
    event.as_ptr()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_temblor_no_es_mover_el_raton() {
        let w = Watched { activity: Arc::default(), travel: Cell::new((0, 0, None)), tap: AtomicPtr::default() };
        let t = Instant::now();
        assert!(!w.moved(1, 0, t) && !w.moved(-1, 1, t) && !w.moved(1, 0, t));
        assert!(!w.moved(2, 0, t + TRAVEL_TIME * 2) && w.moved(1, 0, t + TRAVEL_TIME * 2));
        assert!(w.moved(0, -9, t + TRAVEL_TIME * 3));
    }
}
