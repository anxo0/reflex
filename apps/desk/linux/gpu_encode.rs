//! Codificador H.264 de la tarjeta gráfica en Linux, con los elementos de GStreamer:
//! NVENC para NVIDIA y VA-API para AMD e Intel.
//!
//! La imagen llega de la captura en memoria, se pasa a NV12 como en Windows sin tarjeta y
//! el codificador la sube a la suya. Entra una imagen y sale una: si alguno se la guarda, no
//! sirve y se prueba el siguiente. Un Ubuntu recién instalado no trae estos elementos: ver
//! [`missing_packages`].

use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

use super::gst::Pipeline;
use crate::capture::Frame;
use crate::codec::out_size;
use crate::logs::log;

/// Si el codificador no contesta en este tiempo, se da por roto y sigue el procesador.
const STUCK: Duration = Duration::from_millis(500);
/// Para abrirlos todos: la primera imagen tarda más, y por encima de 3 s salta el vigía.
const OPENING: Duration = Duration::from_secs(2);

/// Por orden. `nvcudah264enc` cambia de tasa sin fotograma clave; `nvh264enc` es el antiguo.
/// Los Intel nuevos solo tienen `vah264lpenc`.
const ELEMENTS: [&str; 4] = ["nvcudah264enc", "nvh264enc", "vah264enc", "vah264lpenc"];

/// Ajustes de todos ellos: cada uno coge los suyos. El que no existe o no admite el valor
/// (cambian según la versión de GStreamer) se queda como estaba.
const PROPS: &[(&str, &str)] = &[
    // Tasa constante y ni una imagen de espera.
    ("rate-control", "cbr"),
    ("rc-mode", "cbr"),
    ("b-frames", "0"),
    ("bframes", "0"),
    ("rc-lookahead", "0"),
    ("zerolatency", "true"),
    ("zero-reorder-delay", "true"),
    ("preset", "low-latency-hq"),
    ("preset", "p4"),
    ("tune", "ultra-low-latency"),
    // Los fotogramas clave se piden. VA-API no admite más de 1024 imágenes entre dos.
    ("gop-size", "-1"),
    ("key-int-max", "1024"),
    ("ref-frames", "1"),
    ("repeat-sequence-header", "true"),
    ("aud", "false"),
];

pub struct GpuEncoder {
    pipe: Pipeline,
    pub name: &'static str,
    size: (usize, usize),
    pub bitrate: u32,
    fps: u32,
    key: bool,
    /// Cambiar de tasa le cuesta un fotograma clave: conviene hacerlo menos.
    pub dear: bool,
    /// La tasa ha cambiado y aún no se ha visto qué hace.
    tuned: bool,
    /// SPS y PPS, por si no los repite en cada fotograma clave.
    header: Vec<u8>,
    half: Vec<u8>,
    nv12: Vec<u8>,
}

impl GpuEncoder {
    /// Abre el primero que funcione con esta imagen y la devuelve ya codificada.
    pub fn open(f: &Frame, bitrate: u32, fps: u32) -> Result<(Self, Vec<u8>)> {
        let limit = Instant::now() + OPENING;
        for name in ELEMENTS {
            if !super::gst::has_element(name) {
                continue;
            }
            let left = limit.saturating_duration_since(Instant::now());
            match Self::open_one(name, f, bitrate, fps, left) {
                Ok(done) => return Ok(done),
                Err(e) => log(format!("Vídeo: {name} no sirve: {e:#}")),
            }
        }
        bail!("no hay codificador de tarjeta gráfica")
    }

    fn open_one(name: &'static str, f: &Frame, bitrate: u32, fps: u32, wait: Duration) -> Result<(Self, Vec<u8>)> {
        let size = out_size(f.width, f.height);
        let pipe = start(name, "video/x-h264,stream-format=byte-stream,alignment=au", size, bitrate, fps)?;
        let mut e = Self { pipe, name, size, bitrate, fps, key: false, dear: false, tuned: false, header: Vec::new(), half: Vec::new(), nv12: Vec::new() };
        let (bits, key) = e.pass(f, wait)?;
        if !key || e.header.is_empty() {
            bail!("no empieza por un fotograma clave");
        }
        Ok((e, bits))
    }

    /// Tamaño de la imagen que sale (puede ser menor que la capturada).
    pub fn size(&self) -> (usize, usize) {
        self.size
    }

    pub fn fits(&self, f: &Frame) -> bool {
        out_size(f.width, f.height) == self.size
    }

