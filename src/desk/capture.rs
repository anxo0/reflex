//! Captura de la pantalla del PC ayudado (fase 4 del plan).
//!
//! - DXGI Desktop Duplication: rápido y solo da imagen cuando algo cambia. Se crea en
//!   el adaptador que tiene el monitor (portátiles con dos tarjetas gráficas).
//! - GDI (`BitBlt`) de respaldo: si DXGI no arranca o falla varias veces seguidas.
//!
//! La imagen sale en BGRA en memoria, con el puntero dibujado encima, para el
//! codificador. Ancho y alto siempre pares (H.264 4:2:0 lo exige).

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use windows::Win32::Foundation::{HMODULE, LPARAM, POINT, RECT};
use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_UNKNOWN;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING, D3D11CreateDevice, ID3D11Device, ID3D11DeviceContext, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory1, DXGI_ERROR_ACCESS_LOST, DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter1, IDXGIFactory1, IDXGIOutput1,
    IDXGIOutputDuplication, IDXGIResource,
};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CAPTUREBLT, CreateCompatibleBitmap, CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject,
    EnumDisplayMonitors, GetDC, GetDIBits, GetMonitorInfoW, GetObjectW, HMONITOR, MONITORINFO, MONITORINFOEXW, HBITMAP, HDC, ReleaseDC, SRCCOPY, SelectObject, BITMAP,
};
use windows::Win32::UI::WindowsAndMessaging::{CURSOR_SHOWING, CURSORINFO, GetCursorInfo, GetIconInfo, HCURSOR, ICONINFO};
use windows::core::{BOOL, Interface as _};

/// Un monitor del PC ayudado.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Monitor {
    pub name: String,
    /// Posición y tamaño en el escritorio virtual, en píxeles físicos.
    pub left: i32,
    pub top: i32,
    pub width: u32,
    pub height: u32,
    pub primary: bool,
}

/// Una imagen capturada.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    /// BGRA, `width * 4` bytes por fila.
    pub bgra: Vec<u8>,
}

/// Las pantallas del escritorio, primero la principal. Se le preguntan a Windows y no a
/// las tarjetas gráficas (DXGI), que no siempre dicen todas: las que DXGI no conozca se
/// capturan con GDI.
pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn each(h: HMONITOR, _: HDC, _: *mut RECT, out: LPARAM) -> BOOL {
        let out = unsafe { &mut *(out.0 as *mut Vec<Monitor>) };
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if unsafe { GetMonitorInfoW(h, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) }.as_bool() {
            let r = info.monitorInfo.rcMonitor;
            out.push(Monitor {
                name: String::from_utf16_lossy(&info.szDevice).trim_end_matches('\0').to_string(),
                left: r.left,
                top: r.top,
                width: (r.right - r.left) as u32,
                height: (r.bottom - r.top) as u32,
                primary: r.left == 0 && r.top == 0,
            });
        }
        true.into()
    }
    let mut out: Vec<Monitor> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&mut out as *mut Vec<Monitor> as isize)) };
    if out.is_empty() {
        return dxgi_monitors();
    }
    out.sort_by_key(|m| (!m.primary, m.left, m.top));
    out
}

/// Las pantallas que conocen las tarjetas gráficas.
pub fn dxgi_monitors() -> Vec<Monitor> {
    let mut out = Vec::new();
    unsafe {
        let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() else { return out };
        let mut a = 0;
        while let Ok(adapter) = factory.EnumAdapters1(a) {
            let mut o = 0;
            while let Ok(output) = adapter.EnumOutputs(o) {
                if let Ok(desc) = output.GetDesc() {
                    if desc.AttachedToDesktop.as_bool() {
                        let r = desc.DesktopCoordinates;
                        let name = String::from_utf16_lossy(&desc.DeviceName).trim_end_matches('\0').to_string();
                        out.push(Monitor {
                            name,
                            left: r.left,
                            top: r.top,
                            width: (r.right - r.left) as u32,
                            height: (r.bottom - r.top) as u32,
                            primary: r.left == 0 && r.top == 0,
                        });
                    }
                }
                o += 1;
            }
            a += 1;
        }
    }
    out.sort_by_key(|m| (!m.primary, m.left, m.top));
    out
}

