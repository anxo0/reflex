//! La memoria entre la app y la DLL de la cámara. La DLL la crea dentro del servicio de cámaras de Windows y la app
//! la abre. Tres huecos guardan imágenes NV12 sin márgenes. Solo la app escribe imágenes. Ningún lado se fía del
//! contenido: las posiciones son constantes y lo que diga la memoria solo se compara.
//!
//! Este archivo lo compilan los dos: la DLL y la app (`apps/webcam/camera.rs`).
// Adaptado de Lenny (GPL-3.0, https://github.com/spizganed/Lenny).
#![allow(dead_code)] // cada lado usa su mitad

use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::*, fence};

/// Clase COM de la cámara. No cambia nunca: es la que queda registrada en Windows.
pub const CLSID: u128 = 0xd78e1324_0b2d_4184_a576_f2739aa68d2f;
/// Atributo de la cámara virtual con el SID de quien la creó.
pub const OWNER: u128 = 0x00989d87_9293_498b_bd44_2eabfb1c9c8a;
pub const CAMERA_NAME: &str = "Reflex Webcam";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Format {
    pub w: u32,
    pub h: u32,
    pub fps: u32,
}

/// Lo que ofrece la cámara. Las apps que no eligen se quedan con el primero.
pub const FORMATS: [Format; 4] = [
    Format { w: 1920, h: 1080, fps: 30 },
    Format { w: 1920, h: 1080, fps: 60 },
    Format { w: 1280, h: 720, fps: 30 },
    Format { w: 1280, h: 720, fps: 60 },
];

const MAGIC: u32 = u32::from_le_bytes(*b"RFXW");
/// Cambia con cada cambio de la disposición. Va también en el nombre: una DLL vieja y una app nueva no se encuentran.
const VERSION: u32 = 1;

const SLOTS: usize = 3;
const HEADER: usize = 4096;
const SLOT: usize = (1920usize * 1080 * 3 / 2).next_multiple_of(4096);
pub const SIZE: usize = HEADER + SLOTS * SLOT;

/// Una señal de vida, de la app en una imagen o de la DLL, vale este tiempo.
const ALIVE_MS: u64 = 1000;

/// Nombre de la memoria. El SID separa a los usuarios.
pub fn name(sid: &str) -> String {
    // Para probar la DLL sin registrarla: fuera del servicio nadie puede crear memoria «Global».
    let place = if cfg!(debug_assertions) && std::env::var_os("REFLEX_WEBCAM_LOCAL").is_some() { "Local" } else { "Global" };
    format!("{place}\\Reflex-Webcam-{VERSION}-{sid}")
}

/// Todo es atómico, porque el otro proceso escribe en cualquier momento.
#[repr(C)]
struct Header {
    magic: AtomicU32,
    version: AtomicU32,
    /// Tamaño de imagen que eligió el programa que mira, ver [`pack`].
    wanted: AtomicU32,
    wanted_fps: AtomicU32,
    /// Imágenes terminadas. La imagen `n` está en el hueco `n % SLOTS`.
    frames: AtomicU64,
    /// Hora de la última señal de vida de la DLL.
    reader: AtomicU64,
    slots: [Slot; SLOTS],
}

#[repr(C)]
struct Slot {
    /// Impar mientras la app escribe en el hueco.
    sequence: AtomicU32,
    size: AtomicU32,
    time: AtomicU64,
}

const _: () = assert!(size_of::<Header>() <= HEADER);

/// `now` puede ser algo anterior a `sign`, porque el otro lado trabaja a la vez.
fn alive(sign: u64, now: u64) -> bool {
    now.abs_diff(sign) < ALIVE_MS
}

fn pack(w: u32, h: u32) -> u32 {
    w << 16 | h
}

/// Dónde va una imagen: los planos de un búfer de vídeo, cuyas filas pueden llevar margen.
pub struct Target<'a> {
    pub y: &'a mut [u8],
    pub uv: &'a mut [u8],
    pub stride: usize,
}

/// Vista de la memoria. Todas las horas son `GetTickCount64`, común a los dos lados.
pub struct Memory(*mut u8);

