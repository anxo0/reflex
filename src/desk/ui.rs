//! Componentes del diseño de Reflex Desk (especificación, sección 2), pintados a mano
//! con el `Painter` de egui. Cada uno recibe la paleta del tema.

use eframe::egui::{self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, pos2, vec2};

use crate::i18n::t as tr;
use crate::theme::{Palette, Person, Weight, font};

// ---------------------------------------------------------------------------
// Iconos (estilo Lucide: rejilla de 24, trazo 2, extremos redondeados).

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Minus,
    Square,
    Restore,
    X,
    Sliders,
    Maximize,
    Minimize,
    Unplug,
    Shield,
    ShieldCheck,
    ShieldAlert,
    UserPlus,
    CircleX,
    Clock,
    WifiOff,
    Eye,
    EyeOff,
    ArrowLeft,
    ArrowUpRight,
    Check,
    ChevronDown,
    TriangleAlert,
    Info,
    Shrink,
    Pointer,
    /// Puntero solo con el contorno (permiso de ratón y teclado).
    Cursor,
    Clipboard,
    Copy,
    Plus,
    Trash,
    Pencil,
    Monitor,
    /// Altavoz con sonido.
    Volume,
    /// Altavoz silenciado.
    VolumeOff,
}

fn arc(c: Pos2, r: f32, from_deg: f32, to_deg: f32, steps: usize) -> Vec<Pos2> {
    (0..=steps)
        .map(|i| {
            let a = (from_deg + (to_deg - from_deg) * i as f32 / steps as f32).to_radians();
            pos2(c.x + r * a.cos(), c.y + r * a.sin())
        })
        .collect()
}

