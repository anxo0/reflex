//! El ratón físico en Windows: el gancho `WH_MOUSE_LL`, en su propio hilo. No ve el ratón
//! sobre ventanas de administrador: con esos permisos dados, la copia elevada pone el suyo
//! y lo cuenta (ver `admin.rs`).

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};

use super::Activity;
use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, LLMHF_INJECTED, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, WH_MOUSE_LL, WM_APP, WM_MOUSEMOVE, WM_QUIT,
};

/// Un temblor (una mesa que vibra, un sensor sucio) no es mover el ratón: tiene que
/// recorrer estos píxeles en este tiempo.
const MIN_TRAVEL: i32 = 3;
const TRAVEL_TIME: Duration = Duration::from_millis(500);

/// Suma lo que se mueve el ratón y dice cuándo es un movimiento de verdad.
#[derive(Default)]
struct Travel {
    x: i32,
    y: i32,
    since: Option<Instant>,
}

impl Travel {
    fn push(&mut self, dx: i32, dy: i32, now: Instant) -> bool {
        if self.since.is_none_or(|t| now.saturating_duration_since(t) > TRAVEL_TIME) {
            *self = Self { x: 0, y: 0, since: Some(now) };
        }
        self.x += dx;
        self.y += dy;
        let moved = self.x.abs().max(self.y.abs()) >= MIN_TRAVEL;
        if moved {
            *self = Self::default();
        }
        moved
    }
}

struct Hooked {
    activity: Arc<Activity>,
    travel: Travel,
    /// Solo para las pruebas: cuenta también lo inyectado que no sea nuestro.
    injected_too: bool,
}

/// Lo que usa el gancho (es una función sin contexto). Solo puede haber uno a la vez.
static HOOK: Mutex<Option<Hooked>> = Mutex::new(None);

/// Vigila el ratón físico de este PC. Al soltarlo se quita el gancho.
pub struct MouseWatch {
    thread_id: u32,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl MouseWatch {
    pub fn start(activity: Arc<Activity>) -> Result<Self> {
        Self::start_with(activity, false)
    }

    fn start_with(activity: Arc<Activity>, injected_too: bool) -> Result<Self> {
        {
            let mut slot = HOOK.lock().unwrap();
            if slot.is_some() {
                return Err(anyhow!("ya se está vigilando el ratón"));
            }
            HIDE_OURS.store(false, Ordering::Relaxed);
            *slot = Some(Hooked { activity, travel: Travel::default(), injected_too });
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new().name("desk-raton".into()).spawn(move || watch_thread(tx)).map_err(anyhow::Error::from).and_then(|thread| match rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self { thread_id, thread: Some(thread) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err(anyhow!("el hilo del ratón terminó antes de tiempo")),
        });
        if started.is_err() {
            *HOOK.lock().unwrap() = None;
        }
        started
    }
}

impl Drop for MouseWatch {
    fn drop(&mut self) {
        unsafe { PostThreadMessageW(self.thread_id, WM_QUIT, 0, 0) };
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        *HOOK.lock().unwrap() = None;
    }
}

fn watch_thread(ready: std::sync::mpsc::Sender<Result<u32>>) {
    unsafe {
        // El gancho da píxeles físicos: `GetCursorPos` tiene que darlos también.
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        // Crea la cola de mensajes antes de dar el id (si no, `PostThreadMessageW` falla).
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), GetModuleHandleW(std::ptr::null()), 0);
        if hook.is_null() {
            let _ = ready.send(Err(anyhow!("no se pudo vigilar el ratón: {}", std::io::Error::last_os_error())));
            return;
        }
        let _ = ready.send(Ok(GetCurrentThreadId()));
        // Las llamadas al gancho se atienden dentro de `GetMessageW`.
        let (mut hook, mut placed) = (hook, None::<Instant>);
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            // Windows llama primero al último gancho puesto: ponerlo otra vez lo deja delante.
            if msg.message == TO_FRONT && placed.is_none_or(|t| t.elapsed() > FRONT_EVERY) {
                placed = Some(Instant::now());
                let new = SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), GetModuleHandleW(std::ptr::null()), 0);
                if !new.is_null() {
                    UnhookWindowsHookEx(hook);
                    hook = new;
                }
            }
        }
        UnhookWindowsHookEx(hook);
    }
}

/// Último movimiento que no es nuestro: dónde, si lo inyectó un programa y cuándo.
static OTHER: Mutex<Option<((i32, i32), bool, Instant)>> = Mutex::new(None);

/// Para el registro: quién se está llevando el puntero.
pub fn who_moves() -> String {
    match *OTHER.lock().unwrap() {
        Some(((x, y), injected, t)) if t.elapsed() < Duration::from_secs(2) => format!("lo mueve {} a {x},{y}", if injected { "otro programa" } else { "un ratón o parecido de ese PC" }),
        _ => "nadie más manda movimientos: lo recoloca Windows o un programa".into(),
    }
}

/// Pide al hilo del gancho que se ponga delante de los de otros programas.
const TO_FRONT: u32 = WM_APP;
const FRONT_EVERY: Duration = Duration::from_secs(2);

