//! Movimiento relativo del ratón, para los juegos que lo atrapan (ver `game_mouse`). Con él
//! no se sabe dónde acaba el puntero, así que el panel se protege mirando el de verdad.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use windows_sys::Win32::Foundation::{HWND, LPARAM, POINT, RECT};
use windows_sys::Win32::System::Threading::GetCurrentProcess;
use windows_sys::Win32::UI::WindowsAndMessaging::{EnumWindows, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, GetWindowRect, GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TRANSPARENT};

use super::win::{process_is_elevated, window_is_elevated};

/// Lo que puede tardar Windows en mover el puntero después de `SendInput`.
const SETTLE: Duration = Duration::from_millis(10);

/// Último movimiento y cuánto se ha movido en los que van seguidos.
static LAST: Mutex<Option<(Instant, i64)>> = Mutex::new(None);

pub fn note(dx: i32, dy: i32) {
    let (mut l, now) = (LAST.lock().unwrap(), Instant::now());
    let before = l.filter(|(t, _)| now.duration_since(*t) < SETTLE).map_or(0, |(_, d)| d);
    *l = Some((now, before + dx.unsigned_abs() as i64 + dy.unsigned_abs() as i64));
}

/// Antes de un clic: si nuestra ventana queda al alcance de un movimiento que quizá aún no
/// se ha aplicado, se espera a que se aplique. Si no, no se pierde ni un momento.
pub fn settle() {
    let Some((t, travel)) = *LAST.lock().unwrap() else { return };
    let left = SETTLE.saturating_sub(t.elapsed());
    let mut p = POINT { x: 0, y: 0 };
    // La aceleración de Windows puede multiplicarlo.
    if !left.is_zero() && unsafe { GetCursorPos(&mut p) } != 0 && ours_within(p, (travel * 4).min(20_000) as i32) {
        std::thread::sleep(left);
    }
}

struct Search {
    at: POINT,
    reach: i32,
    found: bool,
}

fn within(r: &RECT, p: POINT, reach: i32) -> bool {
    (r.left - reach..r.right + reach).contains(&p.x) && (r.top - reach..r.bottom + reach).contains(&p.y)
}

/// Si hay una ventana nuestra, que no dejen pasar los clics, a menos de `reach` píxeles.
fn ours_within(at: POINT, reach: i32) -> bool {
    unsafe extern "system" fn each(w: HWND, data: LPARAM) -> i32 {
        let s = unsafe { &mut *(data as *mut Search) };
        let (mut pid, mut r) = (0u32, RECT::default());
        unsafe {
            GetWindowThreadProcessId(w, &mut pid);
            if pid == std::process::id() && IsWindowVisible(w) != 0 && IsIconic(w) == 0 && GetWindowLongPtrW(w, GWL_EXSTYLE) as u32 & WS_EX_TRANSPARENT == 0 && w != crate::overlay::frame_window() && GetWindowRect(w, &mut r) != 0 {
                s.found |= within(&r, s.at, s.reach);
            }
        }
        !s.found as i32
    }
    let mut s = Search { at, reach, found: false };
    unsafe { EnumWindows(Some(each), &raw mut s as LPARAM) };
    s.found
}

/// Si a esa ventana le llega lo que inyectamos (no es de administrador, o lo somos).
pub fn can_reach(window: isize) -> bool {
    !window_is_elevated(window as HWND) || process_is_elevated(unsafe { GetCurrentProcess() }).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn al_alcance_de_un_movimiento() {
        let r = RECT { left: 100, top: 100, right: 200, bottom: 200 };
        assert!(within(&r, POINT { x: 90, y: 150 }, 10) && within(&r, POINT { x: 150, y: 150 }, 0));
        assert!(!within(&r, POINT { x: 89, y: 150 }, 10) && !within(&r, POINT { x: 150, y: 300 }, 40));
    }
}
