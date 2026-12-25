//! Codificar y decodificar la imagen (fases 5 y 7 del plan).
//!
//! Aquí está lo que funciona en cualquier PC: codificar con OpenH264 por procesador (modo
//! «contenido de pantalla», sin fotogramas B). En Windows, si se puede, codifica la
//! tarjeta gráfica (`gpu_encode.rs`) y esto queda de respaldo. Al decodificar se usa la
//! tarjeta si la hay (`gpu_decode.rs`), y si no OpenH264 (`src/h264.rs`).

use anyhow::{Result, anyhow};
use openh264::OpenH264API;
use openh264::encoder::{BitRate, EncoderConfig, FrameRate, RateControlMode, UsageType};
use openh264::formats::{BgraSliceU8, YUVBuffer};

use crate::capture::Frame;
use crate::h264::{H264Decoder, VideoDecoder, best_decoder};

/// Ancho máximo que se envía. Las pantallas 2K (2560) van enteras; por encima (4K) se
/// reduce a la mitad: con OpenH264 por software no llegaría a 30 fps.
pub const MAX_WIDTH: usize = 2560;

pub struct Encoder {
    enc: openh264::encoder::Encoder,
    yuv: YUVBuffer,
    width: usize,
    height: usize,
    pub bitrate: u32,
    pub fps: f32,
    scaled: Vec<u8>,
}

impl Encoder {
    pub fn new(src_width: usize, src_height: usize, bitrate: u32, fps: f32) -> Result<Self> {
        let (width, height) = out_size(src_width, src_height);
        let config = EncoderConfig::new()
            .bitrate(BitRate::from_bps(bitrate))
            .max_frame_rate(FrameRate::from_hz(fps))
            .usage_type(UsageType::ScreenContentRealTime)
            .rate_control_mode(RateControlMode::Bitrate)
            .skip_frames(true)
            // Varios hilos: con uno solo, una pantalla grande no llega a 30 fps.
            .num_threads(std::thread::available_parallelism().map(|n| n.get().min(4) as u16).unwrap_or(2));
        let enc = openh264::encoder::Encoder::with_api_config(OpenH264API::from_source(), config).map_err(|e| anyhow!("OpenH264: {e}"))?;
        Ok(Self { enc, yuv: YUVBuffer::new(width, height), width, height, bitrate, fps, scaled: Vec::new() })
    }

    /// Tamaño de la imagen que sale (puede ser menor que la capturada).
    pub fn size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Si este codificador sirve para imágenes de este tamaño.
    pub fn fits(&self, f: &Frame) -> bool {
        out_size(f.width, f.height) == (self.width, self.height)
    }

    pub fn force_keyframe(&mut self) {
        self.enc.force_intra_frame();
    }

    /// Codifica una imagen. Devuelve H.264 Annex B (vacío si el control de tasa la saltó).
    pub fn encode(&mut self, f: &Frame) -> Result<Vec<u8>> {
        if (f.width, f.height) == (self.width, self.height) {
            self.yuv.read_bgra8(BgraSliceU8::new(&f.bgra, (f.width, f.height)));
        } else {
            half(&f.bgra, f.width, f.height, &mut self.scaled);
            self.yuv.read_bgra8(BgraSliceU8::new(&self.scaled, (self.width, self.height)));
        }
        Ok(self.enc.encode(&self.yuv).map_err(|e| anyhow!("OpenH264: {e}"))?.to_vec())
    }
}

pub fn out_size(w: usize, h: usize) -> (usize, usize) {
    if w > MAX_WIDTH { ((w / 2) & !1, (h / 2) & !1) } else { (w & !1, h & !1) }
}

/// Reduce a la mitad promediando cada bloque de 2x2 (el texto aguanta mejor que
/// saltándose píxeles).
pub fn half(src: &[u8], w: usize, h: usize, out: &mut Vec<u8>) {
    let (ow, oh) = ((w / 2) & !1, (h / 2) & !1);
    out.resize(ow * oh * 4, 0);
    for y in 0..oh {
        let r0 = &src[(2 * y) * w * 4..];
        let r1 = &src[(2 * y + 1) * w * 4..];
        let o = &mut out[y * ow * 4..(y + 1) * ow * 4];
        for x in 0..ow {
            for k in 0..4 {
                let s = r0[8 * x + k] as u16 + r0[8 * x + 4 + k] as u16 + r1[8 * x + k] as u16 + r1[8 * x + 4 + k] as u16;
                o[4 * x + k] = (s / 4) as u8;
            }
        }
    }
}

