//! Captura del teclado en Mac, solo mientras la ventana de la sesión está delante.
//!
//! Lo normal llega por las teclas que macOS le da a la propia app, y eso no necesita ningún
//! permiso. Los atajos que se queda macOS (Cmd+Tab, Cmd+Espacio) solo se pueden mandar
//! con el permiso de Accesibilidad: si está dado, se cogen antes con un `CGEventTap`.
//!
//! Nunca se registra qué tecla es.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result};
use block2::RcBlock;
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask};
use objc2_core_foundation::{CFMachPort, CFRetained, CFRunLoop, kCFRunLoopCommonModes};
use objc2_core_graphics::{CGEvent, CGEventField, CGEventTapLocation, CGEventTapOptions, CGEventTapPlacement, CGEventTapProxy, CGEventType};

use crate::input::InputEvent;
use crate::logs::log;
use crate::mac::access;
use crate::mac::keymap::{self, LEFT_ALT, LEFT_CTRL, PhysKey};

/// La app confirma en cada fotograma que sigue delante. Si se queda colgada o minimizada
/// deja de hacerlo, y el teclado tiene que volver a este Mac.
const ALIVE: Duration = Duration::from_secs(2);

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn KBGetLayoutType(keyboard: i16) -> u32;
}

const ISO: u32 = u32::from_be_bytes(*b"ISO ");

/// Lo que el otro PC tiene pulsado por nosotros.
#[derive(Default)]
struct Keys {
    pressed: HashSet<PhysKey>,
    /// Cmd+Tab va como Alt+Tab hasta que se suelta Command.
    switching: bool,
}

impl Keys {
    /// Una tecla del Mac. Devuelve lo que hay que mandar, o `None` si no es nuestra.
    fn key(&mut self, code: u16, iso: bool, down: bool) -> Option<Vec<(PhysKey, bool)>> {
        let key = keymap::to_scan(code, iso)?;
        let mut out = Vec::new();
        if down {
            if code == keymap::TAB && !self.switching && self.pressed.remove(&LEFT_CTRL) {
                self.switching = true;
                out.push((LEFT_CTRL, false));
                self.pressed.insert(LEFT_ALT);
                out.push((LEFT_ALT, true));
            }
            self.pressed.insert(key);
            out.push((key, true));
        } else if code == keymap::LEFT_COMMAND && self.switching {
            self.switching = false;
            if self.pressed.remove(&LEFT_ALT) {
                out.push((LEFT_ALT, false));
            }
        } else if self.pressed.remove(&key) {
            out.push((key, false));
        } else {
            return None;
        }
        Some(out)
    }
}

struct Shared {
    active: AtomicBool,
    alive: Mutex<Instant>,
    keys: Mutex<Keys>,
    sink: Box<dyn Fn(InputEvent) + Send + Sync>,
    /// El `CGEventTap`, para volver a ponerlo si macOS lo quita por lento.
    tap: AtomicPtr<CFMachPort>,
}

impl Shared {
    fn capturing(&self) -> bool {
        self.active.load(Ordering::Acquire) && self.alive.lock().unwrap().elapsed() < ALIVE
    }

    fn send(&self, (sc, extended): PhysKey, down: bool) {
        (self.sink)(InputEvent::Key { sc, extended, down });
    }

    fn release_pressed(&self) {
        // Se manda con el conjunto cogido: así una repetición no se cuela después.
        let mut keys = self.keys.lock().unwrap();
        keys.switching = false;
        keys.pressed.drain().for_each(|k| self.send(k, false));
    }

