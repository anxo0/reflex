//! El movimiento del ratón en Windows, sin esperar a que se repinte la ventana.
//!
//! egui da el puntero una vez por fotograma, y el fotograma espera a la pantalla: hasta
//! 16 ms de retardo. Aquí lo da un gancho `WH_MOUSE_LL` en cuanto ocurre. (La entrada
//! directa, `WM_INPUT`, no vale: solo la puede pedir una ventana por proceso y ya lo hace
//! winit.) Van dos hilos:
//!
//! - El del gancho solo apunta la posición y avisa: mientras no vuelve, el ratón de este
//!   PC espera.
//! - El que manda mira qué ventana hay debajo, limita el ritmo y envía la última posición.
//!
//! Los botones y la rueda siguen saliendo de la interfaz. Cuando el gancho ve un botón, los
//! movimientos se paran hasta que la interfaz lo manda (o pasa [`HOLD_MAX`]): así el otro PC
//! no arrastra hasta más allá de donde se soltó. Nunca se registra lo que hace el ratón.

use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use eframe::egui;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST};
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, GA_ROOT, GetAncestor, GetCursorPos, GetForegroundWindow, GetMessageW, HC_ACTION, LLMHF_INJECTED, MSG, MSLLHOOKSTRUCT, PM_NOREMOVE, PeekMessageW,
    PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_MOUSE_LL, WM_LBUTTONDOWN, WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEMOVE, WM_QUIT,
    WM_RBUTTONDOWN, WM_RBUTTONUP, WM_XBUTTONDOWN, WM_XBUTTONUP, WindowFromPoint,
};

use super::{MoveLog, SharedMoves, normalize};
use crate::input::InputEvent;

/// Entre dos envíos: 250 por segundo como mucho.
const MIN_GAP: Duration = Duration::from_millis(4);
/// Con el ratón quieto este tiempo, se mira dónde quedó de verdad: el gancho da la posición
/// antes de que Windows la recorte a la pantalla o a la zona donde un programa lo encierre.
const SETTLE: Duration = Duration::from_millis(10);
/// Lo que se espera a que la interfaz mande un botón. Si no llega, no era para el otro PC.
const HOLD_MAX: u32 = 50;
/// Fotogramas seguidos en los que la interfaz ve moverse el puntero y el gancho no.
const SILENT_FRAMES: u32 = 3;

/// Ventana de la sesión (HWND como entero). 0: aún no se sabe.
static WINDOW: AtomicIsize = AtomicIsize::new(0);

pub fn set_window(hwnd: isize) {
    WINDOW.store(hwnd, Ordering::Release);
}

// ---------------------------------------------------------------------------
// Lógica sin sistema.

/// Dónde cuenta el ratón, en píxeles físicos desde la esquina del interior de la ventana.
/// Desde la ventana y no desde la pantalla: así moverla no lo deja anticuado.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    image: egui::Rect,
    bar: Option<egui::Rect>,
}

impl Area {
    /// `scale` es `pixels_per_point`: ya lleva el zoom de egui y el DPI de la pantalla.
    pub fn new(image: egui::Rect, bar: Option<egui::Rect>, scale: f32) -> Self {
        Self { image: image * scale, bar: bar.map(|b| b * scale) }
    }

    /// Posición en la imagen, de 0 a 1, de un punto de la pantalla. `origin` es dónde está
    /// el interior de la ventana. Arrastrando vale también fuera de la imagen, pegado al borde.
    fn place(&self, pt: (i32, i32), origin: (i32, i32), dragging: bool) -> Option<(f32, f32)> {
        if self.image.width() <= 0.0 || self.image.height() <= 0.0 {
            return None;
        }
        let p = egui::pos2((pt.0 - origin.0) as f32, (pt.1 - origin.1) as f32);
        if self.bar.is_some_and(|b| b.contains(p)) || !(dragging || self.image.contains(p)) {
            return None;
        }
        Some(normalize(p, self.image))
    }
}

