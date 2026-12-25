//! Captura del teclado en Linux: se escucha el teclado de Wayland sobre la ventana de la
//! app, por la misma conexión que ya tiene abierta, pero en una cola aparte. Así sale la
//! tecla física exacta (egui no dice todas, por ejemplo la Ñ).
//!
//! Los atajos del escritorio (Super, Alt+Tab) se le piden con
//! `keyboard-shortcuts-inhibit`: la primera vez el escritorio pregunta a la persona, que
//! puede recuperarlos cuando quiera. Si dice que no, todo lo demás funciona igual.
//!
//! Si el otro PC prefiere que esos atajos actúen aquí, no se piden y se los queda el
//! escritorio. De Alt+Tab solo se ve Alt y que la ventana pierde el teclado.

use std::collections::HashSet;
use std::os::fd::AsRawFd as _;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};
use raw_window_handle::{HasDisplayHandle as _, HasWindowHandle as _, RawDisplayHandle, RawWindowHandle};
use wayland_client::backend::{Backend, ObjectId, WaylandError};
use wayland_client::protocol::{wl_keyboard, wl_registry, wl_seat, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy as _, QueueHandle, WEnum, delegate_noop};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{zwp_keyboard_shortcuts_inhibit_manager_v1 as manager, zwp_keyboard_shortcuts_inhibitor_v1 as inhibitor};

use super::{PhysKey, Route, is_modifier, route};
use crate::input::InputEvent;
use crate::linux::keymap::from_evdev;
use crate::logs::log;

/// La conexión y la ventana de la app (punteros de Wayland), que viven lo que la app.
static WINDOW: Mutex<Option<(usize, usize)>> = Mutex::new(None);

/// Apunta la ventana de la app para poder leer su teclado.
pub fn attach_window(cc: &eframe::CreationContext<'_>) {
    let (Ok(d), Ok(w)) = (cc.display_handle(), cc.window_handle()) else { return };
    match (d.as_raw(), w.as_raw()) {
        (RawDisplayHandle::Wayland(d), RawWindowHandle::Wayland(w)) => *WINDOW.lock().unwrap() = Some((d.display.as_ptr() as usize, w.surface.as_ptr() as usize)),
        _ => log("Teclado: la ventana no es de Wayland"),
    }
}

/// La conexión y la ventana apuntadas con [`attach_window`].
pub fn window() -> Option<(usize, usize)> {
    *WINDOW.lock().unwrap()
}

struct Shared {
    active: AtomicBool,
    stop: AtomicBool,
    /// Lo que el otro PC tiene pulsado por nosotros.
    pressed: Mutex<HashSet<PhysKey>>,
    /// Los atajos del sistema (Super, Alt+Tab, Ctrl+Esc) van al otro PC.
    system: AtomicBool,
    sink: Box<dyn Fn(InputEvent) + Send + Sync>,
}

impl Shared {
    fn send(&self, (sc, extended): PhysKey, down: bool) {
        (self.sink)(InputEvent::Key { sc, extended, down });
    }

    /// Manda soltar todas las teclas que el otro PC tiene pulsadas por nosotros.
    fn release_pressed(&self) {
        // Se manda con el conjunto cogido: así una repetición no se cuela después.
        self.release(&mut self.pressed.lock().unwrap());
    }

    fn release(&self, keys: &mut HashSet<PhysKey>) {
        // Soltar Alt o Super sin haber pulsado nada más abriría el menú de la ventana o el
        // de inicio: un Ctrl en medio lo evita. Pasa siempre que el escritorio se queda el
        // Tab de Alt+Tab.
        const CTRL: PhysKey = (0x1D, false);
        if keys.iter().any(|k| matches!(k.0, 0x38 | 0x5B | 0x5C)) && !keys.contains(&CTRL) {
            self.send(CTRL, true);
            self.send(CTRL, false);
        }
        keys.drain().for_each(|k| self.send(k, false));
    }

