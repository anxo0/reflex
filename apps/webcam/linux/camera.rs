//! La cámara «Reflex Webcam» en Ubuntu: un dispositivo del módulo `v4l2loopback`, que ya trae el sistema. La app escribe
//! en él y los demás programas lo leen como una cámara cualquiera. Mismas funciones que `camera.rs` de Windows.
//!
//! El módulo no deja que cada programa elija tamaño: el que escribe fija uno para todos.

use std::fs::File;
use std::io::{Error, ErrorKind, Result, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::logs::log;
use crate::shared::{CAMERA_NAME, Format};

/// Lo que ven todos los programas.
pub const FORMAT: Format = Format { w: 1920, h: 1080, fps: 30 };

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum CameraState {
    Starting,
    On,
    /// No está: hay que activarla.
    Missing,
    /// Está, pero no se ha podido usar. Con un código de `install.rs`.
    Failed(u32),
}

pub struct Camera {
    pub state: Arc<Mutex<CameraState>>,
}

/// El dispositivo abierto. Es uno por proceso: lo abre [`Camera`] y lo usa [`Screen`].
static OPEN: Mutex<Option<Device>> = Mutex::new(None);

impl Camera {
    /// Como si ya estuviera puesta, sin abrir la del sistema.
    #[cfg(test)]
    pub fn pretend() -> Self {
        Self { state: Arc::new(Mutex::new(CameraState::On)) }
    }

    pub fn start(wake: crate::cable::Wake) -> Self {
        let state = Arc::new(Mutex::new(CameraState::Starting));
        // Sin nadie que lo guarde, es que la han soltado antes de acabar de abrirla.
        let mine = Arc::downgrade(&state);
        std::thread::Builder::new()
            .name("camara".into())
            .spawn(move || {
                let opened = open_soon();
                let Some(state) = mine.upgrade() else { return };
                let now = match opened {
                    Ok(Some(device)) => {
                        log(format!("Cámara virtual en marcha: {} (aviso de uso: {})", device.path.display(), device.tells));
                        *OPEN.lock().unwrap() = Some(device);
                        CameraState::On
                    }
                    Ok(None) => {
                        log("La cámara virtual no está puesta");
                        CameraState::Missing
                    }
                    Err(e) => {
                        log(format!("No se pudo abrir la cámara virtual: {e}"));
                        CameraState::Failed(if e.kind() == ErrorKind::ResourceBusy { crate::install::TAKEN } else { crate::install::OPEN })
                    }
                };
                *state.lock().unwrap() = now;
                wake();
            })
            .expect("no se pudo crear el hilo de la cámara");
        Self { state }
    }
}

impl Drop for Camera {
    fn drop(&mut self) {
        *OPEN.lock().unwrap() = None; // al momento: para quitar el módulo no puede haber nadie usándolo
    }
}

/// Recién puesta, el sistema tarda un instante en crearla y en dar permiso para usarla.
fn open_soon() -> Result<Option<Device>> {
    let end = Instant::now() + Duration::from_secs(2);
    loop {
        let opened = find().map(|p| Device::open(&p, FORMAT)).transpose();
        let wait = match &opened {
            Ok(None) => crate::install::configured(),
            Err(e) => matches!(e.kind(), ErrorKind::PermissionDenied | ErrorKind::NotFound),
            _ => false,
        };
        if !wait || Instant::now() >= end {
            return opened;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Dónde está nuestra cámara, por su nombre.
pub fn find() -> Option<PathBuf> {
    named(Path::new("/sys/class/video4linux")).map(|n| Path::new("/dev").join(n))
}

fn named(list: &Path) -> Option<String> {
    let mut all: Vec<String> = std::fs::read_dir(list).ok()?.flatten().filter_map(|d| d.file_name().into_string().ok()).collect();
    all.sort();
    all.into_iter().find(|n| std::fs::read_to_string(list.join(n).join("name")).is_ok_and(|s| s.trim() == CAMERA_NAME))
}

// ---- Lo que se le dice al módulo (linux/videodev2.h) ----

const fn code(way: u32, number: u32, size: usize) -> libc::c_ulong {
    (way << 30 | (size as u32) << 16 | (b'V' as u32) << 8 | number) as libc::c_ulong
}
const WRITE: u32 = 1;
const READ: u32 = 2;

#[repr(C)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus: [u8; 32],
    version: u32,
    capabilities: u32,
    device: u32,
    reserved: [u32; 3],
}

/// `v4l2_format` con `v4l2_pix_format` dentro. La unión empieza en el 8 y mide 200.
#[repr(C)]
struct PixFormat {
    kind: u32,
    _gap: u32,
    width: u32,
    height: u32,
    pixels: u32,
    field: u32,
    line: u32,
    size: u32,
    colorspace: u32,
    private: u32,
    flags: u32,
    ycbcr: u32,
    range: u32,
    transfer: u32,
    _rest: [u32; 38],
}

/// `v4l2_streamparm` con `v4l2_outputparm` dentro.
#[repr(C)]
struct Pace {
    kind: u32,
    capability: u32,
    mode: u32,
    numerator: u32,
    denominator: u32,
    _rest: [u32; 46],
}

#[repr(C)]
struct Subscription {
    kind: u32,
    id: u32,
    flags: u32,
    reserved: [u32; 5],
}

#[repr(C, align(8))]
struct Event {
    kind: u32,
    _gap: u32,
    /// Lo primero de la unión: cuántos leen.
    count: u32,
    _data: [u32; 15],
    pending: u32,
    sequence: u32,
    time: [u64; 2],
    id: u32,
    reserved: [u32; 8],
}

const QUERYCAP: libc::c_ulong = code(READ, 0, size_of::<Capability>());
const S_FMT: libc::c_ulong = code(READ | WRITE, 5, size_of::<PixFormat>());
const S_PARM: libc::c_ulong = code(READ | WRITE, 22, size_of::<Pace>());
const DQEVENT: libc::c_ulong = code(READ, 89, size_of::<Event>());
const SUBSCRIBE: libc::c_ulong = code(WRITE, 90, size_of::<Subscription>());

const OUTPUT: u32 = 2;
/// Dos píxeles en cuatro bytes: es lo que más programas entienden, y lo que usa OBS.
const YUYV: u32 = u32::from_le_bytes(*b"YUYV");
/// Aviso propio de `v4l2loopback`: alguien ha empezado o ha dejado de leer (`V4L2_EVENT_PRI_CLIENT_USAGE`).
const USAGE: u32 = 0x0800_0000 + 0x08E0_0000 + 1;
/// Que mande ya cómo está ahora.
const SEND_INITIAL: u32 = 1;

fn ask<T>(file: &File, code: libc::c_ulong, data: &mut T) -> Result<()> {
    // SAFETY: cada código lleva dentro el tamaño de su `T`, que es lo que el sistema lee y escribe.
    if unsafe { libc::ioctl(file.as_raw_fd(), code as _, std::ptr::from_mut(data)) } == -1 { Err(Error::last_os_error()) } else { Ok(()) }
}

struct Device {
    file: File,
    path: PathBuf,
    /// El módulo avisa de cuándo lo leen. Los antiguos no: entonces se mira quién lo tiene abierto.
    tells: bool,
    used: bool,
    looked: Option<Instant>,
    /// Lo que se le da a `draw`, y lo que se escribe.
    nv12: Vec<u8>,
    yuyv: Vec<u8>,
}

impl Device {
    fn open(path: &Path, format: Format) -> Result<Self> {
        let file = std::fs::OpenOptions::new().read(true).write(true).custom_flags(libc::O_NONBLOCK).open(path)?;
        // SAFETY: son números sueltos; todo a cero vale.
        let (mut about, mut pixels, mut pace): (Capability, PixFormat, Pace) = unsafe { (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed()) };
        ask(&file, QUERYCAP, &mut about)?;
        if !about.driver.starts_with(b"v4l2 loopback\0") {
            return Err(Error::other("no es de v4l2loopback"));
        }
        (pixels.kind, pixels.width, pixels.height, pixels.pixels, pixels.field) = (OUTPUT, format.w, format.h, YUYV, 1);
        (pixels.line, pixels.size) = (format.w * 2, format.w * 2 * format.h);
        // Como una webcam corriente: sRGB, BT.601 y rango de televisión. Firefox lo lee siempre así, diga lo que diga aquí.
        (pixels.colorspace, pixels.private, pixels.ycbcr, pixels.range, pixels.transfer) = (8, 0xfeed_cafe, 1, 2, 2);
        ask(&file, S_FMT, &mut pixels)?;
        if (pixels.width, pixels.height, pixels.pixels) != (format.w, format.h, YUYV) {
            return Err(Error::other(format!("el módulo no acepta el formato: {}x{}", pixels.width, pixels.height)));
        }
        (pace.kind, pace.numerator, pace.denominator) = (OUTPUT, 1, format.fps);
        if let Err(e) = ask(&file, S_PARM, &mut pace) {
            log(format!("La cámara no acepta {} imágenes por segundo: {e}", format.fps));
        }
        let mut usage = Subscription { kind: USAGE, id: 0, flags: SEND_INITIAL, reserved: [0; 5] };
        let tells = ask(&file, SUBSCRIBE, &mut usage).is_ok();
        let luma = (format.w * format.h) as usize;
        let mut device = Self { file, path: path.into(), tells, used: false, looked: None, nv12: vec![0; luma * 3 / 2], yuyv: vec![0; luma * 2] };
        // Hasta que no hay una imagen, los navegadores no la ven como cámara.
        device.lid()?;
        Ok(device)
    }

    fn write(&mut self, draw: impl FnOnce(Format, &mut [u8], &mut [u8])) -> Result<()> {
        let (y, uv) = self.nv12.split_at_mut((FORMAT.w * FORMAT.h) as usize);
        draw(FORMAT, y, uv);
        yuyv(FORMAT.w as usize, y, uv, &mut self.yuyv);
        match self.file.write(&self.yuyv)? {
            n if n == self.yuyv.len() => Ok(()),
            n => Err(Error::other(format!("imagen a medias: {n} bytes"))),
        }
    }

    fn lid(&mut self) -> Result<()> {
        self.write(|f, y, uv| crate::shared::lid(f.w as usize, f.h as usize, y, uv))
    }

    fn watched(&mut self) -> bool {
        let before = self.used;
        if self.tells {
            // SAFETY: son números sueltos; todo a cero vale.
            let mut event: Event = unsafe { std::mem::zeroed() };
            while ask(&self.file, DQEVENT, &mut event).is_ok() {
                if event.kind == USAGE {
                    self.used = event.count > 0;
                }
                if event.pending == 0 {
                    break;
                }
            }
        } else if self.looked.is_none_or(|t| t.elapsed() > Duration::from_millis(500)) {
            self.looked = Some(Instant::now());
            self.used = !readers(&self.path).is_empty();
        }
        // El siguiente que la abra recibe lo último escrito: que no sea una imagen de antes.
        if before
            && !self.used
            && let Err(e) = self.lid()
        {
            log(format!("No se pudo tapar la cámara: {e}"));
        }
        self.used
    }
}

/// Lo que usa `output.rs`, con la misma forma que en Windows.
#[derive(Default)]
pub struct Screen {
    failed: bool,
}

impl Screen {
    pub fn watching(&mut self) -> Option<Format> {
        OPEN.lock().unwrap().as_mut()?.watched().then_some(FORMAT)
    }

    pub fn write(&mut self, draw: impl FnOnce(Format, &mut [u8], &mut [u8])) {
        let done = OPEN.lock().unwrap().as_mut().map_or(Ok(()), |d| d.write(draw));
        if let Err(e) = &done
            && !self.failed
        {
            log(format!("No se pudo mandar la imagen a la cámara: {e}"));
        }
        self.failed = done.is_err();
    }
}

/// NV12 en BT.709, como lo da `picture.rs`, a YUYV en BT.601. El color de cada fila par vale también para la de abajo.
fn yuyv(w: usize, y: &[u8], uv: &[u8], to: &mut [u8]) {
    for (i, (row, line)) in y.chunks_exact(w).zip(to.chunks_exact_mut(w * 2)).enumerate() {
        let colors = &uv[i / 2 * w..][..w];
        for ((p, l), c) in line.chunks_exact_mut(4).zip(row.chunks_exact(2)).zip(colors.chunks_exact(2)) {
            // De una matriz a la otra, en 1/1024. Los grises se quedan igual.
            let (u, v) = (c[0] as i32 - 128, c[1] as i32 - 128);
            let light = (102 * u + 196 * v + 512) >> 10;
            let color = |n: i32| (128 + ((n + 512) >> 10)).clamp(0, 255) as u8;
            let luma = |n: u8| (n as i32 + light).clamp(0, 255) as u8;
            p.copy_from_slice(&[luma(l[0]), color(1014 * u - 113 * v), luma(l[1]), color(1007 * v - 74 * u)]);
        }
    }
}

/// Los programas que tienen abierta la cámara, por el nombre de su ejecutable. Solo se ven los de este usuario.
pub fn users() -> Vec<String> {
    find().map(|p| readers(&p)).unwrap_or_default()
}

fn readers(device: &Path) -> Vec<String> {
    let me = std::process::id().to_string();
    let Ok(all) = std::fs::read_dir("/proc") else { return Vec::new() };
    all.flatten().filter(|p| p.file_name().to_str().is_some_and(|n| n != me && n.bytes().all(|b| b.is_ascii_digit()))).filter(|p| has_open(&p.path(), device)).map(|p| program(&p.path())).collect()
}

fn has_open(process: &Path, device: &Path) -> bool {
    std::fs::read_dir(process.join("fd")).is_ok_and(|all| all.flatten().any(|f| std::fs::read_link(f.path()).is_ok_and(|to| to == device)))
}

fn program(process: &Path) -> String {
    let exe = std::fs::read_link(process.join("exe")).ok().and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned()));
    exe.or_else(|| std::fs::read_to_string(process.join("comm")).ok()).map(|n| n.trim().trim_end_matches(" (deleted)").to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Los números de `videodev2.h` en 64 bits.
    #[test]
    fn codes_are_the_system_ones() {
        assert_eq!([QUERYCAP, S_FMT, S_PARM, DQEVENT, SUBSCRIBE], [0x8068_5600, 0xc0d0_5605, 0xc0cc_5616, 0x8088_5659, 0x4020_565a]);
        assert_eq!((std::mem::offset_of!(PixFormat, width), std::mem::offset_of!(Event, count), std::mem::offset_of!(Event, pending), std::mem::offset_of!(Event, id)), (8, 8, 72, 96));
        assert_eq!(USAGE, 0x10E0_0001);
    }

    /// BT.601 en rango de televisión, con las fórmulas de la norma.
    fn webcam([r, g, b]: [u8; 3]) -> [f32; 3] {
        let (r, g, b) = (r as f32, g as f32, b as f32);
        let y = 0.299 * r + 0.587 * g + 0.114 * b;
        [16.0 + y * 219.0 / 255.0, 128.0 + (b - y) / 1.772 * 224.0 / 255.0, 128.0 + (r - y) / 1.402 * 224.0 / 255.0]
    }

    #[test]
    fn colors_are_a_webcam_s_and_go_to_both_rows() {
        let pairs = [[[200, 40, 60], [30, 60, 220]], [[255, 0, 0], [0, 255, 0]], [[0, 0, 255], [255, 255, 0]], [[0, 0, 0], [255, 255, 255]]];
        for [left, right] in pairs {
            let (l, r) = (crate::shared::yuv(left), crate::shared::yuv(right));
            let mut to = [0; 16];
            yuyv(4, &[l[0], l[0], r[0], r[0], l[0], l[0], r[0], r[0]], &[l[1], l[2], r[1], r[2]], &mut to);
            for (i, p) in to.chunks(4).enumerate() {
                let want = webcam(if i % 2 == 0 { left } else { right });
                for (got, want) in [(p[0], want[0]), (p[2], want[0]), (p[1], want[1]), (p[3], want[2])] {
                    assert!((got as f32 - want).abs() <= 1.5, "{left:?} {right:?}: {to:?}, {want}");
                }
            }
        }
    }

    #[test]
    fn finds_ours_by_name() {
        let dir = std::env::temp_dir().join(format!("reflex-webcam-nombres-{}", std::process::id()));
        for (n, name) in [("video0", "Integrated Camera\n"), ("video2", "OBS Virtual Camera\n"), ("video7", "Reflex Webcam\n")] {
            std::fs::create_dir_all(dir.join(n)).unwrap();
            std::fs::write(dir.join(n).join("name"), name).unwrap();
        }
        assert_eq!(named(&dir).as_deref(), Some("video7"));
        std::fs::remove_dir_all(dir.join("video7")).unwrap();
        assert_eq!(named(&dir), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sees_who_has_a_file_open() {
        let path = std::env::temp_dir().join(format!("reflex-webcam-abierto-{}", std::process::id()));
        std::fs::write(&path, "x").unwrap();
        let path = path.canonicalize().unwrap();
        assert!(readers(&path).is_empty());
        let mut other = std::process::Command::new("sleep").arg("30").stdin(File::open(&path).unwrap()).spawn().unwrap();
        // El hijo tarda un instante en pasar a ser `sleep`.
        let until = Instant::now() + Duration::from_secs(5);
        let mut seen = readers(&path);
        while seen.len() != 1 && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(10));
            seen = readers(&path);
        }
        let _ = other.kill();
        let _ = other.wait();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(seen.len(), 1);
    }

    /// Con la cámara activada: `cargo test --bin ReflexWebcam real_loopback -- --ignored --nocapture`. Escribe como la app
    /// y lee como un programa de videollamadas, sin pasar por ninguno.
    #[test]
    #[ignore]
    fn real_loopback() {
        use std::io::Read;
        let mut device = Device::open(&find().expect("la cámara no está activada"), FORMAT).unwrap();
        eprintln!("{}: aviso de uso {}", device.path.display(), device.tells);
        assert!(!device.watched());
        let mut reader = File::open(&device.path).unwrap();
        let frame = (FORMAT.w * FORMAT.h * 2) as usize;
        let mut got = vec![0; frame];
        reader.read_exact(&mut got).unwrap();
        assert!((got[0] as f32 - webcam([0xDC, 0xE4, 0xFF])[0]).abs() <= 1.5, "lo primero es la tapa");
        assert!(device.watched());
        device
            .write(|_, y, uv| {
                y.fill(99);
                uv.fill(128);
            })
            .unwrap();
        reader.read_exact(&mut got).unwrap();
        assert!(got.chunks(2).all(|p| p == [99, 128]));
        drop(reader);
        std::thread::sleep(Duration::from_millis(600));
        assert!(!device.watched());
    }
}