/// Recorta un punto a una pantalla (`left, top, right, bottom`).
fn clamp_to(pt: (i32, i32), r: (i32, i32, i32, i32)) -> (i32, i32) {
    (pt.0.clamp(r.0, (r.2 - 1).max(r.0)), pt.1.clamp(r.1, (r.3 - 1).max(r.1)))
}

fn pack(pt: (i32, i32)) -> u64 {
    (pt.0 as u32 as u64) << 32 | pt.1 as u32 as u64
}

fn unpack(v: u64) -> (i32, i32) {
    ((v >> 32) as u32 as i32, v as u32 as i32)
}

/// Botones que vio el gancho y la interfaz aún no ha mandado: cuántos y desde cuándo (ms),
/// en un solo número para que el gancho no espere a nadie. 0: ninguno.
fn hold_add(v: u64, now: u32) -> u64 {
    (now as u64) << 32 | (v as u32).saturating_add(1) as u64
}

fn hold_done(v: u64, n: u32) -> u64 {
    match (v as u32).saturating_sub(n) {
        0 => 0,
        left => v >> 32 << 32 | left as u64,
    }
}

/// Lo que queda de espera. `None`: no hay que esperar (o ya se esperó bastante).
fn hold_left(v: u64, now: u32) -> Option<Duration> {
    let waited = now.wrapping_sub((v >> 32) as u32);
    (v as u32 > 0 && waited < HOLD_MAX).then(|| Duration::from_millis((HOLD_MAX - waited) as u64))
}

fn update(a: &AtomicU64, f: impl Fn(u64) -> u64) {
    let mut v = a.load(Ordering::Acquire);
    while let Err(now) = a.compare_exchange_weak(v, f(v), Ordering::AcqRel, Ordering::Acquire) {
        v = now;
    }
}

/// Límite de ritmo.
#[derive(Default)]
struct Pace(Option<Instant>);

impl Pace {
    fn left(&self, now: Instant) -> Duration {
        self.0.map_or(Duration::ZERO, |t| MIN_GAP.saturating_sub(now.saturating_duration_since(t)))
    }

    fn mark(&mut self, now: Instant) {
        self.0 = Some(now);
    }
}

/// Qué le toca al hilo que manda.
#[derive(Debug, PartialEq)]
enum Step {
    /// Mandar la última posición.
    Send,
    /// Mirar dónde quedó el puntero.
    Settle,
    /// Esperar por el ritmo. Con precisión y sin que nadie lo despierte.
    Sleep(Duration),
    /// Esperar hasta que lo despierten, o este tiempo.
    Park(Option<Duration>),
}

/// `settle`: lo que falta para mirar dónde quedó, si toca.
fn step(hold: Option<Duration>, dirty: bool, pace: Duration, settle: Option<Duration>) -> Step {
    match (hold, dirty, settle) {
        (Some(left), ..) => Step::Park(Some(left)),
        (None, true, _) if pace.is_zero() => Step::Send,
        (None, true, _) => Step::Sleep(pace),
        (None, false, Some(left)) if left.is_zero() => Step::Settle,
        (None, false, left) => Step::Park(left),
    }
}

/// Si el gancho se ha quedado mudo: Windows lo quita sin avisar cuando va lento, y no ve el
/// dedo en una pantalla táctil ni el ratón sobre ventanas de administrador. Entonces los
/// movimientos vuelven a salir de la interfaz.
#[derive(Default)]
struct Silence {
    seen: u32,
    frames: u32,
    /// El gancho vio moverse el ratón desde el fotograma anterior.
    fresh: bool,
}

impl Silence {
    /// Una vez por fotograma. `moved`: la interfaz ha visto moverse el puntero.
    fn frame(&mut self, seen: u32, moved: bool) {
        self.fresh = seen != self.seen;
        self.seen = seen;
        if self.fresh {
            self.frames = 0;
        } else if moved {
            self.frames = self.frames.saturating_add(1);
        }
    }

    fn deaf(&self) -> bool {
        self.frames >= SILENT_FRAMES
    }
}

