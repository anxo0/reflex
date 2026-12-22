//! Colores y letras de Reflex Desk, tal cual la especificación del diseño
//! (`docs/superpowers/specs/2026-12-21-reflex-desk-ui-spec.md`, sección 1). Claro por
//! defecto; cambiar de tema es cambiar la tabla, las medidas no cambian.
//!
//! Las letras del diseño (Sora e Inter) aún no van incluidas: se usa su respaldo, Segoe
//! UI, que trae todo Windows (normal, seminegrita y negrita son archivos aparte).

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};

/// Colores de un tema, con los nombres de la especificación.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    /// Fondo de la app («peer» del diseño Conexiones rápidas).
    pub bg: Color32,
    /// Huecos sobre el fondo: botones secundarios, «Añadir equipo», pistas.
    pub peer_slot: Color32,
    /// Texto sobre el fondo.
    pub on_peer: Color32,
    /// Escudo «clave de siempre» sobre azul.
    pub ok_on_brand: Color32,
    /// Relleno de lo que se pulsa o está activo: botón principal, opción elegida, permiso dado.
    pub action: Color32,
    /// Texto sobre `action`.
    pub plug_btn_ink: Color32,
    pub band: Color32,
    pub hover: Color32,
    pub screen: Color32,
    pub well: Color32,
    pub ink: Color32,
    pub sub: Color32,
    pub bezel: Color32,
    pub focus: Color32,
    pub brand: Color32,
    pub brand_screen: Color32,
    pub on_brand: Color32,
    pub on_brand_soft: Color32,
    pub on_brand_ghost: Color32,
    pub ice: Color32,
    pub switch_on: Color32,
    pub switch_off: Color32,
    pub calling: Color32,
    pub live: Color32,
    pub off: Color32,
    pub danger: Color32,
    pub on_danger: Color32,
    pub danger_on_brand: Color32,
    pub warn: Color32,
    pub warn_on_brand: Color32,
    pub track_off: Color32,
    pub knob_on: Color32,
    pub knob_off: Color32,
    pub screen_off: Color32,
    pub on_screen_off: Color32,
    pub on_screen_off_strong: Color32,
    pub scrim: Color32,
    pub toast_bg: Color32,
    pub toast_ink: Color32,
    pub toast_action: Color32,
    pub toast_ok: Color32,
    pub toast_warn: Color32,
    pub shadow: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied_const(r, g, b, (a * 255.0) as u8)
}

pub const LIGHT: Palette = Palette {
    dark: false,
    bg: hex(0xF6F8FC),
    peer_slot: hex(0xDCE2F0),
    on_peer: hex(0x001489),
    action: hex(0x001489),
    plug_btn_ink: hex(0xFFFFFF),
    ok_on_brand: hex(0x8CF0B5),
    band: hex(0xFFFFFF),
    hover: hex(0xDCE2F0),
    screen: hex(0xFFFFFF),
    well: hex(0xEEF2FF),
    ink: hex(0x0B0E1A),
    sub: hex(0x4A5170),
    bezel: hex(0x0B0E1A),
    focus: hex(0x7088FF),
    brand: hex(0x001489),
    brand_screen: hex(0x001489),
    on_brand: hex(0xFFFFFF),
    on_brand_soft: hex(0xDCE4FF),
    on_brand_ghost: rgba(255, 255, 255, 0.14),
    ice: hex(0xA9BFFF),
    switch_on: hex(0x6EE7A0),
    switch_off: rgba(255, 255, 255, 0.22),
    calling: hex(0x4FA673),
    live: hex(0x1D7A46),
    off: hex(0x8A92AC),
    danger: hex(0xB42318),
    on_danger: hex(0xFFFFFF),
    danger_on_brand: hex(0xFFB4AE),
    warn: hex(0x7A5000),
    warn_on_brand: hex(0xFFD58A),
    track_off: hex(0xA9B2CC),
    knob_on: hex(0xFFFFFF),
    knob_off: hex(0xFFFFFF),
    screen_off: hex(0x1B2033),
    on_screen_off: hex(0x8A92AC),
    on_screen_off_strong: hex(0xD5DAE8),
    scrim: rgba(11, 14, 26, 0.55),
    toast_bg: hex(0x001489),
    toast_ink: hex(0xFFFFFF),
    toast_action: hex(0xA9BFFF),
    toast_ok: hex(0x8CF0B5),
    toast_warn: hex(0xFFD58A),
    shadow: rgba(11, 14, 26, 0.16),
};

