//! La parte de Windows: mirar el ratón en el PC ayudado, y en el que ayuda encerrar el
//! puntero y leer el ratón directamente (`WM_INPUT`, sin la aceleración de Windows) en un
//! hilo propio, para no esperar a que se pinte la ventana.

use std::collections::HashSet;
use std::sync::Arc;
use std::sync::atomic::AtomicU32;
use std::thread::JoinHandle;

use anyhow::{Result, anyhow};
use windows_sys::Win32::Foundation::{HWND, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{ClientToScreen, GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, GetRegisteredRawInputDevices, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, MOUSE_VIRTUAL_DESKTOP, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER, RAWMOUSE, RID_INPUT, RIDEV_INPUTSINK, RIDEV_REMOVE, RIM_TYPEMOUSE,
    RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

use super::*;

fn same(a: &RECT, b: &RECT) -> bool {
    (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
}

fn clip_now() -> Option<RECT> {
    let mut r = RECT::default();
    (unsafe { GetClipCursor(&mut r) } != 0).then_some(r)
}

fn is_ours(w: HWND) -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(w, &mut pid) };
    pid == std::process::id()
}

// --- PC ayudado ------------------------------------------------------------------

#[derive(Default)]
pub struct Watch {
    /// Última ventana comprobada y si le llega lo que inyectamos.
    checked: isize,
    reach: bool,
}

fn clip_kind(c: &RECT, desk: &RECT) -> Clip {
    if c.left <= desk.left && c.top <= desk.top && c.right >= desk.right && c.bottom >= desk.bottom {
        Clip::None
    } else if c.right - c.left <= 16 && c.bottom - c.top <= 16 {
        Clip::Point
    } else {
        Clip::Zone
    }
}

/// Encerrado en la esquina de arriba a la izquierda: un juego lo deja en su centro. Es un
/// programa que ha pedido una zona vacía.
fn in_corner(c: &RECT, screen: &RECT) -> bool {
    let at = |x: i32, y: i32| (c.left - x).abs() <= 2 && (c.top - y).abs() <= 2;
    c.right - c.left <= 16 && c.bottom - c.top <= 16 && (at(0, 0) || at(screen.left, screen.top))
}

impl Watch {
    pub fn look(&mut self, admin: bool) -> Look {
        unsafe {
            let fg = GetForegroundWindow();
            if fg.is_null() || is_ours(fg) {
                return Look::default();
            }
            if self.checked != fg as isize {
                self.checked = fg as isize;
                self.reach = crate::input_inject::can_reach(fg as isize);
            }
            let mut ci = CURSORINFO { cbSize: size_of::<CURSORINFO>() as u32, ..Default::default() };
            if !(self.reach || admin) || GetCursorInfo(&mut ci) == 0 {
                return Look::default();
            }
            let hidden = if ci.flags != 0 { Some(false) } else { (GetSystemMetrics(SM_MOUSEPRESENT) != 0).then_some(true) };
            let (x, y) = (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN));
            let desk = RECT { left: x, top: y, right: x + GetSystemMetrics(SM_CXVIRTUALSCREEN), bottom: y + GetSystemMetrics(SM_CYVIRTUALSCREEN) };
            let (mut w, mut mi) = (RECT::default(), MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() });
            let full = GetWindowRect(fg, &mut w) != 0 && GetMonitorInfoW(MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 && clip_kind(&w, &mi.rcMonitor) == Clip::None;
            Look {
                window: fg as isize,
                full,
                hidden,
                clip: clip_now().map_or(Clip::None, |c| if in_corner(&c, &mi.rcMonitor) { Clip::None } else { clip_kind(&c, &desk) }),
                at: (ci.ptScreenPos.x, ci.ptScreenPos.y),
                asked: crate::input_inject::last_point(),
            }
        }
    }
}

// --- PC que ayuda ------------------------------------------------------------------

/// Hay un puntero encerrado. Al ponerlo a `false`, su hilo lo suelta.
static HELD: AtomicBool = AtomicBool::new(false);
static ESCAPED: AtomicBool = AtomicBool::new(false);
/// La Z del atajo sigue pulsada: ni sus repeticiones ni soltarla van a ninguna parte.
static EATING: AtomicBool = AtomicBool::new(false);

