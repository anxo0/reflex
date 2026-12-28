//! Inyección de ratón y teclado en el PC ayudado, con `SendInput`.
//!
//! - Ratón en coordenadas absolutas sobre el escritorio virtual
//!   (`MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK`), teniendo en cuenta el monitor
//!   que se está viendo.
//! - Teclado por código de escaneo (`KEYEVENTF_SCANCODE`, más `KEYEVENTF_EXTENDEDKEY`
//!   para las teclas con prefijo E0): manda la distribución de teclado de este PC.
//! - Registro de lo pulsado: se suelta todo al cortar, al quitar el permiso de control
//!   y cuando una tecla lleva más de 30 s pulsada sin noticias (sin repeticiones).
//! - Ventanas de administrador: `SendInput` no llega a ellas (UIPI) y falla en silencio,
//!   así que se avisa al que ayuda.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ACCESS_DENIED, HANDLE};
use windows_sys::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, QueryFullProcessImageNameW, PROCESS_QUERY_LIMITED_INFORMATION};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSEINPUT,
};
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    ClipCursor, GetAncestor, CURSORINFO, GetClipCursor, GetCursorInfo, GetCursorPos, GetWindowRect, WindowFromPoint, GA_ROOT,
    GetForegroundWindow, GetSystemMetrics, GetWindowLongPtrW, GetWindowThreadProcessId, GWL_EXSTYLE, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_MOUSEPRESENT, SM_XVIRTUALSCREEN,
    SM_YVIRTUALSCREEN, WS_EX_TRANSPARENT, XBUTTON1, XBUTTON2,
};

use super::{LAST_POINT, LAST_REMOTE_CLICK, PressedRegistry, STALE_KEY, norm_to_pixel, note_point};
use crate::capture::Monitor;
use crate::input::{seq_is_newer, InputEvent, InputNotice, MouseButton};

/// Marca en `dwExtraInfo` de lo que inyectamos, por si hay que reconocerlo.
static LOGGED_KEY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub const EXTRA_INFO: usize = 0x5245_464C; // «REFL»

/// Rectángulo del escritorio virtual (todos los monitores), en píxeles físicos.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VirtualDesk {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

impl VirtualDesk {
    /// El escritorio virtual ahora mismo (`SM_XVIRTUALSCREEN` y compañía).
    pub fn current() -> Self {
        unsafe {
            Self {
                left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                width: GetSystemMetrics(SM_CXVIRTUALSCREEN),
                height: GetSystemMetrics(SM_CYVIRTUALSCREEN),
            }
        }
    }
}

/// Coordenadas absolutas de `SendInput` (0 a 65535) para un píxel del escritorio virtual.
/// Windows hace `píxel = abs * ancho / 65536` redondeando hacia abajo; aquí se calcula
/// el menor `abs` que cae en el píxel pedido, para que no se desplace uno a la izquierda.
pub fn pixel_to_absolute(px: i32, py: i32, vd: &VirtualDesk) -> (i32, i32) {
    let axis = |p: i32, start: i32, len: i32| -> i32 {
        let len = len.max(1) as i64;
        let off = ((p - start) as i64).clamp(0, len - 1);
        ((off * 65536 + len - 1) / len).min(65535) as i32
    };
    (axis(px, vd.left, vd.width), axis(py, vd.top, vd.height))
}

/// Cuenta las veces seguidas que el puntero no está en ninguno de los sitios a los que se
/// acaba de mandar. Los movimientos llegan cada 4 ms: se mira cada [`Stray::EVERY`].
#[derive(Default)]
struct Stray {
    recent: VecDeque<((i32, i32), Instant)>,
    looked: Option<Instant>,
    times: u32,
    /// Las veces que se ha ido desde que se contó, aunque vuelva entre medias.
    left: u32,
}

impl Stray {
    const EVERY: Duration = Duration::from_millis(12);

