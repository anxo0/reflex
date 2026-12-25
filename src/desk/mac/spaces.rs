//! Las apps a pantalla completa, que en macOS van en un escritorio aparte. Al otro equipo se
//! le enseñan como una pantalla más: al elegirla, este Mac pasa a ella.
//!
//! macOS no tiene una forma pública de saber qué escritorios hay. Se usan dos funciones de
//! CoreGraphics sin documentar, buscadas al vuelo: si un día faltan, solo dejan de salir.

use std::ffi::{CStr, c_void};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
use objc2_core_foundation::{CFRetained, CFString};
use objc2_core_graphics::{CGEvent, CGEventFlags, CGEventSource, CGEventSourceStateID, CGEventTapLocation, CGMainDisplayID};
use objc2_foundation::{NSArray, NSDictionary, NSNumber, NSString};

use crate::capture::Monitor;

/// Un escritorio de macOS.
#[derive(Clone, Debug, PartialEq)]
pub struct Space {
    pub id: u64,
    /// De una app a pantalla completa: su proceso.
    pub app: Option<i32>,
    /// Es el que se ve ahora en su pantalla.
    pub shown: bool,
    /// Número de la pantalla en la que está, para macOS.
    pub display: u32,
}

/// Tipo que da macOS a un escritorio con una app a pantalla completa, o dos en paralelo.
const FULL: i64 = 4;

fn symbol(name: &CStr) -> Option<*mut c_void> {
    // SAFETY: solo busca el nombre entre lo que ya está cargado.
    let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    (!p.is_null()).then_some(p)
}

fn number(o: Option<Retained<AnyObject>>) -> Option<i64> {
    let o = o?;
    if let Some(n) = o.downcast_ref::<NSNumber>() {
        return Some(n.as_i64());
    }
    // Dos apps en paralelo pueden venir en una lista: vale la primera.
    number(o.downcast_ref::<NSArray>()?.firstObject())
}

fn get(d: &NSDictionary, key: &str) -> Option<Retained<AnyObject>> {
    // SAFETY: las claves de estos diccionarios son textos.
    unsafe { d.cast_unchecked::<NSString, AnyObject>() }.objectForKey(&NSString::from_str(key))
}

/// Cómo llama macOS a esa pantalla en la lista de escritorios.
fn display_uuid(id: u32) -> Option<String> {
    let f = symbol(c"CGDisplayCreateUUIDFromDisplayID")?;
    let text = symbol(c"CFUUIDCreateString")?;
    // SAFETY: las dos son públicas, con esta forma, y dan algo que hay que soltar.
    unsafe {
        let f: extern "C" fn(u32) -> *const c_void = std::mem::transmute(f);
        let text: extern "C" fn(*const c_void, *const c_void) -> *mut CFString = std::mem::transmute(text);
        let uuid = CFRetained::from_raw(std::ptr::NonNull::new(f(id) as *mut objc2_core_foundation::CFType)?);
        let s = CFRetained::from_raw(std::ptr::NonNull::new(text(std::ptr::null(), &*uuid as *const _ as *const c_void))?);
        Some(s.to_string())
    }
}

/// Los escritorios de estas pantallas, en el orden de Mission Control.
pub fn list(monitors: &[Monitor]) -> Vec<Space> {
    objc2::rc::autoreleasepool(|_| read(monitors).unwrap_or_default())
}

