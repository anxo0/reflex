//! Protocolo de ratón y teclado entre el PC que ayuda y el PC ayudado.
//!
//! Formato: cada evento es un objeto JSON compacto con la etiqueta `"in"`, por
//! ejemplo `{"in":"mv","x":0.5,"y":0.25,"n":17}` o `{"in":"key","sc":30,"e":false,"d":true}`.
//! JSON porque son mensajes pequeños, fáciles de leer en los registros y porque el
//! canal `Ctl` también lleva otros mensajes: cualquier mensaje sin la etiqueta `"in"`
//! no se reconoce como evento de entrada (`decode` devuelve `None`) y la sesión puede
//! probar a leerlo como otra cosa.
//!
//! Canales:
//! - `Move` va por `Channel::Pos` (sin orden ni reenvíos): solo importa la última
//!   posición. Lleva un número de secuencia `n` para descartar las que lleguen tarde.
//! - Todo lo demás va por `Channel::Ctl` (fiable y en orden): un botón o una tecla
//!   perdidos dejarían algo pulsado en el otro PC.
//!
//! Coordenadas: `x` e `y` van de 0 a 1 sobre el monitor que se está viendo (0,0 es la
//! esquina superior izquierda). El PC ayudado las convierte a su escritorio virtual.
//!
//! Teclado: se manda la tecla física (código de escaneo del conjunto 1 de Windows y si
//! lleva el prefijo E0), no el carácter. Así manda la distribución de teclado del PC
//! ayudado, igual que si el teclado estuviera enchufado allí.
//!
//! Los avisos de vuelta (ventana de administrador, Ctrl+Alt+Supr imposible) van por
//! `Channel::Ctl` con la etiqueta `"in_aviso"`.

use serde::{Deserialize, Serialize};

use super::rtc::Channel;
use crate::i18n::t as tr;

/// Botón del ratón.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MouseButton {
    #[serde(rename = "l")]
    Left,
    #[serde(rename = "r")]
    Right,
    #[serde(rename = "m")]
    Middle,
    #[serde(rename = "x1")]
    X1,
    #[serde(rename = "x2")]
    X2,
}

/// Un evento de entrada que el PC que ayuda manda al PC ayudado.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "in")]
pub enum InputEvent {
    /// Puntero en posición absoluta, normalizada de 0 a 1 sobre el monitor visto.
    /// `seq` crece con cada movimiento (dando la vuelta en `u32::MAX`).
    #[serde(rename = "mv")]
    Move {
        x: f32,
        y: f32,
        #[serde(rename = "n")]
        seq: u32,
    },
    /// Lo que se mueve el puntero, en pasos del ratón. No viaja tal cual entre los dos PC:
    /// sale de los totales de `game_mouse`.
    #[serde(rename = "mby")]
    MoveBy { dx: i32, dy: i32 },
    /// Botón pulsado (`down = true`) o soltado.
    #[serde(rename = "btn")]
    Button {
        #[serde(rename = "b")]
        button: MouseButton,
        #[serde(rename = "d")]
        down: bool,
    },
    /// Rueda en unidades de Windows (120 = un paso). `dy > 0` es rueda hacia delante
    /// (subir); `dx > 0` es rueda inclinada a la derecha.
    #[serde(rename = "whl")]
    Wheel { dx: i32, dy: i32 },
    /// Tecla física: código de escaneo (sin el prefijo E0) y si es extendida.
    #[serde(rename = "key")]
    Key {
        sc: u16,
        #[serde(rename = "e")]
        extended: bool,
        #[serde(rename = "d")]
        down: bool,
    },
    /// Soltar todas las teclas y botones que el PC ayudado tenga pulsados por nosotros.
    #[serde(rename = "rel")]
    ReleaseAll,
    /// El botón «Ctrl+Alt+Supr».
    #[serde(rename = "cad")]
    CtrlAltDel,
}