/// Primera espera antes de volver a probar DXGI.
const RETRY_DXGI: Duration = Duration::from_secs(2);

/// Captura de un monitor, con DXGI o GDI.
pub struct Capturer {
    monitor: Monitor,
    backend: Backend,
    /// Fallos seguidos de DXGI: con 3 en 10 s se pasa a GDI.
    dxgi_failures: Vec<Instant>,
    /// Con GDI por un fallo de DXGI: cuándo se vuelve a probar y cuánto se espera la
    /// próxima vez. Mientras está el aviso de administrador, DXGI no funciona.
    retry: Option<(Instant, Duration)>,
    gdi_logged: Option<Instant>,
    last: Option<Frame>,
    last_sent: Instant,
    cursor: CursorCache,
}

enum Backend {
    Dxgi(Box<Dxgi>),
    Gdi,
}

impl Capturer {
    pub fn new(monitor: Monitor, prefer_dxgi: bool) -> Self {
        let backend = if prefer_dxgi {
            match Dxgi::new(&monitor) {
                Ok(d) => Backend::Dxgi(Box::new(d)),
                Err(e) => {
                    crate::logs::log(format!("Captura: DXGI no arranca ({e:#}), se usa GDI"));
                    Backend::Gdi
                }
            }
        } else {
            Backend::Gdi
        };
        let retry = (prefer_dxgi && matches!(backend, Backend::Gdi)).then(|| (Instant::now() + RETRY_DXGI, RETRY_DXGI));
        Self { monitor, backend, dxgi_failures: Vec::new(), retry, gdi_logged: None, last: None, last_sent: Instant::now(), cursor: CursorCache::default() }
    }

    pub fn monitor(&self) -> &Monitor {
        &self.monitor
    }

    pub fn backend_name(&self) -> &'static str {
        match self.backend {
            Backend::Dxgi(_) => "DXGI",
            Backend::Gdi => "GDI",
        }
    }

    /// Espera hasta `timeout` a una imagen nueva. `None` si no cambió nada; aun así,
    /// una vez por segundo repite la última, para que el otro lado sepa que seguimos.
    pub fn next(&mut self, timeout: Duration) -> Option<&Frame> {
        if let (Backend::Gdi, Some((at, wait))) = (&self.backend, self.retry) {
            if Instant::now() >= at {
                // Cada vez más espaciado, por si en este PC no funciona nunca.
                let wait = (wait * 2).min(Duration::from_secs(60));
                self.retry = Some((Instant::now() + wait, wait));
                if let Ok(d) = Dxgi::new(&self.monitor) {
                    crate::logs::log("Captura: DXGI vuelve a funcionar");
                    self.dxgi_failures.clear();
                    self.backend = Backend::Dxgi(Box::new(d));
                }
            }
        }
        let fresh = match &mut self.backend {
            Backend::Dxgi(d) => match d.capture(timeout) {
                Ok(f) => f,
                Err(e) => {
                    let now = Instant::now();
                    self.dxgi_failures.retain(|t| now - *t < Duration::from_secs(10));
                    self.dxgi_failures.push(now);
                    crate::logs::log(format!("Captura DXGI: {e:#}"));
                    std::thread::sleep(Duration::from_millis(100));
                    if self.dxgi_failures.len() >= 3 {
                        crate::logs::log("Captura: DXGI falla demasiado, se pasa a GDI");
                        self.backend = Backend::Gdi;
                        let wait = self.retry.map_or(RETRY_DXGI, |(_, w)| w);
                        self.retry = Some((now + wait, wait));
                    } else if let Ok(d2) = Dxgi::new(&self.monitor) {
                        // Pérdida de acceso (UAC, cambio de resolución, bloqueo): se recrea.
                        self.backend = Backend::Dxgi(Box::new(d2));
                    }
                    None
                }
            },
            Backend::Gdi => {
                std::thread::sleep(timeout.min(Duration::from_millis(33)));
                match gdi_capture(&self.monitor) {
                    Ok(f) => Some(f),
                    Err(e) => {
                        if self.gdi_logged.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
                            self.gdi_logged = Some(Instant::now());
                            crate::logs::log(format!("Captura GDI: {e:#}"));
                        }
                        None
                    }
                }
            }
        };
        match fresh {
            Some(mut f) => {
                self.cursor.draw(&mut f, &self.monitor);
                self.last = Some(f);
                self.last_sent = Instant::now();
                self.last.as_ref()
            }
            None if self.last.is_some() && self.last_sent.elapsed() > Duration::from_secs(1) => {
                self.last_sent = Instant::now();
                self.last.as_ref()
            }
            None => None,
        }
    }
}

