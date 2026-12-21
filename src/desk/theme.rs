//! Colores y letras de Reflex Desk, sacados de `docs/marca/tokens.json` y del diseño
//! de Satinbird. Claro por defecto y oscuro en Ajustes.
//!
//! Las letras del diseño (Sora, Inter y JetBrains Mono) aún no van incluidas: se usan
//! sus alternativas del propio sistema (Segoe UI y Consolas), que trae todo Windows.

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};

/// Paleta de un tema.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub dark: bool,
    pub blue: Color32,
    pub blue_bright: Color32,
    pub ice: Color32,
    pub on_blue: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub surface: Color32,
    pub raised: Color32,
    pub line: Color32,
    pub danger: Color32,
    pub ok: Color32,
}

const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

pub const LIGHT: Palette = Palette {
    dark: false,
    blue: hex(0x001489),
    blue_bright: hex(0x2447E0),
    ice: hex(0xA9BFFF),
    on_blue: hex(0xFFFFFF),
    ink: hex(0x0B0E1A),
    muted: hex(0x4A5170),
    surface: hex(0xF6F8FC),
    raised: hex(0xFFFFFF),
    line: hex(0xDCE2F0),
    danger: hex(0xD92D20),
    ok: hex(0x12805C),
};

pub const DARK: Palette = Palette {
    dark: true,
    blue: hex(0x7088FF),
    blue_bright: hex(0x2447E0),
    ice: hex(0xA9BFFF),
    on_blue: hex(0xFFFFFF),
    ink: hex(0xEEF2FF),
    muted: hex(0xA3ABC8),
    surface: hex(0x0B0E1A),
    raised: hex(0x151A2E),
    line: hex(0x262D47),
    danger: hex(0xFF5A4F),
    ok: hex(0x3DD68C),
};

/// Familia de la seminegrita (títulos y botones).
pub fn strong() -> FontFamily {
    FontFamily::Name("fuerte".into())
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, strong())
}

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn mono(size: f32) -> FontId {
    FontId::monospace(size)
}

/// Carga las letras del sistema. Si falta alguna, se queda la de egui.
pub fn install_fonts(ctx: &egui::Context) {
    let dir = std::env::var("WINDIR").map(|w| std::path::PathBuf::from(w).join("Fonts")).unwrap_or_default();
    let load = |name: &str| std::fs::read(dir.join(name)).ok();
    let mut fonts = FontDefinitions::default();
    let mut add = |key: &str, file: &str, family: FontFamily| {
        if let Some(bytes) = load(file) {
            fonts.font_data.insert(key.into(), FontData::from_owned(bytes).into());
            fonts.families.entry(family).or_default().insert(0, key.into());
            true
        } else {
            false
        }
    };
    add("segoe", "segoeui.ttf", FontFamily::Proportional);
    add("consolas", "consola.ttf", FontFamily::Monospace);
    if !add("segoe-sb", "seguisb.ttf", strong()) {
        add("segoe-b", "segoeuib.ttf", strong());
    }
    // La familia fuerte cae en la normal para los caracteres que no tenga.
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.families.entry(strong()).or_default().extend(fallback);
    ctx.set_fonts(fonts);
}

/// Ajusta los estilos de egui a la paleta.
pub fn apply(ctx: &egui::Context, p: &Palette) {
    ctx.set_theme(if p.dark { egui::Theme::Dark } else { egui::Theme::Light });
    ctx.global_style_mut(|s| {
        let v = &mut s.visuals;
        v.panel_fill = p.surface;
        v.window_fill = p.raised;
        v.extreme_bg_color = if p.dark { hex(0x10142A) } else { hex(0xEEF2FA) };
        v.override_text_color = Some(p.ink);
        v.selection.bg_fill = p.blue.gamma_multiply(0.35);
        v.selection.stroke.color = p.blue;
        v.hyperlink_color = p.blue;
        v.widgets.noninteractive.bg_stroke.color = p.line;
        v.widgets.inactive.bg_fill = p.raised;
        v.widgets.inactive.weak_bg_fill = p.raised;
        v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, p.line);
        v.widgets.hovered.weak_bg_fill = p.surface;
        v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.blue.gamma_multiply(0.6));
        v.widgets.active.weak_bg_fill = p.surface;
        let r = egui::CornerRadius::same(10);
        v.widgets.inactive.corner_radius = r;
        v.widgets.hovered.corner_radius = r;
        v.widgets.active.corner_radius = r;
        s.spacing.button_padding = egui::vec2(16.0, 9.0);
        s.spacing.item_spacing = egui::vec2(8.0, 8.0);
    });
}
