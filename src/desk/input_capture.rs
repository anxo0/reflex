//! Captura de ratón y teclado en el PC que ayuda.
//!
//! Teclado: gancho `WH_KEYBOARD_LL` en un hilo propio con su bucle de mensajes. Nunca
//! en el hilo de egui: si un fotograma tarda más que `LowLevelHooksTimeout`, Windows
//! quita el gancho sin avisar. Así Win, Alt+Tab, Ctrl+Esc y compañía llegan al otro PC
//! en vez de actuar en este. Solo captura mientras está activo (la app lo activa cuando
//! la ventana de la sesión tiene el foco y el puntero está sobre la imagen); mientras
//! tanto las teclas se tragan y no llegan a este PC. Al desactivarse se mandan soltar
//! las teclas que seguían pulsadas.
//!
//! Ratón: lo da egui. `PointerTranslator` convierte los eventos de puntero del
//! fotograma (posición sobre el rectángulo de la imagen, botones, rueda) a `InputEvent`.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{anyhow, Result};
use eframe::egui;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE,
    WH_KEYBOARD_LL, WM_QUIT,
};

use super::input::{vk_is_extended, InputEvent, MouseButton};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{MapVirtualKeyW, MAPVK_VK_TO_VSC_EX};

/// Función que recibe cada evento capturado. Se llama desde el hilo del gancho y desde
/// el que llame a `set_active`, así que debe ser rápida (por ejemplo, `RtcSession::send`
/// o meterlo en un canal) y poder usarse desde varios hilos.
pub type InputSink = Box<dyn Fn(InputEvent) + Send + Sync + 'static>;

/// Tecla física: código de escaneo y si es extendida.
type PhysKey = (u16, bool);

struct Shared {
    active: AtomicBool,
    /// Ventana de la sesión (HWND como entero). 0: no se comprueba el primer plano.
    window: AtomicIsize,
    /// Teclas cuya pulsación nos hemos tragado y mandado al otro PC.
    pressed: Mutex<HashSet<PhysKey>>,
    sink: InputSink,
}

impl Shared {
    fn capturing(&self) -> bool {
        if !self.active.load(Ordering::Acquire) {
            return false;
        }
        let w = self.window.load(Ordering::Acquire);
        let fg = unsafe { GetForegroundWindow() };
        if w != 0 {
            return fg as isize == w;
        }
        // Solo si la ventana de delante es nuestra: si la app tarda un fotograma en
        // desactivar, las teclas de otra ventana no se pierden.
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(fg, &mut pid) };
        pid == std::process::id()
    }

    /// Manda soltar todas las teclas que el otro PC tiene pulsadas por nosotros.
    fn release_pressed(&self) {
        let keys: Vec<PhysKey> = self.pressed.lock().unwrap().drain().collect();
        for (sc, extended) in keys {
            (self.sink)(InputEvent::Key { sc, extended, down: false });
        }
    }
}

/// Estado que lee el gancho (es una función sin contexto, así que va en un global).
/// Solo puede haber una captura a la vez.
static HOOK: Mutex<Option<Arc<Shared>>> = Mutex::new(None);

/// Gancho de teclado de bajo nivel en marcha. Al soltarlo se quita el gancho y se
/// sueltan en el otro PC las teclas pulsadas.
pub struct KeyboardCapture {
    shared: Arc<Shared>,
    thread_id: u32,
    thread: Option<JoinHandle<()>>,
}