/// Imagen decodificada lista para la textura.
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

pub struct Decoder {
    dec: Kind,
    errors: u32,
}

enum Kind {
    #[cfg(windows)]
    Gpu(crate::gpu_decode::GpuDecoder),
    Planes(Box<dyn VideoDecoder>),
}

impl Decoder {
    /// `gpu`: con la tarjeta gráfica, si puede.
    pub fn new(gpu: bool) -> Result<Self> {
        #[cfg(windows)]
        if gpu && std::env::var("REFLEX_DECODER").map_or(true, |v| !v.eq_ignore_ascii_case("openh264")) {
            match crate::gpu_decode::GpuDecoder::new(None) {
                Ok(d) => {
                    crate::logs::log(format!("Vídeo: decodifica la tarjeta gráfica, {}", d.name));
                    return Ok(Self { dec: Kind::Gpu(d), errors: 0 });
                }
                Err(e) => crate::logs::log(format!("Vídeo: la tarjeta gráfica no decodifica: {e:#}")),
            }
        }
        let dec: Box<dyn VideoDecoder> = if gpu && cfg!(windows) { best_decoder()? } else { Box::new(H264Decoder::without_delay()?) };
        crate::logs::log(format!("Vídeo: decodifica {}", dec.name()));
        Ok(Self { dec: Kind::Planes(dec), errors: 0 })
    }

    /// Decodifica un fotograma. `Ok(None)` si aún no hay imagen; `Err` si faltan
    /// datos de referencia y conviene pedir un fotograma clave.
    /// Sin `out` solo se pone al día, para imágenes que ya no se van a enseñar.
    pub fn decode(&mut self, data: &[u8], out: Option<&mut Rgba>) -> Result<bool> {
        let (result, soft) = match &mut self.dec {
            #[cfg(windows)]
            Kind::Gpu(d) => (d.decode(data, out), false),
            Kind::Planes(d) => {
                let soft = d.name() == "OpenH264";
                let result = match d.decode(data) {
                    (_, Some(f)) => {
                        if let Some(out) = out {
                            out.width = f.width;
                            out.height = f.height;
                            out.pixels.resize(f.width * f.height * 4, 0);
                            yuv420_to_rgba(f.y, f.u, f.v, (f.width, f.height), f.strides, &mut out.pixels);
                        }
                        Ok(true)
                    }
                    (0, None) => Ok(false),
                    (state, None) => Err(anyhow!("decodificador: estado {state:#x}")),
                };
                (result, soft)
            }
        };
        match &result {
            Ok(true) => self.errors = 0,
            Ok(false) => {}
            Err(e) => {
                self.errors += 1;
                // La tarjeta no puede con esto: se sigue por procesador.
                if self.errors == 10 && !soft {
                    crate::logs::log(format!("Vídeo: la tarjeta falla al decodificar ({e:#}), se pasa a OpenH264"));
                    self.dec = Kind::Planes(Box::new(H264Decoder::without_delay()?));
                }
            }
        }
        result
    }
}

/// YUV 4:2:0 (BT.601, rango limitado) a RGBA, con enteros.
pub fn yuv420_to_rgba(y: &[u8], u: &[u8], v: &[u8], (w, h): (usize, usize), (ys, us, vs): (usize, usize, usize), out: &mut [u8]) {
    let cw = w.div_ceil(2);
    let mut uv = vec![0u8; cw * 2];
    for (row, o) in out.chunks_exact_mut((w * 4).max(1)).take(h).enumerate() {
        if row % 2 == 0 {
            let (ur, vr) = (&u[(row / 2) * us..][..cw], &v[(row / 2) * vs..][..cw]);
            interleave(ur, vr, &mut uv);
        }
        row_to_rgba(&y[row * ys..][..w], &uv, o);
    }
}

