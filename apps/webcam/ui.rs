//! Las piezas del diseño: texto, iconos, botones, interruptores y selectores. Se dibujan en su sitio exacto.

use std::f32::consts::TAU;
use std::sync::Arc;

use eframe::egui::epaint::PathShape;
use eframe::egui::text::{LayoutJob, TextFormat, TextWrapping};
use eframe::egui::{self, Align2, Color32, CornerRadius, CursorIcon, FontId, Galley, Id, ImageSource, Pos2, Rect, Response, Sense, Stroke, Ui, Vec2, WidgetInfo, Role, pos2, vec2};

use crate::theme::{Face, Palette};

/// Un estilo de texto: letra, tamaño, alto de línea y separación entre letras (en «em», como en el diseño).
#[derive(Clone, Copy)]
pub struct Style(pub Face, pub f32, pub f32, pub f32);

pub const POSTER: Style = Style(Face::Bold, 52.0, 1.08, -0.04);
pub const PAGE: Style = Style(Face::Bold, 34.0, 1.15, -0.03);
pub const STATE: Style = Style(Face::Bold, 38.0, 1.1, -0.035);
pub const NOTICE: Style = Style(Face::Semi, 22.0, 1.3, -0.015);
pub const SECTION: Style = Style(Face::Semi, 20.0, 1.3, -0.015);
pub const PHONE: Style = Style(Face::Semi, 20.0, 1.25, -0.02);
pub const NAME: Style = Style(Face::Semi, 16.0, 1.3, 0.0);
pub const STEP: Style = Style(Face::Semi, 16.0, 1.3, -0.01);
pub const BODY: Style = Style(Face::Text, 15.0, 1.5, 0.0);
pub const BODY_MEDIUM: Style = Style(Face::TextMedium, 15.0, 1.5, 0.0);
pub const BODY_SEMI: Style = Style(Face::TextSemi, 15.0, 1.5, 0.0);
pub const SMALL: Style = Style(Face::Text, 14.0, 1.5, 0.0);
pub const SMALL_MEDIUM: Style = Style(Face::TextMedium, 14.0, 1.2, 0.0);
pub const SMALL_SEMI: Style = Style(Face::TextSemi, 14.0, 1.2, 0.0);
pub const TINY: Style = Style(Face::Text, 13.0, 1.5, 0.0);
pub const TINY_MEDIUM: Style = Style(Face::TextMedium, 13.0, 1.5, 0.0);
pub const DATA: Style = Style(Face::Data, 13.0, 1.4, 0.0);

macro_rules! glyph {
    ($name:literal) => {
        eframe::egui::include_image!(concat!("../../assets/webcam/icons/", $name, ".svg"))
    };
}
pub(crate) use glyph;

pub fn galley(ui: &Ui, style: Style, text: &str, color: Color32, width: f32) -> Arc<Galley> {
    let Style(face, size, line, spacing) = style;
    let format = TextFormat { font_id: FontId::new(size, face.family()), color, extra_letter_spacing: spacing * size, line_height: Some(size * line), ..Default::default() };
    let mut job = LayoutJob::single_section(text.into(), format);
    job.wrap = TextWrapping { max_width: width, ..Default::default() };
    ui.fonts_mut(|f| f.layout_job(job))
}

/// Como `text-wrap: balance`: con las mismas líneas, lo más estrecho posible.
pub fn balanced(ui: &Ui, style: Style, text: &str, color: Color32, width: f32) -> Arc<Galley> {
    let first = galley(ui, style, text, color, width);
    let rows = first.rows.len();
    if rows < 2 {
        return first;
    }
    // Nunca más estrecho que la palabra más larga y su espacio: la partiría.
    let word = text.split_whitespace().map(|w| galley(ui, style, w, color, f32::INFINITY).size().x.ceil() + style.1 * 0.35).fold(0.0, f32::max);
    let (mut low, mut high) = ((width / rows as f32 * 0.5).max(word), first.size().x.min(width).ceil());
    while high - low > 1.0 {
        let middle = ((low + high) / 2.0).round();
        if galley(ui, style, text, color, middle).rows.len() > rows { low = middle } else { high = middle }
    }
    galley(ui, style, text, color, high)
}