pub const DARK: Palette = Palette {
    dark: true,
    bg: hex(0x0C101F),
    peer_slot: hex(0x1E274A),
    on_peer: hex(0xA9BFFF),
    action: hex(0xA9BFFF),
    plug_btn_ink: hex(0x0B0E1A),
    ok_on_brand: hex(0x8CF0B5),
    band: hex(0x151A2E),
    hover: hex(0x1E274A),
    screen: hex(0x151A2E),
    well: hex(0x1E274A),
    ink: hex(0xEEF2FF),
    sub: hex(0xA3ABC8),
    bezel: hex(0x262D47),
    focus: hex(0x7088FF),
    brand: hex(0xA9BFFF),
    brand_screen: hex(0x2447E0),
    on_brand: hex(0xFFFFFF),
    on_brand_soft: hex(0xDCE4FF),
    on_brand_ghost: rgba(255, 255, 255, 0.14),
    ice: hex(0xA9BFFF),
    switch_on: hex(0x6EE7A0),
    switch_off: rgba(255, 255, 255, 0.22),
    calling: hex(0x4FA673),
    live: hex(0x6EE7A0),
    off: hex(0x5A6386),
    danger: hex(0xFF8A80),
    on_danger: hex(0x2A0605),
    danger_on_brand: hex(0xFFB4AE),
    warn: hex(0xF4C76B),
    warn_on_brand: hex(0xFFD58A),
    track_off: hex(0x3A477A),
    knob_on: hex(0x0B0E1A),
    knob_off: hex(0x0B0E1A),
    screen_off: hex(0x05060C),
    on_screen_off: hex(0x7F89AB),
    on_screen_off_strong: hex(0xA3ABC8),
    scrim: rgba(0, 0, 0, 0.62),
    toast_bg: hex(0xDCE4FF),
    toast_ink: hex(0x001489),
    toast_action: hex(0x001489),
    toast_ok: hex(0x1D7A46),
    toast_warn: hex(0x8A5A00),
    shadow: rgba(0, 0, 0, 0.5),
};

/// Texto sobre el verde de lo que se enseña, igual en todos los temas.
pub const ON_GREEN: Color32 = hex(0x001489);

/// Gris mate, sin tinte azul: entre el claro y el oscuro.
pub const GRAPHITE: Palette = Palette {
    dark: true,
    bg: hex(0x2B2D31),
    peer_slot: hex(0x43464D),
    on_peer: hex(0xD9DBE0),
    action: hex(0x3A5AD9),
    plug_btn_ink: hex(0xF1F3FA),
    ok_on_brand: hex(0xA8F5C8),
    band: hex(0x36393F),
    hover: hex(0x43464D),
    screen: hex(0x36393F),
    well: hex(0x43464D),
    ink: hex(0xE4E6EA),
    sub: hex(0xB1B5BE),
    bezel: hex(0x43464D),
    focus: hex(0x7088FF),
    brand: hex(0x8FA3FF),
    brand_screen: hex(0x3A5AD9),
    on_brand: hex(0xF1F3FA),
    on_brand_soft: hex(0xDCE4FF),
    on_brand_ghost: rgba(15, 16, 18, 0.24),
    ice: hex(0x8FA3FF),
    switch_on: hex(0x6EE7A0),
    switch_off: rgba(255, 255, 255, 0.22),
    calling: hex(0x4FA673),
    live: hex(0x8ADBAA),
    off: hex(0x666A74),
    danger: hex(0xF0948C),
    on_danger: hex(0x2A0605),
    danger_on_brand: hex(0xFFE3E0),
    warn: hex(0xE8C27A),
    warn_on_brand: hex(0xFFE3A8),
    track_off: hex(0x666A74),
    knob_on: hex(0x2B2D31),
    knob_off: hex(0x2B2D31),
    screen_off: hex(0x1B1C1F),
    on_screen_off: hex(0x9CA0AA),
    on_screen_off_strong: hex(0xB1B5BE),
    scrim: rgba(20, 21, 24, 0.6),
    toast_bg: hex(0xD9DBE0),
    toast_ink: hex(0x2B2D31),
    toast_action: hex(0x2A45B8),
    toast_ok: hex(0x17653A),
    toast_warn: hex(0x6E4800),
    shadow: rgba(15, 16, 18, 0.4),
};

