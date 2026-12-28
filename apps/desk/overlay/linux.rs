//! En Wayland una app no puede poner ventanas encima de las demás ni elegir su sitio, así
//! que de momento no hay marco ni números: Ubuntu ya enseña su propio indicador en la
//! barra de arriba mientras se comparte la pantalla.

use crate::capture::Monitor;

pub fn place_frame(_: &Monitor) {}

pub fn fade_overlay(_: &str, _: f32) {}

pub fn hide_overlay(_: &str) {}

pub fn show_overlay(_: &str) -> bool {
    false
}

pub fn place_overlay(_: &str, _x: i32, _y: i32, _w: i32, _h: i32) {}