pub fn icon(painter: &egui::Painter, ic: Icon, rect: Rect, color: Color32) {
    let s = rect.width() / 24.0;
    let p = |x: f32, y: f32| pos2(rect.left() + x * s, rect.top() + y * s);
    let st = Stroke::new((2.0 * s).max(1.2), color);
    let line = |pts: Vec<Pos2>| painter.add(Shape::line(pts, st));
    let closed = |pts: Vec<Pos2>| painter.add(Shape::closed_line(pts, st));
    let circle = |x: f32, y: f32, r: f32| painter.circle_stroke(p(x, y), r * s, st);
    let dot = |x: f32, y: f32| painter.circle_filled(p(x, y), 1.2 * s, color);
    let arcp = |x: f32, y: f32, r: f32, a: f32, b: f32| arc(p(x, y), r * s, a, b, 16);
    match ic {
        Icon::Minus => {
            line(vec![p(5.0, 12.0), p(19.0, 12.0)]);
        }
        Icon::Plus => {
            line(vec![p(5.0, 12.0), p(19.0, 12.0)]);
            line(vec![p(12.0, 5.0), p(12.0, 19.0)]);
        }
        Icon::Square => {
            painter.rect_stroke(Rect::from_min_max(p(4.0, 4.0), p(20.0, 20.0)), 2.0 * s, st, StrokeKind::Middle);
        }
        Icon::Restore => {
            painter.rect_stroke(Rect::from_min_max(p(4.0, 8.0), p(16.0, 20.0)), 2.0 * s, st, StrokeKind::Middle);
            line(vec![p(8.0, 8.0), p(8.0, 4.0), p(20.0, 4.0), p(20.0, 16.0), p(16.0, 16.0)]);
        }
        Icon::X => {
            line(vec![p(18.0, 6.0), p(6.0, 18.0)]);
            line(vec![p(6.0, 6.0), p(18.0, 18.0)]);
        }
        Icon::Sliders => {
            for (y, k) in [(5.0, 14.0), (12.0, 8.0), (19.0, 16.0)] {
                line(vec![p(3.0, y), p(k - 2.0, y)]);
                line(vec![p(k + 2.0, y), p(21.0, y)]);
                line(vec![p(k - 2.0, y - 2.5), p(k - 2.0, y + 2.5)]);
            }
        }
        Icon::Maximize => {
            line(vec![p(8.0, 3.0), p(3.0, 3.0), p(3.0, 8.0)]);
            line(vec![p(16.0, 3.0), p(21.0, 3.0), p(21.0, 8.0)]);
            line(vec![p(3.0, 16.0), p(3.0, 21.0), p(8.0, 21.0)]);
            line(vec![p(21.0, 16.0), p(21.0, 21.0), p(16.0, 21.0)]);
        }
        Icon::Minimize => {
            line(vec![p(8.0, 3.0), p(8.0, 8.0), p(3.0, 8.0)]);
            line(vec![p(16.0, 3.0), p(16.0, 8.0), p(21.0, 8.0)]);
            line(vec![p(3.0, 16.0), p(8.0, 16.0), p(8.0, 21.0)]);
            line(vec![p(21.0, 16.0), p(16.0, 16.0), p(16.0, 21.0)]);
        }
        Icon::Shrink => {
            line(vec![p(4.0, 14.0), p(10.0, 14.0), p(10.0, 20.0)]);
            line(vec![p(20.0, 10.0), p(14.0, 10.0), p(14.0, 4.0)]);
            line(vec![p(14.0, 10.0), p(21.0, 3.0)]);
            line(vec![p(3.0, 21.0), p(10.0, 14.0)]);
        }
        Icon::Unplug => {
            // Dos mitades de enchufe separadas, con sus cables.
            line(vec![p(2.0, 22.0), p(5.5, 18.5)]);
            line(vec![p(22.0, 2.0), p(18.5, 5.5)]);
            closed(vec![p(4.0, 15.5), p(8.5, 20.0), p(11.5, 17.0), p(7.0, 12.5)]);
            closed(vec![p(12.5, 7.0), p(17.0, 11.5), p(20.0, 8.5), p(15.5, 4.0)]);
            line(vec![p(8.0, 11.5), p(10.0, 9.5)]);
            line(vec![p(12.5, 16.0), p(14.5, 14.0)]);
        }
        Icon::Shield | Icon::ShieldCheck | Icon::ShieldAlert => {
            let mut pts = Vec::new();
            for [a, b, c, d] in [
                [(20.0, 13.0), (20.0, 18.0), (16.5, 20.5), (12.34, 21.95)],
                [(11.67, 21.94), (7.5, 20.5), (4.0, 18.0), (4.0, 13.0)],
                [(5.0, 5.0), (7.0, 5.0), (9.5, 3.8), (11.24, 2.28)],
                [(12.76, 2.28), (14.51, 3.81), (17.0, 5.0), (19.0, 5.0)],
            ] {
                if a == (5.0, 5.0) {
                    pts.extend([p(4.0, 6.0), p(4.3, 5.3)]);
                }
                pts.extend((0..=8).map(|i| {
                    let t = i as f32 / 8.0;
                    let k = [(1.0 - t).powi(3), 3.0 * t * (1.0 - t).powi(2), 3.0 * t * t * (1.0 - t), t.powi(3)];
                    let at = |f: fn((f32, f32)) -> f32| f(a) * k[0] + f(b) * k[1] + f(c) * k[2] + f(d) * k[3];
                    p(at(|q| q.0), at(|q| q.1))
                }));
            }
            pts.extend([p(19.7, 5.3), p(20.0, 6.0)]);
            closed(pts);
            match ic {
                Icon::ShieldCheck => {
                    line(vec![p(9.0, 12.0), p(11.0, 14.0), p(15.0, 10.0)]);
                }
                Icon::ShieldAlert => {
                    line(vec![p(12.0, 8.0), p(12.0, 12.0)]);
                    dot(12.0, 15.8);
                }
                _ => {}
            }
        }
        Icon::UserPlus => {
            circle(10.0, 8.0, 4.5);
            line(arcp(10.0, 21.0, 7.0, 180.0, 360.0));
            line(vec![p(19.0, 8.0), p(19.0, 14.0)]);
            line(vec![p(16.0, 11.0), p(22.0, 11.0)]);
        }
        Icon::CircleX => {
            circle(12.0, 12.0, 10.0);
            line(vec![p(15.0, 9.0), p(9.0, 15.0)]);
            line(vec![p(9.0, 9.0), p(15.0, 15.0)]);
        }
        Icon::Clock => {
            circle(12.0, 12.0, 10.0);
            line(vec![p(12.0, 6.0), p(12.0, 12.0), p(16.0, 14.0)]);
        }
        Icon::WifiOff => {
            line(arcp(12.0, 20.0, 5.0, 225.0, 315.0));
            line(arcp(12.0, 20.0, 10.0, 220.0, 320.0));
            line(arcp(12.0, 20.0, 15.0, 218.0, 322.0));
            dot(12.0, 20.0);
            line(vec![p(2.0, 2.0), p(22.0, 22.0)]);
        }
        Icon::Eye => {
            let mut pts = arcp(12.0, 17.5, 13.0, 205.0, 335.0);
            pts.extend(arcp(12.0, 6.5, 13.0, 25.0, 155.0));
            closed(pts);
            circle(12.0, 12.0, 3.0);
        }
        Icon::EyeOff => {
            line(arcp(12.0, 15.75, 10.75, 263.2, 337.6));
            line(arcp(12.0, 8.25, 10.75, 22.4, 37.8));
            line(arcp(12.0, 8.25, 10.75, 59.4, 157.6));
            line(arcp(12.0, 15.75, 10.75, 202.4, 239.3));
            line(arcp(11.96, 12.04, 3.0, 45.0, 225.0));
            line(vec![p(2.0, 2.0), p(22.0, 22.0)]);
        }
        Icon::ArrowLeft => {
            line(vec![p(19.0, 12.0), p(5.0, 12.0)]);
            line(vec![p(12.0, 19.0), p(5.0, 12.0), p(12.0, 5.0)]);
        }
        Icon::ArrowUpRight => {
            line(vec![p(7.0, 17.0), p(17.0, 7.0)]);
            line(vec![p(7.0, 7.0), p(17.0, 7.0), p(17.0, 17.0)]);
        }
        Icon::Check => {
            line(vec![p(20.0, 6.0), p(9.0, 17.0), p(4.0, 12.0)]);
        }
        Icon::ChevronDown => {
            line(vec![p(6.0, 9.0), p(12.0, 15.0), p(18.0, 9.0)]);
        }
        Icon::TriangleAlert => {
            closed(vec![p(12.0, 3.0), p(22.0, 20.0), p(2.0, 20.0)]);
            line(vec![p(12.0, 9.0), p(12.0, 13.5)]);
            dot(12.0, 16.8);
        }
        Icon::Info => {
            circle(12.0, 12.0, 10.0);
            line(vec![p(12.0, 16.0), p(12.0, 11.5)]);
            dot(12.0, 8.0);
        }
        Icon::Pointer => {
            let pts = vec![p(4.0, 4.0), p(11.0, 21.0), p(13.5, 13.5), p(21.0, 11.0)];
            painter.add(Shape::convex_polygon(pts.clone(), Color32::WHITE, Stroke::NONE));
            closed(pts);
        }
        Icon::Cursor => {
            closed(vec![p(21.4, 10.1), p(4.4, 3.1), p(3.4, 3.4), p(3.1, 4.4), p(10.1, 21.4), p(11.0, 22.0), p(11.9, 21.3), p(14.0, 15.8), p(14.6, 14.6), p(15.8, 14.0), p(21.5, 11.9), p(22.0, 11.0)]);
        }
        Icon::Clipboard => {
            painter.rect_stroke(Rect::from_min_max(p(8.0, 2.0), p(16.0, 6.0)), 1.0 * s, st, StrokeKind::Middle);
            line(vec![p(16.0, 4.0), p(18.5, 4.0), p(19.6, 4.6), p(20.0, 6.0), p(20.0, 20.0), p(19.4, 21.4), p(18.0, 22.0), p(6.0, 22.0), p(4.6, 21.4), p(4.0, 20.0), p(4.0, 6.0), p(4.6, 4.6), p(6.0, 4.0), p(8.0, 4.0)]);
        }
        Icon::Copy => {
            painter.rect_stroke(Rect::from_min_max(p(8.0, 8.0), p(21.0, 21.0)), 2.0 * s, st, StrokeKind::Middle);
            line(vec![p(4.0, 16.0), p(3.0, 15.0), p(3.0, 4.0), p(4.0, 3.0), p(15.0, 3.0), p(16.0, 4.0)]);
        }
        Icon::Trash => {
            line(vec![p(3.0, 6.0), p(21.0, 6.0)]);
            line(vec![p(19.0, 6.0), p(18.0, 20.0), p(17.0, 21.0), p(7.0, 21.0), p(6.0, 20.0), p(5.0, 6.0)]);
            line(vec![p(8.0, 6.0), p(8.0, 4.0), p(9.0, 3.0), p(15.0, 3.0), p(16.0, 4.0), p(16.0, 6.0)]);
        }
        Icon::Pencil => {
            closed(vec![p(16.0, 3.5), p(20.5, 8.0), p(8.0, 20.5), p(3.5, 20.5), p(3.5, 16.0)]);
            line(vec![p(13.5, 6.0), p(18.0, 10.5)]);
        }
        Icon::Monitor => {
            painter.rect_stroke(Rect::from_min_max(p(3.0, 4.0), p(21.0, 16.0)), 2.0 * s, st, StrokeKind::Middle);
            line(vec![p(12.0, 16.0), p(12.0, 20.0)]);
            line(vec![p(8.0, 20.0), p(16.0, 20.0)]);
        }
        Icon::Volume | Icon::VolumeOff => {
            closed(vec![p(11.0, 5.0), p(6.0, 9.0), p(2.0, 9.0), p(2.0, 15.0), p(6.0, 15.0), p(11.0, 19.0)]);
            if matches!(ic, Icon::Volume) {
                line(arcp(12.0, 12.0, 5.0, -45.0, 45.0));
                line(arcp(12.0, 12.0, 9.5, -45.0, 45.0));
            } else {
                line(vec![p(16.0, 9.0), p(22.0, 15.0)]);
                line(vec![p(22.0, 9.0), p(16.0, 15.0)]);
            }
        }
    }
}

