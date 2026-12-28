//! La imagen de la cámara en memoria: girarla, ponerla en espejo y encajarla en lo que pide cada programa.

use crate::h264::Frame;
use crate::shared::yuv;

/// Lo que rellena los lados de una imagen vertical.
const BAND: [u8; 3] = [0x0B, 0x0E, 0x1A];

/// Imagen I420 sin márgenes, de lados pares.
#[derive(Clone, PartialEq, Debug)]
pub struct Picture {
    pub w: usize,
    pub h: usize,
    pub y: Vec<u8>,
    pub u: Vec<u8>,
    pub v: Vec<u8>,
}

/// Cómo se enseña: cuartos de vuelta a la derecha y espejo.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Pose {
    pub quarters: u8,
    pub mirror: bool,
}

impl Pose {
    /// Un movimiento en la imagen que se ve, pasado a la que manda el móvil.
    pub fn undo(self, (x, y): (f32, f32)) -> (f32, f32) {
        let start = (if self.mirror { -x } else { x }, y);
        (0..self.quarters % 4).fold(start, |(x, y), _| (y, -x))
    }
}

/// Qué parte se enseña cuando se ha movido la imagen con zoom. Las posiciones van de -1 a 1 sobre el plano a 1×.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Aim {
    /// Se ha movido del centro. Si no, el zoom lo hace todo el móvil.
    pub moved: bool,
    pub zoom: f32,
    pub at: (f32, f32),
    /// El zoom que tiene puesto el móvil.
    pub phone: f32,
}

impl Default for Aim {
    fn default() -> Self {
        Self { moved: false, zoom: 1.0, at: (0.0, 0.0), phone: 1.0 }
    }
}

impl Aim {
    /// Sin salirse de lo que ve la cámara.
    pub fn go(&mut self, x: f32, y: f32) {
        let room = (1.0 - 1.0 / self.zoom).max(0.0);
        self.at = (x.clamp(-room, room), y.clamp(-room, room));
    }

    /// El mayor zoom del móvil en el que todavía cabe entero lo que se enseña: así se recorta lo menos posible.
    pub fn tightest(&self) -> f32 {
        1.0 / (self.at.0.abs().max(self.at.1.abs()) + 1.0 / self.zoom)
    }
}

impl Picture {
    /// Lo que se enseña de una imagen hecha con el zoom `phone`.
    pub fn cut(&self, aim: &Aim, phone: f32) -> Self {
        let part = (phone / aim.zoom).min(1.0);
        let side = |all: usize, at: f32| {
            let size = ((all as f32 * part) as usize & !1).max(2);
            let from = ((1.0 + at * phone) * all as f32 - size as f32) / 2.0;
            ((from.max(0.0) as usize & !1).min(all - size), size)
        };
        let ((x, w), (y, h)) = (side(self.w, aim.at.0), side(self.h, aim.at.1));
        let plane = |from: &[u8], wide: usize, x: usize, y: usize, w: usize, h: usize| from.chunks_exact(wide).skip(y).take(h).flat_map(|r| &r[x..x + w]).copied().collect();
        let color = |from: &[u8]| plane(from, self.w / 2, x / 2, y / 2, w / 2, h / 2);
        Self { w, h, y: plane(&self.y, self.w, x, y, w, h), u: color(&self.u), v: color(&self.v) }
    }

    pub fn copy(f: &Frame) -> Self {
        let (w, h) = (f.width & !1, f.height & !1);
        let plane = |from: &[u8], stride: usize, w: usize, h: usize| {
            let mut to = Vec::with_capacity(w * h);
            from.chunks(stride).take(h).for_each(|row| to.extend_from_slice(&row[..w]));
            to
        };
        Self { w, h, y: plane(f.y, f.strides.0, w, h), u: plane(f.u, f.strides.1, w / 2, h / 2), v: plane(f.v, f.strides.2, w / 2, h / 2) }
    }

    /// De una imagen RGBA (capturas de la interfaz sin móvil).
    pub fn from_rgba(w: usize, h: usize, rgba: &[u8]) -> Self {
        let (cw, ch) = (w / 2, h / 2);
        let at = |x: usize, y: usize| {
            let p = &rgba[(y * w + x) * 4..];
            yuv([p[0], p[1], p[2]])
        };
        let (mut y, mut u, mut v) = (Vec::with_capacity(cw * ch * 4), Vec::with_capacity(cw * ch), Vec::with_capacity(cw * ch));
        for row in 0..ch * 2 {
            for x in 0..cw * 2 {
                let c = at(x, row);
                y.push(c[0]);
                if row % 2 == 0 && x % 2 == 0 {
                    u.push(c[1]);
                    v.push(c[2]);
                }
            }
        }
        Self { w: cw * 2, h: ch * 2, y, u, v }
    }

    pub fn posed(&self, pose: Pose) -> Self {
        let (cw, ch) = (self.w / 2, self.h / 2);
        let turned = pose.quarters % 2 == 1;
        let (w, h) = if turned { (self.h, self.w) } else { (self.w, self.h) };
        Self { w, h, y: pose_plane(&self.y, self.w, self.h, pose), u: pose_plane(&self.u, cw, ch, pose), v: pose_plane(&self.v, cw, ch, pose) }
    }