/// Como `text-wrap: pretty`: que no quede una palabra sola en la última línea, si estrechando un poco se arregla.
fn pretty(ui: &Ui, style: Style, text: &str, color: Color32, width: f32) -> Arc<Galley> {
    let first = galley(ui, style, text, color, width);
    let alone = |g: &Galley| g.rows.last().is_some_and(|r| !r.text().trim().contains(' '));
    if first.rows.len() < 2 || !alone(&first) {
        return first;
    }
    (1..=10).map(|i| galley(ui, style, text, color, width * (1.0 - 0.02 * i as f32))).find(|g| g.rows.len() == first.rows.len() && !alone(g)).unwrap_or(first)
}

/// Escribe y devuelve dónde acaba por abajo.
pub fn text(ui: &Ui, at: Pos2, style: Style, text: &str, color: Color32, width: f32) -> f32 {
    let g = pretty(ui, style, text, color, width);
    let end = at.y + g.size().y;
    ui.painter().galley(at, g, color);
    end
}

pub fn text_balanced(ui: &Ui, at: Pos2, style: Style, text: &str, color: Color32, width: f32) -> f32 {
    let g = balanced(ui, style, text, color, width);
    let end = at.y + g.size().y;
    ui.painter().galley(at, g, color);
    end
}

/// Una línea centrada (o pegada a un lado) en vertical respecto a `at`. Devuelve lo que ocupa.
pub fn label(ui: &Ui, at: Pos2, anchor: Align2, style: Style, text: &str, color: Color32) -> Rect {
    let g = galley(ui, style, text, color, f32::INFINITY);
    let rect = anchor.anchor_size(at, g.size());
    ui.painter().galley(rect.min, g, color);
    rect
}

pub fn fill(ui: &Ui, rect: Rect, radius: f32, color: Color32) {
    ui.painter().rect_filled(rect, CornerRadius::same(radius as u8), color);
}

pub fn icon(ui: &Ui, source: ImageSource<'_>, center: Pos2, size: f32, color: Color32) {
    egui::Image::new(source).tint(color).fit_to_exact_size(Vec2::splat(size)).paint_at(ui, Rect::from_center_size(center, Vec2::splat(size)));
}

/// El aro que gira: 18 por fuera, trazo de 2,5 y un cuarto sin pintar.
pub fn spinner(ui: &Ui, center: Pos2, size: f32, width: f32, color: Color32) {
    let turn = if crate::app::still() { 0.0 } else { (ui.input(|i| i.time) / 0.9).fract() as f32 * TAU };
    let r = (size - width) / 2.0;
    let points = (0..=36).map(|i| turn + TAU / 8.0 + TAU * 0.75 * i as f32 / 36.0).map(|a| center + r * vec2(a.cos(), a.sin())).collect();
    ui.painter().add(PathShape::line(points, Stroke::new(width, color)));
    ui.ctx().request_repaint();
}

fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    a.lerp_to_gamma(b, t)
}

/// Zona que se pulsa, con su nombre para lectores de pantalla y el borde de foco del diseño.
pub fn press(ui: &Ui, p: &Palette, rect: Rect, radius: f32, id: impl std::hash::Hash + std::fmt::Debug, name: &str, on: Option<bool>) -> Response {
    let r = ui.interact(rect, ui.scope_id().with(id), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
    let name = name.to_string();
    r.widget_info(|| match on {
        Some(on) => WidgetInfo::selected(Role::CheckBox, true, on, &name),
        None => WidgetInfo::labeled(Role::Button, true, &name),
    });
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same((radius + 2.0) as u8), Stroke::new(3.0, p.focus), egui::StrokeKind::Outside);
    }
    r
}

