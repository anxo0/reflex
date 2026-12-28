//! Fuera de Windows el ratón va siempre por posiciones.

use super::*;

#[derive(Default)]
pub struct Watch;

impl Watch {
    pub fn look(&mut self, _admin: bool) -> Look {
        Look::default()
    }
}

pub struct Hold;

impl Hold {
    pub fn start(_: (i32, i32), _: impl Fn(Channel, Vec<u8>) + Send + Sync + 'static) -> anyhow::Result<Self> {
        anyhow::bail!("solo en Windows")
    }

    pub fn alive(&self) -> bool {
        false
    }

    pub fn keep(&self, _: (i32, i32)) {}

    pub fn flush(&self) {}
}

pub fn take_escape() -> bool {
    false
}