    /// La encaja entera en un NV12 de `w` por `h`, con bandas si no tiene la misma forma.
    pub fn fit(&self, w: usize, h: usize, y: &mut [u8], uv: &mut [u8]) {
        let (mut dw, mut dh) = (w, w * self.h / self.w);
        if dh > h {
            (dw, dh) = (h * self.w / self.h, h);
        }
        let (dw, dh) = ((dw & !1).max(2), (dh & !1).max(2));
        let (x0, y0) = ((w - dw) / 2 & !1, (h - dh) / 2 & !1);
        let [by, bu, bv] = yuv(BAND);
        if (dw, dh) != (w, h) {
            y.fill(by);
            uv.chunks_exact_mut(2).for_each(|p| p.copy_from_slice(&[bu, bv]));
        }
        scale(&self.y, (self.w, self.h), (dw, dh), |row, line| y[(y0 + row) * w + x0..][..dw].copy_from_slice(line));
        let (from, to) = ((self.w / 2, self.h / 2), (dw / 2, dh / 2));
        for (plane, part) in [(&self.u, 0), (&self.v, 1)] {
            scale(plane, from, to, |row, line| {
                let row = &mut uv[(y0 / 2 + row) * w + x0..][..dw];
                row.chunks_exact_mut(2).zip(line).for_each(|(p, &c)| p[part] = c);
            });
        }
    }
}

fn pose_plane(from: &[u8], w: usize, h: usize, pose: Pose) -> Vec<u8> {
    let mut to = Vec::with_capacity(w * h);
    // El espejo es de lo que se ve, después de girar.
    match pose.quarters % 4 {
        0 if !pose.mirror => to.extend_from_slice(&from[..w * h]),
        0 => from.chunks_exact(w).take(h).for_each(|r| to.extend(r.iter().rev())),
        2 if pose.mirror => from.chunks_exact(w).take(h).rev().for_each(|r| to.extend_from_slice(r)),
        2 => from.chunks_exact(w).take(h).rev().for_each(|r| to.extend(r.iter().rev())),
        q => {
            // Por bloques, que saltar de fila en cada píxel va muy lento.
            to.resize(w * h, 0);
            for by in (0..h).step_by(16) {
                for bx in (0..w).step_by(16) {
                    for y in by..(by + 16).min(h) {
                        for x in bx..(bx + 16).min(w) {
                            let (tx, ty) = if q == 1 { (h - 1 - y, x) } else { (y, w - 1 - x) };
                            let tx = if pose.mirror { h - 1 - tx } else { tx };
                            to[ty * h + tx] = from[y * w + x];
                        }
                    }
                }
            }
        }
    }
    to
}

/// Cambia de tamaño un plano (bilineal) y entrega cada fila ya hecha.
fn scale(from: &[u8], (sw, sh): (usize, usize), (dw, dh): (usize, usize), mut row_done: impl FnMut(usize, &[u8])) {
    if (sw, sh) == (dw, dh) {
        from.chunks_exact(sw).take(sh).enumerate().for_each(|(i, r)| row_done(i, r));
        return;
    }
    let place = |i: usize, s: usize, d: usize| {
        let p = ((i * 2 + 1) * s * 128 / d).saturating_sub(128).min((s - 1) * 256);
        (p / 256, (p % 256) as u32)
    };
    let columns: Vec<(usize, u32)> = (0..dw).map(|x| place(x, sw, dw)).collect();
    let mut line = vec![0; dw];
    for row in 0..dh {
        let (r, fy) = place(row, sh, dh);
        let a = &from[r * sw..][..sw];
        let b = &from[(r + 1).min(sh - 1) * sw..][..sw];
        for (p, &(x, fx)) in line.iter_mut().zip(&columns) {
            let x1 = (x + 1).min(sw - 1);
            let top = u32::from(a[x]) * (256 - fx) + u32::from(a[x1]) * fx;
            let low = u32::from(b[x]) * (256 - fx) + u32::from(b[x1]) * fx;
            *p = ((top * (256 - fy) + low * fy + (1 << 15)) >> 16) as u8;
        }
        row_done(row, &line);
    }
}