    pub fn force_keyframe(&mut self) {
        self.key = true;
    }

    pub fn set_bitrate(&mut self, bitrate: u32) {
        rate(bitrate, self.fps).iter().for_each(|(name, value)| self.pipe.set(name, value));
        self.bitrate = bitrate;
        self.tuned = true;
    }

    /// Codifica una imagen. Devuelve H.264 Annex B.
    pub fn encode(&mut self, f: &Frame) -> Result<Vec<u8>> {
        let asked = std::mem::take(&mut self.key);
        if asked {
            self.pipe.force_key();
        }
        let (bits, key) = self.pass(f, STUCK)?;
        if asked && !key {
            // No ha hecho caso: recién abierto siempre empieza por uno.
            let (e, bits) = Self::open_one(self.name, f, self.bitrate, self.fps, OPENING)?;
            *self = Self { dear: self.dear, ..e };
            return Ok(bits);
        }
        if std::mem::take(&mut self.tuned) && key && !asked {
            self.dear = true;
        }
        Ok(bits)
    }

    /// Mete la imagen y espera a que salga. Dice si es un fotograma clave.
    fn pass(&mut self, f: &Frame, wait: Duration) -> Result<(Vec<u8>, bool)> {
        crate::soft_encode::to_nv12(f, self.size, &mut self.half, &mut self.nv12)?;
        let padded = pad(&self.nv12, self.size);
        if !self.pipe.push(padded.as_deref().unwrap_or(&self.nv12)) {
            bail!("{} no admite la imagen", self.name);
        }
        let bits = self.pipe.pull(wait, |d, _, _| d.to_vec());
        let bits = bits.with_context(|| self.pipe.error().unwrap_or_else(|| format!("{} no contesta", self.name)))?;
        let (header, key) = inspect(&bits);
        if !header.is_empty() {
            self.header = header.to_vec();
        } else if key {
            return Ok(([&self.header[..], &bits[..]].concat(), true));
        }
        Ok((bits, key))
    }
}

/// La tubería: imágenes NV12 por un lado y lo que saca `element` por el otro.
fn start(element: &str, out: &str, (w, h): (usize, usize), bitrate: u32, fps: u32) -> Result<Pipeline> {
    let text = format!(
        "appsrc name=in is-live=true do-timestamp=true format=time caps=video/x-raw,format=NV12,width={w},height={h},framerate={fps}/1,colorimetry=bt601 \
         ! {element} name=e ! {out} ! appsink name=s sync=false async=false"
    );
    let rate = rate(bitrate, fps);
    let props: Vec<_> = PROPS.iter().copied().chain(rate.iter().map(|(n, v)| (*n, v.as_str()))).collect();
    Pipeline::open(&text, &props)
}