// SAFETY: apunta a memoria que pueden usar todos los hilos, con atómicos para todo menos las imágenes.
unsafe impl Send for Memory {}
unsafe impl Sync for Memory {}

impl Memory {
    /// # Safety
    /// `at` apunta a [`SIZE`] bytes escribibles, al comienzo de una página, mientras viva el valor.
    pub unsafe fn new(at: *mut u8) -> Self {
        Self(at)
    }

    fn header(&self) -> &Header {
        // SAFETY: `new` promete el espacio, cualquier patrón de bits es válido y los campos son atómicos.
        unsafe { &*self.0.cast() }
    }

    fn picture(&self, slot: usize) -> *mut u8 {
        assert!(slot < SLOTS);
        // SAFETY: dentro de SIZE.
        unsafe { self.0.add(HEADER + slot * SLOT) }
    }

    fn valid(&self) -> bool {
        self.header().magic.load(Acquire) == MAGIC && self.header().version.load(Relaxed) == VERSION
    }

    /// DLL: un programa ha abierto la cámara con este formato.
    pub fn start(&self, format: Format, now: u64) {
        let header = self.header();
        header.wanted.store(pack(format.w, format.h), Relaxed);
        header.wanted_fps.store(format.fps, Relaxed);
        header.version.store(VERSION, Relaxed);
        header.magic.store(MAGIC, Release);
        self.alive(now);
    }

    /// DLL: la cámara sigue abierta.
    pub fn alive(&self, now: u64) {
        self.header().reader.store(now, Relaxed);
    }

    /// DLL: la han cerrado. La app lo sabe al momento, sin esperar a que caduque la señal.
    pub fn end(&self) {
        self.header().reader.store(0, Relaxed);
    }

    /// DLL: número de la última imagen, si la app sigue viva y escribe en este tamaño.
    pub fn newest(&self, w: u32, h: u32, now: u64) -> Option<u64> {
        let n = self.header().frames.load(Acquire);
        let slot = &self.header().slots[(n % SLOTS as u64) as usize];
        let fresh = alive(slot.time.load(Relaxed), now);
        (self.valid() && n != 0 && slot.size.load(Relaxed) == pack(w, h) && fresh).then_some(n)
    }

    /// DLL: copia la imagen `n`. Falso si la app escribió en el hueco mientras tanto: el destino queda con trozos de dos.
    pub fn read(&self, n: u64, w: u32, h: u32, target: Target) -> bool {
        let (rows, w) = (h as usize, w as usize);
        let Target { y, uv, stride } = target;
        let fits = |plane: &[u8], rows: usize| plane.len() >= stride * (rows - 1) + w;
        if w * rows * 3 / 2 > SLOT || stride < w || !fits(y, rows) || !fits(uv, rows / 2) {
            return false;
        }
        let index = (n % SLOTS as u64) as usize;
        let slot = &self.header().slots[index];
        let sequence = slot.sequence.load(Acquire);
        if !sequence.is_multiple_of(2) || slot.size.load(Relaxed) != pack(w as u32, h) {
            return false;
        }
        for (plane, rows, skipped) in [(y, rows, 0), (uv, rows / 2, rows)] {
            for (i, row) in plane.chunks_mut(stride).take(rows).enumerate() {
                let row = &mut row[..w];
                // SAFETY: la comprobación de arriba deja todas las filas dentro del hueco. La app puede escribir a la vez;
                // cualquier byte es válido, y la secuencia avisa.
                unsafe { self.picture(index).add((skipped + i) * w).copy_to_nonoverlapping(row.as_mut_ptr(), w) };
            }
        }
        fence(Acquire);
        slot.sequence.load(Relaxed) == sequence
    }

    /// App: el formato con el que algún programa tiene abierta la cámara ahora mismo.
    pub fn watching(&self, now: u64) -> Option<Format> {
        if !self.valid() || !alive(self.header().reader.load(Relaxed), now) {
            return None;
        }
        let (size, fps) = (self.header().wanted.load(Relaxed), self.header().wanted_fps.load(Relaxed));
        FORMATS.into_iter().find(|f| pack(f.w, f.h) == size && f.fps == fps)
    }