impl InputEvent {
    /// Canal por el que debe ir este evento.
    pub fn channel(&self) -> Channel {
        match self {
            InputEvent::Move { .. } => Channel::Pos,
            _ => Channel::Ctl,
        }
    }

    /// Bytes listos para `RtcSession::send`.
    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("un InputEvent siempre se puede serializar")
    }

    /// Lee un mensaje del canal. `None` si no es un evento de entrada válido.
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let ev: Self = serde_json::from_slice(bytes).ok()?;
        match ev {
            // Nada de NaN ni infinitos: se recortan al aplicar, pero NaN no se puede recortar.
            InputEvent::Move { x, y, .. } if !x.is_finite() || !y.is_finite() => None,
            ev => Some(ev),
        }
    }
}

/// Aviso que el PC ayudado devuelve al que ayuda cuando algo no se pudo hacer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "in_aviso")]
pub enum InputNotice {
    /// La ventana en primer plano es de un programa de administrador (UIPI).
    #[serde(rename = "admin")]
    ElevatedWindow,
    /// Ctrl+Alt+Supr no se puede pulsar desde fuera sin un servicio de Windows.
    #[serde(rename = "cad")]
    CtrlAltDelUnavailable,
    /// El panel de Reflex Desk del otro PC: sin permisos de administrador no se toca.
    #[serde(rename = "panel")]
    ProtectedPanel,
    /// Lo mismo donde no hay permisos de administrador que dar (Linux). Las versiones que
    /// no lo conocen no dicen nada, que es mejor que pedir un permiso que no existe.
    #[serde(rename = "panel_local")]
    LocalPanel,
}

impl InputNotice {
    /// Texto para el que ayuda.
    pub fn message(&self) -> &'static str {
        match self {
            InputNotice::ElevatedWindow => tr("Esa ventana es de administrador. Solo la puede usar la persona del otro PC.", "That's an administrator window. Only the person at the other PC can use it."),
            InputNotice::CtrlAltDelUnavailable => tr("Ese atajo solo lo puede pulsar la persona del otro PC.", "Only the person at the other PC can use that shortcut."),
            InputNotice::ProtectedPanel => tr("Para tocar el panel de Reflex Desk, la otra persona tiene que darte permisos de administrador. Sin ellos, solo puedes minimizarlo.", "You need administrator permission from the other person to use the Reflex Desk panel. Without it, you can only minimize it."),
            InputNotice::LocalPanel => tr("Eso solo lo puede cambiar la persona del otro PC.", "Only the person at the other PC can change that."),
        }
    }

    /// Siempre por `Channel::Ctl`.
    pub fn channel(&self) -> Channel {
        Channel::Ctl
    }

    pub fn encode(&self) -> Vec<u8> {
        serde_json::to_vec(self).expect("un InputNotice siempre se puede serializar")
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        serde_json::from_slice(bytes).ok()
    }
}

/// `true` si `seq` es más reciente que `last`, teniendo en cuenta la vuelta del contador.
pub fn seq_is_newer(seq: u32, last: u32) -> bool {
    (seq.wrapping_sub(last) as i32) > 0
}