// --- DXGI -----------------------------------------------------------------------

struct Dxgi {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    dup: IDXGIOutputDuplication,
    staging: Option<(ID3D11Texture2D, u32, u32)>,
}

impl Dxgi {
    fn new(monitor: &Monitor) -> Result<Self> {
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            let mut a = 0;
            while let Ok(adapter) = factory.EnumAdapters1(a) {
                a += 1;
                let mut o = 0;
                while let Ok(output) = adapter.EnumOutputs(o) {
                    o += 1;
                    let desc = output.GetDesc()?;
                    if desc.DesktopCoordinates.left != monitor.left || desc.DesktopCoordinates.top != monitor.top {
                        continue;
                    }
                    let (device, context) = device_for(&adapter)?;
                    let output1: IDXGIOutput1 = output.cast()?;
                    let dup = output1.DuplicateOutput(&device).context("DuplicateOutput")?;
                    return Ok(Self { device, context, dup, staging: None });
                }
            }
            Err(anyhow!("no se encuentra el monitor {}", monitor.name))
        }
    }

    fn capture(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        unsafe {
            let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
            let mut resource: Option<IDXGIResource> = None;
            match self.dup.AcquireNextFrame(timeout.as_millis() as u32, &mut info, &mut resource) {
                Ok(()) => {}
                Err(e) if e.code() == DXGI_ERROR_WAIT_TIMEOUT => return Ok(None),
                Err(e) if e.code() == DXGI_ERROR_ACCESS_LOST => return Err(anyhow!("acceso perdido")),
                Err(e) => return Err(e.into()),
            }
            // Solo se movió el ratón: no hay imagen nueva (el puntero lo pintamos nosotros).
            let result = if info.LastPresentTime == 0 {
                Ok(None)
            } else {
                let resource = resource.ok_or_else(|| anyhow!("fotograma sin textura"))?;
                self.copy(&resource.cast()?).map(Some)
            };
            let _ = self.dup.ReleaseFrame();
            result
        }
    }

    unsafe fn copy(&mut self, tex: &ID3D11Texture2D) -> Result<Frame> {
        unsafe {
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            tex.GetDesc(&mut desc);
            if !matches!(&self.staging, Some((_, w, h)) if *w == desc.Width && *h == desc.Height) {
                let mut sd = desc;
                sd.Usage = D3D11_USAGE_STAGING;
                sd.BindFlags = 0;
                sd.CPUAccessFlags = D3D11_CPU_ACCESS_READ.0 as u32;
                sd.MiscFlags = 0;
                sd.MipLevels = 1;
                sd.ArraySize = 1;
                let mut staging = None;
                self.device.CreateTexture2D(&sd, None, Some(&mut staging))?;
                self.staging = Some((staging.ok_or_else(|| anyhow!("sin textura de copia"))?, desc.Width, desc.Height));
            }
            let (staging, w, h) = self.staging.as_ref().unwrap();
            self.context.CopyResource(staging, tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            self.context.Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))?;
            let (w, h) = ((*w & !1) as usize, (*h & !1) as usize);
            let mut bgra = vec![0u8; w * h * 4];
            let base = mapped.pData as *const u8;
            for y in 0..h {
                let row = std::slice::from_raw_parts(base.add(y * mapped.RowPitch as usize), w * 4);
                bgra[y * w * 4..(y + 1) * w * 4].copy_from_slice(row);
            }
            self.context.Unmap(staging, 0);
            Ok(Frame { width: w, height: h, bgra })
        }
    }
}