fn read(monitors: &[Monitor]) -> Option<Vec<Space>> {
    let (main, copy) = (symbol(c"CGSMainConnectionID")?, symbol(c"CGSCopyManagedDisplaySpaces")?);
    // SAFETY: es la forma que tienen desde hace muchas versiones; la lista hay que soltarla.
    let all: Retained<NSArray> = unsafe {
        let main: extern "C" fn() -> i32 = std::mem::transmute(main);
        let copy: extern "C" fn(i32) -> *mut NSArray = std::mem::transmute(copy);
        Retained::from_raw(copy(main()))?
    };
    let displays: Vec<(u32, Option<String>)> = monitors.iter().filter_map(crate::capture::display_id).map(|id| (id, display_uuid(id))).collect();
    let mut out = Vec::new();
    for d in all.iter() {
        let Some(d) = d.downcast_ref::<NSDictionary>() else { continue };
        let Some(name) = get(d, "Display Identifier").and_then(|n| n.downcast::<NSString>().ok()).map(|n| n.to_string()) else { continue };
        // Con un solo grupo de escritorios para todas las pantallas viene «Main».
        let on = |(id, uuid): &&(u32, Option<String>)| if name == "Main" { *id == CGMainDisplayID() } else { uuid.as_deref() == Some(&name) };
        let Some(&(display, _)) = displays.iter().find(on) else { continue };
        let shown = get(d, "Current Space").and_then(|c| number(get(c.downcast_ref::<NSDictionary>()?, "ManagedSpaceID")));
        let Some(spaces) = get(d, "Spaces").and_then(|s| s.downcast::<NSArray>().ok()) else { continue };
        for s in spaces.iter() {
            let Some(s) = s.downcast_ref::<NSDictionary>() else { continue };
            let Some(id) = number(get(s, "ManagedSpaceID")) else { continue };
            let app = (number(get(s, "type")) == Some(FULL)).then(|| number(get(s, "pid")).unwrap_or(0) as i32);
            out.push(Space { id: id as u64, app, shown: Some(id) == shown, display });
        }
    }
    Some(out)
}

/// Número de cada app a pantalla completa, detrás de los de las pantallas. Mientras siga
/// abierta conserva el suyo, aunque se cierre otra.
#[derive(Default)]
pub struct Numbers(Vec<(u64, usize)>);

impl Numbers {
    pub fn update(&mut self, spaces: &[Space], monitors: usize) -> Vec<(usize, Space)> {
        let full: Vec<&Space> = spaces.iter().filter(|s| s.app.is_some()).collect();
        self.0.retain(|(id, n)| *n > monitors && full.iter().any(|s| s.id == *id));
        for s in &full {
            if !self.0.iter().any(|(id, _)| *id == s.id) {
                let n = (monitors + 1..).find(|n| self.0.iter().all(|(_, used)| used != n)).unwrap_or(monitors + 1);
                self.0.push((s.id, n));
            }
        }
        let mut out: Vec<(usize, Space)> = full.into_iter().filter_map(|s| Some((self.0.iter().find(|(id, _)| *id == s.id)?.1, s.clone()))).collect();
        out.sort_by_key(|(n, _)| *n);
        out
    }
}

/// A qué escritorio normal se vuelve desde una app a pantalla completa: el más cercano a su
/// izquierda, que es de donde suele salir.
pub fn desktop_of(spaces: &[Space], display: u32) -> Option<u64> {
    let here: Vec<&Space> = spaces.iter().filter(|s| s.display == display).collect();
    let now = here.iter().position(|s| s.shown)?;
    here[..now].iter().rev().chain(&here[now..]).find(|s| s.app.is_none()).map(|s| s.id)
}

/// Cuántos escritorios hay que pasar, a la derecha si es positivo.
fn steps(spaces: &[Space], to: u64) -> Option<i32> {
    let target = spaces.iter().find(|s| s.id == to)?;
    let here: Vec<&Space> = spaces.iter().filter(|s| s.display == target.display).collect();
    Some(here.iter().position(|s| s.id == to)? as i32 - here.iter().position(|s| s.shown)? as i32)
}

static JUMP: AtomicU32 = AtomicU32::new(0);