/// Relleno de algo que se pulsa: con el ratón encima se acerca un poco al color de su texto.
pub fn hover(r: &Response, back: Color32, ink: Color32) -> Color32 {
    match (r.is_pointer_button_down_on(), r.hovered()) {
        (true, _) => mix(back, ink, 0.14),
        (_, true) => mix(back, ink, 0.07),
        _ => back,
    }
}

/// Botón en cápsula. `back` y `ink` son los del diseño para cada fondo.
pub fn pill(ui: &Ui, p: &Palette, rect: Rect, name: &str, back: Color32, ink: Color32) -> bool {
    let r = press(ui, p, rect, 22.0, ("boton", name), name, None);
    fill(ui, rect, 22.0, hover(&r, back, ink));
    label(ui, rect.center(), Align2::CENTER_CENTER, BODY_SEMI, name, ink);
    r.clicked()
}

/// Ancho de una cápsula con su texto.
pub fn pill_width(ui: &Ui, name: &str) -> f32 {
    galley(ui, BODY_SEMI, name, Color32::BLACK, f32::INFINITY).size().x.round() + 44.0
}

/// Colores de lo que se toca, que cambian con el fondo (azul, verde o helado).
#[derive(Clone, Copy)]
pub struct Skin {
    pub toggle: (Color32, Color32),
    pub toggle_off: (Color32, Color32),
    pub track: Color32,
    pub chosen: (Color32, Color32),
    pub ink: Color32,
}

impl Skin {
    pub fn plain(p: &Palette) -> Self {
        Self { toggle: (p.brand, p.knob), toggle_off: (p.track_off, p.knob), track: p.peer_slot, chosen: (p.action, p.plug_btn_ink), ink: p.on_peer }
    }
    pub fn capped(p: &Palette) -> Self {
        Self { track: p.peer, ink: p.on_cap, ..Self::plain(p) }
    }
    pub fn blue(p: &Palette) -> Self {
        let off = Color32::from_rgba_unmultiplied(255, 255, 255, 76);
        Self { toggle: (p.on_brand, p.brand_screen), toggle_off: (off, p.on_brand), track: p.on_brand_ghost, chosen: (p.on_brand, p.brand_screen), ink: p.on_brand }
    }
    pub fn green(p: &Palette) -> Self {
        let off = Color32::from_rgba_unmultiplied(0, 20, 137, 89);
        Self { toggle: (p.on_onair, p.onair), toggle_off: (off, Color32::WHITE), track: p.onair_ghost, chosen: (p.on_onair, p.onair), ink: p.on_onair }
    }
}

/// Interruptor de 44 x 26 con el lado derecho en `right`.
pub fn toggle(ui: &Ui, p: &Palette, skin: &Skin, right: Pos2, name: &str, on: bool) -> bool {
    let rect = Rect::from_min_size(pos2(right.x - 44.0, right.y - 13.0), vec2(44.0, 26.0));
    let r = press(ui, p, rect.expand2(vec2(4.0, 9.0)), 13.0, ("interruptor", name), name, Some(on));
    let t = if crate::app::still() { f32::from(on) } else { ui.ctx().animate_bool_with_time(r.id, on, 0.14) };
    let ((on_back, on_knob), (off_back, off_knob)) = (skin.toggle, skin.toggle_off);
    fill(ui, rect, 13.0, mix(off_back, on_back, t));
    ui.painter().circle_filled(pos2(rect.left() + 13.0 + 18.0 * t, rect.center().y), 10.0, mix(off_knob, on_knob, t));
    r.clicked()
}