    fn sent(&mut self, at: (i32, i32), now: Instant) {
        self.recent.push_back((at, now));
        while self.recent.len() > 1 && self.recent.front().is_some_and(|(_, t)| now.saturating_duration_since(*t) > Duration::from_millis(100)) {
            self.recent.pop_front();
        }
    }

    /// Si toca mirar dónde está el puntero, el último sitio al que se mandó.
    fn due(&mut self, now: Instant) -> Option<(i32, i32)> {
        let (at, last) = *self.recent.back()?;
        // Tras una pausa pudo moverlo la persona: se empieza de nuevo.
        if now.saturating_duration_since(last) > Duration::from_millis(500) {
            *self = Self::default();
            return None;
        }
        // Windows tarda un poco en aplicar el primero.
        let since = self.looked.unwrap_or(self.recent.front()?.1);
        (now.saturating_duration_since(since) >= Self::EVERY).then_some(at)
    }

    fn look(&mut self, cursor: (i32, i32), now: Instant) -> u32 {
        self.looked = Some(now);
        let near = |p: (i32, i32)| (p.0 - cursor.0).abs() <= 40 && (p.1 - cursor.1).abs() <= 40;
        self.times = if self.recent.iter().any(|(p, _)| near(*p)) { 0 } else { self.times + 1 };
        self.left += (self.times > 0) as u32;
        self.times
    }
}

/// Aplica en este PC los eventos que manda el que ayuda.
pub struct Injector {
    enabled: bool,
    pressed: PressedRegistry,
    last_seq: Option<u32>,
    /// Última ventana en primer plano que se comprobó, y si se avisó por ella.
    checked_window: isize,
    self_elevated: bool,
    /// Para ver si el puntero se queda donde se manda.
    stray: Stray,
    strayed_logged: Option<Instant>,
    strayed_told: Option<Instant>,
    held_at: Option<Instant>,
    returned: u32,
    returned_told: Option<Instant>,
    /// Pantalla del último evento y dónde estaba el puntero en ella (de 0 a 1).
    monitor: Option<Monitor>,
    last_move: Option<(f32, f32, u32)>,
    /// Ha cambiado la pantalla y el puntero aún está en la de antes.
    behind: bool,
}

impl Default for Injector {
    fn default() -> Self {
        Self::new()
    }
}