    /// `true` si la tecla es para el otro PC y no debe seguir en este Mac.
    fn event(&self, kind: CGEventType, code: u16, flags: u64, keyboard: i64, from_tap: bool) -> bool {
        if !self.capturing() {
            return false;
        }
        // SAFETY: solo consulta una tabla de tipos de teclado.
        let iso = unsafe { KBGetLayoutType(keyboard as i16) } == ISO;
        let mut keys = self.keys.lock().unwrap();
        // Bloq Mayús avisa una vez por pulsación: se manda entera.
        let steps: &[bool] = match kind {
            // macOS no le cuenta a la app que se suelta una tecla con Command pulsado: se
            // suelta ya, o en el otro PC se quedaría puesta.
            CGEventType::KeyDown if !from_tap && flags & keymap::COMMAND_FLAG != 0 => &[true, false],
            CGEventType::KeyDown => &[true],
            CGEventType::KeyUp => &[false],
            CGEventType::FlagsChanged if code == keymap::CAPS_LOCK => &[true, false],
            CGEventType::FlagsChanged => match keymap::modifier_down(code, flags) {
                Some(true) => &[true],
                Some(false) => &[false],
                None => return false,
            },
            _ => return false,
        };
        let mut ours = false;
        for &down in steps {
            for (key, down) in keys.key(code, iso, down).into_iter().flatten() {
                self.send(key, down);
                ours = true;
            }
        }
        // Una tecla que no existe en un PC tampoco debe hacer nada aquí.
        ours || kind == CGEventType::KeyDown
    }

    fn cg_event(&self, kind: CGEventType, event: &CGEvent, from_tap: bool) -> bool {
        let field = |f| CGEvent::integer_value_field(Some(event), f);
        self.event(kind, field(CGEventField::KeyboardEventKeycode) as u16, CGEvent::flags(Some(event)).0, field(CGEventField::KeyboardEventKeyboardType), from_tap)
    }
}

/// Captura en marcha. Al soltarla se sueltan en el otro PC las teclas pulsadas.
pub struct KeyboardCapture {
    shared: Arc<Shared>,
    monitor: Retained<AnyObject>,
    tap: RefCell<Option<Tap>>,
    /// Cuándo se miró por última vez si ya está el permiso.
    checked: Cell<Option<Instant>>,
}