    /// Decide si la pulsación de `key` va al otro PC. Si se queda aquí, lo apunta en `kept`.
    /// `sent` es lo que hay en `pressed`.
    fn goes_away(&self, sent: &mut HashSet<PhysKey>, kept: &mut HashSet<PhysKey>, super_down: bool, key: PhysKey) -> bool {
        let system = self.system.load(Ordering::Acquire);
        let r = if !system && super_down { Route::Local } else { route(system, sent, kept, key) };
        if r == Route::HandOver {
            kept.extend(sent.iter().copied().filter(|k| is_modifier(*k)));
            self.release(sent);
        }
        if r != Route::Remote && is_modifier(key) {
            kept.insert(key);
        }
        r == Route::Remote
    }
}

/// Lectura del teclado en marcha. Al soltarla se sueltan en el otro PC las teclas pulsadas.
pub struct KeyboardCapture {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl KeyboardCapture {
    /// Empieza desactivada.
    pub fn start(sink: impl Fn(InputEvent) + Send + Sync + 'static) -> Result<Self> {
        let Some(window) = *WINDOW.lock().unwrap() else { bail!("hace falta una sesión de Wayland") };
        let shared = Arc::new(Shared { active: AtomicBool::new(false), stop: AtomicBool::new(false), pressed: Mutex::new(HashSet::new()), system: AtomicBool::new(true), sink: Box::new(sink) });
        let s = shared.clone();
        let thread = std::thread::Builder::new().name("desk-teclado".into()).spawn(move || {
            if let Err(e) = listen(window, &s) {
                log(format!("Teclado: {e:#}"));
            }
            s.release_pressed();
        })?;
        Ok(Self { shared, thread: Some(thread) })
    }

    /// Activa o desactiva la captura. Al desactivar se sueltan las teclas pulsadas.
    pub fn set_active(&self, on: bool) {
        let was = self.shared.active.swap(on, Ordering::AcqRel);
        if was != on {
            log(format!("Teclado: captura {}", if on { "activa" } else { "parada" }));
        }
        if was && !on {
            self.shared.release_pressed();
        }
    }

    /// Si los atajos del sistema van al otro PC o se quedan aquí. Al cambiar se suelta lo
    /// pulsado. Se puede llamar en cada fotograma.
    pub fn set_system(&self, on: bool) {
        if self.shared.system.swap(on, Ordering::AcqRel) != on {
            log(format!("Teclado: los atajos del sistema actúan en {}", if on { "el otro PC" } else { "este PC" }));
            self.shared.release_pressed();
        }
    }