impl Injector {
    /// Empieza con el control permitido.
    pub fn new() -> Self {
        Self { enabled: true, pressed: PressedRegistry::default(), last_seq: None, checked_window: 0, self_elevated: process_is_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false), stray: Stray::default(), strayed_logged: None, strayed_told: None, held_at: None, returned: 0, returned_told: None, monitor: None, last_move: None, behind: false }
    }

    /// Permiso de control. Al quitarlo se suelta todo y se ignora lo que llegue.
    pub fn set_enabled(&mut self, on: bool) {
        if !on {
            self.release_all();
        }
        self.enabled = on;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    /// Aplica un evento sobre `monitor` (el que se está mandando en vídeo). Devuelve un
    /// aviso para el que ayuda si algo no se pudo hacer.
    pub fn apply(&mut self, ev: &InputEvent, monitor: &Monitor) -> Option<InputNotice> {
        self.tick();
        if !self.enabled {
            return None;
        }
        if self.monitor.as_ref() != Some(monitor) {
            // Otra pantalla: lo que se arrastraba se suelta, y un clic sin mover antes el
            // ratón no puede caer en la de antes (quizá ya no se comparte).
            self.behind = self.monitor.is_some();
            self.monitor = Some(monitor.clone());
            if self.behind {
                let buttons = self.pressed.take_buttons();
                send(&buttons.into_iter().map(|b| button_input(b, false)).collect::<Vec<_>>());
            }
        }
        if let (true, InputEvent::Button { down: true, .. } | InputEvent::Wheel { .. }, Some((x, y, seq))) = (self.behind, ev, self.last_move) {
            self.last_seq = None;
            self.apply(&InputEvent::Move { x, y, seq }, monitor);
        }
        match *ev {
            InputEvent::Move { x, y, seq } => {
                if let Some(last) = self.last_seq {
                    // El mismo otra vez es volver a llevar el puntero a su sitio (`local_mouse`).
                    if seq != last && !seq_is_newer(seq, last) {
                        return None; // llegó tarde por el canal sin orden
                    }
                }
                self.last_seq = Some(seq);
                self.last_move = Some((x, y, seq));
                self.behind = false;
                let (px, py) = norm_to_pixel(x, y, monitor);
                note_point(px, py);
                self.check_stray(monitor);
                self.stray.sent((px, py), Instant::now());
                let (ax, ay) = pixel_to_absolute(px, py, &VirtualDesk::current());
                send(&[mouse(ax, ay, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK)]);
                None
            }
            InputEvent::MoveBy { dx, dy } => {
                (self.last_move, self.behind) = (None, false);
                self.stray = Stray::default();
                super::note_move(ev, monitor);
                if (dx, dy) != (0, 0) {
                    super::relative::note(dx, dy);
                    send(&[mouse(dx, dy, 0, MOUSEEVENTF_MOVE)]);
                }
                None
            }
            InputEvent::Button { .. } | InputEvent::Key { .. } if panel_guard(ev, false).is_some() => Some(InputNotice::ProtectedPanel),
            InputEvent::Button { button, down } => {
                if down {
                    self.pressed.button_down(button);
                } else if !self.pressed.button_up(button) {
                    return None; // soltar algo que no pulsamos: no lo tocamos
                }
                send(&[button_input(button, down)]);
                if down { self.check_foreground() } else { None }
            }
            InputEvent::Wheel { dx, dy } => {
                let mut v = Vec::new();
                if dy != 0 {
                    v.push(mouse(0, 0, dy as u32, MOUSEEVENTF_WHEEL));
                }
                if dx != 0 {
                    v.push(mouse(0, 0, dx as u32, MOUSEEVENTF_HWHEEL));
                }
                send(&v);
                self.check_foreground()
            }
            InputEvent::Key { sc, extended, down } => {
                if !LOGGED_KEY.swap(true, std::sync::atomic::Ordering::Relaxed) {
                    crate::logs::log("Teclado: primera tecla recibida del otro PC");
                }
                if down {
                    self.pressed.key_down(sc, extended, Instant::now());
                } else if !self.pressed.key_up(sc, extended) {
                    return None;
                }
                send(&[key_input(sc, extended, down)]);
                if down { self.check_foreground() } else { None }
            }
            InputEvent::ReleaseAll => {
                self.release_all();
                None
            }
            // Sin un servicio de Windows no se puede abrir la pantalla segura.
            InputEvent::CtrlAltDel => Some(InputNotice::CtrlAltDelUnavailable),
        }
    }

    /// Si el puntero ha aparecido en la esquina de la pantalla sin que nadie lo lleve allí,
    /// se devuelve a donde lo dejó el otro PC. `check_stray` solo actúa al moverlo, y al
    /// parar se quedaba en la esquina. Con un juego que lo atrapa no se toca.
    /// `true`: hay que volver a llevarlo.
    pub fn left_its_place(&mut self, monitor: &Monitor) -> bool {
        let now = Instant::now();
        if !self.enabled || self.held_at.is_some_and(|t| now - t < Duration::from_millis(8)) || crate::game_mouse::captured_here() {
            return false;
        }
        self.held_at = Some(now);
        // Sin moverlo el otro PC, si está en la esquina es que lo dejó ahí la persona.
        if !super::remote_moved_recently() {
            return false;
        }
        let Some((x, y)) = super::last_point() else { return false };
        let mut pt = POINT { x: 0, y: 0 };
        if unsafe { GetCursorPos(&mut pt) } == 0 || ![(0, 0), (monitor.left, monitor.top)].into_iter().any(|c| super::jumped_to(c, (pt.x, pt.y), (x, y))) {
            return false;
        }
        let mut c = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        if unsafe { GetClipCursor(&mut c) } != 0 && !((c.left..c.right).contains(&x) && (c.top..c.bottom).contains(&y)) {
            unsafe { ClipCursor(std::ptr::null()) };
        }
        self.returned += 1;
        if self.returned_told.is_none_or(|t| now - t > Duration::from_secs(10)) {
            self.returned_told = Some(now);
            crate::health::note(format!("Ratón: devuelto de la esquina {} veces (zona {},{} a {},{}; ventana de administrador delante: {}); {}", self.returned, c.left, c.top, c.right, c.bottom, if window_is_elevated(unsafe { GetForegroundWindow() }) { "sí" } else { "no" }, crate::local_mouse::who_moves()));
        }
        true
    }

    /// Mira si el puntero sigue donde se dejó. Si otro programa se lo lleva una y otra vez
    /// (por ejemplo un juego que lo encierra en su ventana), queda en el registro quién
    /// está delante, y se quita el encierro si no deja llegar a donde se pide.
    fn check_stray(&mut self, monitor: &Monitor) {
        let now = Instant::now();
        let Some((x, y)) = self.stray.due(now) else { return };
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        if unsafe { GetCursorInfo(&mut ci) } == 0 {
            return;
        }
        let pt = ci.ptScreenPos;
        let seen = self.stray.look((pt.x, pt.y), now);
        if self.stray.left >= 10 && self.strayed_told.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            (self.stray.left, self.strayed_told) = (0, Some(now));
            let mut c = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            unsafe { GetClipCursor(&mut c) };
            crate::health::note(format!(
                "Ratón: se manda a {x},{y} y se va a {},{} (estado {}, ratón conectado {}, zona {},{} a {},{}); {}",
                pt.x, pt.y, ci.flags, unsafe { GetSystemMetrics(SM_MOUSEPRESENT) }, c.left, c.top, c.right, c.bottom, crate::local_mouse::who_moves()
            ));
        }
        // Escondido puede ser un juego: se deja tiempo a que `game_mouse` lo reconozca.
        if seen < if ci.flags == 0 { 40 } else { 5 } {
            return;
        }
        let mut clip = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        let clipped = unsafe { GetClipCursor(&mut clip) } != 0 && !((clip.left..clip.right).contains(&x) && (clip.top..clip.bottom).contains(&y));
        if self.strayed_logged.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            self.strayed_logged = Some(Instant::now());
            let hwnd = unsafe { GetForegroundWindow() };
            crate::logs::log(format!(
                "Ratón: se manda a {x},{y} y está en {},{} (zona permitida {},{} a {},{}; pantalla {} en {},{}; delante: {}{})",
                pt.x,
                pt.y,
                clip.left,
                clip.top,
                clip.right,
                clip.bottom,
                monitor.name,
                monitor.left,
                monitor.top,
                window_exe(hwnd),
                if window_is_elevated(hwnd) { ", de administrador" } else { "" }
            ));
        }
        if clipped {
            unsafe { ClipCursor(std::ptr::null()) };
        }
    }

    /// Suelta todo lo que tengamos pulsado en este PC.
    pub fn release_all(&mut self) {
        let (keys, buttons) = self.pressed.take_all();
        let mut v: Vec<INPUT> = keys.into_iter().map(|(sc, e)| key_input(sc, e, false)).collect();
        v.extend(buttons.into_iter().map(|b| button_input(b, false)));
        send(&v);
    }

    /// Suelta las teclas que llevan más de 30 s sin noticias. `apply` ya lo llama; la
    /// sesión debería llamarlo también de vez en cuando (por ejemplo cada segundo) por
    /// si el otro PC deja de mandar.
    pub fn tick(&mut self) {
        let stale = self.pressed.take_stale(Instant::now(), STALE_KEY);
        if !stale.is_empty() {
            crate::logs::log(format!("Reflex Desk: se sueltan {} teclas pulsadas sin noticias", stale.len()));
            let v: Vec<INPUT> = stale.into_iter().map(|(sc, e)| key_input(sc, e, false)).collect();
            send(&v);
        }
    }

    /// Avisa (una vez por ventana) si la ventana en primer plano es de administrador y
    /// nosotros no: Windows no deja que le lleguen nuestras teclas ni clics.
    fn check_foreground(&mut self) -> Option<InputNotice> {
        if self.self_elevated {
            return None;
        }
        let hwnd = unsafe { GetForegroundWindow() };
        if hwnd.is_null() || hwnd as isize == self.checked_window {
            return None;
        }
        self.checked_window = hwnd as isize;
        window_is_elevated(hwnd).then_some(InputNotice::ElevatedWindow)
    }
}