/// La tasa, en kbps, y lo que puede acumular: dos imágenes en NVIDIA, como en Windows, y seis
/// en VA-API.
fn rate(bitrate: u32, fps: u32) -> [(&'static str, String); 3] {
    let kbps = (bitrate / 1000).max(1);
    let images = |n: u32| (kbps * n / fps.max(1)).max(1).to_string();
    [("bitrate", kbps.to_string()), ("vbv-buffer-size", images(2)), ("cpb-size", images(6))]
}

/// GStreamer espera filas de un ancho múltiplo de 4. `None` si ya lo es.
fn pad(nv12: &[u8], (w, _): (usize, usize)) -> Option<Vec<u8>> {
    let extra = w.next_multiple_of(4) - w;
    (extra > 0).then(|| nv12.chunks_exact(w).flat_map(|row| row.iter().copied().chain(std::iter::repeat_n(0, extra))).collect())
}

/// Lo que va antes de la imagen: los SPS y PPS (vacío si no hay), y si es un fotograma clave.
fn inspect(bits: &[u8]) -> (&[u8], bool) {
    let (mut from, mut to) = (None, None);
    let mut i = 0;
    while i + 3 < bits.len() {
        if bits[i..i + 3] != [0, 0, 1] {
            i += 1;
            continue;
        }
        // El cero de más de `00 00 00 01` es del que empieza.
        let begin = if i > 0 && bits[i - 1] == 0 { i - 1 } else { i };
        let kind = bits[i + 3] & 31;
        match kind {
            7 | 8 => from = from.or(Some(begin)),
            _ if from.is_some() => to = to.or(Some(begin)),
            _ => {}
        }
        if matches!(kind, 1 | 5) {
            let header = from.zip(to).map_or(&[][..], |(a, b)| &bits[a..b]);
            return (header, kind == 5);
        }
        i += 4;
    }
    (&[], false)
}

const NVIDIA: u32 = 0x10de;
const AMD: u32 = 0x1002;
const INTEL: u32 = 0x8086;

/// Paquetes de Ubuntu que faltan para usar la tarjeta gráfica de este PC. Vacío si están, si
/// no hay tarjeta conocida o si no es un sistema con `apt`.
pub fn missing_packages() -> Vec<&'static str> {
    const LIBS: &str = "/usr/lib/x86_64-linux-gnu";
    // Solo en depuración: `REFLEX_DESK_FALTAN=1` hace como si faltaran con una NVIDIA y una Intel.
    if cfg!(debug_assertions) && std::env::var_os("REFLEX_DESK_FALTAN").is_some() {
        return missing(&[NVIDIA, INTEL], |_| false);
    }
    let exists = |p: &str| std::path::Path::new(p).exists();
    if !exists("/usr/bin/apt") || !exists(&format!("{LIBS}/gstreamer-1.0")) {
        return Vec::new();
    }
    let cards = std::fs::read_dir("/sys/class/drm").into_iter().flatten().flatten();
    let cards = cards.filter(|c| c.file_name().to_string_lossy().starts_with("renderD"));
    let mut vendors: Vec<u32> = cards.filter_map(|c| std::fs::read_to_string(c.path().join("device/vendor")).ok()).filter_map(|v| u32::from_str_radix(v.trim().trim_start_matches("0x"), 16).ok()).collect();
    // Con el controlador libre, la NVIDIA no codifica: no hay nada que instalar desde aquí.
    vendors.retain(|v| *v != NVIDIA || exists("/proc/driver/nvidia/version"));
    missing(&vendors, |f| exists(&format!("{LIBS}/{f}")))
}