    /// App: escribe la imagen siguiente en el tamaño pedido. `draw` rellena la luma y el color, sin márgenes.
    pub fn write(&self, now: u64, draw: impl FnOnce(Format, &mut [u8], &mut [u8])) -> bool {
        let Some(format) = self.watching(now) else { return false };
        let header = self.header();
        let n = header.frames.load(Relaxed).wrapping_add(1);
        let index = (n % SLOTS as u64) as usize;
        let slot = &header.slots[index];
        // Ya es impar si una app anterior se cerró a medias.
        let sequence = slot.sequence.load(Relaxed) | 1;
        slot.sequence.store(sequence, Relaxed);
        fence(Release);
        let luma = (format.w * format.h) as usize;
        // SAFETY: dentro del hueco, porque caben todos los tamaños de FORMATS. Solo este proceso escribe imágenes.
        let (y, uv) = unsafe {
            let at = self.picture(index);
            (std::slice::from_raw_parts_mut(at, luma), std::slice::from_raw_parts_mut(at.add(luma), luma / 2))
        };
        draw(format, y, uv);
        slot.size.store(pack(format.w, format.h), Relaxed);
        slot.time.store(now, Relaxed);
        slot.sequence.store(sequence.wrapping_add(1), Release);
        header.frames.store(n, Release);
        true
    }
}

/// Color de pantalla a vídeo (BT.709, rango de televisión).
pub fn yuv([r, g, b]: [u8; 3]) -> [u8; 3] {
    let [r, g, b] = [r, g, b].map(|c| f32::from(c) / 255.0);
    let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    [16.0 + 219.0 * l, 128.0 + 224.0 * (b - l) / 1.8556, 128.0 + 224.0 * (r - l) / 1.5748].map(|v| v.round() as u8)
}