impl Drop for Injector {
    fn drop(&mut self) {
        self.release_all();
    }
}

/// El panel de Reflex Desk de este PC no se toca desde fuera, salvo su botón de
/// minimizar: así nadie se da permisos ni quita el aviso. Con permisos de administrador
/// (`admin`) sí se toca: quien está delante ya ha dado el PC entero. Devuelve el aviso
/// si `ev` es un clic o una tecla que iría al panel y no puede.
pub fn panel_guard(ev: &InputEvent, admin: bool) -> Option<InputNotice> {
    if let InputEvent::Button { down: true, .. } = *ev {
        *LAST_REMOTE_CLICK.lock().unwrap() = Some(std::time::Instant::now());
    }
    let blocked = !admin && match *ev {
        InputEvent::Button { down: true, .. } => on_protected_panel(),
        InputEvent::Key { down: true, .. } => foreground_is_ours(),
        _ => false,
    };
    // Para el registro: si los clics llegan y si es el panel quien no los deja pasar.
    if let InputEvent::Button { down: true, .. } = *ev {
        use std::sync::atomic::{AtomicBool, Ordering};
        static LOGGED: [AtomicBool; 2] = [AtomicBool::new(false), AtomicBool::new(false)];
        if !LOGGED[blocked as usize].swap(true, Ordering::Relaxed) {
            crate::logs::log(if blocked { "Ratón: clic del otro PC bloqueado, está sobre el panel de Reflex Desk" } else { "Ratón: primer clic recibido del otro PC" });
        }
    }
    blocked.then_some(InputNotice::ProtectedPanel)
}