fn missing(vendors: &[u32], have: impl Fn(&str) -> bool) -> Vec<&'static str> {
    let is = |v| vendors.contains(&v);
    let mut out = Vec::new();
    if is(NVIDIA) && !have("gstreamer-1.0/libgstnvcodec.so") || (is(AMD) || is(INTEL)) && !have("gstreamer-1.0/libgstva.so") {
        out.push("gstreamer1.0-plugins-bad");
    }
    if is(AMD) && !have("dri/radeonsi_drv_video.so") {
        out.push("mesa-va-drivers");
    }
    if is(INTEL) && !have("dri/iHD_drv_video.so") {
        out.push("intel-media-va-driver-non-free");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPS: [u8; 6] = [0, 0, 0, 1, 0x67, 9];
    const PPS: [u8; 5] = [0, 0, 1, 0x68, 8];
    const IDR: [u8; 6] = [0, 0, 0, 1, 0x65, 7];

    #[test]
    fn encuentra_las_cabeceras() {
        let head = [&SPS[..], &PPS].concat();
        assert_eq!(inspect(&[&head[..], &IDR].concat()), (&head[..], true));
        // Con separador delante y otra cosa en medio.
        let (aud, sei) = ([0, 0, 0, 1, 9, 0xf0], [0, 0, 1, 6, 5]);
        assert_eq!(inspect(&[&aud[..], &head, &sei, &IDR].concat()), (&head[..], true));
        assert_eq!(inspect(&IDR), (&[][..], true));
        assert_eq!(inspect(&[0, 0, 0, 1, 0x41, 1]), (&[][..], false));
        assert_eq!(inspect(&[]), (&[][..], false));
    }

    #[test]
    fn filas_de_cuatro_en_cuatro() {
        assert_eq!(pad(&[1; 24], (4, 4)), None);
        // 6x2: dos filas de luz y una de color.
        assert_eq!(pad(&[1; 18], (6, 2)).unwrap(), [1, 1, 1, 1, 1, 1, 0, 0].repeat(3));
    }

    #[test]
    fn solo_pide_lo_que_falta() {
        assert!(missing(&[], |_| false).is_empty());
        assert!(missing(&[0x15ad], |_| false).is_empty(), "una máquina virtual no tiene nada que instalar");
        assert_eq!(missing(&[NVIDIA], |_| false), ["gstreamer1.0-plugins-bad"]);
        assert_eq!(missing(&[INTEL, NVIDIA], |f| f.starts_with("gst")), ["intel-media-va-driver-non-free"]);
        assert_eq!(missing(&[AMD], |f| f.starts_with("dri")), ["gstreamer1.0-plugins-bad"]);
        assert!(missing(&[AMD, INTEL, NVIDIA], |_| true).is_empty());
    }

    /// El camino por GStreamer sin tarjeta: `identity` devuelve la imagen tal cual.
    #[test]
    fn la_imagen_pasa_entera() {
        let size = (6, 4);
        let Ok(pipe) = start("identity", "video/x-raw", size, 1_000_000, 60) else {
            return eprintln!("sin GStreamer");
        };
        for n in 1..4u8 {
            let data = pad(&[n; 36], size).unwrap();
            assert!(pipe.push(&data));
            pipe.force_key();
            pipe.set("no-existe", "1");
            assert_eq!(pipe.pull(Duration::from_secs(5), |d, w, h| (d.to_vec(), w, h)), Some((data, 6, 4)));
        }
        assert_eq!(pipe.error(), None);
    }

    /// Los fotogramas clave se piden igual a cualquier codificador: aquí, a uno de procesador
    /// que Ubuntu suele traer.
    #[test]
    fn el_fotograma_clave_llega_al_codificador() {
        if !super::super::gst::has_element("vp8enc") {
            return eprintln!("sin vp8enc");
        }
        let size = (64, 64);
        let pipe = start("videoconvert ! vp8enc deadline=1 keyframe-max-dist=9999", "video/x-vp8", size, 1_000_000, 60).unwrap();
        for n in 0..30u8 {
            let asked = n == 12 || n == 20;
            if asked {
                pipe.force_key();
            }
            assert!(pipe.push(&[100 + n; 64 * 64 * 3 / 2]));
            let key = pipe.pull(Duration::from_secs(5), |d, _, _| d[0] & 1 == 0);
            assert_eq!(key, Some(n == 0 || asked), "imagen {n}: {:?}", pipe.error());
        }
    }

    /// En un PC con tarjeta: abre cada codificador que haya, y comprueba imágenes, fotogramas
    /// clave y cambios de tasa. Dice lo que tarda.
    #[test]
    #[ignore]
    fn con_tarjeta() {
        let (w, h) = (1920, 1080);
        // Rayas que se mueven, con ruido para que gaste.
        let frame = |i: usize| {
            let mut seed = i as u32 + 1;
            let bgra = (0..w * h).flat_map(|p| {
                seed ^= seed << 13;
                seed ^= seed >> 17;
                seed ^= seed << 5;
                let v = (((p % w + i * 8) / 64 % 2) * 180) as u8 + (seed & 31) as u8;
                [v, v / 2, 255 - v, 255]
            });
            Frame { width: w, height: h, bgra: bgra.collect() }
        };
        let frames: Vec<_> = (0..30).map(frame).collect();
        let mut found = 0;
        for name in ELEMENTS.into_iter().filter(|n| super::super::gst::has_element(n)) {
            found += 1;
            let t = Instant::now();
            let (mut e, first) = GpuEncoder::open_one(name, &frames[0], 20_000_000, 60, OPENING).unwrap();
            println!("{name}: abierto en {} ms", t.elapsed().as_millis());
            let mut dec = crate::codec::Decoder::new(false).unwrap();
            let mut seen = crate::codec::Rgba { width: 0, height: 0, pixels: Vec::new() };
            dec.decode(&first, Some(&mut seen)).unwrap();
            for (kbps, max) in [(20_000, 1.4), (4_000, 1.6), (20_000, 1.4)] {
                e.set_bitrate(kbps * 1000);
                let (mut bytes, mut took) = (0, Duration::ZERO);
                for i in 0..120 {
                    let key = i == 60;
                    if key {
                        e.force_keyframe();
                    }
                    let t = Instant::now();
                    let bits = e.encode(&frames[i % 30]).unwrap();
                    took += t.elapsed();
                    assert!(!key || inspect(&bits).1 && !inspect(&bits).0.is_empty(), "fotograma clave");
                    assert!(dec.decode(&bits, Some(&mut seen)).unwrap(), "se ve cada imagen");
                    assert_eq!((seen.width, seen.height), (w, h));
                    bytes += if i >= 20 { bits.len() } else { 0 };
                }
                let real = bytes as f32 * 8.0 * 60.0 / 100.0 / 1000.0;
                println!("  {kbps} kbps: salen {real:.0}, {:.1} ms por imagen, clave al cambiar: {}", took.as_secs_f32() * 1000.0 / 120.0, e.dear);
                assert!(real < kbps as f32 * max);
            }
        }
        assert!(found > 0, "este PC no tiene ningún codificador de tarjeta");
    }
}