/// Logo de Reflex Desk (`assets/desk-icon.svg`): una pantalla con un cursor.
pub fn logo(painter: &egui::Painter, rect: Rect) {
    let s = rect.width() / 160.0;
    let p = |x: f32, y: f32| pos2(rect.left() + x * s, rect.top() + y * s);
    let (blue, ice) = (Color32::from_rgb(0x00, 0x14, 0x89), Color32::from_rgb(0xA9, 0xBF, 0xFF));
    painter.rect_filled(Rect::from_min_max(p(0.0, 0.0), p(160.0, 160.0)), 36.0 * s, blue);
    painter.rect_filled(Rect::from_min_max(p(24.0, 34.0), p(136.0, 110.0)), 14.0 * s, ice);
    painter.rect_filled(Rect::from_min_max(p(72.0, 108.0), p(88.0, 122.0)), 0.0, ice);
    painter.rect_filled(Rect::from_min_max(p(54.0, 120.0), p(106.0, 130.0)), 5.0 * s, ice);
    let arrow = [p(66.0, 48.0), p(66.0, 96.0), p(77.0, 85.0), p(86.0, 103.0), p(95.0, 99.0), p(86.0, 81.0), p(101.0, 81.0)];
    // La flecha no es convexa: se pinta en dos piezas convexas.
    painter.add(egui::Shape::convex_polygon(vec![arrow[0], arrow[1], arrow[2], arrow[5], arrow[6]], Color32::WHITE, Stroke::NONE));
    painter.add(egui::Shape::convex_polygon(vec![arrow[2], arrow[3], arrow[4], arrow[5]], Color32::WHITE, Stroke::NONE));
}

/// Anillo que gira (18 px, trazo 2,5, una vuelta cada 0,9 s).
pub fn spinner(ui: &Ui, center: Pos2, size: f32, color: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let start = (t / 0.9 * 360.0) % 360.0;
    let r = size / 2.0 - 1.25;
    ui.painter().add(Shape::line(arc(center, r, start, start + 270.0, 24), Stroke::new(2.5, color)));
    ui.ctx().request_repaint();
}

// ---------------------------------------------------------------------------
// Texto.

/// Un trozo de texto con su letra y su color.
pub struct Run<'a>(pub &'a str, pub FontId, pub Color32);

pub fn job(runs: &[Run<'_>], wrap: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::default();
    for Run(t, f, c) in runs {
        job.append(t, 0.0, egui::TextFormat { font_id: f.clone(), color: *c, ..Default::default() });
    }
    job.wrap.max_width = wrap;
    job
}

/// Pinta varios trozos seguidos en `pos` (arriba a la izquierda). Devuelve el tamaño.
pub fn paint_runs(ui: &Ui, pos: Pos2, runs: &[Run<'_>], wrap: f32) -> Vec2 {
    let galley = ui.fonts_mut(|f| f.layout_job(job(runs, wrap)));
    let size = galley.size();
    ui.painter().galley(pos, galley, Color32::WHITE);
    size
}

pub fn text_size(ui: &Ui, text: &str, f: &FontId) -> Vec2 {
    ui.fonts_mut(|fonts| fonts.layout_no_wrap(text.to_string(), f.clone(), Color32::WHITE).size())
}

// ---------------------------------------------------------------------------
// Botones.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Variant {
    /// Acción principal sobre la pantalla azul.
    OnBrand,
    /// Secundaria sobre azul o sobre pantalla apagada.
    Ghost,
    /// Principal sobre fondo claro.
    Primary,
    /// Secundaria sobre fondo claro.
    Quiet,
    /// Cortar.
    Danger,
}

pub struct Button<'a> {
    pub text: &'a str,
    pub variant: Variant,
    pub icon: Option<Icon>,
    pub height: f32,
    pub width: Option<f32>,
    pub enabled: bool,
}

impl<'a> Button<'a> {
    pub fn new(text: &'a str, variant: Variant) -> Self {
        let height = if matches!(variant, Variant::Primary | Variant::OnBrand) { 44.0 } else { 42.0 };
        Self { text, variant, icon: None, height, width: None, enabled: true }
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.height = h;
        self
    }
    pub fn wide(mut self, w: f32) -> Self {
        self.width = Some(w);
        self.height = 50.0;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }

    fn colors(&self, p: &Palette) -> (Color32, Color32) {
        match self.variant {
            Variant::OnBrand => (p.on_brand, p.brand_screen),
            Variant::Ghost => (p.on_brand_ghost, p.on_brand),
            Variant::Primary => (p.action, p.plug_btn_ink),
            Variant::Quiet => (p.peer_slot, p.on_peer),
            Variant::Danger => (p.danger, p.on_danger),
        }
    }

    fn font(&self) -> FontId {
        let size = if matches!(self.variant, Variant::Primary | Variant::OnBrand) || self.width.is_some() { 15.0 } else { 14.0 };
        let w = Weight::Semibold;
        font(size, w)
    }

    pub fn size(&self, ui: &Ui) -> Vec2 {
        let pad = if matches!(self.variant, Variant::Primary | Variant::OnBrand) { 26.0 } else { 20.0 };
        let tw = text_size(ui, self.text, &self.font()).x;
        let iw = if self.icon.is_some() { 17.0 + 8.0 } else { 0.0 };
        vec2(self.width.unwrap_or(tw + iw + pad * 2.0), self.height)
    }

    pub fn show(self, ui: &mut Ui, p: &Palette) -> Response {
        let size = self.size(ui);
        let (rect, resp) = ui.allocate_exact_size(size, if self.enabled { Sense::click() } else { Sense::hover() });
        self.paint(ui, p, rect, &resp);
        resp
    }