/// Si la ventana de delante es de este proceso (el panel de Reflex Desk).
fn foreground_is_ours() -> bool {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid == std::process::id()
}

/// Si el puntero está sobre una ventana de este proceso, fuera de la esquina de
/// arriba a la derecha (donde está el botón de minimizar del panel).
///
/// Se miran los dos sitios: donde se mandó, que puede no haberse aplicado aún, y donde está
/// de verdad, porque la persona o un juego pueden haberlo movido después.
fn on_protected_panel() -> bool {
    let asked = *LAST_POINT.lock().unwrap();
    if asked.is_none() {
        super::relative::settle();
    }
    let mut now = POINT { x: 0, y: 0 };
    let real = (unsafe { GetCursorPos(&mut now) } != 0).then_some(now);
    asked.map(|(x, y)| POINT { x, y }).into_iter().chain(real).any(is_protected)
}

fn is_protected(pt: POINT) -> bool {
    unsafe {
        let hwnd = GetAncestor(WindowFromPoint(pt), GA_ROOT);
        // Ni el marco ni los números cuentan: los clics los atraviesan.
        if hwnd.is_null() || hwnd == crate::overlay::frame_window() || GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT != 0 {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid != std::process::id() {
            return false;
        }
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut r);
        // El panel mide 372 puntos de ancho: de ahí sale la escala del monitor.
        let scale = ((r.right - r.left) as f32 / 372.0).max(1.0);
        let minimize_corner = ((r.right - pt.x) as f32) < 54.0 * scale && ((pt.y - r.top) as f32) < 60.0 * scale;
        !minimize_corner
    }
}