impl KeyboardCapture {
    /// Pone el gancho en su hilo. Empieza desactivado.
    pub fn start(sink: impl Fn(InputEvent) + Send + Sync + 'static) -> Result<Self> {
        let shared = Arc::new(Shared {
            active: AtomicBool::new(false),
            window: AtomicIsize::new(0),
            pressed: Mutex::new(HashSet::new()),
            sink: Box::new(sink),
        });
        {
            let mut slot = HOOK.lock().unwrap();
            if slot.is_some() {
                return Err(anyhow!("ya hay una captura de teclado en marcha"));
            }
            *slot = Some(shared.clone());
        }
        let (tx, rx) = std::sync::mpsc::channel::<Result<u32>>();
        let thread = std::thread::Builder::new().name("desk-teclado".into()).spawn(move || hook_thread(tx));
        let thread = match thread {
            Ok(t) => t,
            Err(e) => {
                *HOOK.lock().unwrap() = None;
                return Err(e.into());
            }
        };
        match rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self { shared, thread_id, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                *HOOK.lock().unwrap() = None;
                Err(e)
            }
            Err(_) => {
                *HOOK.lock().unwrap() = None;
                Err(anyhow!("el hilo del teclado terminó antes de tiempo"))
            }
        }
    }

    /// Activa o desactiva la captura. Al desactivar se mandan soltar las teclas que
    /// seguían pulsadas. Se puede llamar en cada fotograma: si no cambia, no hace nada.
    pub fn set_active(&self, on: bool) {
        let was = self.shared.active.swap(on, Ordering::AcqRel);
        if was != on {
            crate::logs::log(format!("Teclado: captura {}", if on { "activa" } else { "parada" }));
        }
        if was && !on {
            self.shared.release_pressed();
        }
    }

    pub fn is_active(&self) -> bool {
        self.shared.active.load(Ordering::Acquire)
    }

    /// Ventana de la sesión (su HWND). Si se indica, el gancho solo captura cuando esa
    /// ventana está en primer plano, aunque la app tarde un fotograma en desactivarlo.
    pub fn set_window(&self, hwnd: Option<isize>) {
        self.shared.window.store(hwnd.unwrap_or(0), Ordering::Release);
    }
}

impl Drop for KeyboardCapture {
    fn drop(&mut self) {
        self.shared.active.store(false, Ordering::Release);
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        *HOOK.lock().unwrap() = None;
        self.shared.release_pressed();
    }
}

fn hook_thread(ready: std::sync::mpsc::Sender<Result<u32>>) {
    unsafe {
        // Crea la cola de mensajes del hilo antes de dar su id (si no, PostThreadMessageW falla).
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook_proc), GetModuleHandleW(std::ptr::null()), 0);
        if hook.is_null() {
            let _ = ready.send(Err(anyhow!("no se pudo poner el gancho de teclado: {}", std::io::Error::last_os_error())));
            return;
        }
        let _ = ready.send(Ok(GetCurrentThreadId()));
        crate::logs::log("Teclado: gancho puesto");
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r == 0 || r == -1 {
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        UnhookWindowsHookEx(hook);
    }
}

static LOGGED_KEY: AtomicBool = AtomicBool::new(false);
/// Diagnóstico (sin registrar qué tecla): si el gancho recibe algo y, si estando activo
/// descarta las teclas, por qué.
static LOGGED_SEEN: AtomicBool = AtomicBool::new(false);
static LOGGED_SKIP: AtomicBool = AtomicBool::new(false);