unsafe fn device_for(adapter: &IDXGIAdapter1) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
    unsafe {
        let mut device = None;
        let mut context = None;
        D3D11CreateDevice(
            adapter,
            D3D_DRIVER_TYPE_UNKNOWN,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            None,
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            Some(&mut context),
        )
        .context("D3D11CreateDevice")?;
        Ok((device.ok_or_else(|| anyhow!("sin dispositivo"))?, context.ok_or_else(|| anyhow!("sin contexto"))?))
    }
}

// --- GDI ------------------------------------------------------------------------

fn gdi_capture(m: &Monitor) -> Result<Frame> {
    let (w, h) = ((m.width & !1) as i32, (m.height & !1) as i32);
    unsafe {
        let screen = GetDC(None);
        let mem = CreateCompatibleDC(Some(screen));
        let bmp = CreateCompatibleBitmap(screen, w, h);
        let old = SelectObject(mem, bmp.into());
        let ok = BitBlt(mem, 0, 0, w, h, Some(screen), m.left, m.top, SRCCOPY | CAPTUREBLT);
        SelectObject(mem, old);
        let result = ok.map_err(anyhow::Error::from).and_then(|_| bitmap_bgra(mem, bmp, w, h));
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(mem);
        ReleaseDC(None, screen);
        Ok(Frame { width: w as usize, height: h as usize, bgra: result? })
    }
}

/// Lee un mapa de bits como BGRA de arriba abajo.
unsafe fn bitmap_bgra(dc: HDC, bmp: HBITMAP, w: i32, h: i32) -> Result<Vec<u8>> {
    let mut info = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: w,
            biHeight: -h,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };
    let mut out = vec![0u8; (w * h * 4) as usize];
    let lines = unsafe { GetDIBits(dc, bmp, 0, h as u32, Some(out.as_mut_ptr().cast()), &mut info, DIB_RGB_COLORS) };
    if lines == 0 {
        return Err(anyhow!("GetDIBits"));
    }
    Ok(out)
}

// --- Puntero ----------------------------------------------------------------------

/// Forma del puntero ya convertida, guardada mientras no cambie.
#[derive(Default)]
struct CursorCache {
    handle: Option<isize>,
    shape: Option<CursorShape>,
}

struct CursorShape {
    hotspot: (i32, i32),
    width: usize,
    height: usize,
    /// BGRA con transparencia; si `xor`, los píxeles con alfa 0 y color invierten el fondo.
    bgra: Vec<u8>,
    xor: Vec<bool>,
}

impl CursorCache {
    fn draw(&mut self, frame: &mut Frame, m: &Monitor) {
        let mut ci = CURSORINFO { cbSize: std::mem::size_of::<CURSORINFO>() as u32, ..Default::default() };
        if unsafe { GetCursorInfo(&mut ci) }.is_err() || ci.flags.0 & CURSOR_SHOWING.0 == 0 {
            return;
        }
        let h = ci.hCursor.0 as isize;
        if self.handle != Some(h) {
            self.handle = Some(h);
            self.shape = unsafe { cursor_shape(ci.hCursor) }.ok();
        }
        let Some(s) = &self.shape else { return };
        let POINT { x, y } = ci.ptScreenPos;
        let (ox, oy) = (x - m.left - s.hotspot.0, y - m.top - s.hotspot.1);
        for cy in 0..s.height {
            let fy = oy + cy as i32;
            if fy < 0 || fy as usize >= frame.height {
                continue;
            }
            for cx in 0..s.width {
                let fx = ox + cx as i32;
                if fx < 0 || fx as usize >= frame.width {
                    continue;
                }
                let si = (cy * s.width + cx) * 4;
                let di = (fy as usize * frame.width + fx as usize) * 4;
                let a = s.bgra[si + 3] as u32;
                if s.xor[cy * s.width + cx] {
                    for k in 0..3 {
                        frame.bgra[di + k] ^= s.bgra[si + k];
                    }
                } else if a > 0 {
                    for k in 0..3 {
                        let d = frame.bgra[di + k] as u32;
                        frame.bgra[di + k] = ((s.bgra[si + k] as u32 * a + d * (255 - a)) / 255) as u8;
                    }
                }
            }
        }
    }
}