fn mouse(dx: i32, dy: i32, data: u32, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 { mi: MOUSEINPUT { dx, dy, mouseData: data, dwFlags: flags, time: 0, dwExtraInfo: EXTRA_INFO } },
    }
}

fn button_input(b: MouseButton, down: bool) -> INPUT {
    let (flags, data) = match (b, down) {
        (MouseButton::Left, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (MouseButton::Left, false) => (MOUSEEVENTF_LEFTUP, 0),
        (MouseButton::Right, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (MouseButton::Right, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (MouseButton::Middle, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (MouseButton::Middle, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (MouseButton::X1, true) => (MOUSEEVENTF_XDOWN, XBUTTON1 as u32),
        (MouseButton::X1, false) => (MOUSEEVENTF_XUP, XBUTTON1 as u32),
        (MouseButton::X2, true) => (MOUSEEVENTF_XDOWN, XBUTTON2 as u32),
        (MouseButton::X2, false) => (MOUSEEVENTF_XUP, XBUTTON2 as u32),
    };
    mouse(0, 0, data, flags)
}

/// Flags de `KEYBDINPUT` para una tecla física.
pub fn key_flags(extended: bool, down: bool) -> u32 {
    let mut f = KEYEVENTF_SCANCODE;
    if extended {
        f |= KEYEVENTF_EXTENDEDKEY;
    }
    if !down {
        f |= KEYEVENTF_KEYUP;
    }
    f
}

fn key_input(sc: u16, extended: bool, down: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: 0, wScan: sc, dwFlags: key_flags(extended, down), time: 0, dwExtraInfo: EXTRA_INFO } },
    }
}

fn send(inputs: &[INPUT]) {
    if inputs.is_empty() {
        return;
    }
    let sent = unsafe { SendInput(inputs.len() as u32, inputs.as_ptr(), std::mem::size_of::<INPUT>() as i32) };
    if (sent as usize) < inputs.len() {
        crate::logs::log(format!("Reflex Desk: SendInput solo aplicó {sent} de {} eventos: {}", inputs.len(), std::io::Error::last_os_error()));
    }
}

/// Pulsa estas teclas en este PC, en orden. Las suelta la persona al levantar los dedos.
pub fn press_here(keys: &[(u16, bool)]) {
    let inputs: Vec<INPUT> = keys.iter().map(|&(sc, extended)| key_input(sc, extended, true)).collect();
    send(&inputs);
}

/// Nombre del programa de una ventana (solo el archivo, sin la ruta ni el título).
fn window_exe(hwnd: windows_sys::Win32::Foundation::HWND) -> String {
    let unknown = "desconocido".to_string();
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return unknown;
        }
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        if ok == 0 {
            return unknown;
        }
        String::from_utf16_lossy(&buf[..len as usize]).rsplit('\\').next().unwrap_or_default().to_string()
    }
}

/// ¿La ventana es de un proceso elevado (administrador)?
pub(super) fn window_is_elevated(hwnd: windows_sys::Win32::Foundation::HWND) -> bool {
    unsafe {
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == 0 {
            return false;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return false;
        }
        let r = process_is_elevated(process);
        CloseHandle(process);
        // Si ni siquiera nos deja leer su token, casi seguro que es de administrador.
        r.unwrap_or(true)
    }
}