/// La tapa: lo que ven los demás con la cámara tapada, sin móvil o con la app cerrada. El anillo del diseño
/// («Webcam PC 06») sin letras, porque lo ven personas con otros idiomas.
pub fn lid(w: usize, h: usize, y: &mut [u8], uv: &mut [u8]) {
    let [back, ring, bar] = [[0xDC, 0xE4, 0xFF], [0xA9, 0xBF, 0xFF], [0x00, 0x14, 0x89]].map(yuv);
    // Medidas del diseño: visor de 812 x 456 por dentro, anillo de 168 con trazo de 18, barra de 76 x 14.
    let s = h as f32 / 456.0;
    let (cx, cy) = (w as f32 / 2.0, h as f32 / 2.0);
    let at = |px: f32, py: f32| -> [f32; 3] {
        let (dx, dy) = (px - cx, py - cy);
        // Distancias al borde de cada figura, en píxeles: medio píxel a cada lado suaviza el canto.
        let to_ring = ((dx * dx + dy * dy).sqrt() - 75.0 * s).abs() - 9.0 * s;
        let along = (dx.abs() - 31.0 * s).max(0.0);
        let to_bar = (along * along + dy * dy).sqrt() - 7.0 * s;
        let mut c = back.map(f32::from);
        for (d, color) in [(to_ring, ring), (to_bar, bar)] {
            let a = (0.5 - d).clamp(0.0, 1.0);
            for (c, to) in c.iter_mut().zip(color) {
                *c += (f32::from(to) - *c) * a;
            }
        }
        c
    };
    for (row, line) in y.chunks_exact_mut(w).take(h).enumerate() {
        for (x, p) in line.iter_mut().enumerate() {
            *p = at(x as f32 + 0.5, row as f32 + 0.5)[0].round() as u8;
        }
    }
    for (row, line) in uv.chunks_exact_mut(w).take(h / 2).enumerate() {
        for (x, p) in line.chunks_exact_mut(2).enumerate() {
            let [_, u, v] = at(x as f32 * 2.0 + 1.0, row as f32 * 2.0 + 1.0);
            p.copy_from_slice(&[u.round() as u8, v.round() as u8]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: Format = Format { w: 1280, h: 720, fps: 30 };

    #[repr(align(4096))]
    #[derive(Clone)]
    struct Page([u8; 4096]);

    fn memory() -> (Vec<Page>, Memory) {
        let mut pages = vec![Page([0; 4096]); SIZE / 4096];
        // SAFETY: las páginas viven tanto como la vista.
        let memory = unsafe { Memory::new(pages.as_mut_ptr().cast()) };
        (pages, memory)
    }

    fn read(m: &Memory, n: u64, stride: usize) -> Option<(Vec<u8>, Vec<u8>)> {
        let (mut y, mut uv) = (vec![9; stride * 720], vec![9; stride * 360]);
        m.read(n, 1280, 720, Target { y: &mut y, uv: &mut uv, stride }).then_some((y, uv))
    }

    #[test]
    fn nobody_watching_nothing_written() {
        let (_pages, m) = memory();
        assert_eq!(m.watching(5000), None);
        assert!(!m.write(5000, |_, _, _| panic!("no hay quien mire")));
    }

    #[test]
    fn a_frame_goes_through() {
        let (_pages, m) = memory();
        m.start(HD, 5000);
        assert_eq!(m.watching(5100), Some(HD));
        assert_eq!(m.newest(1280, 720, 5100), None);
        assert!(m.write(5100, |f, y, uv| {
            assert_eq!(f, HD);
            y.fill(100);
            uv.fill(50);
        }));
        let n = m.newest(1280, 720, 5110).unwrap();
        // Con margen al final de cada fila, que no se toca.
        let (y, uv) = read(&m, n, 1344).unwrap();
        assert!(y.chunks(1344).all(|r| r[..1280].iter().all(|&p| p == 100) && r[1280..].iter().all(|&p| p == 9)));
        assert!(uv.chunks(1344).all(|r| r[..1280].iter().all(|&p| p == 50)));
        // En otro tamaño no sirve, y pasado un segundo tampoco.
        assert_eq!(m.newest(1920, 1080, 5110), None);
        assert_eq!(m.newest(1280, 720, 6200), None);
    }

    #[test]
    fn the_app_knows_when_the_camera_closes() {
        let (_pages, m) = memory();
        m.start(HD, 5000);
        assert_eq!(m.watching(5999), Some(HD));
        assert_eq!(m.watching(6000), None);
        m.alive(6500);
        assert!(m.watching(6600).is_some());
        m.end();
        assert_eq!(m.watching(6600), None);
    }

    #[test]
    fn a_half_written_frame_is_refused() {
        let (_pages, m) = memory();
        m.start(HD, 5000);
        m.write(5000, |_, y, _| y.fill(1));
        let n = m.newest(1280, 720, 5000).unwrap();
        let slot = &m.header().slots[(n % 3) as usize];
        slot.sequence.fetch_add(1, SeqCst);
        assert!(read(&m, n, 1280).is_none());
        // Tras tres imágenes la app vuelve a ese hueco y lo deja bien.
        for _ in 0..3 {
            m.write(5000, |_, y, _| y.fill(2));
        }
        assert!(read(&m, m.newest(1280, 720, 5000).unwrap(), 1280).is_some());
    }

    #[test]
    fn garbage_is_ignored() {
        let (_pages, m) = memory();
        m.start(HD, 5000);
        m.header().wanted.store(pack(9999, 9999), Relaxed);
        assert_eq!(m.watching(5000), None);
        // Un destino pequeño no se rellena a medias.
        let (mut y, mut uv) = (vec![0; 100], vec![0; 100]);
        assert!(!m.read(1, 1280, 720, Target { y: &mut y, uv: &mut uv, stride: 1280 }));
    }

    #[test]
    fn the_lid_has_ring_and_bar() {
        let (w, h) = (1280, 720);
        let (mut y, mut uv) = (vec![0; w * h], vec![0; w * h / 2]);
        lid(w, h, &mut y, &mut uv);
        let s = h as f32 / 456.0;
        assert_eq!(y[0], yuv([0xDC, 0xE4, 0xFF])[0]);
        assert_eq!(y[h / 2 * w + w / 2], yuv([0x00, 0x14, 0x89])[0]);
        assert_eq!(y[(h / 2 - (75.0 * s) as usize) * w + w / 2], yuv([0xA9, 0xBF, 0xFF])[0]);
    }

    #[test]
    fn colors() {
        assert_eq!(yuv([0, 0, 0]), [16, 128, 128]);
        assert_eq!(yuv([255, 255, 255]), [235, 128, 128]);
    }
}
