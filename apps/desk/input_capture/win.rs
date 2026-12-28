//! Captura del teclado en Windows: gancho `WH_KEYBOARD_LL` en un hilo propio con su bucle de mensajes. Nunca
//! en el hilo de egui: si un fotograma tarda más que `LowLevelHooksTimeout`, Windows
//! quita el gancho sin avisar. Así Win, Alt+Tab, Ctrl+Esc y compañía llegan al otro PC
//! en vez de actuar en este. Solo captura mientras está activo (la app lo activa cuando
//! la ventana de la sesión tiene el foco y el puntero está sobre la imagen); mientras
//! tanto las teclas se tragan y no llegan a este PC. Al desactivarse se mandan soltar
//! las teclas que seguían pulsadas.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{anyhow, Result};
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, DispatchMessageW, GetForegroundWindow, GetMessageExtraInfo, GetMessageW, GetWindowThreadProcessId, PeekMessageW, PostThreadMessageW, SetWindowsHookExW,
    TranslateMessage, UnhookWindowsHookEx, HC_ACTION, KBDLLHOOKSTRUCT, LLKHF_EXTENDED, LLKHF_INJECTED, LLKHF_UP, MSG, PM_NOREMOVE,
    WH_KEYBOARD_LL, WM_QUIT,
};

use super::{PhysKey, Route, is_modifier, route};
use crate::input::{vk_is_extended, InputEvent};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, GetKeyState, MapVirtualKeyW, MAPVK_VK_TO_VSC_EX, MAPVK_VSC_TO_VK_EX, VK_LWIN, VK_RWIN};

/// Función que recibe cada evento capturado. Se llama desde el hilo del gancho y desde
/// el que llame a `set_active`, así que debe ser rápida (por ejemplo, `RtcSession::send`
/// o meterlo en un canal) y poder usarse desde varios hilos.
pub type InputSink = Box<dyn Fn(InputEvent) + Send + Sync + 'static>;

struct Shared {
    active: AtomicBool,
    /// Ventana de la sesión (HWND como entero). 0: no se comprueba el primer plano.
    window: AtomicIsize,
    /// Teclas cuya pulsación nos hemos tragado y mandado al otro PC.
    pressed: Mutex<HashSet<PhysKey>>,
    /// Los atajos del sistema (Windows, Alt+Tab, Ctrl+Esc) van al otro PC.
    system: AtomicBool,
    /// Modificadores pulsados que se han quedado en este PC.
    kept: Mutex<HashSet<PhysKey>>,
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

    /// Lo mismo, a mitad de un atajo. Soltar Alt o Windows sin haber pulsado nada más
    /// abriría el menú de la ventana o el de inicio: un Ctrl en medio lo evita.
    fn release_shortcut(&self) {
        let lone = {
            let p = self.pressed.lock().unwrap();
            p.iter().any(|k| matches!(k.0, 0x38 | 0x5B | 0x5C)) && !p.contains(&(0x1D, false))
        };
        if lone {
            for down in [true, false] {
                (self.sink)(InputEvent::Key { sc: 0x1D, extended: false, down });
            }
        }
        self.release_pressed();
    }

    /// Decide a dónde va la pulsación de `key` y, si se queda aquí, lo apunta. Devuelve
    /// los modificadores que hay que pulsar en este PC antes que ella.
    fn keep_here(&self, key: PhysKey) -> Option<Vec<PhysKey>> {
        let mut kept = self.kept.lock().unwrap();
        // Con la pantalla de bloqueo delante (Windows+L) no llega el soltar.
        kept.retain(|k| still_down(*k));
        let r = route(self.system.load(Ordering::Acquire), &self.pressed.lock().unwrap(), &kept, key);
        let mut moved = Vec::new();
        if r == Route::HandOver {
            moved.extend(self.pressed.lock().unwrap().iter().copied().filter(|k| is_modifier(*k)));
        }
        if r != Route::Remote {
            kept.extend(moved.iter().copied().chain(is_modifier(key).then_some(key)));
        }
        (r != Route::Remote).then_some(moved)
    }
}