pub fn take_escape() -> bool {
    ESCAPED.swap(false, Ordering::AcqRel)
}

/// Lo llama la captura del teclado con cada tecla. `true`: es del atajo para soltar el
/// ratón y no se manda. Lo suelta aquí mismo, sin esperar a la ventana.
pub fn escape_key(pressed: &Mutex<HashSet<(u16, bool)>>, vk: u32, down: bool) -> bool {
    if vk != 0x5A {
        return false;
    }
    if !down {
        return EATING.swap(false, Ordering::AcqRel);
    }
    if EATING.load(Ordering::Acquire) {
        return true;
    }
    if !HELD.load(Ordering::Acquire) || !is_escape(&pressed.lock().unwrap(), vk) {
        return false;
    }
    EATING.store(true, Ordering::Release);
    ESCAPED.store(true, Ordering::Release);
    HELD.store(false, Ordering::Release);
    unsafe { ClipCursor(std::ptr::null()) };
    true
}

struct Link {
    totals: Mutex<Totals>,
    /// Dónde se encierra, en píxeles de la ventana.
    point: Mutex<(i32, i32)>,
    /// Última señal de vida de la ventana.
    kept: Mutex<Instant>,
    alive: AtomicBool,
    sink: Box<dyn Fn(Channel, Vec<u8>) + Send + Sync>,
}

impl Link {
    fn send(&self, ch: Channel) {
        let mut t = self.totals.lock().unwrap();
        let data = t.next();
        (self.sink)(ch, data);
    }
}