unsafe fn cursor_shape(cursor: HCURSOR) -> Result<CursorShape> {
    unsafe {
        let mut ii = ICONINFO::default();
        GetIconInfo(cursor.into(), &mut ii)?;
        let screen = GetDC(None);
        let dc = CreateCompatibleDC(Some(screen));
        let size = |b: HBITMAP| {
            let mut bm = BITMAP::default();
            GetObjectW(b.into(), std::mem::size_of::<BITMAP>() as i32, Some((&mut bm as *mut BITMAP).cast()));
            (bm.bmWidth, bm.bmHeight)
        };
        let result = (|| {
            let (mw, mh) = size(ii.hbmMask);
            if !ii.hbmColor.is_invalid() {
                // Puntero en color: el color trae alfa (o no, en los antiguos: se usa la máscara).
                let (w, h) = size(ii.hbmColor);
                let mut bgra = bitmap_bgra(dc, ii.hbmColor, w, h)?;
                let mask = bitmap_bgra(dc, ii.hbmMask, mw, mh)?;
                let has_alpha = bgra.chunks(4).any(|p| p[3] != 0);
                if !has_alpha {
                    for (i, p) in bgra.chunks_mut(4).enumerate() {
                        p[3] = if mask[i * 4] == 0 { 255 } else { 0 };
                    }
                }
                let n = (w * h) as usize;
                Ok(CursorShape { hotspot: (ii.xHotspot as i32, ii.yHotspot as i32), width: w as usize, height: h as usize, bgra, xor: vec![false; n] })
            } else {
                // Monocromo: la máscara tiene el doble de alto (AND arriba, XOR abajo).
                let h = mh / 2;
                let m = bitmap_bgra(dc, ii.hbmMask, mw, mh)?;
                let n = (mw * h) as usize;
                let mut bgra = vec![0u8; n * 4];
                let mut xor = vec![false; n];
                for i in 0..n {
                    let and = m[i * 4] != 0;
                    let x = m[(n + i) * 4] != 0;
                    match (and, x) {
                        (false, false) => bgra[i * 4..i * 4 + 4].copy_from_slice(&[0, 0, 0, 255]),
                        (false, true) => bgra[i * 4..i * 4 + 4].copy_from_slice(&[255, 255, 255, 255]),
                        (true, true) => {
                            bgra[i * 4..i * 4 + 4].copy_from_slice(&[255, 255, 255, 0]);
                            xor[i] = true;
                        }
                        (true, false) => {}
                    }
                }
                Ok(CursorShape { hotspot: (ii.xHotspot as i32, ii.yHotspot as i32), width: mw as usize, height: h as usize, bgra, xor })
            }
        })();
        let _ = DeleteDC(dc);
        ReleaseDC(None, screen);
        if !ii.hbmColor.is_invalid() {
            let _ = DeleteObject(ii.hbmColor.into());
        }
        let _ = DeleteObject(ii.hbmMask.into());
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn los_nombres_de_las_pantallas_no_cambian() {
        let names = || monitors().into_iter().map(|m| m.name).collect::<Vec<_>>();
        let first = names();
        assert_eq!(first, names());
        assert!(first.iter().all(|n| !n.contains('\0')), "{first:?}");
    }

    #[test]
    fn captura_el_monitor_principal() {
        let ms = monitors();
        assert!(!ms.is_empty(), "sin monitores");
        let mut c = Capturer::new(ms[0].clone(), true);
        let mut got = false;
        for _ in 0..60 {
            if let Some(f) = c.next(Duration::from_millis(50)) {
                assert_eq!(f.bgra.len(), f.width * f.height * 4);
                assert!(f.width % 2 == 0 && f.height % 2 == 0);
                got = true;
                break;
            }
        }
        // Con DXGI la primera imagen puede tardar si nada cambia: GDI siempre da una.
        if !got {
            let f = gdi_capture(&ms[0]).unwrap();
            assert!(f.width > 0);
        }
    }
}