/// Junta U y V en pares.
fn interleave(u: &[u8], v: &[u8], out: &mut [u8]) {
    let n = u.len();
    assert!(v.len() == n && out.len() == n * 2);
    #[cfg_attr(not(target_arch = "x86_64"), allow(unused_mut))]
    let mut done = 0;
    #[cfg(target_arch = "x86_64")]
    while done + 16 <= n {
        use std::arch::x86_64::*;
        // SSE2 lo tienen todos los procesadores de 64 bits, y los tamaños están comprobados.
        unsafe {
            let (a, b) = (_mm_loadu_si128(u.as_ptr().add(done).cast()), _mm_loadu_si128(v.as_ptr().add(done).cast()));
            let o = out.as_mut_ptr().add(done * 2);
            _mm_storeu_si128(o.cast(), _mm_unpacklo_epi8(a, b));
            _mm_storeu_si128(o.add(16).cast(), _mm_unpackhi_epi8(a, b));
        }
        done += 16;
    }
    for i in done..n {
        out[2 * i] = u[i];
        out[2 * i + 1] = v[i];
    }
}

/// Lo mismo con U y V entrelazados (NV12), como lo dan las tarjetas gráficas.
pub fn nv12_to_rgba(y: &[u8], uv: &[u8], (w, h): (usize, usize), (ys, cs): (usize, usize), out: &mut [u8]) {
    for (row, o) in out.chunks_exact_mut((w * 4).max(1)).take(h).enumerate() {
        row_to_rgba(&y[row * ys..][..w], &uv[(row / 2) * cs..][..w.div_ceil(2) * 2], o);
    }
}

/// Una línea: `uv` lleva un par U, V por cada dos píxeles.
fn row_to_rgba(y: &[u8], uv: &[u8], out: &mut [u8]) {
    let w = y.len();
    assert!(uv.len() >= w.div_ceil(2) * 2 && out.len() >= w * 4);
    #[cfg(target_arch = "x86_64")]
    let done = if std::arch::is_x86_feature_detected!("avx2") {
        // Los tamaños están comprobados arriba, y el procesador tiene AVX2.
        unsafe { row_avx2(y, uv, out) }
    } else {
        0
    };
    #[cfg(not(target_arch = "x86_64"))]
    let done = 0;
    for col in done..w {
        let c = (y[col] as i32 - 16) * 298;
        let d = uv[col / 2 * 2] as i32 - 128;
        let e = uv[col / 2 * 2 + 1] as i32 - 128;
        let r = (c + 409 * e + 128) >> 8;
        let g = (c - 100 * d - 208 * e + 128) >> 8;
        let b = (c + 516 * d + 128) >> 8;
        out[4 * col..4 * col + 4].copy_from_slice(&[r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8, 255]);
    }
}