/// Teclas virtuales que en Windows llevan siempre el prefijo E0 (código extendido).
/// El gancho de teclado ya trae el bit «extendida», pero hay casos en que llega mal
/// (por ejemplo teclas generadas por otros programas); esta tabla lo corrige.
/// Ojo: Intro y «/» del teclado numérico comparten tecla virtual con Intro y «/» o «-»
/// normales, así que esas dependen del bit del gancho y no están aquí.
pub fn vk_is_extended(vk: u32) -> bool {
    matches!(
        vk,
        0x21 // RePág (VK_PRIOR)
            | 0x22 // AvPág (VK_NEXT)
            | 0x23 // Fin
            | 0x24 // Inicio
            | 0x25..=0x28 // flechas
            | 0x2C // Impr Pant (VK_SNAPSHOT)
            | 0x2D // Insert
            | 0x2E // Supr
            | 0x5B // Win izquierda
            | 0x5C // Win derecha
            | 0x5D // menú contextual (VK_APPS)
            | 0x6F // «/» del teclado numérico (VK_DIVIDE)
            | 0x90 // Bloq Num
            | 0xA3 // Ctrl derecho
            | 0xA5 // Alt derecho (AltGr)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ida_y_vuelta_de_todos_los_eventos() {
        let all = [
            InputEvent::Move { x: 0.5, y: 0.25, seq: 7 },
            InputEvent::Button { button: MouseButton::Left, down: true },
            InputEvent::Button { button: MouseButton::X2, down: false },
            InputEvent::Wheel { dx: -120, dy: 240 },
            InputEvent::Key { sc: 0x1E, extended: false, down: true },
            InputEvent::Key { sc: 0x38, extended: true, down: false },
            InputEvent::ReleaseAll,
            InputEvent::CtrlAltDel,
        ];
        for ev in all {
            assert_eq!(InputEvent::decode(&ev.encode()), Some(ev.clone()), "{ev:?}");
        }
    }

    #[test]
    fn formato_compacto_documentado() {
        let mv = InputEvent::Move { x: 0.5, y: 0.25, seq: 17 };
        assert_eq!(String::from_utf8(mv.encode()).unwrap(), r#"{"in":"mv","x":0.5,"y":0.25,"n":17}"#);
        let key = InputEvent::Key { sc: 30, extended: false, down: true };
        assert_eq!(String::from_utf8(key.encode()).unwrap(), r#"{"in":"key","sc":30,"e":false,"d":true}"#);
    }

    #[test]
    fn canales() {
        assert_eq!(InputEvent::Move { x: 0.0, y: 0.0, seq: 0 }.channel(), Channel::Pos);
        assert_eq!(InputEvent::Wheel { dx: 0, dy: 120 }.channel(), Channel::Ctl);
        assert_eq!(InputEvent::Key { sc: 1, extended: false, down: true }.channel(), Channel::Ctl);
        assert_eq!(InputEvent::ReleaseAll.channel(), Channel::Ctl);
        assert_eq!(InputNotice::ElevatedWindow.channel(), Channel::Ctl);
    }

    #[test]
    fn otros_mensajes_del_canal_no_son_entrada() {
        assert_eq!(InputEvent::decode(b"hola"), None);
        assert_eq!(InputEvent::decode(br#"{"t":"clip","texto":"x"}"#), None);
        assert_eq!(InputEvent::decode(br#"{"in":"nada"}"#), None);
        assert_eq!(InputEvent::decode(br#"{"in":"admin"}"#), None);
        assert_eq!(InputNotice::decode(br#"{"in":"rel"}"#), None);
    }

    #[test]
    fn avisos_ida_y_vuelta() {
        for n in [InputNotice::ElevatedWindow, InputNotice::CtrlAltDelUnavailable, InputNotice::ProtectedPanel, InputNotice::LocalPanel] {
            assert_eq!(InputNotice::decode(&n.encode()), Some(n));
            assert!(!n.message().is_empty());
        }
    }

    #[test]
    fn secuencia_con_vuelta() {
        assert!(seq_is_newer(2, 1));
        assert!(!seq_is_newer(1, 2));
        assert!(!seq_is_newer(5, 5));
        assert!(seq_is_newer(0, u32::MAX));
        assert!(seq_is_newer(3, u32::MAX - 2));
        assert!(!seq_is_newer(u32::MAX, 0));
    }

    #[test]
    fn tabla_de_teclas_extendidas() {
        for vk in [0x25, 0x26, 0x27, 0x28, 0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, 0xA3, 0xA5, 0x6F, 0x5B, 0x5C, 0x90] {
            assert!(vk_is_extended(vk), "{vk:#x}");
        }
        // Ctrl y Alt izquierdos, letras, Intro, números del teclado numérico: normales.
        for vk in [0xA2, 0xA4, 0x41, 0x0D, 0x60, 0x6B, 0x14, 0x10] {
            assert!(!vk_is_extended(vk), "{vk:#x}");
        }
    }
}