/// Si una tecla está pulsada en este PC.
fn still_down((sc, extended): PhysKey) -> bool {
    unsafe { GetAsyncKeyState(MapVirtualKeyW(sc as u32 | if extended { 0xE000 } else { 0 }, MAPVK_VSC_TO_VK_EX) as i32) < 0 }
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
            system: AtomicBool::new(true),
            kept: Mutex::new(HashSet::new()),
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

    /// Si los atajos del sistema van al otro PC o se quedan aquí. Al cambiar se suelta lo
    /// pulsado. Se puede llamar en cada fotograma.
    pub fn set_system(&self, on: bool) {
        if self.shared.system.swap(on, Ordering::AcqRel) != on {
            crate::logs::log(format!("Teclado: los atajos del sistema actúan en {}", if on { "el otro PC" } else { "este PC" }));
            self.shared.release_shortcut();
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

/// winit pide el teclado en crudo (`RegisterRawInputDevices`) para unos avisos que aquí no
/// usa nadie, y con eso Windows no llama al gancho mientras la ventana de delante es de este
/// proceso: Windows y Alt+Tab actuaban en los dos PC. El ratón en crudo no se toca.
fn drop_raw_keyboard() {
    use windows_sys::Win32::UI::Input::{RegisterRawInputDevices, RAWINPUTDEVICE, RIDEV_REMOVE};
    let keyboard = RAWINPUTDEVICE { usUsagePage: 1, usUsage: 6, dwFlags: RIDEV_REMOVE, hwndTarget: std::ptr::null_mut() };
    if unsafe { RegisterRawInputDevices(&keyboard, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32) } == 0 {
        crate::logs::log(format!("Teclado: sigue pedido en crudo ({})", std::io::Error::last_os_error()));
    }
}

fn hook_thread(ready: std::sync::mpsc::Sender<Result<u32>>) {
    unsafe {
        // Crea la cola de mensajes del hilo antes de dar su id (si no, PostThreadMessageW falla).
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        drop_raw_keyboard();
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
                if crate::game_mouse::escape_key(&shared.pressed, k.vkCode, down) {
                    shared.release_pressed();
                    return 1;
                }
                if !down && shared.kept.lock().unwrap().remove(&key) {
                    return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
                }
                if shared.capturing() {
                    if down {
                        if let Some(mut moved) = shared.keep_here(key) {
                            if moved.is_empty() {
                                return unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) };
                            }
                            // Estos ya nos los tragamos: se sueltan en el otro PC y se
                            // pulsan aquí, con la tecla detrás para que lleguen en orden.
                            shared.release_shortcut();
                            moved.push(key);
                            crate::input_inject::press_here(&moved);
                            return 1;
                        }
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
            if crate::game_mouse::escape_key(&shared.pressed, wparam as u32, down) {
                KEY_TAKEN.store(down, Ordering::Relaxed);
                shared.release_pressed();
                return 0;
            }
            if let Some(key) = physical_key(wparam as u32, scan, extended) {
                if down && stays_here(&shared, key) {
                    return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
                }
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

/// Lo mismo que decide el gancho, para las teclas que llegan a la ventana. Aquí la tecla ya
/// ha pasado por este PC, así que no hay que volver a pulsar nada.
fn stays_here(shared: &Shared, key: PhysKey) -> bool {
    let system = shared.system.load(Ordering::Acquire);
    let kept = shared.kept.lock().unwrap(); // antes que `pressed`, como el gancho
    let r = route(system, &shared.pressed.lock().unwrap(), &kept, key);
    drop(kept);
    if r == Route::HandOver {
        shared.release_shortcut();
    }
    // La ventana recibe las teclas más tarde que el gancho: puede que Windows ya no conste
    // como pulsada, o que sea la pulsación que hemos repetido aquí.
    let late = || unsafe { GetKeyState(VK_LWIN as i32) < 0 || GetKeyState(VK_RWIN as i32) < 0 || GetMessageExtraInfo() as usize == crate::input_inject::EXTRA_INFO };
    r != Route::Remote || !system && late()
}

/// Tecla física de un evento del gancho, o `None` si no se debe mandar.
fn hook_key(k: &KBDLLHOOKSTRUCT) -> Option<PhysKey> {
    // Lo que mete Reflex Desk (si este PC también es el ayudado) no es de la persona.
    // Lo que inyectan otros programas sí se manda: los que remapean el teclado
    // (PowerToys, AutoHotkey, el software del teclado) reescriben cada pulsación.
    if k.flags & LLKHF_INJECTED != 0 && k.dwExtraInfo == crate::input_inject::EXTRA_INFO {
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

#[cfg(test)]
mod tests {
    use super::*;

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

    fn shared(system: bool, sent: &'static Mutex<Vec<(u16, bool)>>) -> Shared {
        Shared {
            active: AtomicBool::new(true),
            window: AtomicIsize::new(0),
            pressed: Mutex::new(HashSet::new()),
            system: AtomicBool::new(system),
            kept: Mutex::new(HashSet::new()),
            sink: Box::new(|e| {
                if let InputEvent::Key { sc, down, .. } = e {
                    sent.lock().unwrap().push((sc, down));
                }
            }),
        }
    }

    /// Alt ya se ha mandado cuando llega Tab: se suelta allí sin abrir ningún menú y pasa a
    /// este PC.
    #[test]
    fn alt_tab_se_queda_aqui() {
        static SENT: Mutex<Vec<(u16, bool)>> = Mutex::new(Vec::new());
        let s = shared(false, &SENT);
        let (alt, tab) = ((0x38, false), (0x0F, false));
        assert_eq!(s.keep_here(alt), None);
        s.pressed.lock().unwrap().insert(alt);
        assert_eq!(s.keep_here(tab), Some(vec![alt]));
        s.release_shortcut();
        assert_eq!(*SENT.lock().unwrap(), [(0x1D, true), (0x1D, false), (0x38, false)]);
        assert!(s.pressed.lock().unwrap().is_empty() && s.kept.lock().unwrap().contains(&alt));
        // Lo apuntado que ya no está pulsado de verdad se olvida: el teclado no se queda aquí.
        assert_eq!(s.keep_here((0x1E, false)), None);
        assert!(s.kept.lock().unwrap().is_empty());
    }

    /// Con los atajos aquí, escribir (también con AltGr) sigue yendo al otro PC y se queda
    /// solo lo del sistema. Llama al gancho a mano, sin pulsar nada, pero lo comparte con
    /// otras pruebas: `cargo test --bin ReflexDesk el_gancho_reparte -- --ignored`.
    #[test]
    #[ignore]
    fn el_gancho_reparte() {
        static SENT: Mutex<Vec<(u16, bool)>> = Mutex::new(Vec::new());
        let s = Arc::new(shared(false, &SENT));
        s.window.store(unsafe { GetForegroundWindow() } as isize, Ordering::SeqCst);
        *HOOK.lock().unwrap() = Some(s);
        let key = |vk: u32, scan: u32, extended: bool, down: bool| {
            let k = KBDLLHOOKSTRUCT { vkCode: vk, scanCode: scan, flags: if extended { LLKHF_EXTENDED } else { 0 } | if down { 0 } else { LLKHF_UP }, time: 0, dwExtraInfo: 0 };
            unsafe { hook_proc(HC_ACTION as i32, 0, &raw const k as LPARAM) == 1 }
        };
        // AltGr+2 como lo manda Windows: un Ctrl falso (0x21D) y el Alt derecho.
        let keys = [(0xA2, 0x21D, false), (0xA5, 0x38, true), (0x32, 0x03, false)];
        assert!(keys.iter().all(|k| key(k.0, k.1, k.2, true)) && keys.iter().rev().all(|k| key(k.0, k.1, k.2, false)));
        assert_eq!(*SENT.lock().unwrap(), [(0x1D, true), (0x38, true), (0x03, true), (0x03, false), (0x38, false), (0x1D, false)]);
        // La tecla Windows no se traga ni se manda.
        assert!(!key(0x5B, 0x5B, true, true) && !key(0x5B, 0x5B, true, false));
        assert_eq!(SENT.lock().unwrap().len(), 6);
        *HOOK.lock().unwrap() = None;
    }

    /// La ventana es la segunda vía: lo que el gancho deja pasar tampoco se manda desde ella.
    #[test]
    fn la_ventana_no_manda_los_atajos_que_se_quedan() {
        static SENT: Mutex<Vec<(u16, bool)>> = Mutex::new(Vec::new());
        let (win, a) = ((0x5B, true), (0x1E, false));
        let s = shared(false, &SENT);
        assert!(stays_here(&s, win) && !stays_here(&s, a));
        s.kept.lock().unwrap().insert(win);
        assert!(stays_here(&s, a));
        let s = shared(true, &SENT);
        assert!(!stays_here(&s, win) && !stays_here(&s, a));
        assert!(SENT.lock().unwrap().is_empty());
    }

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
            system: AtomicBool::new(true),
            kept: Mutex::new(HashSet::new()),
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