/// El puntero encerrado. Al soltarlo queda libre.
pub struct Hold {
    link: Arc<Link>,
    id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Hold {
    pub fn start(point: (i32, i32), sink: impl Fn(Channel, Vec<u8>) + Send + Sync + 'static) -> Result<Self> {
        static TIMES: AtomicU32 = AtomicU32::new(0);
        let totals = Totals::new(TIMES.fetch_add(1, Ordering::Relaxed) + 1);
        let link = Arc::new(Link { totals: Mutex::new(totals), point: Mutex::new(point), kept: Mutex::new(Instant::now()), alive: AtomicBool::new(true), sink: Box::new(sink) });
        let (tx, rx) = std::sync::mpsc::channel();
        let l = link.clone();
        let thread = std::thread::Builder::new().name("desk-juego".into()).spawn(move || {
            match Session::start() {
                Ok(mut s) => {
                    let _ = tx.send(Ok(unsafe { GetCurrentThreadId() }));
                    s.run(&l);
                }
                Err(e) => drop(tx.send(Err(e))),
            }
            l.alive.store(false, Ordering::Release);
        })?;
        let id = rx.recv().map_err(|_| anyhow!("el hilo terminó antes de tiempo"))??;
        Ok(Self { link, id, thread: Some(thread) })
    }

    pub fn alive(&self) -> bool {
        self.link.alive.load(Ordering::Acquire)
    }

    /// La ventana sigue ahí, y este es el centro de la imagen.
    pub fn keep(&self, point: (i32, i32)) {
        *self.link.point.lock().unwrap() = point;
        *self.link.kept.lock().unwrap() = Instant::now();
    }

    /// Manda ya lo movido, por el canal de los clics.
    pub fn flush(&self) {
        self.link.send(Channel::Ctl);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        HELD.store(false, Ordering::Release);
        self.link.alive.store(false, Ordering::Release);
        if let Some(t) = self.thread.take() {
            unsafe { PostThreadMessageW(self.id, WM_NULL, 0, 0) };
            let _ = t.join();
        }
    }
}

const MOUSE: (u16, u16) = (1, 2);

/// Quién recibe ahora el ratón directo en este proceso (winit).
fn registered() -> Option<RAWINPUTDEVICE> {
    unsafe {
        let mut n = 0u32;
        GetRegisteredRawInputDevices(std::ptr::null_mut(), &mut n, size_of::<RAWINPUTDEVICE>() as u32);
        let mut v = vec![RAWINPUTDEVICE::default(); n as usize];
        let got = GetRegisteredRawInputDevices(v.as_mut_ptr(), &mut n, size_of::<RAWINPUTDEVICE>() as u32);
        v.truncate(if got == u32::MAX { 0 } else { got as usize });
        v.into_iter().find(|d| (d.usUsagePage, d.usUsage) == MOUSE)
    }
}

fn register(d: RAWINPUTDEVICE) -> bool {
    unsafe { RegisterRawInputDevices(&d, 1, size_of::<RAWINPUTDEVICE>() as u32) != 0 }
}

/// Lectura directa del ratón en este hilo. Al soltarla vuelve a quien la tenía.
struct RawMouse {
    window: HWND,
    before: Option<RAWINPUTDEVICE>,
}

impl RawMouse {
    fn start() -> Result<Self> {
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        let window = unsafe { CreateWindowExW(0, class.as_ptr(), std::ptr::null(), 0, 0, 0, 0, 0, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null()) };
        if window.is_null() {
            return Err(anyhow!("sin ventana: {}", std::io::Error::last_os_error()));
        }
        let raw = Self { window, before: registered() };
        // Con el destino en otro hilo hace falta `INPUTSINK`; si la ventana de la sesión
        // deja de estar delante se para enseguida.
        if !register(RAWINPUTDEVICE { usUsagePage: MOUSE.0, usUsage: MOUSE.1, dwFlags: RIDEV_INPUTSINK, hwndTarget: window }) {
            return Err(anyhow!("sin lectura directa: {}", std::io::Error::last_os_error()));
        }
        Ok(raw)
    }
}

impl Drop for RawMouse {
    fn drop(&mut self) {
        register(self.before.unwrap_or(RAWINPUTDEVICE { usUsagePage: MOUSE.0, usUsage: MOUSE.1, dwFlags: RIDEV_REMOVE, hwndTarget: std::ptr::null_mut() }));
        unsafe { DestroyWindow(self.window) };
    }
}

/// Lo que se ha movido según un `WM_INPUT`. Las tabletas y las máquinas virtuales dan la
/// posición (de 0 a 65535): se resta la anterior.
fn raw_delta(m: &RAWMOUSE, size: impl Fn(bool) -> (i32, i32), last: &mut Option<(i32, i32)>) -> (i32, i32) {
    if m.usFlags & MOUSE_MOVE_ABSOLUTE == 0 {
        return (m.lLastX, m.lLastY);
    }
    let (w, h) = size(m.usFlags & MOUSE_VIRTUAL_DESKTOP != 0);
    let px = |v: i32, len: i32| (v as i64 * len as i64 / 65536) as i32;
    let at = (px(m.lLastX, w), px(m.lLastY, h));
    let was = last.replace(at).unwrap_or(at);
    (at.0 - was.0, at.1 - was.1)
}

struct Session {
    raw: RawMouse,
    window: HWND,
    clip: Option<RECT>,
    absolute: Option<(i32, i32)>,
}

impl Session {
    fn start() -> Result<Self> {
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let window = unsafe { GetForegroundWindow() };
        if window.is_null() || !is_ours(window) {
            // No es un fallo: se intentará otra vez cuando vuelva a estar delante.
            return Ok(Self { raw: RawMouse::start()?, window: std::ptr::null_mut(), clip: None, absolute: None });
        }
        let raw = RawMouse::start()?;
        HELD.store(true, Ordering::Release);
        Ok(Self { raw, window, clip: None, absolute: None })
    }