/// De 16 en 16 píxeles, con las mismas cuentas (da los mismos bytes). Devuelve cuántos
/// píxeles ha hecho; el resto de la línea es de quien llama.
#[cfg(target_arch = "x86_64")]
#[target_feature(enable = "avx2")]
unsafe fn row_avx2(y: &[u8], uv: &[u8], out: &mut [u8]) -> usize {
    use std::arch::x86_64::*;
    let n = y.len() / 16;
    // Dos coeficientes de 16 bits juntos, para multiplicar y sumar parejas.
    let pair = |a: i16, b: i16| _mm256_set1_epi32(((b as u16 as i32) << 16) | a as u16 as i32);
    let (kr, kb, kg, kg2) = (pair(298, 409), pair(298, 516), pair(298, -100), pair(-208, 128));
    let (half, one, alpha) = (_mm256_set1_epi32(128), _mm256_set1_epi16(1), _mm256_set1_epi16(255));
    for i in 0..n {
        unsafe {
            let c = _mm256_sub_epi16(_mm256_cvtepu8_epi16(_mm_loadu_si128(y.as_ptr().add(i * 16).cast())), _mm256_set1_epi16(16));
            let p = _mm256_sub_epi16(_mm256_cvtepu8_epi16(_mm_loadu_si128(uv.as_ptr().add(i * 16).cast())), _mm256_set1_epi16(128));
            // Cada U y cada V, repetidas para sus dos píxeles.
            let d = _mm256_shufflehi_epi16::<0xA0>(_mm256_shufflelo_epi16::<0xA0>(p));
            let e = _mm256_shufflehi_epi16::<0xF5>(_mm256_shufflelo_epi16::<0xF5>(p));
            let (ce0, ce1) = (_mm256_unpacklo_epi16(c, e), _mm256_unpackhi_epi16(c, e));
            let (cd0, cd1) = (_mm256_unpacklo_epi16(c, d), _mm256_unpackhi_epi16(c, d));
            let (e0, e1) = (_mm256_unpacklo_epi16(e, one), _mm256_unpackhi_epi16(e, one));
            let two = |a, b, k| {
                let f = |v| _mm256_srai_epi32::<8>(_mm256_add_epi32(_mm256_madd_epi16(v, k), half));
                _mm256_packs_epi32(f(a), f(b))
            };
            let g = |cd, e| _mm256_srai_epi32::<8>(_mm256_add_epi32(_mm256_madd_epi16(cd, kg), _mm256_madd_epi16(e, kg2)));
            let rb = _mm256_packus_epi16(two(ce0, ce1, kr), two(cd0, cd1, kb));
            let ga = _mm256_packus_epi16(_mm256_packs_epi32(g(cd0, e0), g(cd1, e1)), alpha);
            let (rg, ba) = (_mm256_unpacklo_epi8(rb, ga), _mm256_unpackhi_epi8(rb, ga));
            let (a, b) = (_mm256_unpacklo_epi16(rg, ba), _mm256_unpackhi_epi16(rg, ba));
            let o = out.as_mut_ptr().add(i * 64);
            _mm256_storeu_si256(o.cast(), _mm256_permute2x128_si256::<0x20>(a, b));
            _mm256_storeu_si256(o.add(32).cast(), _mm256_permute2x128_si256::<0x31>(a, b));
        }
    }
    n * 16
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// La cuenta píxel a píxel, para comprobar la rápida (y medir cuánto se gana).
    pub fn rgba_de_referencia(y: &[u8], u: &[u8], v: &[u8], (w, h): (usize, usize), (ys, us, vs): (usize, usize, usize), out: &mut [u8]) {
        for row in 0..h {
            let yr = &y[row * ys..row * ys + w];
            let ur = &u[(row / 2) * us..];
            let vr = &v[(row / 2) * vs..];
            let o = &mut out[row * w * 4..(row + 1) * w * 4];
            for col in 0..w {
                let c = (yr[col] as i32 - 16) * 298;
                let d = ur[col / 2] as i32 - 128;
                let e = vr[col / 2] as i32 - 128;
                o[4 * col] = ((c + 409 * e + 128) >> 8).clamp(0, 255) as u8;
                o[4 * col + 1] = ((c - 100 * d - 208 * e + 128) >> 8).clamp(0, 255) as u8;
                o[4 * col + 2] = ((c + 516 * d + 128) >> 8).clamp(0, 255) as u8;
                o[4 * col + 3] = 255;
            }
        }
    }

    /// La conversión rápida da los mismos bytes con cualquier valor y cualquier ancho.
    #[test]
    fn el_color_rapido_es_exacto() {
        let mut seed = 12345u32;
        let mut rnd = |n: usize| -> Vec<u8> {
            (0..n)
                .map(|_| {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    // La cuarta parte, extremos: ahí es donde se podría desbordar.
                    match seed >> 30 {
                        0 => [0, 255, 16, 235][(seed >> 20) as usize % 4],
                        _ => (seed >> 16) as u8,
                    }
                })
                .collect()
        };
        for (w, h) in [(1usize, 1usize), (15, 3), (16, 2), (17, 5), (498, 32), (1366, 64), (1920, 128)] {
            let (stride, cstride, ch) = (w + 40, w.div_ceil(2) + 20, h.div_ceil(2));
            let (y, u, v) = (rnd(stride * h), rnd(cstride * ch), rnd(cstride * ch));
            let (mut good, mut a, mut b) = (vec![0; w * h * 4], vec![0; w * h * 4], vec![0; w * h * 4]);
            rgba_de_referencia(&y, &u, &v, (w, h), (stride, cstride, cstride), &mut good);
            yuv420_to_rgba(&y, &u, &v, (w, h), (stride, cstride, cstride), &mut a);
            assert!(a == good, "{w}x{h}");
            let uv: Vec<u8> = u.iter().zip(&v).flat_map(|(u, v)| [*u, *v]).collect();
            nv12_to_rgba(&y, &uv, (w, h), (stride, cstride * 2), &mut b);
            assert!(b == good, "{w}x{h} en NV12");
        }
    }

    #[test]
    fn codifica_y_decodifica() {
        let (w, h) = (320, 240);
        let mut bgra = vec![0u8; w * h * 4];
        for (i, p) in bgra.chunks_mut(4).enumerate() {
            let (x, y) = (i % w, i / w);
            p.copy_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128, 255]);
        }
        let frame = Frame { width: w, height: h, bgra };
        let mut enc = Encoder::new(w, h, 1_000_000, 30.0).unwrap();
        let mut dec = Decoder::new(false).unwrap();
        let mut out = Rgba { width: 0, height: 0, pixels: Vec::new() };
        let mut shown = false;
        for _ in 0..5 {
            let bits = enc.encode(&frame).unwrap();
            if !bits.is_empty() && dec.decode(&bits, Some(&mut out)).unwrap() {
                shown = true;
            }
        }
        assert!(shown);
        assert_eq!((out.width, out.height), (w, h));
        // El píxel (160, 120) era B=160, G=120, R=128: sale en RGBA parecido.
        let i = (120 * w + 160) * 4;
        let p = &out.pixels[i..i + 4];
        assert!((p[0] as i32 - 128).abs() < 12 && (p[1] as i32 - 120).abs() < 12 && (p[2] as i32 - 160).abs() < 12, "{p:?}");
    }

    #[test]
    fn reduce_4k_a_la_mitad() {
        assert_eq!(out_size(3840, 2160), (1920, 1080));
        assert_eq!(out_size(1920, 1080), (1920, 1080));
        assert_eq!(out_size(1365, 767), (1364, 766));
    }
}

