//! Captura en Linux: cada pantalla concedida por el escritorio llega por PipeWire y se
//! lee con GStreamer. El puntero ya viene dentro de la imagen.

use std::os::fd::{AsRawFd as _, OwnedFd};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::{Frame, Monitor};
use crate::linux::gst::Pipeline;
use crate::linux::portal;
use crate::logs::log;

/// Las pantallas que se pueden enseñar: las concedidas, si ya hay permiso, o las que dice
/// el escritorio (para elegirlas al aceptar).
pub fn monitors() -> Vec<Monitor> {
    let list = portal::monitors().unwrap_or_else(portal::desktop_monitors);
    if !list.is_empty() {
        return list;
    }
    // Un escritorio que no dice sus pantallas: se sabrá cuál es al dar el permiso.
    vec![Monitor { name: "pantalla".into(), left: 0, top: 0, width: 1920, height: 1080, primary: true }]
}

pub struct Capturer {
    monitor: Monitor,
    /// La conexión con PipeWire se guarda mientras se use.
    source: Option<(Pipeline, OwnedFd)>,
    /// El permiso con el que se abrió: con otro hay que abrir de nuevo.
    grant: Option<Arc<portal::Granted>>,
    next_try: Instant,
    last: Option<Frame>,
    last_sent: Instant,
}

impl Capturer {
    pub fn new(monitor: Monitor, _prefer_fast: bool) -> Self {
        Self { monitor, source: None, grant: None, next_try: Instant::now(), last: None, last_sent: Instant::now() }
    }

    pub fn monitor(&self) -> &Monitor {
        &self.monitor
    }

    pub fn backend_name(&self) -> &'static str {
        "PipeWire"
    }

    fn open(&self) -> Option<(Pipeline, OwnedFd)> {
        let g = self.grant.as_ref()?;
        let r = g.video(&self.monitor).and_then(|(fd, node)| {
            let p = Pipeline::play(&format!(
                "pipewiresrc fd={} path={node} do-timestamp=true ! videoconvert ! video/x-raw,format=BGRx ! appsink name=s max-buffers=1 drop=true sync=false",
                fd.as_raw_fd()
            ))?;
            Ok((p, fd))
        });
        r.map_err(|e| log(format!("Captura: {e:#}"))).ok()
    }

    /// Espera hasta `timeout` a una imagen nueva. `None` si no cambió nada; aun así,
    /// una vez por segundo repite la última, para que el otro lado sepa que seguimos.
    pub fn next(&mut self, timeout: Duration) -> Option<&Frame> {
        let grant = portal::granted();
        if grant.as_ref().map(Arc::as_ptr) != self.grant.as_ref().map(Arc::as_ptr) {
            (self.source, self.last, self.grant) = (None, None, grant);
            self.next_try = Instant::now();
        }
        if self.source.is_none() && Instant::now() >= self.next_try {
            self.source = self.open();
            // Sin permiso aún se mira a menudo; si falla de verdad, se espera más.
            let wait = if self.grant.is_some() { 1000 } else { 100 };
            self.next_try = Instant::now() + Duration::from_millis(wait);
        }
        let Some((pipe, _)) = &self.source else {
            std::thread::sleep(timeout);
            return None;
        };
        match pipe.pull(timeout, frame) {
            Some(Some(f)) => {
                self.last = Some(f);
                self.last_sent = Instant::now();
                return self.last.as_ref();
            }
            Some(None) => {}
            None => {
                if let Some(e) = pipe.error() {
                    log(format!("Captura: PipeWire: {e}"));
                    self.source = None;
                    self.next_try = Instant::now() + Duration::from_secs(1);
                    return None;
                }
            }
        }
        if self.last.is_some() && self.last_sent.elapsed() >= Duration::from_secs(1) {
            self.last_sent = Instant::now();
            return self.last.as_ref();
        }
        None
    }
}

/// La imagen, con el ancho y el alto pares (lo exige H.264 4:2:0).
fn frame(data: &[u8], w: usize, h: usize) -> Option<Frame> {
    let (width, height) = (w & !1, h & !1);
    if width == 0 || height == 0 || data.len() < w * h * 4 {
        return None;
    }
    let bgra = if width == w { data[..w * height * 4].to_vec() } else { data.chunks_exact(w * 4).take(height).flat_map(|r| &r[..width * 4]).copied().collect() };
    Some(Frame { width, height, bgra })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tamanos_impares_se_recortan() {
        let data: Vec<u8> = (0..3 * 3 * 4).collect();
        let f = frame(&data, 3, 3).unwrap();
        assert_eq!((f.width, f.height), (2, 2));
        assert_eq!(f.bgra, [&data[0..8], &data[12..20]].concat());
        assert!(frame(&data, 4, 4).is_none());
    }
}