// ---------------------------------------------------------------------------
// Hilos.

/// Lo que se pregunta al sistema. Aparte para poder probar el resto sin mover el ratón.
trait Desktop: Send + Sync {
    fn cursor(&self) -> Option<(i32, i32)>;
    /// El punto, recortado a la pantalla en la que cae.
    fn clamp(&self, pt: (i32, i32)) -> (i32, i32);
    /// Dónde está el interior de la ventana, si está delante y el punto cae en ella (y no en
    /// otra que la tape). Arrastrando no importa qué haya debajo.
    fn origin(&self, pt: (i32, i32), dragging: bool) -> Option<(i32, i32)>;
}

#[derive(Clone, Copy, Default)]
struct State {
    /// `None`: ahora no se manda nada.
    area: Option<Area>,
    dragging: bool,
}

struct Shared {
    started: Instant,
    stop: AtomicBool,
    active: AtomicBool,
    /// Última posición que dio el gancho, y si está por mandar.
    pos: AtomicU64,
    dirty: AtomicBool,
    /// Mandar dónde está el puntero ahora, aunque no se haya movido.
    sync: AtomicBool,
    /// Movimientos vistos por el gancho.
    seen: AtomicU32,
    hold: AtomicU64,
    state: Mutex<State>,
    moves: SharedMoves,
    desktop: Box<dyn Desktop>,
    send: Box<dyn Fn(InputEvent) + Send + Sync>,
}

impl Shared {
    fn now(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// Manda el puntero si está donde debe.
    fn send_at(&self, pt: (i32, i32)) {
        let State { area: Some(_), dragging } = *self.state() else { return };
        let Some(origin) = self.desktop.origin(pt, dragging) else { return };
        // Con el contador cogido: la interfaz no puede quedar en medio, ni esto colarse
        // entre su movimiento y su botón. Y se vuelve a mirar si aún toca.
        let mut log: MutexGuard<'_, MoveLog> = self.moves.lock().unwrap();
        let State { area, dragging } = *self.state();
        if let Some(ev) = area.and_then(|a| a.place(pt, origin, dragging)).and_then(|p| log.next(p)) {
            (self.send)(ev);
        }
    }
}

fn send_loop(s: &Shared) {
    raise_thread();
    let mut pace = Pace::default();
    let mut settle_at: Option<Instant> = None;
    while !s.stop.load(Ordering::Acquire) {
        let held = s.hold.load(Ordering::Acquire);
        let hold = hold_left(held, s.now());
        if hold.is_none() && held != 0 {
            // Caducado. Si justo ahora llega otro botón, se queda el nuevo.
            let _ = s.hold.compare_exchange(held, 0, Ordering::AcqRel, Ordering::Acquire);
            continue;
        }
        let now = Instant::now();
        let dirty = s.dirty.load(Ordering::Acquire) || s.sync.load(Ordering::Acquire);
        match step(hold, dirty, pace.left(now), settle_at.map(|t| t.saturating_duration_since(now))) {
            Step::Send => {
                pace.mark(now);
                // Primero se apaga el aviso y luego se lee: si llega otra, se vuelve a mandar.
                let sync = s.sync.swap(false, Ordering::AcqRel);
                let moved = s.dirty.swap(false, Ordering::AcqRel);
                let at = if moved { Some(s.desktop.clamp(unpack(s.pos.load(Ordering::Acquire)))) } else { s.desktop.cursor().filter(|_| sync) };
                if let Some(at) = at {
                    s.send_at(at);
                    settle_at = Some(now + SETTLE);
                }
            }
            Step::Settle => {
                pace.mark(now);
                settle_at = None;
                if let Some(at) = s.desktop.cursor() {
                    s.send_at(at);
                }
            }
            Step::Sleep(d) => std::thread::sleep(d),
            Step::Park(Some(d)) => std::thread::park_timeout(d),
            Step::Park(None) => std::thread::park(),
        }
    }
}

/// Gancho del ratón en marcha. Al soltarlo se quita.
pub struct MouseCapture {
    shared: Arc<Shared>,
    sender: Option<JoinHandle<()>>,
    /// Hilo del gancho y su id.
    hook: Option<(JoinHandle<()>, u32)>,
    silence: Silence,
}

impl MouseCapture {
    /// Pone el gancho. No manda nada hasta el primer `begin` con zona.
    pub fn start(moves: SharedMoves, send: impl Fn(InputEvent) + Send + Sync + 'static) -> Result<Self> {
        if WINDOW.load(Ordering::Acquire) == 0 {
            return Err(anyhow!("no se sabe cuál es la ventana"));
        }
        let mut me = Self::start_sender(moves, Box::new(send), Box::new(Windows))?;
        let (tx, rx) = std::sync::mpsc::channel();
        let (shared, wake) = (me.shared.clone(), me.sender.as_ref().map(|t| t.thread().clone()).expect("recién creado"));
        let thread = std::thread::Builder::new().name("desk-raton-gancho".into()).spawn(move || hook_thread(shared, wake, tx))?;
        let id = rx.recv().map_err(|_| anyhow!("el hilo del ratón terminó antes de tiempo"))??;
        me.hook = Some((thread, id));
        Ok(me)
    }

