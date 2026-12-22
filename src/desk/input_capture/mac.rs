//! Teclado del Mac que controla otro PC. Todavía no se recoge.

use anyhow::{Result, bail};

use crate::input::InputEvent;

pub struct KeyboardCapture;

impl KeyboardCapture {
    pub fn start(_sink: impl Fn(InputEvent) + Send + Sync + 'static) -> Result<Self> {
        bail!("en Mac todavía no se recoge el teclado")
    }

    pub fn set_active(&self, _on: bool) {}

    pub fn is_active(&self) -> bool {
        false
    }
}
