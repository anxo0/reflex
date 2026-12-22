//! Portapapeles del Mac. Todavía no se comparte.

use super::{ClipboardError, ClipboardEvent};

pub struct ClipboardSync;

impl ClipboardSync {
    pub fn start<F>(_enabled: bool, _callback: F) -> Result<Self, String>
    where
        F: Fn(ClipboardEvent) + Send + 'static,
    {
        Err("en Mac todavía no está".into())
    }

    pub fn set_enabled(&self, _enabled: bool) {}

    pub fn write_remote(&self, _text: &str) -> Result<(), ClipboardError> {
        Err(ClipboardError::Disabled)
    }
}