impl KeyboardCapture {
    /// Empieza desactivada. Hay que llamarla desde el hilo de la ventana.
    pub fn start(sink: impl Fn(InputEvent) + Send + Sync + 'static) -> Result<Self> {
        let shared = Arc::new(Shared { active: AtomicBool::new(false), alive: Mutex::new(Instant::now()), keys: Mutex::default(), sink: Box::new(sink), tap: AtomicPtr::default() });
        let s = shared.clone();
        let block = RcBlock::new(move |event: NonNull<NSEvent>| -> *mut NSEvent {
            // SAFETY: macOS da un evento válido durante la llamada.
            let ours = unsafe { event.as_ref() }.CGEvent().is_some_and(|e| s.cg_event(CGEvent::r#type(Some(&e)), &e, false));
            if ours { std::ptr::null_mut() } else { event.as_ptr() }
        });
        let mask = NSEventMask::KeyDown | NSEventMask::KeyUp | NSEventMask::FlagsChanged;
        // SAFETY: el bloque devuelve el mismo evento o nada.
        let monitor = unsafe { NSEvent::addLocalMonitorForEventsMatchingMask_handler(mask, &block) }.context("macOS no deja leer el teclado de la app")?;
        Ok(Self { shared, monitor, tap: RefCell::new(None), checked: Cell::new(None) })
    }

    /// Activa o desactiva la captura. Al desactivar se sueltan las teclas pulsadas.
    pub fn set_active(&self, on: bool) {
        // Al abrirse, la ventana aún no sabe si está delante: se le pregunta a macOS. Si
        // no, se quedaría con lo que se escribe en otra app.
        let on = on && MainThreadMarker::new().is_some_and(|m| NSApplication::sharedApplication(m).isActive());
        *self.shared.alive.lock().unwrap() = Instant::now();
        let was = self.shared.active.swap(on, Ordering::AcqRel);
        if was != on {
            log(format!("Teclado: captura {}", if on { "activa" } else { "parada" }));
            if let Some(t) = &*self.tap.borrow() {
                CGEvent::tap_enable(&t.port.0, on);
            }
        }
        if was && !on {
            self.shared.release_pressed();
        }
        if on {
            self.start_tap();
        }
    }

    /// Pone el `CGEventTap` si ya está el permiso. Se puede dar en plena sesión.
    fn start_tap(&self) {
        if self.tap.borrow().is_some() || self.checked.get().is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        self.checked.set(Some(Instant::now()));
        if !access::accessibility() {
            return;
        }
        match Tap::start(self.shared.clone()) {
            Ok(t) => {
                log("Teclado: también los atajos de macOS");
                *self.tap.borrow_mut() = Some(t);
            }
            Err(e) => log(format!("Teclado: sin los atajos de macOS ({e:#})")),
        }
    }

    pub fn is_active(&self) -> bool {
        self.shared.active.load(Ordering::Acquire)
    }
}

impl Drop for KeyboardCapture {
    fn drop(&mut self) {
        self.shared.active.store(false, Ordering::Release);
        // SAFETY: es el que devolvió `addLocalMonitor...`.
        unsafe { NSEvent::removeMonitor(&self.monitor) };
        self.tap.take();
        self.shared.release_pressed();
    }
}

/// Un objeto de CoreFoundation que se usa desde otro hilo.
struct Shareable<T>(T);
// SAFETY: `CFMachPort` y `CFRunLoop` se pueden usar desde cualquier hilo.
unsafe impl Send for Shareable<CFRetained<CFMachPort>> {}
unsafe impl Send for Shareable<CFRetained<CFRunLoop>> {}

/// El `CGEventTap`, en su propio hilo: en el de la ventana, un fotograma lento pararía el
/// teclado de todo el Mac.
struct Tap {
    port: Shareable<CFRetained<CFMachPort>>,
    run_loop: Shareable<CFRetained<CFRunLoop>>,
    thread: Option<JoinHandle<()>>,
}

impl Tap {
    fn start(shared: Arc<Shared>) -> Result<Self> {
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::Builder::new().name("desk-atajos".into()).spawn(move || {
            let mask = [CGEventType::KeyDown, CGEventType::KeyUp, CGEventType::FlagsChanged].iter().fold(0u64, |m, t| m | 1 << t.0);
            // SAFETY: `shared` vive en este hilo hasta después de quitar el tap.
            let port = unsafe { CGEvent::tap_create(CGEventTapLocation::SessionEventTap, CGEventTapPlacement::HeadInsertEventTap, CGEventTapOptions::Default, mask, Some(tapped), Arc::as_ptr(&shared) as *mut c_void) };
            let (Some(port), Some(run_loop)) = (port, CFRunLoop::current()) else { return };
            let Some(source) = CFMachPort::new_run_loop_source(None, Some(&port), 0) else { return };
            // SAFETY: es una constante del sistema.
            run_loop.add_source(Some(&source), unsafe { kCFRunLoopCommonModes });
            shared.tap.store(CFRetained::as_ptr(&port).as_ptr(), Ordering::Release);
            if tx.send((Shareable(port.clone()), Shareable(run_loop))).is_ok() {
                CFRunLoop::run();
            }
            shared.tap.store(std::ptr::null_mut(), Ordering::Release);
            port.invalidate();
        })?;
        let (port, run_loop) = rx.recv().context("macOS no ha dejado")?;
        Ok(Self { port, run_loop, thread: Some(thread) })
    }
}

impl Drop for Tap {
    fn drop(&mut self) {
        CGEvent::tap_enable(&self.port.0, false);
        // Si el hilo aún no había entrado en su bucle, `stop` no haría nada: se repite.
        while self.thread.as_ref().is_some_and(|t| !t.is_finished()) {
            self.run_loop.0.stop();
            std::thread::sleep(Duration::from_millis(1));
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

unsafe extern "C-unwind" fn tapped(_: CGEventTapProxy, kind: CGEventType, event: NonNull<CGEvent>, user: *mut c_void) -> *mut CGEvent {
    // SAFETY: es el `Shared` del hilo del tap, que vive más que él.
    let shared = unsafe { &*(user as *const Shared) };
    if matches!(kind, CGEventType::TapDisabledByTimeout | CGEventType::TapDisabledByUserInput) {
        // Se ha podido perder alguna tecla soltada.
        shared.release_pressed();
        // SAFETY: el puerto sigue vivo mientras corre su hilo, que es este.
        if let Some(port) = unsafe { shared.tap.load(Ordering::Acquire).as_ref() }.filter(|_| shared.capturing()) {
            CGEvent::tap_enable(port, true);
        }
        return event.as_ptr();
    }
    // SAFETY: macOS da un evento válido durante la llamada.
    if shared.cg_event(kind, unsafe { event.as_ref() }, true) { std::ptr::null_mut() } else { event.as_ptr() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const C: PhysKey = (0x2E, false);
    const TAB: PhysKey = (0x0F, false);

    #[test]
    fn cmd_c_es_ctrl_c() {
        let mut k = Keys::default();
        assert_eq!(k.key(0x37, true, true), Some(vec![(LEFT_CTRL, true)]));
        assert_eq!(k.key(0x08, true, true), Some(vec![(C, true)]));
        assert_eq!(k.key(0x08, true, false), Some(vec![(C, false)]));
        assert_eq!(k.key(0x37, true, false), Some(vec![(LEFT_CTRL, false)]));
        assert!(k.pressed.is_empty());
        // Soltar algo que no se mandó no es nuestro.
        assert_eq!(k.key(0x08, true, false), None);
    }

    /// Lo que se manda, tecla a tecla, con la captura puesta.
    fn sent(events: &[(CGEventType, u16, u64)], from_tap: bool) -> Vec<(PhysKey, bool)> {
        let out = Arc::new(Mutex::new(Vec::new()));
        let o = out.clone();
        let sink = move |e| {
            if let InputEvent::Key { sc, extended, down } = e {
                o.lock().unwrap().push(((sc, extended), down));
            }
        };
        let s = Shared { active: AtomicBool::new(true), alive: Mutex::new(Instant::now()), keys: Mutex::default(), sink: Box::new(sink), tap: AtomicPtr::default() };
        events.iter().for_each(|&(kind, code, flags)| assert!(s.event(kind, code, flags, 0, from_tap)));
        out.lock().unwrap().clone()
    }

    #[test]
    fn con_command_la_tecla_se_suelta_ya() {
        let cmd = keymap::COMMAND_FLAG | 0x08;
        let keys = [(CGEventType::FlagsChanged, 0x37, cmd), (CGEventType::KeyDown, 0x08, cmd), (CGEventType::FlagsChanged, 0x37, 0)];
        assert_eq!(sent(&keys, false), [(LEFT_CTRL, true), (C, true), (C, false), (LEFT_CTRL, false)]);
        // Con el permiso sí llega cuándo se suelta.
        assert_eq!(sent(&keys, true), [(LEFT_CTRL, true), (C, true), (LEFT_CTRL, false)]);
    }

    #[test]
    fn cmd_tab_es_alt_tab() {
        let mut k = Keys::default();
        k.key(0x37, true, true);
        assert_eq!(k.key(0x30, true, true), Some(vec![(LEFT_CTRL, false), (LEFT_ALT, true), (TAB, true)]));
        assert_eq!(k.key(0x30, true, false), Some(vec![(TAB, false)]));
        // El segundo Tab ya va con Alt.
        assert_eq!(k.key(0x30, true, true), Some(vec![(TAB, true)]));
        k.key(0x30, true, false);
        assert_eq!(k.key(0x37, true, false), Some(vec![(LEFT_ALT, false)]));
        assert!(k.pressed.is_empty() && !k.switching);
    }
}
