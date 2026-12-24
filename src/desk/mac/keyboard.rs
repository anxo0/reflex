//! El teclado de este Mac: si es ISO o ANSI, y Bloq Mayús.

use std::ffi::{c_char, c_void};

use objc2_core_graphics::{CGEventFlags, CGEventSource, CGEventSourceStateID};

#[link(name = "Carbon", kind = "framework")]
unsafe extern "C" {
    fn KBGetLayoutType(keyboard: i16) -> u32;
    fn LMGetKbdType() -> u8;
}

#[link(name = "IOKit", kind = "framework")]
unsafe extern "C" {
    fn IOServiceMatching(name: *const c_char) -> *mut c_void;
    fn IOServiceGetMatchingService(port: u32, matching: *mut c_void) -> u32;
    fn IOServiceOpen(service: u32, task: u32, kind: u32, connect: *mut u32) -> i32;
    fn IOServiceClose(connect: u32) -> i32;
    fn IOObjectRelease(object: u32) -> i32;
    fn IOHIDSetModifierLockState(connect: u32, selector: i32, state: bool) -> i32;
    static mach_task_self_: u32;
}

const ISO: u32 = u32::from_be_bytes(*b"ISO ");

pub fn is_iso(kind: i16) -> bool {
    // SAFETY: solo consulta una tabla de tipos de teclado.
    unsafe { KBGetLayoutType(kind) == ISO }
}

/// Tipo del último teclado usado en este Mac, y si es ISO.
pub fn current() -> (u32, bool) {
    // SAFETY: solo lee una variable del sistema.
    let kind = unsafe { LMGetKbdType() };
    (kind as u32, is_iso(kind as i16))
}

pub fn caps_lock() -> bool {
    CGEventSource::flags_state(CGEventSourceStateID::HIDSystemState).0 & CGEventFlags::MaskAlphaShift.0 != 0
}

/// Pone o quita Bloq Mayús, con su luz.
pub fn toggle_caps_lock() {
    /// `kIOHIDParamConnectType` y `kIOHIDCapsLockState`.
    const PARAM: u32 = 1;
    const CAPS: i32 = 1;
    let on = !caps_lock();
    // SAFETY: `matching` lo consume la búsqueda, y lo que se abre se cierra.
    unsafe {
        let service = IOServiceGetMatchingService(0, IOServiceMatching(c"IOHIDSystem".as_ptr()));
        let mut connect = 0;
        if service != 0 && IOServiceOpen(service, mach_task_self_, PARAM, &mut connect) == 0 {
            IOHIDSetModifierLockState(connect, CAPS, on);
            IOServiceClose(connect);
        }
        if service != 0 {
            IOObjectRelease(service);
        }
    }
}