/// Selector en cápsula. Devuelve la opción pulsada. `widths` son los anchos de cada opción.
pub fn segments(ui: &Ui, p: &Palette, skin: &Skin, rect: Rect, options: &[&str], on: usize, widths: &[f32]) -> Option<usize> {
    fill(ui, rect, 22.0, skin.track);
    let mut x = rect.left() + 4.0;
    let mut chosen = None;
    for (i, (name, w)) in options.iter().zip(widths).enumerate() {
        let part = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(*w, rect.height() - 8.0));
        x += w + 2.0;
        let r = press(ui, p, part, 18.0, ("opcion", name), name, Some(i == on));
        let (style, ink) = if i == on { (SMALL_SEMI, skin.chosen.1) } else { (SMALL_MEDIUM, skin.ink) };
        if i == on {
            fill(ui, part, 18.0, skin.chosen.0);
        } else if r.hovered() {
            fill(ui, part, 18.0, ink.gamma_multiply(0.08));
        }
        label(ui, part.center(), Align2::CENTER_CENTER, style, name, ink);
        if r.clicked() && i != on {
            chosen = Some(i);
        }
    }
    chosen
}

/// Desplegable de 210 de ancho. Devuelve la opción elegida.
pub fn select(ui: &Ui, p: &Palette, right: Pos2, id: &str, options: &[&str], on: usize) -> Option<usize> {
    let rect = Rect::from_min_size(pos2(right.x - 210.0, right.y - 22.0), vec2(210.0, 44.0));
    let r = press(ui, p, rect, 22.0, ("desplegable", id), options[on], None);
    fill(ui, rect, 22.0, hover(&r, p.well, p.ink));
    label(ui, pos2(rect.left() + 18.0, rect.center().y), Align2::LEFT_CENTER, SMALL_MEDIUM, options[on], p.ink);
    icon(ui, glyph!("chevron-down"), pos2(rect.right() - 24.0, rect.center().y), 20.0, p.ink);
    let key = Id::unique(("desplegado", id));
    let was = ui.data(|d| d.get_temp::<bool>(key).unwrap_or(false));
    let mut open = was != r.clicked();
    let mut chosen = None;
    if open {
        let size = vec2(210.0, options.len() as f32 * 40.0 + 12.0);
        let top = if rect.bottom() + 6.0 + size.y > ui.ctx().content_rect().bottom() - 8.0 { rect.top() - 6.0 - size.y } else { rect.bottom() + 6.0 };
        let area = egui::Area::new(key).order(egui::Order::Foreground).fixed_pos(pos2(rect.left(), top)).show(ui.ctx(), |ui| {
            let (all, _) = ui.allocate_exact_size(size, Sense::hover());
            float(ui, p, all, 20.0);
            for (i, name) in options.iter().enumerate() {
                let row = Rect::from_min_size(all.min + vec2(6.0, 6.0 + i as f32 * 40.0), vec2(198.0, 40.0));
                let r = press(ui, p, row, 14.0, ("fila", i), name, Some(i == on));
                if i == on || r.hovered() {
                    fill(ui, row, 14.0, if i == on { p.well } else { mix(p.band, p.well, 0.6) });
                }
                label(ui, pos2(row.left() + 12.0, row.center().y), Align2::LEFT_CENTER, SMALL_MEDIUM, name, p.ink);
                if r.clicked() {
                    chosen = Some(i);
                }
            }
        });
        let away = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape)) || (was && area.response.clicked_elsewhere() && !r.clicked());
        if chosen.is_some() || away {
            open = false;
        }
    }
    ui.data_mut(|d| d.insert_temp(key, open));
    chosen.filter(|c| *c != on)
}

/// Fondo de lo que flota: hoja con su sombra.
pub fn float(ui: &Ui, p: &Palette, rect: Rect, radius: f32) {
    let shadow = egui::Shadow { offset: [0, 14], blur: 36, spread: 0, color: p.shadow };
    ui.painter().add(shadow.as_shape(rect, CornerRadius::same(radius as u8)));
    fill(ui, rect, radius, p.band);
}
