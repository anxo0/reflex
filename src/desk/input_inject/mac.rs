//! Ratón y teclado que llegan, en Mac. Todavía no se aplican.

use crate::capture::Monitor;
use crate::input::{InputEvent, InputNotice};

pub struct Injector {
    enabled: bool,
}

impl Injector {
    pub fn new() -> Self {
        Self { enabled: true }
    }

    pub fn set_enabled(&mut self, on: bool) {
        self.enabled = on;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn apply(&mut self, _ev: &InputEvent, _monitor: &Monitor) -> Option<InputNotice> {
        None
    }

    pub fn release_all(&mut self) {}

    pub fn tick(&mut self) {}
}

pub fn panel_guard(_ev: &InputEvent, _admin: bool) -> Option<InputNotice> {
    None
}
