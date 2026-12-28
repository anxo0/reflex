//! Ventana sin marco en Windows.
//!
//! winit deja el estilo de ventana con marco (para poder minimizar y redimensionar) y
//! Windows lo pinta en algunos momentos: al moverla, al activarla… Para que nunca se vea,
//! interceptamos los mensajes con los que Windows calcula y dibuja el marco.

#[cfg(windows)]
mod imp {
    use std::sync::atomic::{AtomicBool, Ordering};

    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows_sys::Win32::Graphics::Gdi::{
        BLACKNESS, CombineRgn, CreateRectRgn, CreateRoundRectRgn, DeleteObject, GetDC, GetMonitorInfoW, InvalidateRect, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow, PatBlt,
        RGN_OR, ReleaseDC, SetWindowRgn,
    };
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_BORDER_COLOR, DWMWA_WINDOW_CORNER_PREFERENCE, DwmExtendFrameIntoClientArea, DwmSetWindowAttribute};
    use windows_sys::Win32::UI::Controls::MARGINS;
    use windows_sys::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GWL_STYLE, GetClientRect, GetWindowLongPtrW, GetWindowRect, HWND_TOP, IsIconic, SIZE_MINIMIZED, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOCOPYBITS, SWP_NOMOVE, SWP_NOREDRAW, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongPtrW, SetWindowPos,
        WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCPAINT, WM_PAINT, WM_SETICON, WM_SETTEXT, WM_SIZE, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };

    // Mensajes no documentados con los que uxtheme pinta la barra de título clásica.
    const WM_NCUAHDRAWCAPTION: u32 = 0x00AE;
    const WM_NCUAHDRAWFRAME: u32 = 0x00AF;

    const SUBCLASS_ID: usize = 0x5245_464C; // «REFL»
    const WM_SIZING: u32 = 0x0214;
    const WM_ERASEBKGND: u32 = 0x0014;
    const WMSZ_LEFT: usize = 1;
    const WMSZ_RIGHT: usize = 2;
    const WMSZ_TOP: usize = 3;
    const WMSZ_TOPLEFT: usize = 4;
    const WMSZ_TOPRIGHT: usize = 5;

    /// Forma que se mantiene al redimensionar con el ratón (en píxeles físicos).
    static ASPECT_LOCK: std::sync::Mutex<Option<super::AspectLock>> = std::sync::Mutex::new(None);

    static HWND_VALUE: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);

    /// Se ha minimizado y falta el primer fotograma de la vuelta. Minimizada, la ventana mide
    /// 160 x 28 y OpenGL se queda con ese tamaño durante un fotograma: al volver se veía una
    /// esquina suelta de la app. Hasta el segundo, la ventana se deja vacía.
    static RESTORED: AtomicBool = AtomicBool::new(false);

    /// Vacía la ventana: negro sin opacidad, o sea transparente.
    fn clear(hwnd: HWND) {
        // SAFETY: hwnd es la ventana viva que recibe el mensaje; el DC se suelta aquí.
        unsafe {
            let mut r: RECT = std::mem::zeroed();
            GetClientRect(hwnd, &mut r);
            let dc = GetDC(hwnd);
            PatBlt(dc, 0, 0, r.right, r.bottom, BLACKNESS);
            ReleaseDC(hwnd, dc);
        }
    }

    /// Dónde estaba la ventana antes de la pantalla completa (píxeles físicos).
    static BEFORE_FULLSCREEN: std::sync::Mutex<Option<RECT>> = std::sync::Mutex::new(None);

    unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM, _id: usize, _data: usize) -> LRESULT {
        match msg {
            // Toda la ventana es zona de cliente: no hay marco que calcular.
            WM_NCCALCSIZE if wparam != 0 => 0,
            // Nunca pintar el marco.
            WM_NCPAINT | WM_NCUAHDRAWCAPTION | WM_NCUAHDRAWFRAME => 0,
            // Cambiar título o icono repinta el marco: lo hacemos con la ventana «invisible» un instante.
            WM_SETTEXT | WM_SETICON => unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_VISIBLE as isize));
                let r = DefSubclassProc(hwnd, msg, wparam, lparam);
                SetWindowLongPtrW(hwnd, GWL_STYLE, style);
                r
            },
            // El fondo lo pinta egui entero: si Windows lo borra antes, parpadea. Solo se vacía al
            // volver de la barra de tareas (ver RESTORED).
            WM_ERASEBKGND => {
                if RESTORED.load(Ordering::Relaxed) {
                    clear(hwnd);
                }
                1
            }
            WM_SIZE => {
                if wparam == SIZE_MINIMIZED as usize {
                    RESTORED.store(true, Ordering::Relaxed);
                }
                unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
            }
            WM_PAINT if unsafe { IsIconic(hwnd) } == 0 && RESTORED.swap(false, Ordering::Relaxed) => {
                let r = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
                clear(hwnd);
                // SAFETY: hwnd es la ventana que está recibiendo el mensaje.
                unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
                r
            }
            // Mientras arrastras la esquina, Windows nos deja corregir el rectángulo:
            // así la ventana mantiene la forma del móvil y el redimensionado es el nativo, fluido.
            WM_SIZING => {
                if let Some(lock) = *ASPECT_LOCK.lock().unwrap() {
                    // SAFETY: con WM_SIZING, lparam apunta a un RECT válido que podemos modificar.
                    let r = unsafe { &mut *(lparam as *mut windows_sys::Win32::Foundation::RECT) };
                    let (w, h) = lock.fit(r.right - r.left, r.bottom - r.top, matches!(wparam, WMSZ_LEFT | WMSZ_RIGHT));
                    if matches!(wparam, WMSZ_LEFT | WMSZ_TOPLEFT | 7) {
                        r.left = r.right - w;
                    } else {
                        r.right = r.left + w;
                    }
                    if matches!(wparam, WMSZ_TOP | WMSZ_TOPLEFT | WMSZ_TOPRIGHT) {
                        r.top = r.bottom - h;
                    } else {
                        r.bottom = r.top + h;
                    }
                    return 1;
                }
                unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
            }
            // Al activarse o desactivarse, Windows pinta el marco antiguo aunque lparam sea -1, y se
            // queda a la vista hasta el siguiente fotograma. Mientras atiende el mensaje, la ventana
            // no tiene estilo de marco: no hay nada que pintar. No vale quitarle WS_VISIBLE, como con
            // el título: eframe la creería escondida y tardaría en volver a dibujar.
            WM_NCACTIVATE => unsafe {
                let style = GetWindowLongPtrW(hwnd, GWL_STYLE);
                SetWindowLongPtrW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW as isize));
                let r = DefSubclassProc(hwnd, msg, wparam, -1);
                // Se devuelven solo esos: si algo cambió otro estilo entre medias, se respeta.
                let now = GetWindowLongPtrW(hwnd, GWL_STYLE);
                SetWindowLongPtrW(hwnd, GWL_STYLE, now | (style & WS_OVERLAPPEDWINDOW as isize));
                r
            },
            _ => unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) },
        }
    }

    pub fn init(cc: &eframe::CreationContext<'_>) {
        let Ok(handle) = cc.window_handle() else { return };
        let RawWindowHandle::Win32(w) = handle.as_raw() else { return };
        let hwnd = w.hwnd.get() as HWND;
        HWND_VALUE.store(hwnd as isize, std::sync::atomic::Ordering::Relaxed);
        // SAFETY: hwnd es la ventana viva de eframe; la subclase vive lo mismo que la ventana
        // y los punteros apuntan a valores locales del tamaño indicado.
        unsafe {
            SetWindowSubclass(hwnd, Some(proc), SUBCLASS_ID, 0);
            let margins = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 0, cyBottomHeight: 0 };
            DwmExtendFrameIntoClientArea(hwnd, &margins);
            let no_color: u32 = 0xFFFF_FFFE; // DWMWA_COLOR_NONE: sin borde de 1 px de Windows 11
            DwmSetWindowAttribute(hwnd, DWMWA_BORDER_COLOR as u32, &no_color as *const u32 as _, 4);
            let no_round: i32 = 1; // DWMWCP_DONOTROUND: las esquinas las dibujamos nosotros
            DwmSetWindowAttribute(hwnd, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &no_round as *const i32 as _, 4);
            // Fuerza a recalcular el marco con la nueva subclase.
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, 0, 0, SWP_FRAMECHANGED | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
        // Tamaño real (sin el marco que ya no existe): genera un evento de tamaño y la
        // superficie de dibujo se ajusta, así el contenido no sale desplazado al arrancar.
        resize(&cc.egui_ctx, crate::app::WINDOW);
    }

    /// Mueve la ventana (posición en puntos de egui, esquina superior izquierda).
    pub fn move_to(ctx: &eframe::egui::Context, pos: eframe::egui::Pos2) {
        let hwnd = HWND_VALUE.load(std::sync::atomic::Ordering::Relaxed);
        if hwnd == 0 {
            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::OuterPosition(pos));
            return;
        }
        let ppp = ctx.pixels_per_point();
        // SAFETY: la ventana sigue viva mientras la app se ejecuta.
        unsafe {
            SetWindowPos(hwnd as HWND, std::ptr::null_mut(), (pos.x * ppp).round() as i32, (pos.y * ppp).round() as i32, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }

    /// Pantalla completa sin pasar por winit: la suya cambia el estilo de la ventana y,
    /// al salir, le devuelve un tamaño calculado con el marco que hemos quitado (quedaba
    /// un recuadro negro y la ventana dejaba de responder bien). Aquí solo se cubre el
    /// monitor con la misma ventana y luego se vuelve exactamente a donde estaba.
    pub fn set_fullscreen(ctx: &eframe::egui::Context, on: bool) {
        let hwnd = HWND_VALUE.load(std::sync::atomic::Ordering::Relaxed);
        if hwnd == 0 {
            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Fullscreen(on));
            return;
        }
        let hwnd = hwnd as HWND;
        set_aspect_lock(None);
        let mut saved = BEFORE_FULLSCREEN.lock().unwrap();
        // SAFETY: la ventana sigue viva mientras la app se ejecuta; las estructuras son locales.
        unsafe {
            if on {
                let mut r: RECT = std::mem::zeroed();
                if saved.is_none() && GetWindowRect(hwnd, &mut r) != 0 {
                    *saved = Some(r);
                }
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi) != 0 {
                    let m = mi.rcMonitor;
                    SetWindowPos(hwnd, HWND_TOP, m.left, m.top, m.right - m.left, m.bottom - m.top, SWP_NOCOPYBITS);
                }
            } else if let Some(r) = saved.take() {
                SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS);
            }
        }
        ctx.request_repaint();
    }

    /// Última forma aplicada, para no rehacer la región en cada fotograma.
    static SHAPE: std::sync::Mutex<Option<Vec<[i32; 5]>>> = std::sync::Mutex::new(None);

    /// Recorta la ventana a unos rectángulos redondeados (en puntos de egui); `None` la deja entera.
    ///
    /// La ventana es transparente, pero con algunas tarjetas gráficas y drivers Windows no
    /// respeta la transparencia de OpenGL y lo que debería verse a través sale negro (y a
    /// veces asoma el borde clásico). Con la región, fuera de la forma no hay ventana.
    pub fn set_shape(ctx: &eframe::egui::Context, shapes: Option<&[(eframe::egui::Rect, f32)]>) {
        let hwnd = HWND_VALUE.load(std::sync::atomic::Ordering::Relaxed);
        if hwnd == 0 {
            return;
        }
        let ppp = ctx.pixels_per_point();
        // Un píxel de margen para no cortar el borde suavizado que pinta egui.
        let px = shapes.map(|v| {
            v.iter()
                .map(|(r, radius)| {
                    [
                        (r.min.x * ppp).floor() as i32 - 1,
                        (r.min.y * ppp).floor() as i32 - 1,
                        (r.max.x * ppp).ceil() as i32 + 2,
                        (r.max.y * ppp).ceil() as i32 + 2,
                        (radius * 2.0 * ppp).round() as i32,
                    ]
                })
                .collect::<Vec<_>>()
        });
        let mut last = SHAPE.lock().unwrap();
        if *last == px {
            return;
        }
        // SAFETY: la ventana sigue viva; la región pasa a ser de Windows al aplicarla y las
        // temporales se borran aquí.
        unsafe {
            let rgn = match &px {
                None => std::ptr::null_mut(),
                Some(v) => {
                    let total = CreateRectRgn(0, 0, 0, 0);
                    for &[l, t, r, b, d] in v {
                        let part = CreateRoundRectRgn(l, t, r, b, d, d);
                        CombineRgn(total, total, part, RGN_OR);
                        DeleteObject(part);
                    }
                    total
                }
            };
            SetWindowRgn(hwnd as HWND, rgn, 1);
        }
        *last = px;
    }

    /// Activa o quita la forma fija para el redimensionado con el ratón.
    pub fn set_aspect_lock(lock: Option<super::AspectLock>) {
        *ASPECT_LOCK.lock().unwrap() = lock;
    }

    /// Cambia el tamaño de la ventana directamente con Windows. Pasar por winit no sirve:
    /// le sumaría el marco nativo que hemos quitado y lo volvería a pintar.
    pub fn resize(ctx: &eframe::egui::Context, size: eframe::egui::Vec2) {
        let hwnd = HWND_VALUE.load(std::sync::atomic::Ordering::Relaxed);
        if hwnd == 0 {
            ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(size));
            return;
        }
        let ppp = ctx.pixels_per_point();
        let (w, h) = ((size.x * ppp).round() as i32, (size.y * ppp).round() as i32);
        // SAFETY: la ventana sigue viva mientras la app se ejecuta.
        unsafe {
            // Sin copiar ni borrar el contenido antiguo: el siguiente fotograma lo pinta todo.
            // Así no parpadea mientras se arrastra.
            SetWindowPos(hwnd as HWND, std::ptr::null_mut(), 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOCOPYBITS | SWP_NOREDRAW);
        }
    }
}