/// Colores de persona (iguales en los dos temas).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Person {
    /// Fondo (miniatura, escritorio, marco).
    pub fill: Color32,
    /// Barra de tareas y texto oscuro sobre el fondo.
    pub bar: Color32,
    pub soft: Color32,
    pub mid: Color32,
    /// Texto sobre el fondo.
    pub ink: Color32,
}

pub fn person(s: crate::store::Swatch) -> Person {
    use crate::store::Swatch::*;
    match s {
        Naranja => Person { fill: hex(0xF2A67A), bar: hex(0x7A3410), soft: hex(0xFDEEE4), mid: hex(0xF8CDB0), ink: hex(0x7A3410) },
        Verde => Person { fill: hex(0x4FA673), bar: hex(0x17482A), soft: hex(0xEAF7EF), mid: hex(0xB9E2C8), ink: hex(0x0F3520) },
        Amarillo => Person { fill: hex(0xE7C24A), bar: hex(0x5E4A06), soft: hex(0xFBF3D6), mid: hex(0xF3DE95), ink: hex(0x5E4A06) },
        Gris => Person { fill: hex(0x8A93AE), bar: hex(0x2E344B), soft: hex(0xEDEFF5), mid: hex(0xC5CADA), ink: hex(0x2E344B) },
        Azul => Person { fill: hex(0x8FA6F5), bar: hex(0x0B1660), soft: hex(0xF2F5FF), mid: hex(0xD3DCFB), ink: hex(0x0B1660) },
        Rosa => Person { fill: hex(0xE58FB4), bar: hex(0x6B1640), soft: hex(0xFCEAF2), mid: hex(0xF4C3D8), ink: hex(0x6B1640) },
    }
}

/// Quien no está en tus equipos.
pub fn stranger() -> Person {
    person(crate::store::Swatch::Gris)
}

/// Peso de la letra. egui no sintetiza pesos: cada uno es una familia.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Medium,
    Semibold,
    Bold,
}

fn family(w: Weight) -> FontFamily {
    match w {
        Weight::Regular => FontFamily::Proportional,
        Weight::Medium => FontFamily::Name("medium".into()),
        Weight::Semibold => FontFamily::Name("semibold".into()),
        Weight::Bold => FontFamily::Name("bold".into()),
    }
}

pub fn font(size: f32, w: Weight) -> FontId {
    FontId::new(size, family(w))
}

