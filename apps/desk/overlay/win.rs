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

/// Hace más o menos visible (de 0 a 1) una de las ventanas que van encima de la pantalla.
/// Nacen invisibles. Lo hace Windows al componer: no hay que volver a pintarla, y a 0 no se
/// ve nada aunque la tarjeta gráfica no respete la transparencia.
pub fn fade_overlay(title: &str, level: f32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetLayeredWindowAttributes, LWA_ALPHA, SetLayeredWindowAttributes};
    let hwnd = overlay_window(title);
    if hwnd.is_null() {
        return;
    }
    let want = (level.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (mut alpha, mut how) = (0u8, 0u32);
    unsafe {
        if GetLayeredWindowAttributes(hwnd, std::ptr::null_mut(), &mut alpha, &mut how) == 0 || alpha != want {
            SetLayeredWindowAttributes(hwnd, 0, want, LWA_ALPHA);
        }
    }
}

/// Deja la ventana sin nada de Windows: ni barra de título, ni borde, ni sombra, ni la
/// animación de abrirse. winit conserva el estilo «con título» aunque no se vea, y Windows
/// lo pintaba un momento, con el aspecto antiguo, cada vez que salía un número.
fn bare_window(hwnd: windows_sys::Win32::Foundation::HWND) {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_TRANSITIONS_FORCEDISABLED, DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_DONOTROUND, DwmSetWindowAttribute};
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Shell::SetWindowSubclass;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GWL_STYLE, GetPropW, GetWindowLongPtrW, GetWindowThreadProcessId, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetLayeredWindowAttributes, SetPropW, SetWindowLongPtrW, SetWindowPos, WS_EX_LAYERED,
    };
    let mark: Vec<u16> = "ReflexDeskSinBorde\0".encode_utf16().collect();
    let (none, square, still) = (0xFFFF_FFFEu32, DWMWCP_DONOTROUND, 1i32);
    unsafe {
        // Solo el hilo de la ventana puede cambiarle los mensajes. La marca va en la propia
        // ventana: se va con ella.
        if GetWindowThreadProcessId(hwnd, std::ptr::null_mut()) != GetCurrentThreadId() || !GetPropW(hwnd, mark.as_ptr()).is_null() {
            return;
        }
        SetPropW(hwnd, mark.as_ptr(), 1 as _);
        DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, &none as *const u32 as _, 4);
        DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &square as *const i32 as _, 4);
        DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED as u32, &still as *const i32 as _, 4);
        // Invisible hasta que `fade_overlay` diga lo contrario.
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, GetWindowLongPtrW(hwnd, GWL_EXSTYLE) | WS_EX_LAYERED as isize);
        SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA);
        SetWindowSubclass(hwnd, Some(bare_proc), 1, 0);
        SetWindowLongPtrW(hwnd, GWL_STYLE, bare_style(GetWindowLongPtrW(hwnd, GWL_STYLE) as u32) as isize);
        SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
    }
}

/// El mismo estilo, sin título, bordes ni botones.
fn bare_style(style: u32) -> u32 {
    use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CAPTION, WS_MAXIMIZEBOX, WS_MINIMIZEBOX, WS_POPUP, WS_SYSMENU, WS_THICKFRAME};
    style & !(WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX) | WS_POPUP
}

/// Mantiene la ventana sin marco aunque winit le vuelva a poner su estilo.
unsafe extern "system" fn bare_proc(
    hwnd: windows_sys::Win32::Foundation::HWND, msg: u32, wparam: usize, lparam: isize, _id: usize, _data: usize,
) -> isize {
    use windows_sys::Win32::UI::Shell::DefSubclassProc;
    use windows_sys::Win32::UI::WindowsAndMessaging::{GWL_EXSTYLE, GWL_STYLE, STYLESTRUCT, WM_NCPAINT, WM_STYLECHANGING, WS_EX_LAYERED, WS_EX_TRANSPARENT};
    match msg {
        WM_NCPAINT => return 0,
        WM_STYLECHANGING if wparam as i32 == GWL_STYLE => {
            // SAFETY: con WM_STYLECHANGING, lparam apunta a un STYLESTRUCT que se puede cambiar.
            let s = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
            s.styleNew = bare_style(s.styleNew);
        }
        // Si dejara de ser una ventana por capas, perdería la opacidad de `fade_overlay`.
        WM_STYLECHANGING if wparam as i32 == GWL_EXSTYLE => {
            // SAFETY: lo mismo que arriba.
            let s = unsafe { &mut *(lparam as *mut STYLESTRUCT) };
            s.styleNew |= WS_EX_LAYERED | WS_EX_TRANSPARENT;
        }
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Esconde una de las ventanas que van encima de la pantalla; `show_overlay` la devuelve.
pub fn hide_overlay(title: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindowAsync, SW_HIDE};
    let hwnd = overlay_window(title);
    if !hwnd.is_null() {
        unsafe { ShowWindowAsync(hwnd, SW_HIDE) };
    }
}

/// Enseña sin activarla la que `hide_overlay` escondió o la que acaba de nacer oculta. Dice si estaba escondida.
pub fn show_overlay(title: &str) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsWindowVisible, ShowWindowAsync, SW_SHOWNOACTIVATE};
    let hwnd = overlay_window(title);
    let hidden = !hwnd.is_null() && unsafe { IsWindowVisible(hwnd) } == 0;
    if hidden {
        bare_window(hwnd);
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
    bare_window(hwnd);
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