#[cfg(windows)]
pub use imp::{init, move_to, resize, set_aspect_lock, set_fullscreen, set_shape};

/// Cómo calcular el tamaño de la ventana de duplicado a partir de lo que pide el ratón.
/// Todo en píxeles físicos.
#[derive(Clone, Copy, Debug)]
pub struct AspectLock {
    /// Ancho/alto de la pantalla del móvil.
    pub aspect: f32,
    /// Marco alrededor de la pantalla, por cada lado.
    pub bezel: f32,
    /// Lo que ocupa la columna de controles (con su separación).
    pub extra_w: f32,
    pub min_h: f32,
    pub max_h: f32,
}

impl AspectLock {
    /// Tamaño de ventana que mantiene la forma. En vertical manda el alto; en horizontal,
    /// o si solo se arrastra un lado, el ancho.
    pub fn fit(&self, w: i32, h: i32, by_width: bool) -> (i32, i32) {
        let b2 = 2.0 * self.bezel;
        let from_h = |h: f32| {
            let h = h.clamp(self.min_h, self.max_h);
            ((h - b2) * self.aspect + b2 + self.extra_w, h)
        };
        let (w, h) = if by_width || self.aspect > 1.0 {
            let phone_w = (w as f32 - self.extra_w).max(b2 + 40.0);
            let phone_h = (phone_w - b2) / self.aspect + b2;
            if self.aspect > 1.0 {
                let max_w = self.max_h * 1.28;
                let phone_w = phone_w.min(max_w);
                let phone_h = (phone_w - b2) / self.aspect + b2;
                (phone_w + self.extra_w, phone_h.max(self.min_h))
            } else {
                from_h(phone_h)
            }
        } else {
            from_h(h as f32)
        };
        (w.round() as i32, h.round() as i32)
    }
}

#[cfg(not(windows))]
pub fn set_aspect_lock(_lock: Option<AspectLock>) {}

#[cfg(not(windows))]
pub fn set_shape(_ctx: &eframe::egui::Context, _shapes: Option<&[(eframe::egui::Rect, f32)]>) {}

#[cfg(not(windows))]
pub fn init(_cc: &eframe::CreationContext<'_>) {}

#[cfg(not(windows))]
pub fn set_fullscreen(ctx: &eframe::egui::Context, on: bool) {
    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Fullscreen(on));
}

#[cfg(not(windows))]
pub fn move_to(ctx: &eframe::egui::Context, pos: eframe::egui::Pos2) {
    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::OuterPosition(pos));
}

#[cfg(not(windows))]
pub fn resize(ctx: &eframe::egui::Context, size: eframe::egui::Vec2) {
    ctx.send_viewport_cmd(eframe::egui::ViewportCommand::InnerSize(size));
}
