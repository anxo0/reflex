//! Retoques de la ventana que egui no ofrece en Wayland: qué trozo recoge los clics y las
//! esquinas redondeadas.

use std::sync::{Arc, Mutex};

use eframe::egui::{self, Rect, pos2, vec2};
use eframe::glow::{self, HasContext as _};
use wayland_client::backend::{Backend, ObjectId};
use wayland_client::protocol::{wl_compositor, wl_region, wl_registry, wl_surface};
use wayland_client::{Connection, Dispatch, Proxy as _, QueueHandle, delegate_noop};

#[derive(Default)]
struct Globals {
    compositor: Option<wl_compositor::WlCompositor>,
}

impl Dispatch<wl_registry::WlRegistry, ()> for Globals {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, version } = e
            && interface == wl_compositor::WlCompositor::interface().name
        {
            s.compositor = Some(r.bind(name, version.min(4), qh, ()));
        }
    }
}

delegate_noop!(Globals: ignore wl_compositor::WlCompositor);
delegate_noop!(Globals: ignore wl_region::WlRegion);

struct Window {
    /// Los demás solo la conocen de lejos: si se soltara, lo que se les pide no llegaría a salir.
    _conn: Connection,
    qh: QueueHandle<Globals>,
    compositor: wl_compositor::WlCompositor,
    surface: wl_surface::WlSurface,
    now: Option<[i32; 4]>,
}

fn open() -> Option<Window> {
    let (display, surface) = crate::input_capture::window()?;
    // La conexión y la ventana son las de la app, que no se cierran antes que ella.
    let conn = Connection::from_backend(unsafe { Backend::from_foreign_display(display as *mut _) });
    let id = unsafe { ObjectId::from_ptr(wl_surface::WlSurface::interface(), surface as *mut _) }.ok()?;
    let surface = wl_surface::WlSurface::from_id(&conn, id).ok()?;
    let mut queue = conn.new_event_queue::<Globals>();
    let qh = queue.handle();
    conn.display().get_registry(&qh, ());
    let mut g = Globals::default();
    queue.roundtrip(&mut g).ok()?;
    Some(Window { _conn: conn, qh, compositor: g.compositor?, surface, now: None })
}

/// Solo `area` recoge los clics; los demás pasan a lo que haya debajo. `None`, toda la
/// ventana. Vale desde la próxima vez que se pinte.
pub fn clicks_only_in(ctx: &egui::Context, area: Option<Rect>) {
    static WINDOW: Mutex<Option<Window>> = Mutex::new(None);
    let mut w = WINDOW.lock().unwrap();
    if w.is_none() {
        if area.is_none() {
            return;
        }
        *w = open();
    }
    let Some(w) = w.as_mut() else { return };
    let zoom = ctx.zoom_factor();
    let area = area.map(|r| [r.left() * zoom, r.top() * zoom, r.width() * zoom, r.height() * zoom].map(|v| v.round() as i32));
    if w.now == area {
        return;
    }
    w.now = area;
    match area {
        Some([x, y, width, height]) => {
            let region = w.compositor.create_region(&w.qh, ());
            region.add(x, y, width, height);
            w.surface.set_input_region(Some(&region));
            region.destroy();
        }
        None => w.surface.set_input_region(None),
    }
    ctx.request_repaint();
}

/// Borra las esquinas de la ventana, ya pintada, para que queden redondas. El escritorio
/// no las redondea en las ventanas sin su marco.
pub struct Corners {
    program: glow::Program,
    vao: glow::VertexArray,
}

const VERTEX: &str = "
const vec2 P[4] = vec2[4](vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0), vec2(1.0, 1.0));
out vec2 at;
void main() {
    at = P[gl_VertexID];
    gl_Position = vec4(at * 2.0 - 1.0, 0.0, 1.0);
}";

const FRAGMENT: &str = "
precision highp float;
in vec2 at;
out vec4 color;
uniform vec2 center;
uniform float radius;
void main() {
    float d = distance(at, center) * radius - radius;
    color = vec4(clamp(0.5 - d, 0.0, 1.0));
}";

impl Corners {
    pub fn new(gl: &glow::Context) -> Option<Arc<Self>> {
        let version = if gl.version().is_embedded { "#version 300 es\n" } else { "#version 330\n" };
        let r = unsafe { Self::build(gl, version) };
        r.map_err(|e| crate::logs::log(format!("Ventana: sin esquinas redondas ({e})"))).ok().map(Arc::new)
    }

    unsafe fn build(gl: &glow::Context, version: &str) -> Result<Self, String> {
        unsafe {
            let program = gl.create_program()?;
            for (kind, text) in [(glow::VERTEX_SHADER, VERTEX), (glow::FRAGMENT_SHADER, FRAGMENT)] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, &format!("{version}{text}"));
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    return Err(gl.get_shader_info_log(s));
                }
                gl.attach_shader(program, s);
                gl.delete_shader(s);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program));
            }
            Ok(Self { program, vao: gl.create_vertex_array()? })
        }
    }

    /// Encima de todo lo demás. `radius`, en puntos.
    pub fn cut(self: &Arc<Self>, ctx: &egui::Context, radius: f32) {
        let r = ctx.viewport_rect();
        let layer = ctx.layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("esquinas")));
        let size = vec2(radius, radius);
        // Dónde queda el centro de cada curva, con el cero abajo a la izquierda.
        let corners = [
            (r.left_top(), (1.0, 0.0)),
            (pos2(r.right() - radius, r.top()), (0.0, 0.0)),
            (pos2(r.left(), r.bottom() - radius), (1.0, 1.0)),
            (pos2(r.right() - radius, r.bottom() - radius), (0.0, 1.0)),
        ];
        for (at, center) in corners {
            let me = self.clone();
            let paint = eframe::egui_glow::CallbackFn::new(move |info, painter| unsafe { me.paint(painter.gl(), center, radius * info.pixels_per_point) });
            layer.add(egui::PaintCallback { rect: Rect::from_min_size(at, size), callback: Arc::new(paint) });
        }
    }

    unsafe fn paint(&self, gl: &glow::Context, center: (f32, f32), radius: f32) {
        unsafe {
            gl.use_program(Some(self.program));
            gl.bind_vertex_array(Some(self.vao));
            gl.uniform_2_f32(gl.get_uniform_location(self.program, "center").as_ref(), center.0, center.1);
            gl.uniform_1_f32(gl.get_uniform_location(self.program, "radius").as_ref(), radius);
            // Multiplica lo ya pintado, color y transparencia.
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ZERO, glow::SRC_ALPHA);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
        }
    }
}
