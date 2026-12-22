//! Ventanas que van encima de la pantalla en Windows: el marco y los números.

use super::FRAME_TITLE;

/// La ventana del marco, si existe.
pub fn frame_window() -> windows_sys::Win32::Foundation::HWND {
    overlay_window(FRAME_TITLE)
}

/// La ventana de este proceso con ese título, si existe.
fn overlay_window(title: &str) -> windows_sys::Win32::Foundation::HWND {
    let wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe { windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW(std::ptr::null(), wide.as_ptr()) }
}

/// Pone el marco alrededor de `m`, en píxeles físicos, encima de todo y sin activarlo.
/// Se puede llamar desde cualquier hilo. Solo toca lo que no esté ya como debe, porque
/// repetirlo hace parpadear el puntero en algunos programas que capturan la pantalla.
pub fn place_frame(m: &crate::capture::Monitor) {
    place_overlay(FRAME_TITLE, m.left, m.top, m.width as i32, m.height as i32);
}

/// Windows 11 rodea estas ventanas, que son transparentes, con una raya fina y una
/// sombra. Se quitan una vez por ventana.
fn no_overlay_border(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Graphics::Dwm::{DWMNCRP_DISABLED, DWMWA_BORDER_COLOR, DWMWA_NCRENDERING_POLICY, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute};
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetPropW, SetPropW};
    let mark: Vec<u16> = "ReflexDeskSinBorde\0".encode_utf16().collect();
    let (none, square, no_shadow) = (0xFFFF_FFFEu32, DWMWCP_DONOTROUND, DWMNCRP_DISABLED);
    unsafe {
        // La marca va en la propia ventana: se va con ella.
        if !GetPropW(hwnd, mark.as_ptr()).is_null() {
            return;
        }
        SetPropW(hwnd, mark.as_ptr(), 1 as _);
        DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, &none as *const u32 as _, 4);
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &square as *const i32 as _, 4);
        DwmSetWindowAttribute(hwnd, DWMWA_NCRENDERING_POLICY as u32, &no_shadow as *const i32 as _, 4);
    }
}

/// Esconde una de las ventanas que van encima de la pantalla; `show_overlay` la devuelve.
pub fn hide_overlay(title: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_HIDE};
    let hwnd = overlay_window(title);
    if !hwnd.is_null() {
        unsafe { ShowWindowAsync(hwnd, SW_HIDE) };
    }
}

/// Devuelve sin activarla la que `hide_overlay` escondió. Dice si estaba escondida.
pub fn show_overlay(title: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindowAsync, SW_SHOWNOACTIVATE};
    let hwnd = overlay_window(title);
    let hidden = !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } == 0;
    if hidden {
        unsafe { ShowWindowAsync(hwnd, SW_SHOWNOACTIVATE) };
    }
    hidden
}

pub fn place_overlay(title: &str, x: i32, y: i32, w: i32, h: i32) {
    use windows_sys::Win32::Graphics::Gdi::{CreateRectRgn, SetWindowRgn};
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowDisplayAffinity, GetWindowLongPtrW, GetWindowRect, IsWindowVisible, SetWindowDisplayAffinity, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_ASYNCWINDOWPOS, SWP_NOACTIVATE, SWP_SHOWWINDOW, WDA_EXCLUDEFROMCAPTURE, WS_EX_LAYERED, WS_EX_TRANSPARENT,
    };
    let hwnd = overlay_window(title);
    if hwnd.is_null() {
        return;
    }
    no_overlay_border(hwnd);
    // winit reserva una fila de píxeles arriba que Windows pinta de gris: la ventana sube
    // uno y esa fila se recorta.
    let (y, h) = (y - 1, h + 1);
    unsafe {
        // Los clics tienen que atravesarlo siempre: tapa la pantalla entera.
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let through = (WS_EX_TRANSPARENT | WS_EX_LAYERED) as isize;
        if ex & through != through {
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | through);
        }
        // Fuera de las capturas (Windows 10 2004 o posterior): se ve en este PC, pero no
        // sale en la imagen que recibe el otro.
        let mut affinity = 0u32;
        let capturable = cfg!(debug_assertions) && std::env::var_os("REFLEX_DESK_CAPTURABLE").is_some();
        if capturable {
        } else if GetWindowDisplayAffinity(hwnd, &mut affinity) == 0 || affinity != WDA_EXCLUDEFROMCAPTURE {
            SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE);
        }
        let mut r = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        GetWindowRect(hwnd, &mut r);
        if (r.left, r.top, r.right - r.left, r.bottom - r.top) != (x, y, w, h) || IsWindowVisible(hwnd) == 0 {
            SetWindowRgn(hwnd, CreateRectRgn(0, 1, w, h), 1);
            SetWindowPos(hwnd, HWND_TOPMOST, x, y, w, h, SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS | SWP_SHOWWINDOW);
        }
    }
}