/// Qué proceso tiene la ventana de delante (para el diagnóstico).
fn foreground_pid() -> u32 {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let k = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        let shared = HOOK.lock().ok().and_then(|s| s.clone());
        if let Some(shared) = shared {
            if !LOGGED_SEEN.swap(true, Ordering::Relaxed) {
                crate::logs::log("Teclado: el gancho recibe teclas");
            }
            let key = hook_key(k);
            if key.is_none() && shared.active.load(Ordering::Relaxed) && !LOGGED_SKIP.swap(true, Ordering::Relaxed) {
                crate::logs::log(format!("Teclado: tecla descartada (inyectada {}, sin código físico {})", k.flags & LLKHF_INJECTED != 0, k.scanCode & 0xFF == 0));
            }
            if let Some(key) = key {
                // Pulsar o soltar sale de `flags` (LLKHF_UP): vale igual para WM_SYSKEY*.
                let down = k.flags & LLKHF_UP == 0;
                if shared.capturing() {
                    if down {
                        if !LOGGED_KEY.swap(true, Ordering::Relaxed) {
                            crate::logs::log("Teclado: primera tecla mandada al otro PC");
                        }
                        shared.pressed.lock().unwrap().insert(key);
                        (shared.sink)(InputEvent::Key { sc: key.0, extended: key.1, down: true });
                        return 1; // tragada: no llega a este PC
                    }
                    // Solo nos tragamos el soltar de teclas cuya pulsación mandamos. Si la
                    // tecla se pulsó antes de activar (por ejemplo Ctrl al entrar con el
                    // puntero), el soltar tiene que llegar a este PC o se quedaría pulsada.
                    if shared.pressed.lock().unwrap().remove(&key) {
                        (shared.sink)(InputEvent::Key { sc: key.0, extended: key.1, down: false });
                        return 1;
                    }
                } else if shared.active.load(Ordering::Relaxed) && !LOGGED_SKIP.swap(true, Ordering::Relaxed) {
                    crate::logs::log(format!("Teclado: activo pero la ventana de delante es de otro proceso ({} y no {})", foreground_pid(), std::process::id()));
                }
                if !shared.capturing() && !shared.pressed.lock().unwrap().is_empty() {
                    // Hemos dejado de capturar sin pasar por `set_active(false)` (otra
                    // ventana en primer plano): soltamos en el otro PC lo que quedara.
                    shared.release_pressed();
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Segunda vía para el teclado: la ventana de la sesión recoge las teclas que le llegan
/// (WM_KEYDOWN y compañía, con su código físico) y las manda al otro PC mientras la
/// captura está activa. El gancho de bajo nivel no es fiable: Windows lo salta si su
/// hilo no contesta a tiempo, y entonces las teclas llegan a la ventana. Lo que el gancho
/// se traga ya no llega aquí, así que nada se manda dos veces. Lo que solo ve el gancho
/// son los atajos de Windows (Win, Alt+Tab).
pub fn attach_window(hwnd: isize) {
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    unsafe { SetWindowSubclass(hwnd as _, Some(window_proc), 0x5245_464B, 0) };
}

static LOGGED_WINDOW_KEY: AtomicBool = AtomicBool::new(false);
/// Si la última pulsación que llegó a la ventana se mandó al otro PC y no siguió adelante.
static KEY_TAKEN: AtomicBool = AtomicBool::new(false);
/// Si winit ha visto una pulsación y puede recibir su tilde.
static DEAD_CHAR_OK: AtomicBool = AtomicBool::new(false);

unsafe extern "system" fn window_proc(hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    use windows_sys::Win32::UI::WindowsAndMessaging::{WM_CHAR, WM_DEADCHAR, WM_KEYDOWN, WM_KEYUP, WM_SYSCHAR, WM_SYSDEADCHAR, WM_SYSKEYDOWN, WM_SYSKEYUP};
    // Windows manda la letra o la tilde de una tecla detrás de su pulsación. Si nos quedamos
    // la pulsación, hay que quedarse también lo demás: a winit le llegaría una tilde sin su
    // tecla y cierra la app (`unwrap` en su `WM_DEADCHAR`).
    match msg {
        WM_CHAR | WM_SYSCHAR if KEY_TAKEN.load(Ordering::Relaxed) => return 0,
        WM_DEADCHAR | WM_SYSDEADCHAR if !DEAD_CHAR_OK.swap(false, Ordering::Relaxed) => return 0,
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            KEY_TAKEN.store(false, Ordering::Relaxed);
            DEAD_CHAR_OK.store(true, Ordering::Relaxed);
        }
        _ => {}
    }
    if matches!(msg, WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP) {
        let shared = HOOK.lock().ok().and_then(|s| s.clone());
        if let Some(shared) = shared.filter(|s| s.active.load(Ordering::Acquire)) {
            let down = matches!(msg, WM_KEYDOWN | WM_SYSKEYDOWN);
            let scan = ((lparam >> 16) & 0xFF) as u32;
            let extended = (lparam >> 24) & 1 == 1;
            if let Some(key) = physical_key(wparam as u32, scan, extended) {
                if down {
                    if !LOGGED_WINDOW_KEY.swap(true, Ordering::Relaxed) {
                        crate::logs::log("Teclado: primera tecla mandada desde la ventana");
                    }
                    KEY_TAKEN.store(true, Ordering::Relaxed);
                    DEAD_CHAR_OK.store(false, Ordering::Relaxed);
                    shared.pressed.lock().unwrap().insert(key);
                    (shared.sink)(InputEvent::Key { sc: key.0, extended: key.1, down: true });
                    return 0;
                }
                if shared.pressed.lock().unwrap().remove(&key) {
                    (shared.sink)(InputEvent::Key { sc: key.0, extended: key.1, down: false });
                    return 0;
                }
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Tecla física de un evento del gancho, o `None` si no se debe mandar.
fn hook_key(k: &KBDLLHOOKSTRUCT) -> Option<PhysKey> {
    // Lo que mete Reflex Desk (si este PC también es el ayudado) no es de la persona.
    // Lo que inyectan otros programas sí se manda: los que remapean el teclado
    // (PowerToys, AutoHotkey, el software del teclado) reescriben cada pulsación.
    if k.flags & LLKHF_INJECTED != 0 && k.dwExtraInfo == super::input_inject::EXTRA_INFO {
        return None;
    }
    physical_key(k.vkCode, k.scanCode, k.flags & LLKHF_EXTENDED != 0)
}

/// Normaliza el código de escaneo del gancho. El Ctrl falso que Windows añade al pulsar
/// AltGr llega con 0x21D: se manda como Ctrl izquierdo (0x1D), así AltGr viaja como
/// Ctrl izquierdo + Alt derecho, que funciona tenga o no AltGr el otro teclado.
fn physical_key(vk: u32, scan: u32, extended_flag: bool) -> Option<PhysKey> {
    let sc = (scan & 0xFF) as u16;
    if sc == 0 {
        // Algunos teclados y programas que remapean entregan la tecla sin código físico:
        // se saca de la tecla virtual, con su prefijo E0 si lo tiene (si no, Play/Pausa
        // saldría como la G). Si tampoco hay, no se manda.
        let ex = unsafe { MapVirtualKeyW(vk, MAPVK_VK_TO_VSC_EX) };
        let sc = (ex & 0xFF) as u16;
        if sc == 0 {
            return None;
        }
        return Some((sc, (ex >> 8) & 0xFF == 0xE0 || vk_is_extended(vk)));
    }
    Some((sc, extended_flag || vk_is_extended(vk)))
}

/// Unidades de Windows por línea de rueda (`WHEEL_DELTA`).
const WHEEL_DELTA: f32 = 120.0;
/// Puntos de egui que equivalen a un paso de rueda, para los paneles táctiles.
const POINTS_PER_NOTCH: f32 = 40.0;
/// Pasos de rueda por página.
const NOTCHES_PER_PAGE: f32 = 3.0;

/// Convierte el puntero de egui en `InputEvent` para el monitor que se ve en la imagen.
/// Guarda los botones pulsados (para soltarlos aunque se suelten fuera de la imagen),
/// el número de secuencia de los movimientos y los restos de rueda.
#[derive(Default)]
pub struct PointerTranslator {
    seq: u32,
    last: Option<(f32, f32)>,
    pressed: HashSet<MouseButton>,
    wheel_rest: (f32, f32),
}

impl PointerTranslator {
    pub fn new() -> Self {
        Self::default()
    }

    /// Lee los eventos de puntero del fotograma. `image` es el rectángulo (en puntos de
    /// egui) donde se pinta la imagen del monitor remoto.
    pub fn translate(&mut self, input: &egui::InputState, image: egui::Rect) -> Vec<InputEvent> {
        self.translate_events(&input.events, input.pointer.hover_pos(), image)
    }

    /// Igual que `translate`, a partir de la lista de eventos y la posición del puntero.
    pub fn translate_events(&mut self, events: &[egui::Event], hover: Option<egui::Pos2>, image: egui::Rect) -> Vec<InputEvent> {
        let mut out = Vec::new();
        if image.width() <= 0.0 || image.height() <= 0.0 {
            return out;
        }
        for ev in events {
            match ev {
                egui::Event::PointerMoved(pos) => {
                    // Fuera de la imagen solo seguimos el puntero si se está arrastrando.
                    if image.contains(*pos) || !self.pressed.is_empty() {
                        self.push_move(normalize(*pos, image), &mut out);
                    }
                }
                egui::Event::PointerButton { pos, button, pressed, .. } => {
                    let b = map_button(*button);
                    if *pressed {
                        if image.contains(*pos) && self.pressed.insert(b) {
                            self.push_move(normalize(*pos, image), &mut out);
                            out.push(InputEvent::Button { button: b, down: true });
                        }
                    } else if self.pressed.remove(&b) {
                        self.push_move(normalize(*pos, image), &mut out);
                        out.push(InputEvent::Button { button: b, down: false });
                    }
                }
                egui::Event::MouseWheel { unit, delta, .. } => {
                    if !hover.is_some_and(|p| image.contains(p)) {
                        continue;
                    }
                    let k = match unit {
                        egui::MouseWheelUnit::Line => WHEEL_DELTA,
                        egui::MouseWheelUnit::Point => WHEEL_DELTA / POINTS_PER_NOTCH,
                        egui::MouseWheelUnit::Page => WHEEL_DELTA * NOTCHES_PER_PAGE,
                    };
                    // egui: y positiva = contenido hacia abajo = rueda hacia delante (positiva
                    // en Windows). x positiva = contenido a la derecha = rueda inclinada a la
                    // izquierda (negativa en Windows).
                    self.wheel_rest.0 += -delta.x * k;
                    self.wheel_rest.1 += delta.y * k;
                    let dx = self.wheel_rest.0.trunc();
                    let dy = self.wheel_rest.1.trunc();
                    self.wheel_rest.0 -= dx;
                    self.wheel_rest.1 -= dy;
                    if dx != 0.0 || dy != 0.0 {
                        out.push(InputEvent::Wheel { dx: dx as i32, dy: dy as i32 });
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Botones que siguen pulsados en el otro PC, para soltarlos (al perder el foco,
    /// al salir de la sesión o al quitar el control).
    pub fn release(&mut self) -> Vec<InputEvent> {
        self.wheel_rest = (0.0, 0.0);
        let mut v: Vec<MouseButton> = self.pressed.drain().collect();
        v.sort_by_key(|b| *b as u8);
        v.into_iter().map(|button| InputEvent::Button { button, down: false }).collect()
    }

    /// Hay algún botón pulsado (un arrastre en curso).
    pub fn dragging(&self) -> bool {
        !self.pressed.is_empty()
    }

    fn push_move(&mut self, p: (f32, f32), out: &mut Vec<InputEvent>) {
        if self.last == Some(p) {
            return;
        }
        self.last = Some(p);
        self.seq = self.seq.wrapping_add(1);
        out.push(InputEvent::Move { x: p.0, y: p.1, seq: self.seq });
    }
}

/// Posición dentro de la imagen, de 0 a 1 y recortada a los bordes.
pub fn normalize(pos: egui::Pos2, image: egui::Rect) -> (f32, f32) {
    let x = ((pos.x - image.min.x) / image.width()).clamp(0.0, 1.0);
    let y = ((pos.y - image.min.y) / image.height()).clamp(0.0, 1.0);
    (x, y)
}

fn map_button(b: egui::PointerButton) -> MouseButton {
    match b {
        egui::PointerButton::Primary => MouseButton::Left,
        egui::PointerButton::Secondary => MouseButton::Right,
        egui::PointerButton::Middle => MouseButton::Middle,
        egui::PointerButton::Extra1 => MouseButton::X1,
        egui::PointerButton::Extra2 => MouseButton::X2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2, Event, Modifiers, MouseWheelSource, MouseWheelUnit, PointerButton, Rect, TouchPhase};

    fn rect() -> Rect {
        Rect::from_min_size(pos2(100.0, 50.0), vec2(200.0, 100.0))
    }

    fn btn(x: f32, y: f32, button: PointerButton, pressed: bool) -> Event {
        Event::PointerButton { pos: pos2(x, y), button, pressed, modifiers: Modifiers::NONE }
    }

    fn wheel(unit: MouseWheelUnit, x: f32, y: f32) -> Event {
        Event::MouseWheel {
            unit,
            delta: vec2(x, y),
            phase: TouchPhase::Move,
            source: MouseWheelSource::Unknown,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn normaliza_y_recorta() {
        assert_eq!(normalize(pos2(100.0, 50.0), rect()), (0.0, 0.0));
        assert_eq!(normalize(pos2(200.0, 100.0), rect()), (0.5, 0.5));
        assert_eq!(normalize(pos2(300.0, 150.0), rect()), (1.0, 1.0));
        assert_eq!(normalize(pos2(0.0, 500.0), rect()), (0.0, 1.0));
    }

    #[test]
    fn movimiento_solo_sobre_la_imagen_y_con_secuencia() {
        let mut t = PointerTranslator::new();
        let out = t.translate_events(&[Event::PointerMoved(pos2(10.0, 10.0))], None, rect());
        assert!(out.is_empty());
        let out = t.translate_events(
            &[Event::PointerMoved(pos2(200.0, 100.0)), Event::PointerMoved(pos2(200.0, 100.0)), Event::PointerMoved(pos2(300.0, 150.0))],
            None,
            rect(),
        );
        assert_eq!(out, vec![InputEvent::Move { x: 0.5, y: 0.5, seq: 1 }, InputEvent::Move { x: 1.0, y: 1.0, seq: 2 }]);
    }

    #[test]
    fn arrastre_que_sale_de_la_imagen() {
        let mut t = PointerTranslator::new();
        let out = t.translate_events(&[btn(200.0, 100.0, PointerButton::Primary, true)], None, rect());
        assert_eq!(out, vec![InputEvent::Move { x: 0.5, y: 0.5, seq: 1 }, InputEvent::Button { button: MouseButton::Left, down: true }]);
        assert!(t.dragging());
        // Fuera de la imagen con el botón pulsado: se sigue, pegado al borde.
        let out = t.translate_events(&[Event::PointerMoved(pos2(400.0, 100.0))], None, rect());
        assert_eq!(out, vec![InputEvent::Move { x: 1.0, y: 0.5, seq: 2 }]);
        // Soltar fuera también se manda.
        let out = t.translate_events(&[btn(400.0, 100.0, PointerButton::Primary, false)], None, rect());
        assert_eq!(out, vec![InputEvent::Button { button: MouseButton::Left, down: false }]);
        assert!(!t.dragging());
    }

    #[test]
    fn pulsar_fuera_no_se_manda() {
        let mut t = PointerTranslator::new();
        let out = t.translate_events(&[btn(10.0, 10.0, PointerButton::Secondary, true), btn(10.0, 10.0, PointerButton::Secondary, false)], None, rect());
        assert!(out.is_empty());
    }

    #[test]
    fn todos_los_botones() {
        let mut t = PointerTranslator::new();
        let evs: Vec<Event> = [PointerButton::Primary, PointerButton::Secondary, PointerButton::Middle, PointerButton::Extra1, PointerButton::Extra2]
            .into_iter()
            .map(|b| btn(150.0, 75.0, b, true))
            .collect();
        let out = t.translate_events(&evs, None, rect());
        let downs: Vec<MouseButton> = out
            .iter()
            .filter_map(|e| match e {
                InputEvent::Button { button, down: true } => Some(*button),
                _ => None,
            })
            .collect();
        assert_eq!(downs, vec![MouseButton::Left, MouseButton::Right, MouseButton::Middle, MouseButton::X1, MouseButton::X2]);
        let ups = t.release();
        assert_eq!(ups.len(), 5);
        assert!(ups.iter().all(|e| matches!(e, InputEvent::Button { down: false, .. })));
        assert!(t.release().is_empty());
    }

    #[test]
    fn rueda_con_sentido_de_windows() {
        let mut t = PointerTranslator::new();
        let dentro = Some(pos2(150.0, 75.0));
        // Una línea hacia arriba (contenido hacia abajo) = +120 en Windows.
        assert_eq!(t.translate_events(&[wheel(MouseWheelUnit::Line, 0.0, 1.0)], dentro, rect()), vec![InputEvent::Wheel { dx: 0, dy: 120 }]);
        // Inclinar a la derecha: egui da x negativa, Windows espera +120.
        assert_eq!(t.translate_events(&[wheel(MouseWheelUnit::Line, -1.0, 0.0)], dentro, rect()), vec![InputEvent::Wheel { dx: 120, dy: 0 }]);
        // Fuera de la imagen no se manda.
        assert!(t.translate_events(&[wheel(MouseWheelUnit::Line, 0.0, 1.0)], Some(pos2(0.0, 0.0)), rect()).is_empty());
    }

    #[test]
    fn rueda_fina_acumula_restos() {
        let mut t = PointerTranslator::new();
        let dentro = Some(pos2(150.0, 75.0));
        // 0,25 puntos = 0,75 unidades: aún nada.
        assert!(t.translate_events(&[wheel(MouseWheelUnit::Point, 0.0, 0.25)], dentro, rect()).is_empty());
        // Otros 0,25 puntos: 1,5 en total, se manda 1 y queda 0,5.
        assert_eq!(t.translate_events(&[wheel(MouseWheelUnit::Point, 0.0, 0.25)], dentro, rect()), vec![InputEvent::Wheel { dx: 0, dy: 1 }]);
    }

    #[test]
    fn tecla_fisica_del_gancho() {
        // «A»: 0x1E normal.
        assert_eq!(physical_key(0x41, 0x1E, false), Some((0x1E, false)));
        // Ctrl falso de AltGr (0x21D): Ctrl izquierdo normal.
        assert_eq!(physical_key(0xA2, 0x21D, false), Some((0x1D, false)));
        // Alt derecho: extendido.
        assert_eq!(physical_key(0xA5, 0x38, true), Some((0x38, true)));
        // Flecha que llega sin el bit: la tabla lo corrige.
        assert_eq!(physical_key(0x25, 0x4B, false), Some((0x4B, true)));
        // Intro del teclado numérico: depende del bit del gancho.
        assert_eq!(physical_key(0x0D, 0x1C, true), Some((0x1C, true)));
        assert_eq!(physical_key(0x0D, 0x1C, false), Some((0x1C, false)));
        // Sin código físico: sale de la tecla virtual, con su E0 (Play/Pausa no es la G).
        assert_eq!(physical_key(0xB3, 0, false), Some((0x22, true)));
        assert_eq!(physical_key(0x41, 0, false), Some((0x1E, false)));
        assert_eq!(physical_key(0xFF, 0, false), None);
    }
}

#[cfg(test)]
mod hook_tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;
    /// Una tilde mientras se controla otro PC: la pulsación se manda y la ventana no puede
    /// recibir después el `WM_DEADCHAR` suelto, porque winit cierra la app.
    #[test]
    fn dead_key_does_not_reach_winit_without_its_key() {
        use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, SendMessageW, HWND_MESSAGE, WM_CHAR, WM_DEADCHAR, WM_KEYDOWN};
        static SEEN: Mutex<Vec<u32>> = Mutex::new(Vec::new());
        // Hace de winit: se pone antes que la nuestra, así que recibe lo que dejamos pasar.
        unsafe extern "system" fn below(h: windows_sys::Win32::Foundation::HWND, msg: u32, w: WPARAM, l: LPARAM, _: usize, _: usize) -> LRESULT {
            if matches!(msg, WM_KEYDOWN | WM_CHAR | WM_DEADCHAR) {
                SEEN.lock().unwrap().push(msg);
            }
            unsafe { DefSubclassProc(h, msg, w, l) }
        }
        static SENT: AtomicUsize = AtomicUsize::new(0);
        let shared = Arc::new(Shared {
            active: AtomicBool::new(true),
            window: AtomicIsize::new(0),
            pressed: Mutex::new(HashSet::new()),
            sink: Box::new(|_| {
                SENT.fetch_add(1, Ordering::SeqCst);
            }),
        });
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        unsafe {
            let hwnd = CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            assert!(!hwnd.is_null());
            SetWindowSubclass(hwnd, Some(below), 1, 0);
            attach_window(hwnd as isize);
            let press = |tail: u32| {
                SendMessageW(hwnd, WM_KEYDOWN, 0xDE, 0x28 << 16);
                SendMessageW(hwnd, tail, 0xB4, 0x28 << 16);
            };
            *HOOK.lock().unwrap() = Some(shared.clone());
            press(WM_DEADCHAR);
            press(WM_CHAR);
            assert_eq!(SENT.load(Ordering::SeqCst), 2);
            assert!(SEEN.lock().unwrap().is_empty(), "a winit le llegó algo de una tecla mandada al otro PC");
            // Sin controlar nada, todo sigue su camino: se puede escribir en la app.
            shared.active.store(false, Ordering::SeqCst);
            press(WM_DEADCHAR);
            press(WM_CHAR);
            *HOOK.lock().unwrap() = None;
            assert_eq!(*SEEN.lock().unwrap(), [WM_KEYDOWN, WM_DEADCHAR, WM_KEYDOWN, WM_CHAR]);
            DestroyWindow(hwnd);
        }
    }

    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, VK_F24};

    /// Pone el gancho, lo activa contra la ventana de delante y pulsa F24 (que no hace
    /// nada): el gancho tiene que verla y tragársela. Toca el teclado real, así que no
    /// corre con los demás: `cargo test --bin ReflexDesk hook_sees_keys -- --ignored`.
    #[test]
    #[ignore]
    fn hook_sees_keys() {
        static SEEN: AtomicUsize = AtomicUsize::new(0);
        let cap = KeyboardCapture::start(|ev| {
            if matches!(ev, InputEvent::Key { .. }) {
                SEEN.fetch_add(1, Ordering::SeqCst);
            }
        })
        .unwrap();
        cap.set_window(Some(unsafe { GetForegroundWindow() } as isize));
        cap.set_active(true);
        let key = |flags| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_F24, wScan: 0x76, dwFlags: flags, time: 0, dwExtraInfo: 0 } },
        };
        unsafe { SendInput(2, [key(0), key(KEYEVENTF_KEYUP)].as_ptr(), std::mem::size_of::<INPUT>() as i32) };
        std::thread::sleep(std::time::Duration::from_millis(300));
        cap.set_active(false);
        assert_eq!(SEEN.load(Ordering::SeqCst), 2, "el gancho no vio la tecla");
    }
}