    pub fn is_active(&self) -> bool {
        self.shared.active.load(Ordering::Acquire)
    }
}

impl Drop for KeyboardCapture {
    fn drop(&mut self) {
        self.shared.active.store(false, Ordering::Release);
        self.shared.stop.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// El bit de Super en los modificadores de Wayland (Mod4).
const SUPER: u32 = 1 << 6;

struct Keys {
    shared: Arc<Shared>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    manager: Option<manager::ZwpKeyboardShortcutsInhibitManagerV1>,
    inhibitor: Option<inhibitor::ZwpKeyboardShortcutsInhibitorV1>,
    surface: wl_surface::WlSurface,
    focused: bool,
    /// Desde cuándo no hacen falta los atajos teniendo la ventana delante.
    idle: Option<Instant>,
    /// Repeticiones por segundo y espera antes de la primera.
    repeat: (u32, Duration),
    /// La última tecla pulsada, que se repite mientras se mantiene, y cuándo toca.
    held: Option<(PhysKey, Instant)>,
    /// Modificadores pulsados que se han quedado en este PC.
    kept: HashSet<PhysKey>,
    /// Super está pulsada, según el escritorio. Al volver a la ventana es lo único que lo
    /// dice: GNOME no cuenta qué teclas siguen pulsadas.
    super_down: bool,
}

fn listen((display, surface): (usize, usize), shared: &Arc<Shared>) -> Result<()> {
    // La conexión y la ventana son las de la app, que no se cierran antes que ella.
    let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(display as *mut _) });
    let id = unsafe { ObjectId::from_ptr(wl_surface::WlSurface::interface(), surface as *mut _) }.context("ventana no válida")?;
    let surface = wl_surface::WlSurface::from_id(&conn, id).context("ventana no válida")?;
    let mut queue = conn.new_event_queue::<Keys>();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut keys = Keys { shared: shared.clone(), seat: None, keyboard: None, manager: None, inhibitor: None, surface, focused: false, idle: None, repeat: (25, Duration::from_millis(600)), held: None, kept: HashSet::new(), super_down: false };
    queue.roundtrip(&mut keys)?;
    queue.roundtrip(&mut keys)?;
    if keys.keyboard.is_none() {
        bail!("no hay teclado");
    }
    if keys.manager.is_none() {
        log("Teclado: este escritorio no cede sus atajos");
    }
    while !shared.stop.load(Ordering::Acquire) {
        keys.step(&qh);
        queue.dispatch_pending(&mut keys)?;
        match queue.flush() {
            Ok(()) => {}
            Err(WaylandError::Io(e)) if e.kind() == std::io::ErrorKind::WouldBlock => {}
            Err(e) => return Err(e.into()),
        }
        let Some(guard) = queue.prepare_read() else { continue };
        let wait = keys.held.map_or(Duration::from_millis(40), |(_, at)| at.saturating_duration_since(Instant::now()).min(Duration::from_millis(40)));
        let mut p = libc::pollfd { fd: guard.connection_fd().as_raw_fd(), events: libc::POLLIN, revents: 0 };
        let ready = unsafe { libc::poll(&mut p, 1, wait.as_millis() as i32) };
        if ready > 0 {
            // Otro hilo pudo leer antes: no es un fallo.
            let _ = guard.read();
        }
    }
    if let Some(i) = keys.inhibitor.take() {
        i.destroy();
    }
    if let Some(k) = keys.keyboard.take().filter(|k| k.version() >= 3) {
        k.release();
    }
    let _ = conn.flush();
    Ok(())
}

impl Keys {
    fn capturing(&self) -> bool {
        self.focused && self.shared.active.load(Ordering::Acquire)
    }

    /// La ventana ya no recibe el teclado: aquí no se verá soltar nada.
    fn unfocus(&mut self) {
        self.focused = false;
        self.held = None;
        self.kept.clear();
        self.super_down = false;
        self.shared.release_pressed();
    }

    /// Lo que toca en cada vuelta: ceder o devolver los atajos y repetir la tecla.
    fn step(&mut self, qh: &QueueHandle<Self>) {
        let on = self.capturing();
        let system = self.shared.system.load(Ordering::Acquire);
        if !system {
            if let Some(i) = self.inhibitor.take() {
                i.destroy();
            }
        }
        if on && system && self.inhibitor.is_none() {
            if let (Some(m), Some(s)) = (&self.manager, &self.seat) {
                self.inhibitor = Some(m.inhibit_shortcuts(&self.surface, s, qh, ()));
            }
        }
        if on {
            self.idle = None;
        } else {
            self.held = None;
            // Sin la ventana delante el escritorio ya recupera sus atajos. No se retira la
            // petición: el aviso que saca quita el foco, y al volver se pediría otra vez.
            let since = self.focused.then(|| *self.idle.get_or_insert_with(Instant::now));
            self.idle = since;
            if since.is_some_and(|t| t.elapsed() > Duration::from_secs(1)) {
                if let Some(i) = self.inhibitor.take() {
                    i.destroy();
                }
            }
        }
        if let Some((key, at)) = self.held.filter(|(_, at)| Instant::now() >= *at) {
            // Windows no repite por su cuenta las teclas que le llegan de fuera.
            let pressed = self.shared.pressed.lock().unwrap();
            if !pressed.contains(&key) {
                self.held = None;
                return;
            }
            self.shared.send(key, true);
            drop(pressed);
            self.held = Some((key, at + Duration::from_secs(1) / self.repeat.0.max(1)));
        }
    }