#[cfg(test)]
mod bench {
    use super::*;
    use openh264::encoder::Complexity;
    use std::time::Instant;

    /// Qué ajustes de OpenH264 van más rápido en este PC.
    #[test]
    #[ignore]
    fn ajustes_de_openh264() {
        let scenes: Vec<Frame> = (0..30).map(crate::stream::latency::scene).collect();
        let mut yuv = YUVBuffer::new(1920, 1080);
        let t = Instant::now();
        for s in &scenes {
            yuv.read_bgra8(BgraSliceU8::new(&s.bgra, (1920, 1080)));
        }
        println!("BGRA a YUV: {:.1} ms", t.elapsed().as_secs_f64() * 1000.0 / 30.0);
        for (name, usage) in [("pantalla", UsageType::ScreenContentRealTime), ("cámara", UsageType::CameraVideoRealTime)] {
            for (cname, c) in [("baja", Complexity::Low), ("media", Complexity::Medium)] {
                for (threads, bps) in [(1u16, 13_600_000), (4, 13_600_000), (4, 40_000_000)] {
                    let config = EncoderConfig::new().bitrate(BitRate::from_bps(bps)).max_frame_rate(FrameRate::from_hz(60.0)).usage_type(usage).rate_control_mode(RateControlMode::Bitrate).skip_frames(true).complexity(c).num_threads(threads);
                    let mut e = openh264::encoder::Encoder::with_api_config(OpenH264API::from_source(), config).unwrap();
                    let (mut ms, mut bytes) = (vec![], 0);
                    for s in &scenes {
                        yuv.read_bgra8(BgraSliceU8::new(&s.bgra, (1920, 1080)));
                        let t = Instant::now();
                        let n = e.encode(&yuv).unwrap().to_vec().len();
                        bytes += n;
                        // Las que se salta no cuentan: no cuestan nada.
                        if n > 0 {
                            ms.push(t.elapsed().as_secs_f64() * 1000.0);
                        }
                    }
                    ms.sort_by(f64::total_cmp);
                    println!("{name} / {cname} / {threads} hilos / {} Mbps: {:.1} ms, {} KB, {} de 30 imágenes", bps / 1_000_000, ms[ms.len() / 2], bytes / 1000, ms.len());
                }
            }
        }
    }
}