    pub fn show_at(self, ui: &mut Ui, p: &Palette, pos: Pos2) -> Response {
        let size = self.size(ui);
        let rect = Rect::from_min_size(pos, size);
        let resp = ui.interact(rect, ui.scope_id().with(("boton", self.text, pos.x as i32, pos.y as i32)), if self.enabled { Sense::click() } else { Sense::hover() });
        self.paint(ui, p, rect, &resp);
        resp
    }

    fn paint(&self, ui: &Ui, p: &Palette, rect: Rect, resp: &Response) {
        let (mut bg, mut fg) = self.colors(p);
        if !self.enabled {
            bg = bg.gamma_multiply(0.45);
            fg = fg.gamma_multiply(0.45);
        } else if resp.hovered() {
            bg = match self.variant {
                Variant::Primary => p.action.lerp_to_gamma(p.bg, 0.14),
                Variant::Ghost => bg.lerp_to_gamma(p.on_brand, 0.1),
                Variant::Quiet => p.peer_slot.lerp_to_gamma(p.on_peer, 0.1),
                _ => bg.gamma_multiply(0.92),
            };
        }
        let rect = if resp.is_pointer_button_down_on() { rect.shrink2(rect.size() * 0.015) } else { rect };
        if self.enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same((rect.height() / 2.0) as u8), bg);
        focus_ring(ui, p, resp, rect, rect.height() / 2.0);
        let f = self.font();
        let tw = text_size(ui, self.text, &f).x;
        let iw = if self.icon.is_some() { 17.0 + 8.0 } else { 0.0 };
        let x0 = rect.center().x - (tw + iw) / 2.0;
        if let Some(ic) = self.icon {
            icon(painter, ic, Rect::from_center_size(pos2(x0 + 8.5, rect.center().y), vec2(17.0, 17.0)), fg);
        }
        painter.text(pos2(x0 + iw, rect.center().y), Align2::LEFT_CENTER, self.text, f, fg);
    }
}

/// Anillo de foco (2 px, separado 2 px) cuando se llega con el teclado.
pub fn focus_ring(ui: &Ui, p: &Palette, resp: &Response, rect: Rect, radius: f32) {
    if resp.has_focus() && ui.input(|i| !i.pointer.any_down()) {
        ui.painter().rect_stroke(rect.expand(2.0), CornerRadius::same((radius + 2.0) as u8), Stroke::new(2.0, p.focus), StrokeKind::Outside);
    }
}

/// Botón de icono (40 x 40 o el tamaño que se pida), sin fondo hasta el hover.
pub fn icon_button(ui: &mut Ui, p: &Palette, ic: Icon, size: Vec2, icon_size: f32, color: Color32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    paint_icon_button(ui, p, ic, rect, &resp, icon_size, color, 10.0);
    resp
}

pub fn paint_icon_button(ui: &Ui, p: &Palette, ic: Icon, rect: Rect, resp: &Response, icon_size: f32, color: Color32, radius: f32) {
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(radius as u8), p.hover);
    }
    focus_ring(ui, p, resp, rect, radius);
    icon(ui.painter(), ic, Rect::from_center_size(rect.center(), vec2(icon_size, icon_size)), color);
}