    fn key(&mut self, code: u32, down: bool) {
        let Some(key) = from_evdev(code) else { return };
        if down {
            let shared = self.shared.clone();
            let mut sent = shared.pressed.lock().unwrap();
            // Se mira con el conjunto cogido: si cambia ahora, lo que se mande se soltará.
            if self.capturing() && shared.goes_away(&mut sent, &mut self.kept, self.super_down, key) {
                sent.insert(key);
                shared.send(key, true);
                self.held = (self.repeat.0 > 0).then(|| (key, Instant::now() + self.repeat.1));
            }
            return;
        }
        if self.held.is_some_and(|(k, _)| k == key) {
            self.held = None;
        }
        self.kept.remove(&key);
        // Solo se suelta lo que se mandó pulsar.
        if self.shared.pressed.lock().unwrap().remove(&key) {
            self.shared.send(key, false);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for Keys {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        let wl_registry::Event::Global { name, interface, version } = e else { return };
        if interface == wl_seat::WlSeat::interface().name && s.seat.is_none() {
            s.seat = Some(r.bind(name, version.min(7), qh, ()));
        } else if interface == manager::ZwpKeyboardShortcutsInhibitManagerV1::interface().name {
            s.manager = Some(r.bind(name, 1, qh, ()));
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for Keys {
    fn event(s: &mut Self, seat: &wl_seat::WlSeat, e: wl_seat::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(c) } = e {
            if c.contains(wl_seat::Capability::Keyboard) && s.keyboard.is_none() {
                s.keyboard = Some(seat.get_keyboard(qh, ()));
            } else if !c.contains(wl_seat::Capability::Keyboard) {
                // Desenchufado: al volver hay que pedirlo otra vez.
                if let Some(k) = s.keyboard.take().filter(|k| k.version() >= 3) {
                    k.release();
                }
                s.unfocus();
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for Keys {
    fn event(s: &mut Self, _: &wl_keyboard::WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            wl_keyboard::Event::Enter { surface, .. } => s.focused = surface == s.surface,
            wl_keyboard::Event::Leave { .. } => s.unfocus(),
            wl_keyboard::Event::Modifiers { mods_depressed, .. } => s.super_down = mods_depressed & SUPER != 0,
            wl_keyboard::Event::Key { key, state: WEnum::Value(state), .. } => s.key(key, state == wl_keyboard::KeyState::Pressed),
            wl_keyboard::Event::RepeatInfo { rate, delay } => s.repeat = (rate.max(0) as u32, Duration::from_millis(delay.max(0) as u64)),
            _ => {}
        }
    }
}

delegate_noop!(Keys: ignore manager::ZwpKeyboardShortcutsInhibitManagerV1);
delegate_noop!(Keys: ignore inhibitor::ZwpKeyboardShortcutsInhibitorV1);

#[cfg(test)]
mod tests {
    use super::*;

    const CTRL: PhysKey = (0x1D, false);
    const ALT: PhysKey = (0x38, false);
    const SUPER_L: PhysKey = (0x5B, true);
    const TAB: PhysKey = (0x0F, false);
    const ESC: PhysKey = (0x01, false);
    const A: PhysKey = (0x1E, false);

    type Sent = Arc<Mutex<Vec<(PhysKey, bool)>>>;

    fn shared(system: bool) -> (Shared, Sent) {
        let sent = Sent::default();
        let s = sent.clone();
        let sink = Box::new(move |e| {
            if let InputEvent::Key { sc, extended, down } = e {
                s.lock().unwrap().push(((sc, extended), down));
            }
        });
        (Shared { active: AtomicBool::new(true), stop: AtomicBool::new(false), pressed: Mutex::default(), system: AtomicBool::new(system), sink }, sent)
    }

    /// Lo que hace `Keys::key` con una pulsación.
    fn press(s: &Shared, kept: &mut HashSet<PhysKey>, super_down: bool, key: PhysKey) -> bool {
        let mut p = s.pressed.lock().unwrap();
        let away = s.goes_away(&mut p, kept, super_down, key);
        if away {
            p.insert(key);
            s.send(key, true);
        }
        away
    }

    /// El escritorio se queda Tab: solo se ve que la ventana pierde el teclado.
    #[test]
    fn alt_tab_no_deja_alt_pulsado_ni_abre_el_menu() {
        let (s, sent) = shared(false);
        assert!(press(&s, &mut HashSet::new(), false, ALT));
        s.release_pressed();
        assert_eq!(*sent.lock().unwrap(), [(ALT, true), (CTRL, true), (CTRL, false), (ALT, false)]);
        assert!(s.pressed.lock().unwrap().is_empty());
    }

    /// Un escritorio que no se queda el atajo: llega entero y tampoco se manda.
    #[test]
    fn los_atajos_del_sistema_se_quedan_aqui() {
        for (first, second) in [(ALT, TAB), (ALT, ESC), (CTRL, ESC)] {
            let ((s, sent), mut kept) = (shared(false), HashSet::new());
            assert!(press(&s, &mut kept, false, first));
            assert!(!press(&s, &mut kept, false, second));
            assert_eq!(sent.lock().unwrap().last(), Some(&(first, false)));
            assert!(sent.lock().unwrap().iter().all(|(k, _)| *k != second));
            assert!(kept.contains(&first) && s.pressed.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn super_y_lo_que_se_pulse_con_ella_se_queda_aqui() {
        let ((s, sent), mut kept) = (shared(false), HashSet::new());
        assert!(!press(&s, &mut kept, false, SUPER_L) && !press(&s, &mut kept, true, A));
        // Al volver a la ventana con Super aún pulsada no hay nada apuntado.
        kept.clear();
        assert!(!press(&s, &mut kept, true, A));
        assert!(sent.lock().unwrap().is_empty());
        assert!(press(&s, &mut kept, false, A));
    }

    #[test]
    fn encendido_va_todo_al_otro_pc() {
        let ((s, _), mut kept) = (shared(true), HashSet::new());
        for (key, super_down) in [(SUPER_L, false), (A, true), (ALT, true), (TAB, true), (CTRL, true), (ESC, true)] {
            assert!(press(&s, &mut kept, super_down, key));
        }
        assert!(kept.is_empty());
    }

    /// Se cambia con teclas pulsadas: se sueltan allí y no vuelven a mandarse.
    #[test]
    fn cambiar_a_mitad_suelta_lo_pulsado() {
        let ((s, sent), mut kept) = (shared(true), HashSet::new());
        let c = KeyboardCapture { shared: Arc::new(s), thread: None };
        assert!(press(&c.shared, &mut kept, false, SUPER_L) && press(&c.shared, &mut kept, true, A));
        c.set_system(false);
        c.set_system(false);
        let got = sent.lock().unwrap().clone();
        assert!(c.shared.pressed.lock().unwrap().is_empty());
        for k in [SUPER_L, A, CTRL] {
            assert_eq!(got.iter().filter(|e| **e == (k, false)).count(), 1);
        }
        assert!(!press(&c.shared, &mut kept, true, A));
        // Con Ctrl ya pulsado no hace falta otro.
        let (s, sent) = shared(true);
        assert!(press(&s, &mut kept, false, CTRL) && press(&s, &mut kept, false, ALT));
        s.release_pressed();
        assert_eq!(sent.lock().unwrap().len(), 4);
    }
}
