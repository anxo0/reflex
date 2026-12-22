//! El ratón de la persona de delante manda sobre el del otro PC.
//!
//! Mientras la persona del PC ayudado mueve su ratón (o pulsa, o usa la rueda), lo que
//! llega del otro con el ratón no hace nada. Lo recupera cuando el de la persona lleva
//! [`HOLD`] quieto. El teclado no entra en el turno.
//!
//! - [`Activity`] y [`Turn`] no dependen del sistema.
//! - [`MouseWatch`] es el gancho `WH_MOUSE_LL`, en su propio hilo. No ve el ratón sobre
//!   ventanas de administrador: con esos permisos dados, la copia elevada pone el suyo y
//!   lo cuenta (ver `admin.rs`).

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{anyhow, Result};

use super::input::{InputEvent, MouseButton};

/// Cuánto tiene que estar quieto el ratón de la persona para que lo recupere el otro.
pub const HOLD: Duration = Duration::from_secs(3);

/// Un temblor (una mesa que vibra, un sensor sucio) no es mover el ratón: tiene que
/// recorrer estos píxeles en este tiempo.
const MIN_TRAVEL: i32 = 3;
const TRAVEL_TIME: Duration = Duration::from_millis(500);

/// Última vez que la persona de delante usó su ratón.
#[derive(Default)]
pub struct Activity(Mutex<Option<Instant>>);

impl Activity {
    pub fn note(&self) {
        self.note_at(Instant::now());
    }

    pub fn note_at(&self, t: Instant) {
        *self.0.lock().unwrap() = Some(t);
    }

    pub fn last(&self) -> Option<Instant> {
        *self.0.lock().unwrap()
    }
}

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

/// De quién es el ratón ahora mismo, en el PC ayudado.
#[derive(Default)]
pub struct Turn {
    busy: bool,
    /// Último movimiento que mandó el otro PC.
    last_move: Option<InputEvent>,
    /// El puntero ya no está donde el otro PC lo dejó.
    away: bool,
}

impl Turn {
    /// Mira si toca cambiar de turno. Devuelve el nuevo estado solo cuando cambia.
    pub fn update(&mut self, last_used: Option<Instant>, now: Instant) -> Option<bool> {
        let busy = last_used.is_some_and(|t| now.saturating_duration_since(t) < HOLD);
        if busy == self.busy {
            return None;
        }
        self.busy = busy;
        self.away |= busy;
        Some(busy)
    }

    /// Lo que hay que aplicar de verdad cuando llega `ev`.
    pub fn filter(&mut self, ev: InputEvent) -> Vec<InputEvent> {
        match ev {
            InputEvent::Move { .. } => {
                self.last_move = Some(ev.clone());
                if self.busy {
                    return Vec::new();
                }
                self.away = false;
                vec![ev]
            }
            InputEvent::Button { down: true, .. } | InputEvent::Wheel { .. } => {
                if self.busy {
                    return Vec::new();
                }
                // Un clic sin mover antes caería donde la persona dejó el puntero, no
                // donde lo tiene el que ayuda.
                let first = if std::mem::take(&mut self.away) { self.last_move.clone() } else { None };
                first.into_iter().chain([ev]).collect()
            }
            ev => vec![ev],
        }
    }
}

/// Suelta los botones que el otro PC tuviera pulsados: si no, la persona seguiría
/// arrastrando lo suyo. Soltar uno que no estaba pulsado no hace nada.
pub fn release_buttons() -> impl Iterator<Item = InputEvent> {
    [MouseButton::Left, MouseButton::Right, MouseButton::Middle, MouseButton::X1, MouseButton::X2].into_iter().map(|button| InputEvent::Button { button, down: false })
}

#[derive(serde::Serialize, serde::Deserialize)]
struct BusyMessage {
    t: String,
    busy: bool,
}

const BUSY_TAG: &str = "mouse";