/// Enlace de texto (Inter 600, 14, color de marca).
pub fn link(ui: &mut Ui, p: &Palette, text: &str, trailing: Option<Icon>) -> Response {
    let f = font(14.0, Weight::Semibold);
    let tw = text_size(ui, text, &f).x;
    let iw = if trailing.is_some() { 20.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(vec2(tw + iw + 16.0, 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(8), p.hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, p, &resp, rect, 8.0);
    ui.painter().text(pos2(rect.left() + 8.0, rect.center().y), Align2::LEFT_CENTER, text, f, p.brand);
    if let Some(ic) = trailing {
        icon(ui.painter(), ic, Rect::from_center_size(pos2(rect.left() + 8.0 + tw + 10.0, rect.center().y), vec2(16.0, 16.0)), p.brand);
    }
    resp
}

/// Enlace pequeño para el pie de la ventana.
pub fn small_link(ui: &mut Ui, p: &Palette, text: &str) -> Response {
    let f = font(15.0, Weight::Semibold);
    let tw = text_size(ui, text, &f).x;
    let (rect, resp) = ui.allocate_exact_size(vec2(tw + 16.0, 32.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(8), p.hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    focus_ring(ui, p, &resp, rect, 8.0);
    ui.painter().text(rect.center(), Align2::CENTER_CENTER, text, f, p.on_peer);
    resp
}

/// Anillo de progreso que se llena desde arriba. `t`: de 0 a 1.
pub fn progress_ring(painter: &egui::Painter, rect: Rect, t: f32, color: Color32, track: Color32) {
    let r = rect.width() / 2.0 - 1.0;
    painter.circle_stroke(rect.center(), r, Stroke::new(2.0, track));
    let t = t.clamp(0.0, 1.0);
    if t > 0.0 {
        painter.add(Shape::line(arc(rect.center(), r, -90.0, -90.0 + 360.0 * t, 40), Stroke::new(2.0, color)));
    }
}

// ---------------------------------------------------------------------------
// Interruptores, opciones y segmentado.

/// Interruptor de 36 x 21. `on_brand`: sobre la pantalla azul (Permiso).
pub fn switch(ui: &mut Ui, p: &Palette, on: &mut bool, on_brand: bool, enabled: bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(40.0, 24.0), if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    paint_switch(ui, p, rect, *on, on_brand, enabled, &resp);
    resp
}

fn paint_switch(ui: &Ui, p: &Palette, rect: Rect, on: bool, on_brand: bool, enabled: bool, resp: &Response) {
    let t = ui.ctx().animate_bool_with_time(resp.id, on, 0.15);
    let (track_on, track_off, knob_on, knob_off) =
        if on_brand { (p.switch_on, p.switch_off, p.brand_screen, p.on_brand) } else { (p.brand, p.track_off, p.knob_on, p.knob_off) };
    let mut track = track_off.lerp_to_gamma(track_on, t);
    let mut knob = knob_off.lerp_to_gamma(knob_on, t);
    if !enabled {
        track = track.gamma_multiply(0.45);
        knob = knob.gamma_multiply(0.45);
    }
    ui.painter().rect_filled(rect, CornerRadius::same(12), track);
    let x = rect.left() + 3.0 + 16.0 * t + 9.0;
    ui.painter().circle_filled(pos2(x, rect.center().y), 9.0, knob);
    focus_ring(ui, p, resp, rect, 12.0);
}

/// Fila «Permiso» (sobre azul) o «Interruptor» con texto: toda la fila se pulsa.
pub fn switch_row(ui: &mut Ui, p: &Palette, on: &mut bool, text: &str, on_brand: bool, width: f32, enabled: bool) -> Response {
    let (rect, mut resp) = ui.allocate_exact_size(vec2(width, 36.0), if enabled { Sense::click() } else { Sense::hover() });
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let sw = Rect::from_min_size(pos2(rect.left(), rect.center().y - 12.0), vec2(40.0, 24.0));
    paint_switch(ui, p, sw, *on, on_brand, enabled, &resp);
    let color = if on_brand { p.on_brand } else { p.on_peer };
    let color = if enabled { color } else { color.gamma_multiply(0.45) };
    ui.painter().text(pos2(sw.right() + 12.0, rect.center().y), Align2::LEFT_CENTER, text, font(15.0, Weight::Medium), color);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Una fila de «Permisos al entrar».
pub struct Ask<'a> {
    pub on: &'a mut bool,
    pub icon: Icon,
    pub text: &'a str,
    /// Segunda línea, más pequeña (vacía: no hay).
    pub note: &'a str,
    pub enabled: bool,
}

/// Bloque sobre azul con un permiso por fila: icono, texto e interruptor a la derecha.
/// Toda la fila se pulsa.
pub fn ask_group(ui: &mut Ui, p: &Palette, width: f32, row: f32, asks: &mut [Ask<'_>]) {
    let (rect, _) = ui.allocate_exact_size(vec2(width, row * asks.len() as f32 + 8.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(20), p.on_brand_ghost);
    for (i, a) in asks.iter_mut().enumerate() {
        let r = Rect::from_min_size(rect.min + vec2(16.0, 4.0 + row * i as f32), vec2(width - 32.0, row));
        let resp = ui.interact(r, ui.scope_id().with(("permiso", a.text)), if a.enabled { Sense::click() } else { Sense::hover() });
        if resp.clicked() {
            *a.on = !*a.on;
        }
        let cy = r.center().y;
        let ink = if a.enabled { p.on_brand } else { p.on_brand.gamma_multiply(0.6) };
        icon(ui.painter(), a.icon, Rect::from_center_size(pos2(r.left() + 10.0, cy), vec2(20.0, 20.0)), ink);
        let x = r.left() + 32.0;
        let up = if a.note.is_empty() { 0.0 } else { 9.0 };
        // En la ventana más estrecha, la letra baja lo justo para no pisar el interruptor.
        let room = r.right() - 40.0 - 8.0 - x;
        let size = (15.0 * room / text_size(ui, a.text, &font(15.0, Weight::Medium)).x).clamp(12.0, 15.0);
        ui.painter().text(pos2(x, cy - up), Align2::LEFT_CENTER, a.text, font(size, Weight::Medium), ink);
        if up > 0.0 {
            ui.painter().text(pos2(x, cy + 10.0), Align2::LEFT_CENTER, a.note, font(13.0, Weight::Regular), ink);
        }
        paint_switch(ui, p, Rect::from_min_size(pos2(r.right() - 40.0, cy - 12.0), vec2(40.0, 24.0)), *a.on, true, a.enabled, &resp);
        if a.enabled && resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
    }
}

/// «Opción»: círculo de 20 con título y nota.
pub fn radio(ui: &mut Ui, p: &Palette, selected: bool, title: &str, note: &str, width: f32) -> Response {
    let note_job = job(&[Run(note, font(14.0, Weight::Regular), p.sub)], width - 32.0);
    let note_g = ui.fonts_mut(|f| f.layout_job(note_job));
    let h = 6.0 + 22.0 + 2.0 + note_g.size().y + 6.0;
    let (rect, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
    let c = pos2(rect.left() + 10.0, rect.top() + 6.0 + 11.0);
    ui.painter().circle_stroke(c, 9.0, Stroke::new(2.0, if selected { p.brand } else { p.track_off }));
    if selected {
        ui.painter().circle_filled(c, 5.0, p.brand);
    }
    focus_ring(ui, p, &resp, Rect::from_center_size(c, vec2(20.0, 20.0)), 10.0);
    ui.painter().text(pos2(rect.left() + 32.0, rect.top() + 6.0), Align2::LEFT_TOP, title, font(15.0, Weight::Semibold), p.on_peer);
    ui.painter().galley(pos2(rect.left() + 32.0, rect.top() + 6.0 + 24.0), note_g, p.sub);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp
}

/// Bloque de permiso: encendido va del color de la acción; apagado, del hueco.
/// Ancho, con el icono a la izquierda; estrecho, con el icono encima.
pub fn permission_tile(ui: &mut Ui, p: &Palette, rect: Rect, on: &mut bool, ic: Icon, title: &str, note: &str) {
    let resp = ui.interact(rect, ui.scope_id().with(("permiso", title)), Sense::click());
    if resp.clicked() {
        *on = !*on;
    }
    let (mut bg, ink) = tile_colors(p, *on);
    if resp.hovered() {
        bg = bg.lerp_to_gamma(ink, 0.08);
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    ui.painter().rect_filled(rect, CornerRadius::same(20), bg);
    focus_ring(ui, p, &resp, rect, 20.0);
    let wide = rect.width() > 200.0;
    let at = if wide { pos2(rect.left() + 16.0, rect.center().y - 11.0) } else { rect.min + vec2(16.0, 14.0) };
    icon(ui.painter(), ic, Rect::from_min_size(at, vec2(22.0, 22.0)), ink);
    let text = if wide { pos2(rect.left() + 50.0, rect.center().y) } else { pos2(rect.left() + 16.0, rect.bottom() - 33.0) };
    tile_text(ui, text, title, note, 15.0, ink);
}

/// Fondo y tinta de un bloque de permiso.
pub fn tile_colors(p: &Palette, on: bool) -> (Color32, Color32) {
    if on { (p.action, p.plug_btn_ink) } else { (p.peer_slot, p.on_peer) }
}

/// Título y nota de un bloque de permiso, centrados en vertical en `at`.
pub fn tile_text(ui: &Ui, at: Pos2, title: &str, note: &str, size: f32, ink: Color32) {
    ui.painter().text(at - vec2(0.0, 9.5), Align2::LEFT_CENTER, title, font(size, Weight::Semibold), ink);
    ui.painter().text(at + vec2(0.0, 9.5), Align2::LEFT_CENTER, note, font(13.0, Weight::Regular), ink);
}

/// «Segmentado». Devuelve el elegido si cambia. Con `width`, todas las opciones miden
/// lo mismo y lo llenan.
pub fn segmented(ui: &mut Ui, p: &Palette, selected: usize, items: &[&str], height: f32, width: Option<f32>) -> Option<usize> {
    let f = font(14.0, Weight::Medium);
    let fs = font(14.0, Weight::Semibold);
    let gaps = 2.0 * (items.len() as f32 - 1.0) + 8.0;
    let widths: Vec<f32> = match width {
        Some(w) => vec![(w - gaps) / items.len() as f32; items.len()],
        None => items.iter().map(|t| text_size(ui, t, &fs).x + 28.0).collect(),
    };
    let total = widths.iter().sum::<f32>() + gaps;
    let (rect, _) = ui.allocate_exact_size(vec2(total, height), Sense::hover());
    let r_out = (height / 2.0) as u8;
    let r_in = ((height - 8.0) / 2.0) as u8;
    ui.painter().rect_filled(rect, CornerRadius::same(r_out), p.peer_slot);
    let mut x = rect.left() + 4.0;
    let mut out = None;
    for (i, (t, w)) in items.iter().zip(&widths).enumerate() {
        let r = Rect::from_min_size(pos2(x, rect.top() + 4.0), vec2(*w, height - 8.0));
        let resp = ui.interact(r, ui.scope_id().with(("segmento", rect.left() as i32, i)), Sense::click());
        if i == selected {
            ui.painter().rect_filled(r, CornerRadius::same(r_in), p.action);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(r_in), p.on_peer.gamma_multiply(0.08));
        }
        focus_ring(ui, p, &resp, r, r_in as f32);
        let color = if i == selected { p.plug_btn_ink } else { p.on_peer };
        ui.painter().text(r.center(), Align2::CENTER_CENTER, *t, if i == selected { fs.clone() } else { f.clone() }, color);
        if resp.clicked() && i != selected {
            out = Some(i);
        }
        if resp.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        x += w + 2.0;
    }
    out
}

// ---------------------------------------------------------------------------
// Campos.

/// Agrupa un código de tres en tres («123 456 789», como mucho nueve cifras) y deja el
/// cursor al final: si no, al meter el espacio la cifra siguiente se cuela antes.
pub fn group_code(ctx: &egui::Context, resp: &Response, text: &mut String) {
    let digits: String = text.chars().filter(|c| c.is_ascii_digit()).take(9).collect();
    let grouped = digits.as_bytes().chunks(3).map(|c| std::str::from_utf8(c).unwrap_or("")).collect::<Vec<_>>().join(" ");
    if grouped != *text {
        *text = grouped;
        if let Some(mut state) = egui::text_edit::TextEditState::load(ctx, resp.id) {
            let end = egui::text::CCursor::new(text.chars().count());
            state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
            state.store(ctx, resp.id);
        }
    }
}

/// Caja de texto con el fondo `well`, sin borde y anillo al enfocar.
pub fn field(ui: &mut Ui, p: &Palette, text: &mut String, size: Vec2, f: FontId, hint: &str, enabled: bool, error: bool, radius: f32) -> Response {
    field_fill(ui, p, text, size, f, hint, enabled, error, radius, p.well)
}

/// Igual que [`field`] con otro fondo (el campo grande del Inicio va en `band`).
pub fn field_fill(ui: &mut Ui, p: &Palette, text: &mut String, size: Vec2, f: FontId, hint: &str, enabled: bool, error: bool, radius: f32, base: Color32) -> Response {
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let mut fill = base;
    if !enabled {
        fill = fill.gamma_multiply(0.5);
    }
    ui.painter().rect_filled(rect, CornerRadius::same(radius as u8), fill);
    let inner = rect.shrink2(vec2(if f.size > 30.0 { 20.0 } else { 14.0 }, 0.0));
    // Color opaco a medio camino entre el fondo del campo y la tinta: el ejemplo no debe
    // parecer un código ya escrito.
    let mix = |a: Color32, b: Color32, t: f32| Color32::from_rgb((a.r() as f32 + (b.r() as f32 - a.r() as f32) * t) as u8, (a.g() as f32 + (b.g() as f32 - a.g() as f32) * t) as u8, (a.b() as f32 + (b.b() as f32 - a.b() as f32) * t) as u8);
    let hint_color = if f.size > 30.0 { mix(base, p.ink, 0.3) } else { mix(base, p.sub, 0.85) };
    let edit = egui::TextEdit::singleline(text)
        .font(f.clone())
        .text_color(if enabled { p.ink } else { p.ink.gamma_multiply(0.5) })
        .frame(egui::Frame::NONE)
        .align(egui::Align2::LEFT_CENTER)
        .desired_width(inner.width());
    let resp = ui.put(inner, |ui: &mut Ui| ui.add_enabled(enabled, edit));
    let empty = text.is_empty();
    // El ejemplo se pinta aparte: egui pone su propio color al texto de ejemplo.
    if empty && !hint.is_empty() {
        ui.painter().text(pos2(inner.left(), inner.center().y), Align2::LEFT_CENTER, hint, f, hint_color);
    }
    if error {
        ui.painter().rect_stroke(rect, CornerRadius::same(radius as u8), Stroke::new(2.0, p.danger), StrokeKind::Outside);
    } else if resp.has_focus() {
        ui.painter().rect_stroke(rect, CornerRadius::same(radius as u8), Stroke::new(3.0, Color32::from_rgba_unmultiplied(112, 136, 255, 115)), StrokeKind::Outside);
    }
    resp
}

// ---------------------------------------------------------------------------
// Monitores.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Screen {
    /// Este PC: azul de marca.
    Mine,
    /// Otro PC: blanco.
    Other,
    /// PC apagado.
    Off,
    /// Escritorio de quien llama, con su color y su inicial.
    Desk(Person, char),
}

/// Medidas de un monitor grande de ancho `w` (pantalla, cuello, pie, etiqueta).
pub struct MonitorRects {
    pub screen: Rect,
    /// Interior de la pantalla, sin el marco ni el relleno.
    pub content: Rect,
    pub label_y: f32,
    pub bottom: f32,
}

pub fn monitor_rects(origin: Pos2, w: f32) -> MonitorRects {
    let h = (w * 344.0 / 580.0).round();
    let screen = Rect::from_min_size(origin, vec2(w, h));
    let pad = vec2(12.0 + 36.0 * (w / 580.0).min(1.0), 12.0 + 34.0 * (w / 580.0).min(1.0));
    let content = screen.shrink2(pad);
    let neck_h = 26.0;
    let foot_h = 10.0;
    let label_y = screen.bottom() + neck_h + foot_h + 14.0;
    MonitorRects { screen, content, label_y, bottom: label_y + 23.0 }
}

/// Pinta el monitor (marco, pantalla, cuello y pie). El contenido va aparte.
pub fn paint_monitor(ui: &Ui, p: &Palette, r: &MonitorRects, kind: Screen) {
    let painter = ui.painter();
    let w = r.screen.width();
    painter.rect_filled(r.screen, CornerRadius::same(18), p.bezel);
    let glass = r.screen.shrink(12.0);
    let fill = match kind {
        Screen::Mine => p.brand_screen,
        Screen::Other => p.screen,
        Screen::Off => p.screen_off,
        Screen::Desk(person, _) => person.fill,
    };
    painter.rect_filled(glass, CornerRadius::same(7), fill);
    if let Screen::Desk(person, initial) = kind {
        let g = glass;
        let at = |x: f32, y: f32, ww: f32, hh: f32| Rect::from_min_size(pos2(g.left() + g.width() * x, g.top() + g.height() * y), vec2(g.width() * ww, g.height() * hh));
        painter.rect_filled(at(0.09, 0.14, 0.46, 0.42), CornerRadius::same(6), person.soft);
        painter.rect_filled(at(0.42, 0.30, 0.44, 0.40), CornerRadius::same(6), person.mid);
        let bar = Rect::from_min_max(pos2(g.left(), g.bottom() - g.height() * 0.11), g.max);
        painter.rect_filled(bar, CornerRadius { nw: 0, ne: 0, sw: 7, se: 7 }, person.bar);
        painter.text(pos2(g.left() + 18.0, bar.top() - g.height() * 0.04), Align2::LEFT_BOTTOM, initial.to_string(), font(46.0, Weight::Bold), person.ink);
    }
    let neck = Rect::from_min_size(pos2(r.screen.center().x - w * 0.09, r.screen.bottom()), vec2(w * 0.18, 26.0));
    painter.rect_filled(neck, 0.0, p.bezel);
    let foot = Rect::from_min_size(pos2(r.screen.center().x - w * 0.19, neck.bottom()), vec2(w * 0.38, 10.0));
    painter.rect_filled(foot, CornerRadius { nw: 6, ne: 6, sw: 3, se: 3 }, p.bezel);
}

/// Etiqueta bajo el monitor: «**Nombre** detalle», centrada.
pub fn monitor_label(ui: &Ui, p: &Palette, r: &MonitorRects, name: &str, detail: &str) {
    let runs = [Run(name, font(15.0, Weight::Semibold), p.ink), Run(" ", font(15.0, Weight::Regular), p.sub), Run(detail, font(15.0, Weight::Regular), p.sub)];
    let galley = ui.fonts_mut(|f| f.layout_job(job(&runs, f32::INFINITY)));
    let pos = pos2(r.screen.center().x - galley.size().x / 2.0, r.label_y);
    ui.painter().galley(pos, galley, p.ink);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Normal,
    Calling,
    Failed,
    Broken,
}

/// Línea entre los dos monitores, centrada en `rect` (columna central).
pub fn link_line(ui: &Ui, p: &Palette, rect: Rect, kind: LineKind, label: &str) {
    let painter = ui.painter();
    let cy = rect.top() + 20.0;
    let color = match kind {
        LineKind::Normal => p.ice,
        LineKind::Calling => p.calling,
        LineKind::Failed => p.danger,
        LineKind::Broken => p.off,
    };
    if kind == LineKind::Broken {
        let pts = [pos2(rect.left(), cy), pos2(rect.right(), cy)];
        for s in Shape::dashed_line(&pts, Stroke::new(4.0, color), 10.0, 8.0) {
            painter.add(s);
        }
    } else {
        painter.rect_filled(Rect::from_min_max(pos2(rect.left(), cy - 2.0), pos2(rect.right(), cy + 2.0)), CornerRadius::same(2), color);
    }
    painter.circle_filled(pos2(rect.center().x, cy), 13.0, p.bg);
    painter.circle_filled(pos2(rect.center().x, cy), 7.0, color);
    painter.text(pos2(rect.center().x, rect.top() + 36.0), Align2::CENTER_TOP, label, font(12.0, Weight::Regular), p.sub);
}

/// Miniatura de equipo (56 x 36, o el tamaño que se pida).
pub fn thumb(ui: &Ui, p: &Palette, rect: Rect, person: Person, asleep: bool) {
    let painter = ui.painter();
    let fill = if asleep { p.track_off } else { person.fill };
    let bar = if asleep { p.off } else { person.bar };
    painter.rect_filled(rect, CornerRadius::same(6), p.bezel);
    let inner = rect.shrink(3.0);
    painter.rect_filled(inner, CornerRadius::same(3), fill);
    painter.rect_filled(Rect::from_min_max(pos2(inner.left(), inner.bottom() - 5.0), inner.max), CornerRadius { nw: 0, ne: 0, sw: 3, se: 3 }, bar);
}

/// Pantallita de la barra de sesión (32 x 22).
pub fn small_screen(ui: &Ui, p: &Palette, rect: Rect, fill: Color32) {
    ui.painter().rect_filled(rect, CornerRadius::same(5), p.bezel);
    ui.painter().rect_filled(rect.shrink(2.5), CornerRadius::same(3), fill);
}

// ---------------------------------------------------------------------------
// Avisos.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Normal,
    Ok,
    Warn,
}

/// Aviso dentro de una sesión: una pestaña pegada al borde de abajo, como la del marco
/// que ve la otra persona. Devuelve si se pulsó su aspa.
pub fn edge_tab(ui: &mut Ui, p: &Palette, area: Rect, kind: ToastKind, ic: Icon, text: &str, closable: bool) -> bool {
    edge_tab_action(ui, p, area, kind, ic, text, None, closable).1
}

/// Como [`edge_tab`], con un botón. Devuelve si se pulsó el botón y si se pulsó el aspa.
#[allow(clippy::too_many_arguments)]
pub fn edge_tab_action(ui: &mut Ui, p: &Palette, area: Rect, kind: ToastKind, ic: Icon, text: &str, action: Option<&str>, closable: bool) -> (bool, bool) {
    let action = action.map(|t| (t, text_size(ui, t, &font(14.0, Weight::Semibold)).x + 28.0));
    let action_w = action.map_or(0.0, |(_, w)| w);
    let close_w = action_w + if closable { 40.0 } else { 18.0 };
    let galley = ui.fonts_mut(|f| f.layout_job(job(&[Run(text, font(14.0, Weight::Medium), p.toast_ink)], (area.width() - 80.0 - 44.0 - close_w).clamp(120.0, 620.0))));
    let size = vec2(44.0 + galley.size().x + close_w, (galley.size().y + 18.0).max(38.0));
    let rect = Rect::from_min_size(pos2((area.center().x - size.x / 2.0).round(), area.bottom() - size.y), size);
    ui.interact(rect, ui.scope_id().with("pestaña"), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius { nw: 16, ne: 16, sw: 0, se: 0 }, p.toast_bg);
    let color = match kind {
        ToastKind::Normal => p.toast_action,
        ToastKind::Ok => p.toast_ok,
        ToastKind::Warn => p.toast_warn,
    };
    icon(ui.painter(), ic, Rect::from_center_size(pos2(rect.left() + 26.0, rect.center().y), vec2(16.0, 16.0)), color);
    ui.painter().galley(pos2(rect.left() + 44.0, rect.center().y - galley.size().y / 2.0), galley, p.toast_ink);
    let mut acted = false;
    if let Some((t, w)) = action {
        let end = rect.right() - if closable { 36.0 } else { 6.0 };
        let r = Rect::from_center_size(pos2(end - w / 2.0, rect.center().y), vec2(w - 8.0, 28.0));
        let resp = ui.interact(r, ui.scope_id().with("accion-pestaña"), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, CornerRadius::same(14), p.toast_action.gamma_multiply(0.2));
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, t, font(14.0, Weight::Semibold), p.toast_action);
        acted = resp.clicked();
    }
    if !closable {
        return (acted, false);
    }
    let x = Rect::from_center_size(pos2(rect.right() - 20.0, rect.center().y), vec2(28.0, 28.0));
    let resp = ui.interact(x, ui.scope_id().with("cerrar-pestaña"), Sense::click()).on_hover_text(tr("Cerrar", "Close"));
    if resp.hovered() {
        ui.painter().rect_filled(x, CornerRadius::same(14), p.toast_action.gamma_multiply(0.2));
    }
    icon(ui.painter(), Icon::X, Rect::from_center_size(x.center(), vec2(12.0, 12.0)), p.toast_ink);
    (acted, resp.clicked())
}

/// Tarjeta flotante con sombra (paneles, tarjetas de aviso).
pub fn card(ui: &Ui, p: &Palette, rect: Rect, radius: f32) {
    ui.painter().add(egui::epaint::Shadow { offset: [0, 14], blur: 36, spread: 0, color: p.shadow }.as_shape(rect, CornerRadius::same(radius as u8)));
    ui.painter().rect_filled(rect, CornerRadius::same(radius as u8), p.band);
}

// ---------------------------------------------------------------------------
// Ventana sin marco.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAction {
    Minimize,
    Maximize,
    Close,
}

/// Minimizar, maximizar y cerrar (46 x 44 cada uno), pegados a la derecha de `right`.
pub fn window_buttons(ui: &mut Ui, p: &Palette, right: f32, top: f32) -> Option<WindowAction> {
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let mut out = None;
    let items = [
        (Icon::Minus, WindowAction::Minimize),
        (if maximized { Icon::Restore } else { Icon::Square }, WindowAction::Maximize),
        (Icon::X, WindowAction::Close),
    ];
    for (i, (ic, action)) in items.into_iter().enumerate() {
        let r = Rect::from_min_size(pos2(right - 46.0 * (3 - i) as f32, top), vec2(46.0, 44.0));
        let resp = ui.interact(r, ui.scope_id().with(("ventana", i)), Sense::click());
        let (bg, fg) = if resp.hovered() && action == WindowAction::Close { (Color32::from_rgb(0xC4, 0x2B, 0x1C), Color32::WHITE) } else if resp.hovered() { (p.peer_slot, p.on_peer) } else { (Color32::TRANSPARENT, p.on_peer) };
        ui.painter().rect_filled(r, 0.0, bg);
        icon(ui.painter(), ic, Rect::from_center_size(r.center(), vec2(13.0, 13.0)), fg);
        if resp.clicked() {
            out = Some(action);
        }
    }
    out
}

pub fn apply_window_action(ctx: &egui::Context, a: WindowAction) {
    match a {
        WindowAction::Minimize => ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(true)),
        WindowAction::Maximize => {
            let m = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!m));
        }
        WindowAction::Close => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
    }
}

