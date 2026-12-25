//! Teclas del Mac (códigos `kVK_*`, que son la posición física) y códigos de escaneo de
//! Windows, que es lo que viaja entre equipos.
//!
//! Los modificadores no se traducen por su sitio sino por lo que hacen: Command izquierdo
//! va como Ctrl, para que Cmd+C copie en el otro PC.

/// Código de escaneo del conjunto 1 y si lleva E0.
pub type PhysKey = (u16, bool);

pub const LEFT_CTRL: PhysKey = (0x1D, false);
pub const LEFT_ALT: PhysKey = (0x38, false);
pub const ALT_GR: PhysKey = (0x38, true);
pub const TAB_KEY: PhysKey = (0x0F, false);

pub const TAB: u16 = 0x30;
pub const LEFT_COMMAND: u16 = 0x37;
pub const CONTROL: u16 = 0x3B;
pub const LEFT_OPTION: u16 = 0x3A;
pub const CAPS_LOCK: u16 = 0x39;
/// Command, el izquierdo o el derecho, entre los modificadores de un evento.
pub const COMMAND_FLAG: u64 = 0x10_0000;
/// La tecla a la izquierda del 1 en los teclados ISO.
const ISO_SECTION: u16 = 0x0A;
/// A la izquierda del 1 en los ANSI; en los ISO, la que está junto a la mayúscula izquierda.
const GRAVE: u16 = 0x32;

/// Tecla del Mac, código de escaneo y si lleva E0.
#[rustfmt::skip]
const KEYS: &[(u16, u16, bool)] = &[
    // Letras.
    (0x00, 0x1E, false), (0x0B, 0x30, false), (0x08, 0x2E, false), (0x02, 0x20, false), (0x0E, 0x12, false),
    (0x03, 0x21, false), (0x05, 0x22, false), (0x04, 0x23, false), (0x22, 0x17, false), (0x26, 0x24, false),
    (0x28, 0x25, false), (0x25, 0x26, false), (0x2E, 0x32, false), (0x2D, 0x31, false), (0x1F, 0x18, false),
    (0x23, 0x19, false), (0x0C, 0x10, false), (0x0F, 0x13, false), (0x01, 0x1F, false), (0x11, 0x14, false),
    (0x20, 0x16, false), (0x09, 0x2F, false), (0x0D, 0x11, false), (0x07, 0x2D, false), (0x10, 0x15, false),
    (0x06, 0x2C, false),
    // Números, del 1 al 0.
    (0x12, 0x02, false), (0x13, 0x03, false), (0x14, 0x04, false), (0x15, 0x05, false), (0x17, 0x06, false),
    (0x16, 0x07, false), (0x1A, 0x08, false), (0x1C, 0x09, false), (0x19, 0x0A, false), (0x1D, 0x0B, false),
    // Signos: - = [ ] ; ' \ , . /
    (0x1B, 0x0C, false), (0x18, 0x0D, false), (0x21, 0x1A, false), (0x1E, 0x1B, false), (0x29, 0x27, false),
    (0x27, 0x28, false), (0x2A, 0x2B, false), (0x2B, 0x33, false), (0x2F, 0x34, false), (0x2C, 0x35, false),
    // Intro, Tab, espacio, retroceso, Esc y Bloq Mayús.
    (0x24, 0x1C, false), (TAB, 0x0F, false), (0x31, 0x39, false), (0x33, 0x0E, false), (0x35, 0x01, false),
    (CAPS_LOCK, 0x3A, false),
    // Modificadores: Command, Control, Option y mayúsculas.
    (LEFT_COMMAND, 0x1D, false), (0x36, 0x5C, true), (0x3B, 0x1D, true), (0x3E, 0x1D, true),
    (0x3A, 0x38, false), (0x3D, 0x38, true), (0x38, 0x2A, false), (0x3C, 0x36, false),
    // F1 a F12. F13 y F14 están donde Impr Pant y Bloq Despl.
    (0x7A, 0x3B, false), (0x78, 0x3C, false), (0x63, 0x3D, false), (0x76, 0x3E, false), (0x60, 0x3F, false),
    (0x61, 0x40, false), (0x62, 0x41, false), (0x64, 0x42, false), (0x65, 0x43, false), (0x6D, 0x44, false),
    (0x67, 0x57, false), (0x6F, 0x58, false), (0x69, 0x37, true), (0x6B, 0x46, false),
    // Insertar (Ayuda), Supr, Inicio, Fin, páginas, flechas y menú.
    (0x72, 0x52, true), (0x75, 0x53, true), (0x73, 0x47, true), (0x77, 0x4F, true), (0x74, 0x49, true),
    (0x79, 0x51, true), (0x7B, 0x4B, true), (0x7C, 0x4D, true), (0x7D, 0x50, true), (0x7E, 0x48, true),
    (0x6E, 0x5D, true),
    // Teclado numérico, con Bloq Num donde está Borrar.
    (0x47, 0x45, false), (0x4B, 0x35, true), (0x43, 0x37, false), (0x4E, 0x4A, false), (0x45, 0x4E, false),
    (0x4C, 0x1C, true), (0x41, 0x53, false), (0x51, 0x59, false), (0x52, 0x52, false), (0x53, 0x4F, false),
    (0x54, 0x50, false), (0x55, 0x51, false), (0x56, 0x4B, false), (0x57, 0x4C, false), (0x58, 0x4D, false),
    (0x59, 0x47, false), (0x5B, 0x48, false), (0x5C, 0x49, false),
    // Teclados japoneses.
    (0x5D, 0x7D, false), (0x5E, 0x73, false), (0x66, 0x7B, false), (0x68, 0x79, false),
];

