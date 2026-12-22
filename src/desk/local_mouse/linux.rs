//! El ratón físico en Linux. No se puede leer: se deduce de la actividad que cuenta el
//! escritorio (ver `linux::mouse`).

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;

use super::Activity;

/// Vigila el ratón de la persona mientras exista.
pub struct MouseWatch(Arc<AtomicBool>);

impl MouseWatch {
    pub fn start(activity: Arc<Activity>) -> Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        crate::linux::mouse::watch(activity, stop.clone())?;
        Ok(Self(stop))
    }
}

impl Drop for MouseWatch {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Relaxed);
    }
}