/// Arrastrar la ventana desde `rect` (doble clic: maximizar).
pub fn drag_area(ui: &mut Ui, rect: Rect) {
    let resp = ui.interact(rect, ui.scope_id().with("arrastre"), Sense::click_and_drag());
    if resp.drag_started_by(egui::PointerButton::Primary) {
        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
    }
    if resp.double_clicked() {
        apply_window_action(ui.ctx(), WindowAction::Maximize);
    }
}

/// Bordes para redimensionar la ventana sin marco (6 px).
pub fn resize_edges(ui: &mut Ui) {
    use egui::{CursorIcon, ResizeDirection as D};
    if ui.input(|i| i.viewport().maximized.unwrap_or(false) || i.viewport().fullscreen.unwrap_or(false)) {
        return;
    }
    let r = ui.ctx().content_rect();
    let e = 6.0;
    let zones = [
        (Rect::from_min_max(r.min, pos2(r.left() + e, r.top() + e)), D::NorthWest, CursorIcon::ResizeNorthWest),
        (Rect::from_min_max(pos2(r.right() - e, r.top()), pos2(r.right(), r.top() + e)), D::NorthEast, CursorIcon::ResizeNorthEast),
        (Rect::from_min_max(pos2(r.left(), r.bottom() - e), pos2(r.left() + e, r.bottom())), D::SouthWest, CursorIcon::ResizeSouthWest),
        (Rect::from_min_max(pos2(r.right() - e, r.bottom() - e), r.max), D::SouthEast, CursorIcon::ResizeSouthEast),
        (Rect::from_min_max(pos2(r.left() + e, r.top()), pos2(r.right() - e, r.top() + 4.0)), D::North, CursorIcon::ResizeVertical),
        (Rect::from_min_max(pos2(r.left() + e, r.bottom() - e), pos2(r.right() - e, r.bottom())), D::South, CursorIcon::ResizeVertical),
        (Rect::from_min_max(pos2(r.left(), r.top() + e), pos2(r.left() + e, r.bottom() - e)), D::West, CursorIcon::ResizeHorizontal),
        (Rect::from_min_max(pos2(r.right() - e, r.top() + e), pos2(r.right(), r.bottom() - e)), D::East, CursorIcon::ResizeHorizontal),
    ];
    for (i, (zone, dir, cursor)) in zones.into_iter().enumerate() {
        let resp = ui.interact(zone, ui.scope_id().with(("borde", i)), Sense::drag());
        if resp.hovered() || resp.dragged() {
            ui.ctx().set_cursor_icon(cursor);
        }
        if resp.drag_started() {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::BeginResize(dir));
        }
    }
}