/// Pasa a ese escritorio, en otro hilo. Primero trayendo su app, que va directo; si no la
/// tiene o no basta, con el atajo de macOS para pasar de uno a otro (Control y flecha).
pub fn go(to: u64) {
    let mine = JUMP.fetch_add(1, Ordering::AcqRel) + 1;
    std::thread::spawn(move || {
        let current = || list(&crate::capture::monitors());
        let arrived = |limit: Duration| {
            let end = Instant::now() + limit;
            loop {
                // Si ha pedido otra mientras tanto, esta ya no cuenta.
                if JUMP.load(Ordering::Acquire) != mine || steps(&current(), to) == Some(0) {
                    return true;
                }
                if Instant::now() > end {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        if arrived(Duration::ZERO) {
            return;
        }
        let app = current().iter().find(|s| s.id == to).and_then(|s| s.app).and_then(NSRunningApplication::runningApplicationWithProcessIdentifier);
        if app.is_some_and(|a| a.activateWithOptions(NSApplicationActivationOptions(0))) && arrived(Duration::from_millis(1200)) {
            return;
        }
        for _ in 0..16 {
            let Some(n) = steps(&current(), to) else { return };
            let from = current().iter().find(|s| s.shown).map(|s| s.id);
            arrow(n > 0);
            let end = Instant::now() + Duration::from_millis(1200);
            while Instant::now() < end && current().iter().find(|s| s.shown).map(|s| s.id) == from {
                std::thread::sleep(Duration::from_millis(30));
            }
            if arrived(Duration::ZERO) {
                return;
            }
            if current().iter().find(|s| s.shown).map(|s| s.id) == from {
                break;
            }
        }
        crate::logs::log("Pantallas: macOS no ha pasado a la app a pantalla completa o al escritorio pedidos");
    });
}

/// Control y flecha.
fn arrow(right: bool) {
    /// Los que lleva siempre una flecha: función y teclado numérico.
    const OF_ARROWS: u64 = 0x80_0000 | 0x20_0000;
    let source = CGEventSource::new(CGEventSourceStateID::Private);
    CGEventSource::set_user_data(source.as_deref(), crate::input_inject::OURS);
    let control = CGEventFlags::MaskControl.0;
    let code = if right { 0x7C } else { 0x7B };
    for (key, down, flags) in [(super::keymap::CONTROL, true, control), (code, true, control | OF_ARROWS), (code, false, control | OF_ARROWS), (super::keymap::CONTROL, false, 0)] {
        let e = CGEvent::new_keyboard_event(source.as_deref(), key, down);
        CGEvent::set_flags(e.as_deref(), CGEventFlags(flags));
        CGEvent::post(CGEventTapLocation::HIDEventTap, e.as_deref());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn space(id: u64, app: Option<i32>, shown: bool) -> Space {
        Space { id, app, shown, display: 1 }
    }

    #[test]
    fn cada_app_conserva_su_numero() {
        let mut n = Numbers::default();
        let ids = |v: Vec<(usize, Space)>| v.into_iter().map(|(n, s)| (n, s.id)).collect::<Vec<_>>();
        let all = [space(1, None, true), space(7, Some(10), false), space(8, Some(11), false)];
        assert_eq!(ids(n.update(&all, 1)), [(2, 7), (3, 8)]);
        // Se cierra la 7: la 8 sigue siendo la 3, y una nueva coge el 2.
        assert_eq!(ids(n.update(&[all[0].clone(), all[2].clone()], 1)), [(3, 8)]);
        assert_eq!(ids(n.update(&[all[0].clone(), all[2].clone(), space(9, Some(12), false)], 1)), [(2, 9), (3, 8)]);
        // Se conecta otra pantalla, que pasa a ser la 2.
        assert_eq!(ids(n.update(&[all[2].clone(), space(9, Some(12), false)], 2)), [(3, 8), (4, 9)]);
    }

    #[test]
    fn se_vuelve_al_escritorio_de_al_lado() {
        let s = [space(1, None, false), space(2, None, false), space(7, Some(10), true), space(3, None, false)];
        assert_eq!(desktop_of(&s, 1), Some(2));
        assert_eq!((steps(&s, 1), steps(&s, 3), steps(&s, 7), steps(&s, 99)), (Some(-2), Some(1), Some(0), None));
        assert_eq!(desktop_of(&[space(7, Some(10), true), space(3, None, false)], 1), Some(3));
        assert_eq!(desktop_of(&s, 2), None);
    }

    /// Cambia de escritorio de verdad: `cargo test --bin ReflexDesk -- --ignored --nocapture salta_de_escritorio`
    /// con alguna app a pantalla completa. Al acabar vuelve a donde estaba.
    #[test]
    #[ignore]
    fn salta_de_escritorio() {
        let now = || list(&crate::capture::monitors());
        let start = now().into_iter().find(|s| s.shown).unwrap();
        println!("{:?}", now());
        let mut targets: Vec<u64> = now().iter().filter(|s| s.app.is_some() && !s.shown).map(|s| s.id).take(1).collect();
        targets.extend(now().iter().find(|s| s.app.is_none()).map(|s| s.id));
        targets.push(start.id);
        for to in targets {
            let t = Instant::now();
            go(to);
            while !now().iter().any(|s| s.id == to && s.shown) {
                assert!(t.elapsed() < Duration::from_secs(8), "no ha llegado a {to}");
                std::thread::sleep(Duration::from_millis(20));
            }
            println!("en {to} tras {} ms", t.elapsed().as_millis());
            std::thread::sleep(Duration::from_millis(900));
        }
    }
}