/// `Some(true)` si el proceso está elevado; `None` si no se pudo leer su token porque
/// no nos deja (acceso denegado). Otros errores cuentan como no elevado.
pub(super) fn process_is_elevated(process: HANDLE) -> Option<bool> {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            return if GetLastError() == ERROR_ACCESS_DENIED { None } else { Some(false) };
        }
        let mut elevation = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            &mut elevation as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut len,
        );
        CloseHandle(token);
        Some(ok != 0 && elevation.TokenIsElevated != 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(left: i32, top: i32, width: u32, height: u32) -> Monitor {
        Monitor { name: "prueba".into(), left, top, width, height, primary: false }
    }

    /// Lo que hace Windows con las coordenadas absolutas.
    fn windows_pixel(abs: i32, start: i32, len: i32) -> i32 {
        start + ((abs as i64 * len as i64) >> 16) as i32
    }

    #[test]
    fn pixel_a_absoluto_cae_en_el_mismo_pixel() {
        // Dos monitores: uno a la izquierda del principal y más alto.
        let vd = VirtualDesk { left: -1920, top: -360, width: 1920 + 2560, height: 1440 + 360 };
        for px in [-1920, -1919, -1, 0, 1, 1280, 2558, 2559] {
            for py in [-360, -1, 0, 719, 1439] {
                let (ax, ay) = pixel_to_absolute(px, py, &vd);
                assert!((0..=65535).contains(&ax) && (0..=65535).contains(&ay));
                assert_eq!(windows_pixel(ax, vd.left, vd.width), px, "x {px}");
                assert_eq!(windows_pixel(ay, vd.top, vd.height), py, "y {py}");
            }
        }
        // Las esquinas.
        assert_eq!(pixel_to_absolute(-1920, -360, &vd), (0, 0));
        // Fuera del escritorio: se recorta al borde.
        let (ax, _) = pixel_to_absolute(99999, 0, &vd);
        assert_eq!(windows_pixel(ax, vd.left, vd.width), 2559);
    }

    #[test]
    fn monitor_secundario_entero() {
        let vd = VirtualDesk { left: 0, top: 0, width: 3840, height: 1080 };
        let m = monitor(1920, 0, 1920, 1080);
        for (x, y) in [(0.0, 0.0), (0.25, 0.75), (1.0, 1.0)] {
            let (px, py) = norm_to_pixel(x, y, &m);
            let (ax, ay) = pixel_to_absolute(px, py, &vd);
            assert_eq!((windows_pixel(ax, 0, 3840), windows_pixel(ay, 0, 1080)), (px, py));
        }
    }

    /// Con movimientos cada 4 ms (y cada 16, los de la versión anterior) se nota que otro
    /// programa tiene el puntero en una esquina.
    #[test]
    fn se_nota_que_el_puntero_esta_encerrado() {
        for gap in [4, 16] {
            let run = |cursor: &dyn Fn(i32) -> (i32, i32)| {
                let (mut s, start, mut worst) = (Stray::default(), Instant::now(), 0);
                for i in 0..(400 / gap) {
                    let now = start + Duration::from_millis((i * gap) as u64);
                    if s.due(now).is_some() {
                        worst = worst.max(s.look(cursor(i), now));
                    }
                    s.sent((300 + i * gap * 3, 500), now);
                }
                worst
            };
            assert!(run(&|_| (0, 0)) >= 20, "cada {gap} ms");
            // Donde se mandó, aunque vaya un poco por detrás: no es nada.
            assert_eq!(run(&|i| (300 + (i - 2).max(0) * gap * 3, 500)), 0);
        }
    }

    #[test]
    fn un_salto_a_la_esquina_no_es_una_mano() {
        use super::super::jumped_to;
        assert!(jumped_to((0, 0), (0, 0), (900, 500)) && jumped_to((0, 0), (8, 9), (900, 500)) && jumped_to((-1920, 0), (-1919, 1), (-500, 0)));
        assert!(!jumped_to((0, 0), (0, 0), (60, 40)), "llegó poco a poco");
        assert!(!jumped_to((0, 0), (300, 0), (900, 500)));
    }

    #[test]
    fn flags_de_teclado() {
        assert_eq!(key_flags(false, true), KEYEVENTF_SCANCODE);
        assert_eq!(key_flags(true, true), KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY);
        assert_eq!(key_flags(true, false), KEYEVENTF_SCANCODE | KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP);
    }
}
