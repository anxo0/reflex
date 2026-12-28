//! Colores y letras del diseño (hoja «Reflex Webcam: design system»). Los nombres son los de sus variables.

use eframe::egui::{Color32, Context, FontData, FontDefinitions, FontFamily};

use crate::config::Theme;

#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Palette {
    pub peer: Color32,
    pub peer_slot: Color32,
    pub on_peer: Color32,
    pub brand_screen: Color32,
    pub brand_bright: Color32,
    pub brand: Color32,
    pub on_brand: Color32,
    pub on_brand_soft: Color32,
    pub on_brand_ghost: Color32,
    /// Pasos de «Enchufa tu Android».
    pub step: Color32,
    pub plug_btn_ink: Color32,
    pub action: Color32,
    pub focus: Color32,
    pub ice: Color32,
    pub band: Color32,
    pub well: Color32,
    pub ink: Color32,
    pub sub: Color32,
    pub track_off: Color32,
    pub knob: Color32,
    pub shadow: Color32,
    /// Lo que oscurece la ventana detrás de una pregunta.
    pub scrim: Color32,
    pub onair: Color32,
    pub on_onair: Color32,
    pub onair_ghost: Color32,
    pub cap: Color32,
    pub on_cap: Color32,
    pub cap_ring: Color32,
}

pub const fn hex(v: u32) -> Color32 {
    Color32::from_rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
}

const fn rgba(v: u32, a: f32) -> Color32 {
    Color32::from_rgba_unmultiplied_const((v >> 16) as u8, (v >> 8) as u8, v as u8, (a * 255.0) as u8)
}

pub const LIGHT: Palette = Palette {
    peer: hex(0xF6F8FC),
    peer_slot: hex(0xDCE2F0),
    on_peer: hex(0x001489),
    brand_screen: hex(0x001489),
    brand_bright: hex(0x2447E0),
    brand: hex(0x001489),
    on_brand: hex(0xFFFFFF),
    on_brand_soft: hex(0xDCE4FF),
    on_brand_ghost: rgba(0xFFFFFF, 0.14),
    step: rgba(0xFFFFFF, 0.14),
    plug_btn_ink: hex(0xFFFFFF),
    action: hex(0x001489),
    focus: hex(0x7088FF),
    ice: hex(0xA9BFFF),
    band: hex(0xFFFFFF),
    well: hex(0xEEF2FF),
    ink: hex(0x0B0E1A),
    sub: hex(0x4A5170),
    track_off: hex(0xA9B2CC),
    knob: hex(0xFFFFFF),
    shadow: rgba(0x0B0E1A, 0.16),
    scrim: rgba(0x0B0E1A, 0.55),
    onair: hex(0x6EE7A0),
    on_onair: hex(0x001489),
    onair_ghost: rgba(0x001489, 0.12),
    cap: hex(0xDCE4FF),
    on_cap: hex(0x001489),
    cap_ring: hex(0xA9BFFF),
};

pub const DARK: Palette = Palette {
    peer: hex(0x0C101F),
    peer_slot: hex(0x1E274A),
    on_peer: hex(0xA9BFFF),
    brand_screen: hex(0x2447E0),
    brand: hex(0xA9BFFF),
    step: rgba(0x001489, 0.34),
    plug_btn_ink: hex(0x0B0E1A),
    action: hex(0xA9BFFF),
    band: hex(0x151A2E),
    well: hex(0x1E274A),
    ink: hex(0xEEF2FF),
    sub: hex(0xA3ABC8),
    track_off: hex(0x3A477A),
    knob: hex(0x0B0E1A),
    shadow: rgba(0x000000, 0.5),
    scrim: rgba(0x000000, 0.62),
    cap: hex(0x1E274A),
    on_cap: hex(0xA9BFFF),
    cap_ring: hex(0x3A477A),
    ..LIGHT
};

pub const GRAPHITE: Palette = Palette {
    peer: hex(0x2B2D31),
    peer_slot: hex(0x43464D),
    on_peer: hex(0xD9DBE0),
    brand_screen: hex(0x3A5AD9),
    brand_bright: hex(0x3A5AD9),
    brand: hex(0x8FA3FF),
    on_brand: hex(0xF1F3FA),
    on_brand_soft: hex(0xE3E8FF),
    on_brand_ghost: rgba(0x0F1012, 0.24),
    step: rgba(0x0F1012, 0.24),
    plug_btn_ink: hex(0xF1F3FA),
    action: hex(0x3A5AD9),
    ice: hex(0x8FA3FF),
    band: hex(0x36393F),
    well: hex(0x43464D),
    ink: hex(0xE4E6EA),
    sub: hex(0xB1B5BE),
    track_off: hex(0x666A74),
    knob: hex(0x2B2D31),
    shadow: rgba(0x0F1012, 0.4),
    scrim: rgba(0x141518, 0.6),
    onair: hex(0x8ADBAA),
    on_onair: hex(0x14251C),
    onair_ghost: rgba(0x14251C, 0.14),
    cap: hex(0x43464D),
    on_cap: hex(0xD9DBE0),
    cap_ring: hex(0x666A74),
    ..LIGHT
};

pub fn palette(theme: Theme, ctx: &Context) -> Palette {
    match theme {
        Theme::Light => LIGHT,
        Theme::Dark => DARK,
        Theme::Graphite => GRAPHITE,
        Theme::System if ctx.system_theme() == Some(eframe::egui::Theme::Dark) => DARK,
        Theme::System => LIGHT,
    }
}

/// El suavizado de la letra: oscura sobre claro sale gorda con el de fábrica.
pub fn smooth(ctx: &Context, light: bool) {
    use eframe::egui::epaint::FontColorTransferFunction as F;
    let want = if light { F::Gamma(0.72) } else { F::DARK_MODE_DEFAULT };
    if ctx.global_style().visuals.text_options.color_transfer_function != want {
        ctx.all_styles_mut(|s| s.visuals.text_options.color_transfer_function = want);
    }
}

/// Las letras: Sora para títulos, Inter para texto y JetBrains Mono para datos.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Face {
    Bold,
    Semi,
    Text,
    TextMedium,
    TextSemi,
    Data,
}

impl Face {
    pub fn family(self) -> FontFamily {
        FontFamily::Name(format!("{self:?}").into())
    }
}

pub fn install_fonts(ctx: &Context) {
    let mut fonts = FontDefinitions::default();
    let backup = fonts.families[&FontFamily::Proportional].clone();
    let faces: [(Face, &'static [u8]); 6] = [
        (Face::Bold, include_bytes!("../../assets/fonts/Sora-Bold.ttf")),
        (Face::Semi, include_bytes!("../../assets/fonts/Sora-SemiBold.ttf")),
        (Face::Text, include_bytes!("../../assets/fonts/Inter-Regular.ttf")),
        (Face::TextMedium, include_bytes!("../../assets/fonts/Inter-Medium.ttf")),
        (Face::TextSemi, include_bytes!("../../assets/fonts/Inter-SemiBold.ttf")),
        (Face::Data, include_bytes!("../../assets/fonts/JetBrainsMono-Medium.ttf")),
    ];
    for (face, bytes) in faces {
        let name = format!("{face:?}");
        fonts.font_data.insert(name.clone(), FontData::from_static(bytes).into());
        // El nombre de un móvil puede traer letras que las del diseño no tienen.
        fonts.families.insert(face.family(), [vec![name], backup.clone()].concat());
    }
    ctx.set_fonts(fonts);
}