/// NV12 BT.709 a RGBA, para la vista previa.
pub fn rgba(w: usize, y: &[u8], uv: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(y.len() * 4);
    for (i, row) in y.chunks_exact(w).enumerate() {
        let colors = &uv[i / 2 * w..][..w];
        for (pair, c) in row.chunks_exact(2).zip(colors.chunks_exact(2)) {
            let (u, v) = (i32::from(c[0]) - 128, i32::from(c[1]) - 128);
            let (r, g, b) = (459 * v, -55 * u - 136 * v, 541 * u);
            for &l in pair {
                let l = 298 * (i32::from(l) - 16) + 128;
                out.extend([l + r, l + g, l + b].map(|c| (c >> 8).clamp(0, 255) as u8));
                out.push(255);
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 4 x 2 con la luma 0..8.
    fn small() -> Picture {
        Picture { w: 4, h: 2, y: (0..8).collect(), u: vec![1, 2], v: vec![3, 4] }
    }

    fn posed(quarters: u8, mirror: bool) -> Vec<u8> {
        small().posed(Pose { quarters, mirror }).y
    }

    #[test]
    fn turns_and_mirror() {
        assert_eq!(posed(0, true), [3, 2, 1, 0, 7, 6, 5, 4]);
        assert_eq!(posed(1, false), [4, 0, 5, 1, 6, 2, 7, 3]);
        assert_eq!(posed(2, false), [7, 6, 5, 4, 3, 2, 1, 0]);
        assert_eq!(posed(3, false), [3, 7, 2, 6, 1, 5, 0, 4]);
        assert_eq!(posed(1, true), [0, 4, 1, 5, 2, 6, 3, 7]);
        assert_eq!(posed(2, true), [4, 5, 6, 7, 0, 1, 2, 3]);
        let p = small().posed(Pose { quarters: 1, mirror: false });
        assert_eq!((p.w, p.h, p.u), (2, 4, vec![1, 2]));
        // Cuatro giros la dejan igual.
        let q = Pose { quarters: 1, mirror: false };
        assert_eq!(small().posed(q).posed(q).posed(q).posed(q), small());
    }

    #[test]
    fn moving_with_zoom() {
        let p = Picture { w: 8, h: 8, y: (0..64).collect(), u: (0..16).collect(), v: vec![0; 16] };
        let mut aim = Aim { zoom: 2.0, ..Aim::default() };
        let c = p.cut(&aim, 1.0);
        assert_eq!((c.w, c.h, c.y[0], c.u[0]), (4, 4, 18, 5));
        aim.go(9.0, -9.0);
        assert_eq!(aim.at, (0.5, -0.5));
        assert_eq!((p.cut(&aim, 1.0).y[0], aim.tightest()), (4, 1.0));
        // El móvil ya tiene ese zoom: entera, aunque esté movida.
        assert_eq!(p.cut(&aim, 2.0), p);
        aim.go(0.0, 0.0);
        assert_eq!(aim.tightest(), 2.0);
        // En la esquina de lo que cabe, con el móvil acercado todo lo posible, el recorte llega justo al borde.
        aim = Aim { zoom: 4.0, ..aim };
        aim.go(0.25, 0.0);
        assert_eq!((aim.tightest(), p.cut(&aim, 2.0).y[0]), (2.0, 20));
    }

    #[test]
    fn dragging_follows_the_pose() {
        // Lo que se ve a la derecha tras girar a la derecha estaba arriba.
        assert_eq!(Pose { quarters: 1, mirror: false }.undo((1.0, 0.0)), (0.0, -1.0));
        assert_eq!(Pose { quarters: 0, mirror: true }.undo((1.0, 0.5)), (-1.0, 0.5));
        assert_eq!(Pose { quarters: 2, mirror: false }.undo((1.0, 0.5)), (-1.0, -0.5));
    }

    #[test]
    fn same_size_is_a_copy_and_flat_stays_flat() {
        let p = Picture { w: 64, h: 36, y: (0..64 * 36).map(|i| i as u8).collect(), u: vec![90; 32 * 18], v: vec![160; 32 * 18] };
        let (mut y, mut uv) = (vec![0; 64 * 36], vec![0; 64 * 18]);
        p.fit(64, 36, &mut y, &mut uv);
        assert_eq!(y, p.y);
        assert!(uv.chunks(2).all(|c| c == [90, 160]));
        let flat = Picture { y: vec![77; 64 * 36], ..p };
        let (mut y, mut uv) = (vec![0; 128 * 72], vec![0; 128 * 36]);
        flat.fit(128, 72, &mut y, &mut uv);
        assert!(y.iter().all(|&l| l == 77) && uv.chunks(2).all(|c| c == [90, 160]));
    }

    #[test]
    fn portrait_gets_bands() {
        let p = Picture { w: 36, h: 64, y: vec![200; 36 * 64], u: vec![128; 18 * 32], v: vec![128; 18 * 32] };
        let (mut y, mut uv) = (vec![0; 64 * 36], vec![0; 64 * 18]);
        p.fit(64, 36, &mut y, &mut uv);
        let band = yuv(BAND)[0];
        assert!(y.chunks(64).all(|r| r[0] == band && r[63] == band && r[32] == 200));
    }

    #[test]
    fn colors_come_back() {
        let from = [200, 40, 60, 255].repeat(4 * 2);
        let p = Picture::from_rgba(4, 2, &from);
        let (mut y, mut uv) = (vec![0; 8], vec![0; 4]);
        p.fit(4, 2, &mut y, &mut uv);
        let back = rgba(4, &y, &uv);
        assert!(back.iter().zip(&from).all(|(a, b)| a.abs_diff(*b) <= 3), "{back:?}");
    }
}