/// Carga las letras del sistema. Si falta alguna, cae en la siguiente.
pub fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts")).unwrap_or_default();
    let mut fonts = FontDefinitions::default();
    let mut load = |key: &str, files: &[&str]| -> Option<String> {
        // Ubuntu trae un solo archivo con todos los grosores: se le dice cuál.
        #[cfg(target_os = "linux")]
        {
            let (name, weight) = match key {
                "segoe" => ("Ubuntu[wdth,wght].ttf", 400.0),
                "segoe-sb" => ("Ubuntu[wdth,wght].ttf", 600.0),
                "segoe-b" => ("Ubuntu[wdth,wght].ttf", 700.0),
                _ => ("UbuntuMono[wght].ttf", 400.0),
            };
            if let Ok(bytes) = std::fs::read(std::path::Path::new("/usr/share/fonts/truetype/ubuntu").join(name)) {
                let mut data = FontData::from_owned(bytes);
                data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", weight)]);
                fonts.font_data.insert(key.into(), data.into());
                return Some(key.to_string());
            }
        }
        // San Francisco, la letra del Mac, también va en un solo archivo.
        #[cfg(target_os = "macos")]
        {
            let (name, weight) = match key {
                "segoe" => ("SFNS.ttf", 400.0),
                "segoe-sb" => ("SFNS.ttf", 600.0),
                "segoe-b" => ("SFNS.ttf", 700.0),
                _ => ("SFNSMono.ttf", 400.0),
            };
            if let Ok(bytes) = std::fs::read(std::path::Path::new("/System/Library/Fonts").join(name)) {
                let mut data = FontData::from_owned(bytes);
                data.tweak.coords = egui::epaint::text::VariationCoords::new([(b"wght", weight)]);
                fonts.font_data.insert(key.into(), data.into());
                return Some(key.to_string());
            }
        }
        for f in files {
            if let Ok(bytes) = std::fs::read(dir.join(f)) {
                fonts.font_data.insert(key.into(), FontData::from_owned(bytes).into());
                return Some(key.to_string());
            }
        }
        None
    };
    let regular = load("segoe", &["segoeui.ttf"]);
    // Segoe UI no trae «medium»: el 500 del diseño va en seminegrita.
    let semibold = load("segoe-sb", &["seguisb.ttf", "segoeuib.ttf"]);
    let bold = load("segoe-b", &["segoeuib.ttf", "seguisb.ttf"]);
    let mono = load("consolas", &["consola.ttf"]);
    let base = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let mut set = |fam: FontFamily, first: Option<String>| {
        let mut list: Vec<String> = first.into_iter().collect();
        list.extend(regular.clone());
        list.extend(base.clone());
        fonts.families.insert(fam, list);
    };
    set(FontFamily::Proportional, None);
    set(family(Weight::Medium), semibold.clone());
    set(family(Weight::Semibold), semibold);
    set(family(Weight::Bold), bold);
    if let Some(m) = mono {
        fonts.families.entry(FontFamily::Monospace).or_default().insert(0, m);
    }
    ctx.set_fonts(fonts);
}

/// Ajusta los estilos de egui a la paleta (lo que pintan los widgets estándar).
pub fn apply(ctx: &egui::Context, p: &Palette) {
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.global_style_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = p.bg;
        v.window_fill = p.band;
        v.extreme_bg_color = p.well;
        v.override_text_color = Some(p.on_peer);
        v.selection.bg_fill = p.focus.gamma_multiply(0.45);
        v.selection.stroke.color = p.ink;
        v.hyperlink_color = p.brand;
        v.text_cursor.stroke.color = p.ink;
        v.widgets.noninteractive.bg_stroke = egui::Stroke::NONE;
        v.widgets.inactive.bg_stroke = egui::Stroke::NONE;
        v.widgets.hovered.bg_stroke = egui::Stroke::NONE;
        v.widgets.active.bg_stroke = egui::Stroke::NONE;
        v.widgets.inactive.weak_bg_fill = p.well;
        v.widgets.inactive.bg_fill = p.well;
        v.widgets.hovered.weak_bg_fill = p.hover;
        v.widgets.hovered.bg_fill = p.hover;
        v.widgets.active.weak_bg_fill = p.hover;
        v.widgets.active.bg_fill = p.hover;
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
        s.interaction.selectable_labels = false;
    });
}