/// Otro programa mueve el puntero mientras lo usa el otro PC. Desde entonces no se le enseña
/// lo nuestro: pararlo no basta, porque a un juego que lee el ratón directamente le llega
/// igual. Si reacciona a cada movimiento, así deja de hacerlo.
static HIDE_OURS: AtomicBool = AtomicBool::new(false);

/// Movimientos de otros programas que no se han dejado pasar.
static BLOCKED: AtomicU32 = AtomicU32::new(0);

/// Lo que inyecta otro programa mientras el otro PC mueve el ratón: se lo llevaría a otro
/// sitio con cada movimiento (visto: siempre junto a la esquina de la pantalla). Lo de un
/// ratón de verdad pasa siempre.
fn unwanted(flags: u32, extra: usize, remote_moving: bool) -> bool {
    remote_moving && flags & LLMHF_INJECTED != 0 && extra != crate::input_inject::EXTRA_INFO
}

/// Para el registro, si se ha parado algo desde la última vez. Con los dos sitios se puede
/// ver si el otro programa repite los nuestros mal calculados.
pub fn blocked_note() -> Option<String> {
    let n = BLOCKED.swap(0, Ordering::Relaxed);
    (n > 0).then(|| format!("Ratón: parados {n} movimientos de otro programa; el último nuestro iba a {:?}; {}", crate::input_inject::last_point(), who_moves()))
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        if wparam as u32 == WM_MOUSEMOVE && m.dwExtraInfo != crate::input_inject::EXTRA_INFO {
            *OTHER.lock().unwrap() = Some(((m.pt.x, m.pt.y), m.flags & LLMHF_INJECTED != 0, Instant::now()));
            if unwanted(m.flags, m.dwExtraInfo, crate::input_inject::remote_moved_recently()) {
                BLOCKED.fetch_add(1, Ordering::Relaxed);
                HIDE_OURS.store(true, Ordering::Relaxed);
                unsafe { PostThreadMessageW(GetCurrentThreadId(), TO_FRONT, 0, 0) };
                return 1;
            }
        }
        if wparam as u32 == WM_MOUSEMOVE && m.dwExtraInfo == crate::input_inject::EXTRA_INFO && HIDE_OURS.load(Ordering::Relaxed) {
            return 0; // pasa, pero sin avisar a los demás ganchos
        }
        if let Some(h) = HOOK.lock().ok().as_mut().and_then(|g| g.as_mut()) {
            // Ni lo que inyectamos nosotros ni lo que mueven otros programas (un juego que
            // recoloca el puntero) es la persona.
            let person = m.flags & LLMHF_INJECTED == 0 || (h.injected_too && m.dwExtraInfo != crate::input_inject::EXTRA_INFO);
            if person {
                let used = if wparam as u32 == WM_MOUSEMOVE {
                    // Durante el gancho el puntero aún está donde estaba.
                    let mut was = POINT { x: 0, y: 0 };
                    unsafe { GetCursorPos(&mut was) != 0 && h.travel.push(m.pt.x - was.x, m.pt.y - was.y, Instant::now()) }
                } else {
                    true
                };
                if used {
                    h.activity.note();
                }
            }
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn un_temblor_no_es_mover_el_raton() {
        let t = Instant::now();
        let mut tr = Travel::default();
        for i in 0..100 {
            assert!(!tr.push(if i % 2 == 0 { 1 } else { -1 }, 0, t + Duration::from_millis(i * 10)));
        }
        // Un píxel por segundo, tampoco. Tres seguidos, sí.
        let mut tr = Travel::default();
        assert!((0..10).all(|i| !tr.push(1, 0, t + Duration::from_secs(i))));
        let mut tr = Travel::default();
        assert_eq!([tr.push(0, 1, t), tr.push(0, 1, t), tr.push(0, 1, t)], [false, false, true]);
    }

    #[test]
    fn solo_se_para_lo_de_otros_programas() {
        assert!(unwanted(LLMHF_INJECTED, 0, true));
        assert!(!unwanted(LLMHF_INJECTED, 0, false), "el otro PC no lo está usando");
        assert!(!unwanted(LLMHF_INJECTED, crate::input_inject::EXTRA_INFO, true), "es nuestro");
        assert!(!unwanted(0, 0, true), "es la persona");
    }

    /// Mueve el puntero de verdad unos píxeles y lo devuelve: solo a mano.
    #[test]
    #[ignore]
    fn real_hook_tells_person_from_us() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{SendInput, INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_MOVE, MOUSEINPUT};
        let nudge = |extra: usize| {
            for dx in [12, -12] {
                let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy: 0, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE, time: 0, dwExtraInfo: extra } } };
                assert_eq!(unsafe { SendInput(1, &i, size_of::<INPUT>() as i32) }, 1);
                std::thread::sleep(Duration::from_millis(40));
            }
        };
        let seen = |injected_too, extra| {
            let a = Arc::new(Activity::default());
            let w = MouseWatch::start_with(a.clone(), injected_too).unwrap();
            nudge(extra);
            drop(w);
            a.last().is_some()
        };
        assert!(seen(true, 0), "el gancho no ve el ratón");
        assert!(!seen(true, crate::input_inject::EXTRA_INFO), "lo nuestro cuenta como la persona");
        assert!(!seen(false, 0), "lo de otros programas cuenta como la persona");
    }
}