    fn run(&mut self, link: &Link) {
        let mut pace = Pacer::default();
        // Si la ventana se queda colgada o se esconde, el ratón queda libre igualmente.
        while HELD.load(Ordering::Acquire) && link.alive.load(Ordering::Acquire) && unsafe { GetForegroundWindow() } == self.window && link.kept.lock().unwrap().elapsed() < ms(1500) {
            self.confine(*link.point.lock().unwrap());
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                if msg.message == WM_INPUT {
                    let (dx, dy) = self.read(msg.lParam as _);
                    if (dx, dy) != (0, 0) {
                        link.totals.lock().unwrap().add(dx, dy);
                        pace.moved();
                    }
                }
                unsafe { DispatchMessageW(&msg) };
                if pace.wait(Instant::now()) == Some(Duration::ZERO) {
                    break;
                }
            }
            let now = Instant::now();
            let wait = pace.wait(now);
            if wait == Some(Duration::ZERO) {
                link.send(Channel::Pos);
                pace.sent(now);
                continue;
            }
            // Se despierta con el ratón; si no, para vigilar que todo siga en su sitio.
            let wait = wait.unwrap_or(ms(50)).clamp(ms(1), ms(50)).as_millis() as u32;
            unsafe { MsgWaitForMultipleObjectsEx(0, std::ptr::null(), wait, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        }
    }

    fn read(&mut self, h: HRAWINPUT) -> (i32, i32) {
        unsafe {
            let mut r = RAWINPUT::default();
            let mut size = size_of::<RAWINPUT>() as u32;
            let got = GetRawInputData(h, RID_INPUT, (&raw mut r).cast(), &mut size, size_of::<RAWINPUTHEADER>() as u32);
            // Lo que inyecta Reflex Desk no es de la persona.
            if got == u32::MAX || r.header.dwType != RIM_TYPEMOUSE || r.data.mouse.ulExtraInformation as usize == crate::input_inject::EXTRA_INFO {
                return (0, 0);
            }
            let size = |desk: bool| if desk { (GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN)) } else { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
            raw_delta(&r.data.mouse, size, &mut self.absolute)
        }
    }

    /// Un solo píxel en el centro de la imagen. winit lo quita al cambiar el puntero, así
    /// que se comprueba siempre.
    fn confine(&mut self, (x, y): (i32, i32)) {
        let mut p = POINT { x, y };
        unsafe { ClientToScreen(self.window, &mut p) };
        let r = RECT { left: p.x, top: p.y, right: p.x + 1, bottom: p.y + 1 };
        if clip_now().is_none_or(|c| !same(&c, &r)) {
            unsafe { ClipCursor(&r) };
        }
        self.clip = Some(r);
    }
}

impl Drop for Session {
    fn drop(&mut self) {
        HELD.store(false, Ordering::Release);
        // Solo se quita el nuestro: puede haber ya otro programa delante con el suyo.
        if self.clip.zip(clip_now()).is_some_and(|(mine, now)| same(&mine, &now)) {
            unsafe { ClipCursor(std::ptr::null()) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    #[test]
    fn tipos_de_encierro() {
        let desk = rect(-1920, 0, 1920, 1080);
        assert_eq!(clip_kind(&desk, &desk), Clip::None);
        assert_eq!(clip_kind(&rect(0, 0, 1920, 1080), &desk), Clip::Zone);
        assert_eq!(clip_kind(&rect(960, 540, 961, 541), &desk), Clip::Point);
        let second = rect(-1920, 0, 0, 1080);
        assert!(in_corner(&rect(0, 0, 0, 0), &second) && in_corner(&rect(-1920, 0, -1919, 1), &second));
        assert!(!in_corner(&rect(960, 540, 961, 541), &second) && !in_corner(&rect(0, 0, 1920, 1080), &second));
    }

    #[test]
    fn deltas_sin_acelerar_y_de_posicion() {
        let size = |desk| if desk { (3840, 1080) } else { (1920, 1080) };
        let mut last = None;
        let m = |flags, x, y| RAWMOUSE { usFlags: flags, lLastX: x, lLastY: y, ..Default::default() };
        assert_eq!(raw_delta(&m(0, -7, 3), size, &mut last), (-7, 3));
        // La primera posición no mueve nada.
        assert_eq!(raw_delta(&m(MOUSE_MOVE_ABSOLUTE, 32768, 32768), size, &mut last), (0, 0));
        assert_eq!(raw_delta(&m(MOUSE_MOVE_ABSOLUTE, 65535, 32768), size, &mut last), (959, 0));
    }

    /// Un programa que responde a cada movimiento nuestro con uno suyo, y un juego que lee el
    /// ratón directamente. El puntero se manda a donde ya está: se queda quieto.
    #[test]
    #[ignore]
    fn un_programa_que_responde_a_lo_nuestro_deja_de_verlo() {
        use windows_sys::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
        use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{INPUT, INPUT_0, INPUT_MOUSE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_MOVE, MOUSEEVENTF_VIRTUALDESK, MOUSEINPUT, SendInput};
        static SEEN: AtomicU32 = AtomicU32::new(0);
        const THEIRS: usize = 0x1234_5678;
        fn inject(extra: usize) {
            std::thread::spawn(move || unsafe {
                let mut p = POINT::default();
                GetCursorPos(&mut p);
                let size = |k| GetSystemMetrics(k);
                let at = |v: i32, from: i32, len: i32| (((v - from) as i64 * 65536 + 32768) / len as i64) as i32;
                let (x, y) = (at(p.x, size(SM_XVIRTUALSCREEN), size(SM_CXVIRTUALSCREEN)), at(p.y, size(SM_YVIRTUALSCREEN), size(SM_CYVIRTUALSCREEN)));
                let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dx: x, dy: y, mouseData: 0, dwFlags: MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK, time: 0, dwExtraInfo: extra } } };
                SendInput(1, &i, size_of::<INPUT>() as i32)
            });
        }
        unsafe extern "system" fn theirs(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
            let m = unsafe { &*(l as *const MSLLHOOKSTRUCT) };
            if m.dwExtraInfo == crate::input_inject::EXTRA_INFO {
                SEEN.fetch_add(1, Ordering::Relaxed);
                inject(THEIRS);
            }
            unsafe { CallNextHookEx(std::ptr::null_mut(), code, w, l) }
        }
        let raw = RawMouse::start().unwrap();
        let watch = crate::local_mouse::MouseWatch::start(Default::default()).unwrap();
        // El suyo, después: ve lo nuestro antes que nosotros.
        let hook = unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(theirs), GetModuleHandleW(std::ptr::null()), 0) };
        let m = crate::capture::Monitor { name: String::new(), left: 0, top: 0, width: 1920, height: 1080, primary: true };
        let round = || {
            crate::input_inject::note_move(&InputEvent::MoveBy { dx: 0, dy: 0 }, &m);
            SEEN.store(0, Ordering::Relaxed);
            let mut game = 0;
            for _ in 0..10 {
                inject(crate::input_inject::EXTRA_INFO);
                let until = Instant::now() + ms(40);
                while Instant::now() < until {
                    let mut msg = MSG::default();
                    while unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } != 0 {
                        if msg.message == WM_INPUT {
                            let (mut r, mut size) = (RAWINPUT::default(), size_of::<RAWINPUT>() as u32);
                            unsafe { GetRawInputData(msg.lParam as _, RID_INPUT, (&raw mut r).cast(), &mut size, size_of::<RAWINPUTHEADER>() as u32) };
                            game += unsafe { r.data.mouse.ulExtraInformation as usize == THEIRS } as u32;
                        }
                        unsafe { DispatchMessageW(&msg) };
                    }
                    std::thread::sleep(ms(1));
                }
            }
            (SEEN.load(Ordering::Relaxed), game, crate::local_mouse::blocked_note().is_some())
        };
        let (first, then) = (round(), round());
        unsafe { UnhookWindowsHookEx(hook) };
        drop((watch, raw));
        println!("(ve lo nuestro, le llega al juego, se para algo): al empezar {first:?}, después {then:?}");
        assert!(first.0 > 0 && first.2, "la prueba no reproduce el fallo");
        assert_eq!(then, (0, 0, false));
    }

    /// Solo se registra y se devuelve; no se toca el puntero.
    #[test]
    fn la_lectura_directa_vuelve_a_quien_la_tenia() {
        let first = RawMouse::start().unwrap();
        let second = RawMouse::start().unwrap();
        assert_eq!(registered().unwrap().hwndTarget, second.window);
        drop(second);
        assert_eq!(registered().unwrap().hwndTarget, first.window);
        drop(first);
        assert!(registered().is_none());
    }

    #[test]
    fn el_atajo_no_se_manda_y_avisa_una_vez() {
        let pressed = Mutex::new(HashSet::from([(0x1D, false), (0x38, false)]));
        // Sin puntero encerrado, Ctrl+Alt+Z es del otro PC.
        assert!(!escape_key(&pressed, 0x5A, true) && !escape_key(&pressed, 0x5A, false));
        EATING.store(true, Ordering::Release);
        // La repetición y soltarla no van a ninguna parte; la siguiente ya es normal.
        assert!(escape_key(&pressed, 0x5A, true) && escape_key(&pressed, 0x5A, false));
        assert!(!escape_key(&pressed, 0x5A, true));
    }
}