    fn start_sender(moves: SharedMoves, send: Box<dyn Fn(InputEvent) + Send + Sync>, desktop: Box<dyn Desktop>) -> Result<Self> {
        let shared = Arc::new(Shared {
            started: Instant::now(),
            stop: AtomicBool::new(false),
            active: AtomicBool::new(false),
            pos: AtomicU64::new(0),
            dirty: AtomicBool::new(false),
            sync: AtomicBool::new(false),
            seen: AtomicU32::new(0),
            hold: AtomicU64::new(0),
            state: Mutex::default(),
            moves,
            desktop,
            send,
        });
        let s = shared.clone();
        let sender = std::thread::Builder::new().name("desk-raton-envio".into()).spawn(move || send_loop(&s))?;
        Ok(Self { shared, sender: Some(sender), hook: None, silence: Silence::default() })
    }

    /// Al empezar el fotograma, antes de mandar los botones. `area`: dónde cuenta el ratón,
    /// o `None` si ahora no se manda. `moved`: la interfaz ha visto moverse el puntero.
    /// Devuelve si de los movimientos se encarga el gancho.
    pub fn begin(&mut self, area: Option<Area>, moved: bool) -> bool {
        let s = &self.shared;
        self.silence.frame(s.seen.load(Ordering::Acquire), moved);
        s.state().area = area;
        if s.active.swap(area.is_some(), Ordering::AcqRel) != area.is_some() {
            s.hold.store(0, Ordering::Release);
            s.dirty.store(false, Ordering::Release);
            // Al volver a la ventana o salir de la barra, el puntero ya está en otro sitio
            // sin que se haya movido desde entonces.
            s.sync.store(area.is_some(), Ordering::Release);
            self.wake();
        }
        !self.silence.deaf()
    }

    /// Al acabar el fotograma: cuántos botones traía (se mandaran o no) y si queda alguno
    /// pulsado en el otro PC.
    pub fn end(&mut self, buttons: u32, dragging: bool) {
        let s = &self.shared;
        s.state().dragging = dragging;
        if buttons == 0 {
            return;
        }
        // La interfaz ha llevado el puntero a donde se pulsó. Si desde entonces ha seguido
        // moviéndose, se manda otra vez dónde está ahora.
        if self.silence.fresh && s.active.load(Ordering::Acquire) {
            s.dirty.store(true, Ordering::Release);
        }
        update(&s.hold, |v| hold_done(v, buttons));
        self.wake();
    }