/// Aviso para el que ayuda: el ratón lo está usando la persona, o vuelve a ser suyo.
pub fn encode_busy(busy: bool) -> Vec<u8> {
    serde_json::to_vec(&BusyMessage { t: BUSY_TAG.into(), busy }).unwrap_or_default()
}

pub fn decode_busy(bytes: &[u8]) -> Option<bool> {
    let m: BusyMessage = serde_json::from_slice(bytes).ok()?;
    (m.t == BUSY_TAG).then_some(m.busy)
}

// --- Gancho de Windows ---------------------------------------------------------------

use windows_sys::Win32::Foundation::{LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{SetThreadDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GetCursorPos, GetMessageW, PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, HC_ACTION, LLMHF_INJECTED, MSG,
    MSLLHOOKSTRUCT, PM_NOREMOVE, WH_MOUSE_LL, WM_MOUSEMOVE, WM_QUIT,
};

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
        while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {}
        UnhookWindowsHookEx(hook);
    }
}

unsafe extern "system" fn hook_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code == HC_ACTION as i32 {
        let m = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        if let Some(h) = HOOK.lock().ok().as_mut().and_then(|g| g.as_mut()) {
            // Ni lo que inyectamos nosotros ni lo que mueven otros programas (un juego que
            // recoloca el puntero) es la persona.
            let person = m.flags & LLMHF_INJECTED == 0 || (h.injected_too && m.dwExtraInfo != super::input_inject::EXTRA_INFO);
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

    fn mv(seq: u32) -> InputEvent {
        InputEvent::Move { x: 0.5, y: 0.5, seq }
    }

    fn click(down: bool) -> InputEvent {
        InputEvent::Button { button: MouseButton::Left, down }
    }

    #[test]
    fn la_persona_manda_hasta_3_segundos_despues() {
        let t = Instant::now();
        let s = Duration::from_secs;
        let mut turn = Turn::default();
        assert_eq!(turn.update(None, t), None);
        assert_eq!(turn.filter(mv(1)), vec![mv(1)]);
        assert_eq!(turn.update(Some(t), t), Some(true));
        assert!(turn.filter(mv(2)).is_empty() && turn.filter(click(true)).is_empty() && turn.filter(InputEvent::Wheel { dx: 0, dy: 120 }).is_empty());
        // El teclado y soltar sí pasan.
        let key = InputEvent::Key { sc: 30, extended: false, down: true };
        assert_eq!((turn.filter(key.clone()), turn.filter(click(false))), (vec![key], vec![click(false)]));
        // Se mueve otra vez a los 2 s: los 3 s vuelven a empezar.
        assert_eq!(turn.update(Some(t + s(2)), t + s(4)), None);
        assert!(turn.filter(mv(3)).is_empty());
        assert_eq!(turn.update(Some(t + s(2)), t + s(5)), Some(false));
        assert_eq!(turn.filter(mv(4)), vec![mv(4)]);
    }

    #[test]
    fn el_primer_clic_vuelve_a_su_sitio() {
        let t = Instant::now();
        let mut turn = Turn::default();
        turn.filter(mv(7));
        turn.update(Some(t), t);
        turn.update(Some(t), t + HOLD);
        // Sin mover antes: primero se lleva el puntero, y solo la primera vez.
        assert_eq!(turn.filter(click(true)), vec![mv(7), click(true)]);
        assert_eq!(turn.filter(click(true)), vec![click(true)]);
    }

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
    fn aviso_ida_y_vuelta() {
        assert_eq!(encode_busy(true), br#"{"t":"mouse","busy":true}"#);
        assert_eq!((decode_busy(&encode_busy(true)), decode_busy(&encode_busy(false))), (Some(true), Some(false)));
        assert_eq!((decode_busy(br#"{"t":"perm","busy":true}"#), decode_busy(b"hola")), (None, None));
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
        assert!(!seen(true, super::super::input_inject::EXTRA_INFO), "lo nuestro cuenta como la persona");
        assert!(!seen(false, 0), "lo de otros programas cuenta como la persona");
    }
}