/// La tecla que se manda al otro PC. `iso`: si el teclado tiene la tecla de más junto a la
/// mayúscula izquierda; en ellos macOS da cruzados los códigos de esa y la del 1.
pub fn to_scan(code: u16, iso: bool) -> Option<PhysKey> {
    match (code, iso) {
        (ISO_SECTION, true) | (GRAVE, false) => Some((0x29, false)),
        (GRAVE, true) | (ISO_SECTION, false) => Some((0x56, false)),
        _ => KEYS.iter().find(|k| k.0 == code).map(|k| (k.1, k.2)),
    }
}

/// La tecla de este Mac para una que llega de otro equipo. Los modificadores van por lo que
/// hacen: Ctrl izquierdo es Command.
pub fn from_scan(key: PhysKey, iso: bool) -> Option<u16> {
    match key {
        (0x29, false) => Some(if iso { ISO_SECTION } else { GRAVE }),
        (0x56, false) => Some(if iso { GRAVE } else { ISO_SECTION }),
        // Las dos teclas Windows: la derecha es Command derecho y la izquierda, Control.
        (0x5B, true) => Some(CONTROL),
        // Control derecho: en la tabla sale antes el izquierdo, que es la misma.
        _ => KEYS.iter().find(|k| (k.1, k.2) == key).map(|k| k.0),
    }
}

/// Los bits de un modificador pulsado.
pub fn modifier_bits(code: u16) -> Option<u64> {
    MODIFIERS.iter().find(|m| m.0 == code).map(|m| m.1 | m.3)
}

/// Un modificador, en los avisos de cambio: su bit propio (izquierda y derecha por
/// separado), los dos de su clase y el bit general de la clase.
#[rustfmt::skip]
const MODIFIERS: &[(u16, u64, u64, u64)] = &[
    (LEFT_COMMAND, 0x08, 0x18, 0x10_0000), (0x36, 0x10, 0x18, 0x10_0000),
    (0x3B, 0x01, 0x2001, 0x4_0000), (0x3E, 0x2000, 0x2001, 0x4_0000),
    (0x3A, 0x20, 0x60, 0x8_0000), (0x3D, 0x40, 0x60, 0x8_0000),
    (0x38, 0x02, 0x06, 0x2_0000), (0x3C, 0x04, 0x06, 0x2_0000),
];

/// Si ese modificador ha quedado pulsado. macOS solo avisa de que ha cambiado.
pub fn modifier_down(code: u16, flags: u64) -> Option<bool> {
    let &(_, own, both, general) = MODIFIERS.iter().find(|m| m.0 == code)?;
    // Hay programas que mandan teclas sin decir de qué lado son.
    Some(if flags & both != 0 { flags & own != 0 } else { flags & general != 0 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ninguna_tecla_repetida() {
        for (i, k) in KEYS.iter().enumerate() {
            assert!(KEYS[i + 1..].iter().all(|o| o.0 != k.0), "tecla {:#x} dos veces", k.0);
            // Los dos Control van a la misma a propósito.
            assert!(k.0 == 0x3B || KEYS[i + 1..].iter().all(|o| (o.1, o.2) != (k.1, k.2)), "código {:#x} dos veces", k.1);
        }
    }

    #[test]
    fn teclas_de_un_teclado_espanol() {
        // ñ, ç, el apóstrofo y la º: van por su sitio, y el otro PC pone su distribución.
        assert_eq!(to_scan(0x29, true), Some((0x27, false)));
        assert_eq!(to_scan(0x2A, true), Some((0x2B, false)));
        assert_eq!(to_scan(0x1B, true), Some((0x0C, false)));
        assert_eq!(to_scan(ISO_SECTION, true), Some((0x29, false)));
        assert_eq!(to_scan(GRAVE, true), Some((0x56, false)));
        assert_eq!(to_scan(GRAVE, false), Some((0x29, false)));
    }

    #[test]
    fn modificadores_por_lo_que_hacen() {
        assert_eq!(to_scan(LEFT_COMMAND, true), Some(LEFT_CTRL));
        assert_eq!(to_scan(0x3B, true), Some((0x1D, true)));
        assert_eq!(to_scan(0x36, true), Some((0x5C, true)));
        assert_eq!(to_scan(0x3A, true), Some(LEFT_ALT));
        assert_eq!(to_scan(0x3D, true), Some((0x38, true)));
    }

    #[test]
    fn ida_y_vuelta() {
        for iso in [false, true] {
            for code in KEYS.iter().map(|k| k.0).chain([ISO_SECTION, GRAVE]) {
                let back = from_scan(to_scan(code, iso).unwrap(), iso);
                assert!(back == Some(code) || (code, back) == (0x3E, Some(CONTROL)), "tecla {code:#x}");
            }
        }
        assert_eq!(from_scan((0x7777, false), true), None);
    }

    #[test]
    fn pulsado_o_soltado() {
        // Con las dos mayúsculas pulsadas se suelta la izquierda.
        assert_eq!(modifier_down(0x38, 0x2_0006), Some(true));
        assert_eq!(modifier_down(0x38, 0x2_0004), Some(false));
        assert_eq!(modifier_down(0x3C, 0x2_0004), Some(true));
        assert_eq!(modifier_down(LEFT_COMMAND, 0x100), Some(false));
        assert_eq!(modifier_down(LEFT_COMMAND, 0x10_0000), Some(true));
        assert_eq!(modifier_down(0x00, 0), None);
    }
}