    fn wake(&self) {
        if let Some(t) = &self.sender {
            t.thread().unpark();
        }
    }
}

impl Drop for MouseCapture {
    fn drop(&mut self) {
        self.shared.active.store(false, Ordering::Release);
        self.shared.state().area = None;
        if let Some((thread, id)) = self.hook.take() {
            unsafe { PostThreadMessageW(id, WM_QUIT, 0, 0) };
            let _ = thread.join();
        }
        self.shared.stop.store(true, Ordering::Release);
        self.wake();
        if let Some(t) = self.sender.take() {
            let _ = t.join();
        }
    }
}

/// Prioridad alta y píxeles físicos. Estos hilos casi no trabajan, pero no pueden esperar
/// detrás de los que decodifican el vídeo.
fn raise_thread() {
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

thread_local! {
    /// Lo que usa el gancho, que es una función sin contexto. Windows la llama siempre en el
    /// hilo que lo puso.
    static HOOKED: RefCell<Option<(Arc<Shared>, Thread)>> = const { RefCell::new(None) };
}

fn hook_thread(shared: Arc<Shared>, wake: Thread, ready: std::sync::mpsc::Sender<Result<u32>>) {
    raise_thread();
    HOOKED.with(|h| *h.borrow_mut() = Some((shared, wake)));
    unsafe {
        // Crea la cola de mensajes antes de dar el id (si no, `PostThreadMessageW` falla).
        let mut msg: MSG = std::mem::zeroed();
        PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE);
        let hook = SetWindowsHookExW(WH_MOUSE_LL, Some(hook_proc), GetModuleHandleW(std::ptr::null()), 0);
        if hook.is_null() {
            let _ = ready.send(Err(anyhow!("no se pudo poner el gancho del ratón: {}", std::io::Error::last_os_error())));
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
        // Lo que mete Reflex Desk no es de la persona (igual que con el teclado).
        if m.flags & LLMHF_INJECTED == 0 || m.dwExtraInfo != crate::input_inject::EXTRA_INFO {
            let _ = HOOKED.try_with(|h| {
                if let Some((s, wake)) = &*h.borrow() {
                    note(s, wake, wparam as u32, (m.pt.x, m.pt.y));
                }
            });
        }
    }
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

/// Lo único que hace el gancho: apuntar y avisar, sin esperar a nadie.
fn note(s: &Shared, wake: &Thread, msg: u32, pt: (i32, i32)) {
    match msg {
        WM_MOUSEMOVE => {
            s.pos.store(pack(pt), Ordering::Release);
            s.seen.fetch_add(1, Ordering::AcqRel);
            if s.active.load(Ordering::Acquire) && !s.dirty.swap(true, Ordering::AcqRel) {
                wake.unpark();
            }
        }
        WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
            if s.active.load(Ordering::Acquire) {
                let now = s.now();
                update(&s.hold, |v| hold_add(v, now));
            }
        }
        _ => {}
    }
}

struct Windows;

impl Desktop for Windows {
    fn cursor(&self) -> Option<(i32, i32)> {
        let mut p = POINT { x: 0, y: 0 };
        (unsafe { GetCursorPos(&mut p) } != 0).then_some((p.x, p.y))
    }

    fn clamp(&self, pt: (i32, i32)) -> (i32, i32) {
        let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<MONITORINFO>() as u32;
        let ok = unsafe { GetMonitorInfoW(MonitorFromPoint(POINT { x: pt.0, y: pt.1 }, MONITOR_DEFAULTTONEAREST), &mut info) };
        let r = info.rcMonitor;
        if ok != 0 { clamp_to(pt, (r.left, r.top, r.right, r.bottom)) } else { pt }
    }

    fn origin(&self, pt: (i32, i32), dragging: bool) -> Option<(i32, i32)> {
        let window = WINDOW.load(Ordering::Acquire) as HWND;
        let mut o = POINT { x: 0, y: 0 };
        unsafe {
            if window.is_null() || GetForegroundWindow() != window {
                return None;
            }
            if !dragging && GetAncestor(WindowFromPoint(POINT { x: pt.0, y: pt.1 }), GA_ROOT) != window {
                return None;
            }
            (ClientToScreen(window, &mut o) != 0).then_some((o.x, o.y))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::MouseButton;
    use crate::input_capture::PointerTranslator;
    use egui::{Rect, pos2, vec2};

    const MS: fn(u64) -> Duration = Duration::from_millis;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn coordenadas_con_zoom_y_dpi() {
        // Imagen en el punto (0, 64), de 800x450 puntos, con 1,5 píxeles por punto y la
        // ventana en una pantalla a la izquierda de la principal.
        let a = Area::new(rect(0.0, 64.0, 800.0, 450.0), None, 1.5);
        let o = (-1900, 100);
        assert_eq!(a.place((-1900, 196), o, false), Some((0.0, 0.0)));
        assert_eq!(a.place((-1300, 100 + 96 + 337), o, false), Some((0.5, 337.0 / 675.0)));
        // Encima de la imagen, nada. Arrastrando, pegado al borde.
        assert_eq!(a.place((-1900, 195), o, false), None);
        assert_eq!(a.place((500, 0), o, true), Some((1.0, 0.0)));
        // La barra tapa la imagen, también al arrastrar.
        let a = Area::new(rect(0.0, 0.0, 800.0, 450.0), Some(rect(300.0, 0.0, 200.0, 50.0)), 1.5);
        assert_eq!((a.place((600, 30), (0, 0), false), a.place((600, 30), (0, 0), true)), (None, None));
        assert!(a.place((600, 90), (0, 0), false).is_some());
        assert_eq!(Area::new(rect(0.0, 0.0, 0.0, 0.0), None, 1.0).place((0, 0), (0, 0), true), None);
    }

    #[test]
    fn el_punto_se_recorta_a_la_pantalla() {
        let screen = (-1920, 0, 0, 1080);
        assert_eq!(clamp_to((-1957, 500), screen), (-1920, 500));
        assert_eq!(clamp_to((3, 1200), screen), (-1, 1079));
        for p in [(0, 0), (-1920, 1079), (i32::MIN, i32::MAX), (5, -7)] {
            assert_eq!(unpack(pack(p)), p);
        }
    }

    #[test]
    fn espera_a_los_botones() {
        assert_eq!(hold_left(0, 7), None);
        let v = hold_add(hold_add(0, 100), 110);
        assert_eq!(hold_left(v, 120), Some(MS(40)));
        // La interfaz manda uno: aún falta el otro.
        assert_eq!(hold_left(hold_done(v, 1), 120), Some(MS(40)));
        assert_eq!((hold_done(v, 2), hold_done(v, 9), hold_done(0, 1)), (0, 0, 0));
        // Uno que no llega nunca no lo deja parado.
        assert_eq!(hold_left(v, 160), None);
    }

    #[test]
    fn ritmo_y_pasos() {
        let t = Instant::now();
        let mut pace = Pace::default();
        assert_eq!(pace.left(t), Duration::ZERO);
        pace.mark(t);
        assert_eq!((pace.left(t + MS(1)), pace.left(t + MS(4)), pace.left(t + MS(900))), (MS(3), MS(0), MS(0)));
        assert_eq!(step(None, true, MS(0), None), Step::Send);
        assert_eq!(step(None, true, MS(3), Some(MS(0))), Step::Sleep(MS(3)));
        assert_eq!(step(Some(MS(20)), true, MS(0), Some(MS(0))), Step::Park(Some(MS(20))));
        assert_eq!(step(None, false, MS(3), Some(MS(6))), Step::Park(Some(MS(6))));
        assert_eq!(step(None, false, MS(0), Some(MS(0))), Step::Settle);
        assert_eq!(step(None, false, MS(0), None), Step::Park(None));
    }

    #[test]
    fn si_el_gancho_calla_vuelve_la_interfaz() {
        let mut s = Silence::default();
        s.frame(5, true);
        assert!(s.fresh && !s.deaf());
        // Quieto no es callado.
        (0..50).for_each(|_| s.frame(5, false));
        assert!(!s.fresh && !s.deaf());
        (0..SILENT_FRAMES).for_each(|_| s.frame(5, true));
        assert!(s.deaf());
        s.frame(6, true);
        assert!(!s.deaf());
    }

    /// Un escritorio de mentira: la ventana está en (0, 0) y el puntero donde se diga.
    #[derive(Clone, Default)]
    struct Fake(Arc<Mutex<(i32, i32)>>);

    impl Desktop for Fake {
        fn cursor(&self) -> Option<(i32, i32)> {
            Some(*self.0.lock().unwrap())
        }
        fn clamp(&self, pt: (i32, i32)) -> (i32, i32) {
            clamp_to(pt, (0, 0, 1000, 1000))
        }
        fn origin(&self, _: (i32, i32), _: bool) -> Option<(i32, i32)> {
            Some((0, 0))
        }
    }

    struct Rig {
        mouse: MouseCapture,
        pointer: PointerTranslator,
        cursor: Fake,
        sent: Arc<Mutex<Vec<InputEvent>>>,
    }

    impl Rig {
        fn new() -> Self {
            let (pointer, cursor, sent) = (PointerTranslator::new(), Fake::default(), Arc::<Mutex<Vec<InputEvent>>>::default());
            let s = sent.clone();
            let mouse = MouseCapture::start_sender(pointer.moves(), Box::new(move |e| s.lock().unwrap().push(e)), Box::new(cursor.clone())).unwrap();
            // Este hilo hace de hilo del gancho.
            HOOKED.with(|h| *h.borrow_mut() = Some((mouse.shared.clone(), mouse.sender.as_ref().unwrap().thread().clone())));
            Self { mouse, pointer, cursor, sent }
        }

        /// Llama al gancho como lo haría Windows, sin tocar el ratón de verdad.
        fn hook(&self, msg: u32, x: i32, y: i32) {
            *self.cursor.0.lock().unwrap() = clamp_to((x, y), (0, 0, 1000, 1000));
            let m = MSLLHOOKSTRUCT { pt: POINT { x, y }, mouseData: 0, flags: 0, time: 0, dwExtraInfo: 0 };
            unsafe { hook_proc(HC_ACTION as i32, msg as WPARAM, &m as *const _ as LPARAM) };
        }

        /// Un fotograma de la interfaz, con el orden de `drive_remote_input`.
        fn frame(&mut self, on: bool, events: &[egui::Event]) {
            let image = rect(0.0, 0.0, 1000.0, 1000.0);
            let by_hook = self.mouse.begin(on.then(|| Area::new(image, None, 1.0)), super::super::moved(events));
            let sent = self.sent.clone();
            self.pointer.send_events(events, None, image, !by_hook, |e| sent.lock().unwrap().push(e));
            self.mouse.end(super::super::button_events(events), self.pointer.dragging());
        }

        fn take(&self) -> Vec<InputEvent> {
            std::thread::sleep(MS(80));
            std::mem::take(&mut *self.sent.lock().unwrap())
        }
    }

    fn press(x: f32, y: f32, pressed: bool) -> egui::Event {
        egui::Event::PointerButton { pos: pos2(x, y), button: egui::PointerButton::Primary, pressed, modifiers: egui::Modifiers::NONE }
    }

    /// Todos los `seq` crecen en el orden en que salen, y dónde acaba el puntero.
    fn last_move(evs: &[InputEvent]) -> Option<(f32, f32)> {
        let moves: Vec<_> = evs.iter().filter_map(|e| if let InputEvent::Move { x, y, seq } = e { Some((*x, *y, *seq)) } else { None }).collect();
        assert!(moves.windows(2).all(|w| w[1].2 > w[0].2), "un movimiento viejo pisa a otro nuevo");
        moves.last().map(|m| (m.0, m.1))
    }

    #[test]
    fn manda_la_ultima_sin_pasarse_de_ritmo() {
        let mut r = Rig::new();
        r.hook(WM_MOUSEMOVE, 1, 1);
        assert!(r.take().is_empty(), "manda sin permiso");
        r.frame(true, &[]);
        assert_eq!(last_move(&r.take()), Some((0.001, 0.001)), "al activarse no dice dónde está");
        let t = Instant::now();
        for i in 0..2000 {
            r.hook(WM_MOUSEMOVE, i % 900, 5);
            if i % 10 == 0 {
                std::thread::sleep(Duration::from_micros(500));
            }
        }
        // Se pasa del borde: cuenta donde Windows lo deja.
        r.hook(WM_MOUSEMOVE, -40, 700);
        let evs = r.take();
        let most = t.elapsed().as_millis() / MIN_GAP.as_millis() + 2;
        assert!(evs.len() > 1 && evs.len() as u128 <= most, "{} de {most}", evs.len());
        assert_eq!(last_move(&evs), Some((0.0, 0.7)));
        r.frame(false, &[]);
        r.hook(WM_MOUSEMOVE, 300, 300);
        assert!(r.take().is_empty(), "sigue mandando parado");
    }

    #[test]
    fn el_clic_cae_donde_se_pulso_y_luego_sigue() {
        let mut r = Rig::new();
        r.hook(WM_MOUSEMOVE, 100, 100);
        r.frame(true, &[]);
        r.take();
        // Se pulsa en (200, 200) y el ratón sigue antes de que la interfaz se entere.
        r.hook(WM_MOUSEMOVE, 200, 200);
        r.hook(WM_LBUTTONDOWN, 200, 200);
        r.hook(WM_MOUSEMOVE, 260, 200);
        r.frame(true, &[egui::Event::PointerMoved(pos2(200.0, 200.0)), press(200.0, 200.0, true)]);
        let evs = r.take();
        let down = evs.iter().position(|e| matches!(e, InputEvent::Button { button: MouseButton::Left, down: true })).unwrap();
        assert_eq!(last_move(&evs[..down]), Some((0.2, 0.2)));
        assert_eq!(last_move(&evs), Some((0.26, 0.2)));
        // Arrastrando fuera de la imagen también sale.
        r.hook(WM_MOUSEMOVE, 5000, 400);
        assert_eq!(last_move(&r.take()), Some((0.999, 0.4)));
        r.hook(WM_LBUTTONUP, 999, 400);
        r.hook(WM_MOUSEMOVE, 500, 500);
        r.frame(true, &[press(999.0, 400.0, false)]);
        let evs = r.take();
        let up = evs.iter().position(|e| matches!(e, InputEvent::Button { down: false, .. })).unwrap();
        assert!(evs[..up].iter().all(|e| !matches!(e, InputEvent::Move { x, .. } if *x == 0.5)), "arrastra más allá de donde se soltó");
        assert_eq!(last_move(&evs), Some((0.5, 0.5)));
    }

    #[test]
    fn un_boton_que_no_llega_no_lo_deja_parado() {
        let mut r = Rig::new();
        r.frame(true, &[]);
        r.take();
        r.hook(WM_RBUTTONDOWN, 10, 10);
        r.hook(WM_MOUSEMOVE, 20, 10);
        std::thread::sleep(MS(120));
        assert_eq!(last_move(&r.take()), Some((0.02, 0.01)));
    }

    #[test]
    fn se_para_aunque_este_esperando() {
        let r = Rig::new();
        let t = Instant::now();
        drop(r);
        assert!(t.elapsed() < Duration::from_secs(1));
    }

    /// Pone y quita el gancho de verdad, sin mover nada: tiene que instalarse y acabar.
    #[test]
    fn el_gancho_se_pone_y_se_quita() {
        let hook = |w: &MouseCapture| w.hook.as_ref().map(|h| h.1);
        set_window(1);
        let m = MouseCapture::start(SharedMoves::default(), |_| {}).unwrap();
        assert!(hook(&m).is_some());
        let shared = Arc::downgrade(&m.shared);
        drop(m);
        assert!(shared.upgrade().is_none(), "queda algún hilo");
    }
}
