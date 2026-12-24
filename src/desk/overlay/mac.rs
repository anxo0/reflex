//! Marco y números en Mac. Todavía no salen: sus ventanas nacen ocultas y así se quedan.
//! Cuando salgan, `input_inject` no debe contarlas como el panel, o bloquearían los clics.

use crate::capture::Monitor;

pub fn place_frame(_: &Monitor) {}

pub fn fade_overlay(_: &str, _: f32) {}

pub fn hide_overlay(_: &str) {}

pub fn show_overlay(_: &str) -> bool {
    false
}

pub fn place_overlay(_: &str, _x: i32, _y: i32, _w: i32, _h: i32) {}
