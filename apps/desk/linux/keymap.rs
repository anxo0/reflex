//! Teclas de Windows (código de escaneo y prefijo E0) a teclas de Linux (evdev), y al
//! revés. De la 0x01 a la 0x58 los números son los mismos, salvo 0x45, 0x54 y 0x55.

/// Teclas con el prefijo E0, con su número en Linux.
const EXTENDED: &[(u16, u32)] = &[
    (0x1C, 96),  // Intro del numérico
    (0x1D, 97),  // Ctrl derecho
    (0x35, 98),  // / del numérico
    (0x37, 99),  // Impr Pant
    (0x38, 100), // AltGr
    (0x45, 69),  // Bloq Num (Windows la manda con E0)
    (0x47, 102), // Inicio
    (0x48, 103), // Arriba
    (0x49, 104), // RePág
    (0x4B, 105), // Izquierda
    (0x4D, 106), // Derecha
    (0x4F, 107), // Fin
    (0x50, 108), // Abajo
    (0x51, 109), // AvPág
    (0x52, 110), // Insertar
    (0x53, 111), // Suprimir
    (0x20, 113), // Silencio
    (0x2E, 114), // Bajar volumen
    (0x30, 115), // Subir volumen
    (0x5B, 125), // Windows izquierda
    (0x5C, 126), // Windows derecha
    (0x5D, 127), // Menú
    (0x19, 163), // Pista siguiente
    (0x22, 164), // Reproducir o pausar
    (0x10, 165), // Pista anterior
    (0x24, 166), // Parar
];

pub fn to_evdev(sc: u16, extended: bool) -> Option<u32> {
    if extended {
        return EXTENDED.iter().find(|(s, _)| *s == sc).map(|(_, k)| *k);
    }
    match sc {
        0x45 => Some(119), // Pausa
        0x01..=0x53 | 0x56..=0x58 => Some(sc as u32),
        0x54 => Some(99),
        _ => None,
    }
}

pub fn from_evdev(key: u32) -> Option<(u16, bool)> {
    if let Some((sc, _)) = EXTENDED.iter().find(|(_, k)| *k == key) {
        return Some((*sc, true));
    }
    match key {
        119 => Some((0x45, false)),
        0x01..=0x53 | 0x56..=0x58 => Some((key as u16, false)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta() {
        for sc in (0x01..=0x53).chain(0x56..=0x58) {
            assert_eq!(from_evdev(to_evdev(sc, false).unwrap()), Some((sc, false)));
        }
        for (sc, _) in EXTENDED {
            assert_eq!(from_evdev(to_evdev(*sc, true).unwrap()), Some((*sc, true)));
        }
    }

    #[test]
    fn teclas_del_teclado_espanol() {
        assert_eq!(to_evdev(0x27, false), Some(39)); // Ñ
        assert_eq!(to_evdev(0x28, false), Some(40)); // tilde
        assert_eq!(to_evdev(0x2B, false), Some(43)); // Ç
        assert_eq!(to_evdev(0x56, false), Some(86)); // <>
        assert_eq!(to_evdev(0x38, true), Some(100)); // AltGr
        assert_eq!(to_evdev(0x55, false), None);
        assert_eq!(to_evdev(0x99, true), None);
    }
}
