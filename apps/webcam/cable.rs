//! El móvil en uso, venga por wifi (`wifi.rs`) o por cable. Aquí está lo del cable: qué móviles hay enchufados, qué cámaras tienen y su vídeo, con el mismo servidor de scrcpy que
//! usa Reflex Mirror, en modo cámara (Android 12 o posterior). No hace falta instalar nada en el móvil.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, bail};

use crate::adb::Adb;
use crate::h264::{H264Decoder, VideoDecoder, best_decoder};
use crate::logs::log;
use crate::output::Output;
use crate::paths;
use crate::picture::{Aim, Picture, Pose};
use crate::protocol::{CODEC_H264, StreamHeader, parse_header};
use crate::web::{self, Got, News};
use crate::wifi::{self, Radar};

pub type Wake = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone, PartialEq, Debug)]
pub enum Ready {
    Yes,
    /// Falta aceptar la depuración USB en su pantalla.
    NotAccepted,
    /// Versión de Android, menor que 12.
    TooOld(String),
    /// Se está arrancando o no contesta.
    NotYet,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Phone {
    pub serial: String,
    /// Vacío si aún no nos deja preguntárselo.
    pub name: String,
    pub ready: Ready,
    /// La marca, el fabricante y el modelo. Vacío si aún no se saben.
    pub make: String,
}

impl Phone {
    pub fn wireless(&self) -> bool {
        self.serial.starts_with(WIFI)
    }
}

/// Así empieza el identificador de los móviles por wifi, para no confundirlos con un número de serie.
pub const WIFI: &str = "wifi:";
/// El que entra por la página, sin app. No se guarda: cada vez se escanea el QR.
pub const WEB: &str = "web";

#[derive(Clone, PartialEq, Debug)]
pub struct Lens {
    pub id: String,
    pub front: bool,
    pub fps: Vec<u32>,
    pub zoom: (f32, f32),
    pub sizes: Vec<(u32, u32)>,
}

/// Sin app, el zoom lo hace el PC recortando: así sirve cualquier navegador.
const WEB_ZOOM: (f32, f32) = (1.0, 5.0);

fn web_lens(front: bool) -> Lens {
    Lens { id: String::new(), front, fps: vec![30], zoom: WEB_ZOOM, sizes: Vec::new() }
}

/// Lo que se le pide a la cámara. Cambiar algo de aquí la vuelve a abrir (menos de un segundo).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Want {
    pub front: bool,
    pub height: u32,
    pub fps: u32,
}

/// La última imagen recibida.
#[derive(Default)]
pub struct Feed {
    last: Mutex<(u64, Option<Arc<Picture>>)>,
    arrived: Condvar,
    /// Se ha perdido el móvil: lo último que mandó ya no vale para enseñarlo.
    pub lost: AtomicBool,
}

impl Feed {
    pub fn put(&self, p: Picture) {
        let mut last = self.last.lock().unwrap();
        *last = (last.0 + 1, Some(Arc::new(p)));
        self.arrived.notify_all();
    }

    pub fn clear(&self) {
        let mut last = self.last.lock().unwrap();
        *last = (last.0 + 1, None);
        self.arrived.notify_all();
    }

    /// Despierta a quien espera, porque ha cambiado algo que no es la imagen.
    pub fn poke(&self) {
        let _hold = self.last.lock().unwrap();
        self.arrived.notify_all();
    }

    /// La última, en cuanto haya una distinta de `seen` o pase `wait`.
    pub fn next(&self, seen: u64, wait: Duration) -> (u64, Option<Arc<Picture>>) {
        let last = self.last.lock().unwrap();
        if last.0 != seen {
            return last.clone();
        }
        self.arrived.wait_timeout(last, wait).unwrap().0.clone()
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Status {
    Opening,
    Live,
    /// El cable se ha soltado.
    Unplugged,
    /// Sigue enchufado, pero se ha cortado: se está reintentando.
    Retrying,
    /// Se ha cerrado la app en el móvil, o ya no se encuentra.
    Gone,
}

pub struct State {
    pub status: Status,
    pub want: Want,
    pub lenses: Vec<Lens>,
    pub zoom: f32,
    pub torch: bool,
    pub battery: Option<u8>,
    /// Tamaño e imágenes por segundo que llegan de verdad.
    pub size: (usize, usize),
    pub fps: f32,
    /// El móvil ya no tiene guardado este PC: hay que preguntar otra vez.
    pub forgotten: bool,
    /// La marca, el fabricante y el modelo, si ya se saben.
    pub make: String,
    /// Sin app: lo que lleva el QR. Es secreto: no se apunta en ningún sitio.
    pub qr: Option<String>,
    /// Sin app: ya ha entrado alguien con el QR.
    pub entered: bool,
}

impl State {
    pub fn lens(&self) -> Option<&Lens> {
        self.lenses.iter().find(|l| l.front == self.want.front)
    }
}

/// Un móvil en uso. Al soltarlo se cierra su cámara.
pub struct Link {
    pub serial: String,
    pub name: String,
    shared: Arc<Shared>,
    thread: Option<std::thread::JoinHandle<()>>,
}

enum Via {
    Cable { adb: Adb, serial: String },
    Wifi { radar: Arc<Radar>, id: String, key: String },
    /// Sin app. El nombre es el de este PC.
    Web { pc: String },
}

struct Shared {
    via: Via,
    /// Por wifi: la conexión que ya está hecha, la primera vez.
    first: Mutex<Option<wifi::Open>>,
    writer: Mutex<Option<wifi::Writer>>,
    out: Arc<Output>,
    state: Mutex<State>,
    feed: Arc<Feed>,
    wake: Wake,
    stop: AtomicBool,
    /// Lo que hay abierto ahora: cerrarlo termina el vídeo y vuelve a empezar.
    open: Mutex<Vec<TcpStream>>,
    control: Mutex<Option<TcpStream>>,
    /// La tarjeta gráfica no ha sabido con este vídeo: se usa el procesador.
    by_hand: AtomicBool,
    /// Sin app: lo que hay que mandarle a la página.
    post: Mutex<Vec<serde_json::Value>>,
}

impl Link {
    pub fn cable(adb: Adb, phone: &Phone, want: Want, out: Arc<Output>, feed: Arc<Feed>, wake: Wake) -> Self {
        Self::start(Via::Cable { adb, serial: phone.serial.clone() }, None, phone, want, out, feed, wake)
    }

    /// `key` es la clave que tiene que tener el móvil.
    #[allow(clippy::too_many_arguments)]
    pub fn wifi(radar: Arc<Radar>, key: String, open: Option<wifi::Open>, phone: &Phone, want: Want, out: Arc<Output>, feed: Arc<Feed>, wake: Wake) -> Self {
        let id = phone.serial.trim_start_matches(WIFI).to_string();
        Self::start(Via::Wifi { radar, id, key }, open, phone, want, out, feed, wake)
    }

    /// Enseña un QR y espera a que entre un móvil sin app.
    pub fn web(pc: String, name: &str, want: Want, out: Arc<Output>, feed: Arc<Feed>, wake: Wake) -> Self {
        let phone = Phone { serial: WEB.into(), name: name.into(), ready: Ready::Yes, make: String::new() };
        Self::start(Via::Web { pc }, None, &phone, want, out, feed, wake)
    }

    pub fn is_web(&self) -> bool {
        matches!(self.shared.via, Via::Web { .. })
    }

    /// Deja de esperar al móvil que se ha parado y vuelve a enseñar el QR.
    pub fn show_qr(&self) {
        self.shared.feed.clear(); // lo último que mandó no puede volver a salir
        self.shared.set(Status::Opening);
    }

    fn start(via: Via, open: Option<wifi::Open>, phone: &Phone, want: Want, out: Arc<Output>, feed: Arc<Feed>, wake: Wake) -> Self {
        out.turn.store(0, Relaxed);
        let state = State { status: Status::Opening, want, lenses: Vec::new(), zoom: 1.0, torch: false, battery: None, size: (0, 0), fps: 0.0, forgotten: false, make: phone.make.clone(), qr: None, entered: false };
        let shared = Arc::new(Shared {
            via,
            first: Mutex::new(open),
            writer: Mutex::default(),
            out,
            state: Mutex::new(state),
            feed,
            wake,
            stop: AtomicBool::new(false),
            open: Mutex::default(),
            control: Mutex::default(),
            by_hand: AtomicBool::new(false),
            post: Mutex::default(),
        });
        let s = shared.clone();
        let thread = std::thread::Builder::new().name("movil".into()).spawn(move || s.run()).expect("no se pudo crear el hilo del móvil");
        let s = shared.clone();
        std::thread::Builder::new().name("avisos".into()).spawn(move || s.keep_told()).expect("no se pudo crear el hilo de los avisos");
        Self { serial: phone.serial.clone(), name: phone.name.clone(), shared, thread: Some(thread) }
    }

    pub fn read<T>(&self, f: impl FnOnce(&State) -> T) -> T {
        f(&self.shared.state.lock().unwrap())
    }

    pub fn change(&self, want: Want) {
        {
            let mut state = self.shared.state.lock().unwrap();
            if state.want == want {
                return;
            }
            if state.want.front != want.front {
                (state.zoom, state.torch) = (1.0, false);
            }
            state.want = want;
        }
        self.shared.reopen();
    }

    pub fn torch(&self, on: bool) {
        self.shared.state.lock().unwrap().torch = on;
        if self.shared.wireless() {
            return self.shared.adjust();
        }
        self.shared.send(&[18, u8::from(on)]);
    }

    /// Lo que se enseña y el zoom que tiene que poner el móvil.
    pub fn aim(&self, mut aim: Aim, phone: f32) {
        if self.is_web() {
            return self.shared.crop(aim);
        }
        if self.shared.wireless() {
            return self.shared.aim(aim, phone);
        }
        self.zoom(phone);
        aim.phone = self.read(|s| s.zoom);
        self.shared.out.set_aim(aim);
    }

    /// Lleva el zoom lo más cerca posible de `to`. El móvil solo entiende «un paso más» y «un paso menos».
    pub fn zoom(&self, to: f32) {
        if self.shared.wireless() {
            return self.shared.aim(Aim { zoom: to, ..Aim::default() }, to);
        }
        let (up, steps) = {
            let mut state = self.shared.state.lock().unwrap();
            let Some(range) = state.lens().map(|l| l.zoom) else { return };
            let (steps, reached) = zoom_steps(state.zoom, to, range);
            let up = to > state.zoom;
            state.zoom = reached;
            (up, steps)
        };
        if steps > 0 {
            self.shared.send(&vec![if up { 19 } else { 20 }; steps]);
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.shared.stop.store(true, Relaxed);
        self.shared.close();
        self.shared.tell(wifi::pc::BYE, &[]); // la conexión la cierra el móvil al recibirlo
        *self.shared.writer.lock().unwrap() = None;
        if self.is_web() {
            // Un momento, para que le dé tiempo a despedirse del móvil aunque se esté cerrando la app.
            let _ = self.thread.take().map(|t| t.join());
        }
        self.shared.feed.clear();
        self.shared.feed.lost.store(false, Relaxed);
    }
}

/// Paso de zoom del servidor de scrcpy.
pub const STEP: f32 = 1.0 + 1.0 / 16.0;

/// Cuántos pasos hay de `from` a `to` y dónde se acaba. scrcpy va siempre a la siguiente potencia de [`STEP`], y en los
/// extremos se queda en el límite de la cámara.
fn zoom_steps(from: f32, to: f32, (low, high): (f32, f32)) -> (usize, f32) {
    let to = to.clamp(low, high);
    let up = to > from;
    let (mut at, mut steps) = (from, 0);
    while steps < 200 {
        let power = at.ln() / STEP.ln();
        let next = if up { (power + 1e-3).floor() + 1.0 } else { (power - 1e-3).ceil() - 1.0 };
        let next = STEP.powf(next).clamp(low, high);
        if (next - to).abs() >= (at - to).abs() {
            break;
        }
        (at, steps) = (next, steps + 1);
    }
    (steps, at)
}

/// Cuánto retraso se ha acumulado desde que se abrió la cámara. El reloj del móvil y el del PC no coinciden, así que se
/// compara con la imagen que menos ha tardado.
#[derive(Default)]
struct Delay {
    best: Option<(i64, Duration)>,
}

impl Delay {
    fn of(&mut self, now: Duration, taken: Duration) -> Duration {
        let took = now.as_micros() as i64 - taken.as_micros() as i64;
        // Los dos relojes se separan un poco con las horas: 100 millonésimas de margen.
        let best = self.best.map_or(took, |(best, at)| took.min(best + (now.saturating_sub(at).as_micros() / 10_000) as i64));
        self.best = Some((best, now));
        Duration::from_micros((took - best) as u64)
    }
}

/// Algunos móviles (realme) anuncian el perfil Baseline completo, y las tarjetas gráficas lo rechazan por cosas que
/// ningún móvil usa. Se marca como Baseline restringido, que es lo que mandan de verdad.
fn plain_baseline(config: &mut [u8]) {
    if let Some(at) = config.windows(5).position(|b| b[..3] == [0, 0, 1] && b[3] & 0x1f == 7 && b[4] == 66)
        && let Some(limits) = config.get_mut(at + 5)
    {
        *limits |= 0x40;
    }
}

/// Ya ha llegado algo más por leer.
#[cfg(target_os = "linux")]
fn waiting(s: &TcpStream) -> bool {
    use std::os::fd::AsRawFd;
    let mut bytes: libc::c_int = 0;
    // SAFETY: el socket está abierto mientras dure `s`, y `bytes` es nuestro.
    unsafe { libc::ioctl(s.as_raw_fd(), libc::FIONREAD, &mut bytes) == 0 && bytes > 0 }
}

/// Ya ha llegado algo más por leer.
#[cfg(windows)]
fn waiting(s: &TcpStream) -> bool {
    use std::os::windows::io::AsRawSocket;
    use windows_sys::Win32::Networking::WinSock::{FIONREAD, ioctlsocket};
    // Sin tocar el modo del socket, que por wifi lo comparte quien escribe.
    let mut bytes = 0u32;
    // SAFETY: el socket está abierto mientras dure `s`, y `bytes` es nuestro.
    unsafe { ioctlsocket(s.as_raw_socket() as usize, FIONREAD, &mut bytes) == 0 && bytes > 0 }
}

impl Shared {
    fn wireless(&self) -> bool {
        matches!(self.via, Via::Wifi { .. })
    }

    fn tell(&self, kind: u8, payload: &[u8]) {
        if let Some(w) = self.writer.lock().unwrap().as_mut() {
            // A medias no vale: lo siguiente ya no se entendería.
            if w.send(kind, payload).is_err() {
                w.shut();
            }
        }
    }

    /// Ha cambiado la cámara o la calidad. Por wifi se pide sin cortar; por cable hay que volver a empezar.
    fn reopen(&self) {
        match self.via {
            Via::Wifi { .. } => self.ask_camera(),
            Via::Web { .. } => {
                let front = self.state.lock().unwrap().want.front;
                self.post.lock().unwrap().push(serde_json::json!({ "set": { "front": front } }));
            }
            Via::Cable { .. } => self.close(),
        }
    }

    fn ask_camera(&self) {
        let order = {
            let state = self.state.lock().unwrap();
            let Some(lens) = state.lens() else { return };
            let (w, h) = size_for(lens, state.want.height);
            let fps = if state.want.fps == 60 && lens.fps.contains(&60) { 60 } else { 30 };
            let aim = self.shown(&state);
            serde_json::json!({ "camera": lens.id, "w": w, "h": h, "fps": fps, "bitrate": bitrate(h, fps), "zoom": state.zoom, "torch": state.torch, "shown": aim.zoom, "x": aim.at.0, "y": aim.at.1 })
        };
        self.tell(wifi::pc::OPEN, order.to_string().as_bytes());
    }

    fn adjust(&self) {
        let order = {
            let state = self.state.lock().unwrap();
            let aim = self.shown(&state);
            serde_json::json!({ "zoom": state.zoom, "torch": state.torch, "shown": aim.zoom, "x": aim.at.0, "y": aim.at.1 })
        };
        self.tell(wifi::pc::SET, order.to_string().as_bytes());
    }

    /// Lo que se está enseñando. Con la imagen movida, el móvil abre el zoom para dejar sitio y el resto lo recorta el PC:
    /// el zoom que cuenta es el de lo que se ve, no el que tiene puesto el móvil.
    fn shown(&self, state: &State) -> Aim {
        Some(self.out.aim()).filter(|a| a.moved).unwrap_or(Aim { zoom: state.zoom, phone: state.zoom, ..Aim::default() })
    }

    /// Zoom sin app: el móvil manda la imagen entera y aquí se enseña un trozo.
    fn crop(&self, mut aim: Aim) {
        aim.zoom = aim.zoom.clamp(WEB_ZOOM.0, WEB_ZOOM.1);
        aim.phone = 1.0;
        aim.moved = aim.zoom > 1.0;
        aim.go(aim.at.0, aim.at.1);
        self.state.lock().unwrap().zoom = aim.zoom;
        self.out.set_aim(aim);
        self.feed.poke();
    }

    /// Lo que cuenta o pide la página.
    fn hear_page(&self, said: &serde_json::Value) {
        if let Some(front) = said["front"].as_bool() {
            // Ya la ha cambiado, o la que tenía si no ha podido.
            let mut state = self.state.lock().unwrap();
            let other = state.want.front != front;
            state.want.front = front;
            state.lenses = vec![web_lens(false), web_lens(true)];
            drop(state);
            if other {
                self.crop(Aim::default());
            }
        }
        let wish = &said["wish"];
        if let Some(on) = wish["covered"].as_bool() {
            self.out.covered.store(on, Relaxed);
        }
        if let Some(to) = wish["zoom"].as_f64().filter(|z| z.is_finite()) {
            self.crop(Aim { zoom: to as f32, ..self.out.aim() });
        }
        if let Some(on) = wish["mirror"].as_bool() {
            self.out.set_pose(Pose { mirror: on, ..self.out.pose() });
        }
        if wish["turn"] == true {
            let pose = self.out.pose();
            self.out.set_pose(Pose { quarters: (pose.quarters + 1) % 4, ..pose });
        }
        self.feed.poke();
    }

    /// La página enseña lo mismo que el PC. Nunca se adelanta: solo dice «tapada» cuando ya lo está.
    fn tell_page(&self) {
        // Se repite cada segundo por si acaba de entrar otro móvil.
        let (mut before, mut told) = (None, Instant::now());
        while !self.stop.load(Relaxed) {
            if !self.state.lock().unwrap().entered {
                before = None;
            } else {
                let seen = self.out.seen.lock().unwrap().clone();
                let aim = self.out.aim();
                // Dónde está el trozo, tal como lo ve el móvil en su pantalla.
                let (x, y) = (0..self.out.turn.load(Relaxed) % 4).fold(aim.at, |(x, y), _| (-y, x));
                let now = serde_json::json!({ "status": {
                    "covered": self.out.covered.load(Relaxed), "seen": seen.is_some(), "by": seen.and_then(|s| s.by),
                    "zoom": aim.zoom, "x": x, "y": y, "mirror": self.out.pose().mirror, "turned": self.out.turned(),
                } });
                if before.as_ref() != Some(&now) || told.elapsed() > Duration::from_secs(1) {
                    self.post.lock().unwrap().push(now.clone());
                    (before, told) = (Some(now), Instant::now());
                }
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    /// Por wifi: el móvil recibe a la vez su zoom y lo que se enseña, para que su pantalla no dé saltos.
    fn aim(&self, mut aim: Aim, phone: f32) {
        {
            let mut state = self.state.lock().unwrap();
            let Some((low, high)) = state.lens().map(|l| l.zoom) else { return };
            let phone = phone.clamp(low, high);
            if !aim.moved {
                aim.zoom = phone;
            }
            aim.phone = phone;
            if state.zoom == phone && self.out.aim() == aim {
                return;
            }
            state.zoom = phone;
        }
        self.out.set_aim(aim);
        self.adjust();
    }

    fn close(&self) {
        *self.control.lock().unwrap() = None;
        for s in self.open.lock().unwrap().drain(..) {
            let _ = s.shutdown(Shutdown::Both);
        }
    }

    fn send(&self, message: &[u8]) {
        if let Some(control) = self.control.lock().unwrap().as_mut() {
            let _ = control.write_all(message);
        }
    }

    fn set(&self, status: Status) {
        let mut state = self.state.lock().unwrap();
        if state.status != status {
            state.status = status;
            drop(state);
            self.feed.lost.store(matches!(status, Status::Unplugged | Status::Retrying), Relaxed);
            self.feed.poke();
            (self.wake)();
        }
    }

    fn sleep(&self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while !self.stop.load(Relaxed) && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    fn run(&self) {
        match &self.via {
            Via::Cable { adb, serial } => self.run_cable(adb, serial),
            Via::Wifi { radar, id, key } => self.run_wifi(radar, id, key),
            Via::Web { pc } => self.run_web(pc),
        }
    }

    fn run_web(&self, pc: &str) {
        while !self.stop.load(Relaxed) {
            let mut player: Option<Player> = None;
            let ended = web::place().and_then(|(page, ip)| web::serve(&page, pc, ip, web::FRESH, false, &self.stop, &self.post, |news| self.hear_web(news, &mut player)));
            {
                let mut state = self.state.lock().unwrap();
                (state.qr, state.entered) = (None, false);
            }
            if let Err(e) = ended {
                log(format!("No se puede esperar a un móvil sin app: {e:#}"));
                if self.state.lock().unwrap().status == Status::Live {
                    self.set(Status::Retrying);
                }
                (self.wake)();
                self.sleep(2000);
            }
        }
    }

    fn hear_web(&self, news: News, player: &mut Option<Player>) -> Got {
        if self.stop.load(Relaxed) {
            return Got::Shown;
        }
        match news {
            News::Qr(link) => self.state.lock().unwrap().qr = Some(link),
            News::Welcome(_) => {
                log("Ha entrado un móvil sin app");
                *player = None;
                self.out.turn.store(0, Relaxed);
                self.post.lock().unwrap().clear();
                let mut state = self.state.lock().unwrap();
                state.entered = true;
                (state.want.front, state.lenses) = (false, vec![web_lens(false)]);
            }
            News::Said(said) => self.hear_page(said),
            News::Refused(_) => log("Un móvil sin app ha llegado con un QR que ya no vale"),
            News::Gone => {
                self.state.lock().unwrap().entered = false;
                if self.state.lock().unwrap().status == Status::Live {
                    self.set(Status::Retrying);
                }
            }
            News::Video { data, at, whole, turn, more } => {
                if player.is_none() {
                    *player = Player::new(self.by_hand.load(Relaxed)).map_err(|e| log(format!("No se puede ver el vídeo: {e:#}"))).ok();
                }
                let Some(p) = player else { return Got::Lost };
                if self.out.turn.swap(turn, Relaxed) != turn {
                    (self.wake)();
                }
                return match p.show(self, data, at, more) {
                    Ok(true) if whole => Got::Shown,
                    Ok(_) => Got::Lost,
                    Err(e) => {
                        log(format!("{e:#}"));
                        *player = None;
                        Got::Lost
                    }
                };
            }
        }
        (self.wake)();
        Got::Shown
    }

    fn run_wifi(&self, radar: &Radar, id: &str, key: &str) {
        let mut open = self.first.lock().unwrap().take();
        let mut searching = Instant::now();
        while !self.stop.load(Relaxed) {
            let done = match open.take() {
                Some(open) => self.session_wifi(open),
                None => match radar.find(id) {
                    Some(near) => wifi::open(&radar.me, &radar.pc, near.addr, |k| k == key).and_then(|mut open| {
                        if open.key != key {
                            bail!("no es el móvil guardado");
                        }
                        if !open.hello.known {
                            self.state.lock().unwrap().forgotten = true;
                            self.set(Status::Gone);
                            bail!("el móvil ha olvidado este PC");
                        }
                        open.writer.send(wifi::pc::ANSWER, &[1])?;
                        self.session_wifi(open)
                    }),
                    None => {
                        // Al empezar no se espera para siempre; si se ha cortado a mitad, sí.
                        if self.state.lock().unwrap().status == Status::Opening && searching.elapsed() > Duration::from_secs(12) {
                            self.set(Status::Gone);
                        }
                        self.sleep(200);
                        continue;
                    }
                },
            };
            *self.writer.lock().unwrap() = None;
            if self.stop.load(Relaxed) {
                return;
            }
            match done {
                Ok(()) => self.set(Status::Gone),
                Err(e) => log(format!("Conexión por wifi cortada: {e:#}")),
            }
            let status = self.state.lock().unwrap().status;
            match status {
                Status::Gone => return,
                Status::Opening => {}
                _ => self.set(Status::Retrying),
            }
            searching = Instant::now();
            self.sleep(500);
        }
    }

    /// Recibe hasta que se corta. `Ok` si el móvil se ha despedido.
    fn session_wifi(&self, open: wifi::Open) -> Result<()> {
        let wifi::Open { mut reader, writer, hello, .. } = open;
        {
            let mut state = self.state.lock().unwrap();
            state.lenses = hello.cameras.iter().map(|c| Lens { id: c.id.clone(), front: c.front, fps: c.fps.clone(), zoom: c.zoom, sizes: c.sizes.clone() }).collect();
            if !hello.make.is_empty() {
                state.make = hello.make();
            }
            if state.lens().is_none() {
                state.want.front = !state.want.front;
            }
            if state.lens().is_none() {
                bail!("el móvil no ha dado ninguna cámara");
            }
        }
        *self.writer.lock().unwrap() = Some(writer);
        self.ask_camera();
        let (mut player, mut config): (Option<Player>, Vec<u8>) = (None, Vec::new());
        loop {
            let (kind, body) = reader.read()?;
            if self.stop.load(Relaxed) {
                continue; // solo se espera a que el móvil cierre
            }
            match kind {
                wifi::phone::CONFIG => {
                    config = body;
                    plain_baseline(&mut config);
                    player = Some(Player::new(self.by_hand.load(Relaxed))?);
                }
                wifi::phone::VIDEO if body.len() > 9 => {
                    let Some(player) = &mut player else { continue };
                    let pts = u64::from_be_bytes(body[..8].try_into().unwrap());
                    let packet = [&std::mem::take(&mut config)[..], &body[9..]].concat();
                    player.show(self, &packet, Duration::from_micros(pts), || waiting(reader.stream()))?;
                }
                wifi::phone::BATTERY if body.len() == 1 => {
                    self.state.lock().unwrap().battery = Some(body[0].min(100));
                    (self.wake)();
                }
                wifi::phone::TURN if body.len() == 1 => {
                    self.out.turn.store(body[0] % 4, Relaxed);
                    self.feed.poke();
                    (self.wake)();
                }
                wifi::phone::WISH => self.grant(serde_json::from_slice(&body).unwrap_or_default()),
                wifi::phone::TROUBLE => {
                    log(format!("El móvil no puede abrir la cámara: {}", wifi::tidy(&String::from_utf8_lossy(&body))));
                    self.set(Status::Retrying);
                }
                wifi::phone::BYE => return Ok(()),
                _ => {}
            }
        }
    }

    /// Lo que se ha tocado en el móvil.
    fn grant(&self, wish: wifi::Wish) {
        if let Some(on) = wish.covered {
            self.out.covered.store(on, Relaxed);
            self.feed.poke();
        }
        if let Some(front) = wish.front {
            let changed = {
                let mut state = self.state.lock().unwrap();
                let changed = state.want.front != front && state.lenses.iter().any(|l| l.front == front);
                if changed {
                    state.want.front = front;
                    (state.zoom, state.torch) = (1.0, false);
                }
                changed
            };
            if changed {
                self.out.set_aim(Aim::default());
                self.ask_camera();
            }
        }
        if let Some(to) = wish.zoom.filter(|z| z.is_finite()) {
            self.aim(Aim { zoom: to, ..Aim::default() }, to);
        }
        (self.wake)();
    }

    /// Por wifi, el móvil enseña lo mismo que el PC: quién mira, si está tapada y qué cámara va. Por cable, la batería.
    fn keep_told(&self) {
        let Via::Cable { adb, serial } = &self.via else {
            if !self.wireless() {
                return self.tell_page();
            }
            let (mut before, mut pinged) = (String::new(), Instant::now());
            while !self.stop.load(Relaxed) {
                if self.writer.lock().unwrap().is_none() {
                    before.clear(); // al volver a conectar se cuenta todo otra vez
                } else {
                    let seen = self.out.seen.lock().unwrap().clone();
                    let covered = self.out.covered.load(Relaxed);
                    let now = {
                        let state = self.state.lock().unwrap();
                        // Los segundos solo se mandan al empezar: el móvil sigue contando.
                        serde_json::json!({ "covered": covered, "seen": seen.is_some(), "by": seen.as_ref().and_then(|s| s.by.clone()), "front": state.want.front, "zoom": self.shown(&state).zoom })
                    }
                    .to_string();
                    if now != before {
                        let mut full: serde_json::Value = serde_json::from_str(&now).unwrap();
                        full["seconds"] = seen.map_or(0, |s| s.since.elapsed().as_secs()).into();
                        self.tell(wifi::pc::STATUS, full.to_string().as_bytes());
                        before = now;
                    }
                    if pinged.elapsed() > Duration::from_secs(1) {
                        pinged = Instant::now();
                        self.tell(wifi::pc::PING, &[]);
                    }
                }
                std::thread::sleep(Duration::from_millis(150));
            }
            return;
        };
        while !self.stop.load(Relaxed) {
            if let Ok(out) = adb.shell(serial, "dumpsys battery") {
                self.state.lock().unwrap().battery = parse_battery(&out);
                (self.wake)();
            }
            self.sleep(30_000);
        }
    }

    fn run_cable(&self, adb: &Adb, serial: &str) {
        let plugged = || adb.devices().is_ok_and(|all| all.iter().any(|d| d.serial == serial && d.state == "device"));
        let mut failures = 0;
        while !self.stop.load(Relaxed) {
            let want = self.state.lock().unwrap().want;
            let mut child = None;
            let mut port = None;
            let ended = self.session(adb, serial, want, &mut child, &mut port);
            self.close();
            if let Some(mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
            if let Some(port) = port {
                adb.forward_remove(serial, port);
            }
            if self.stop.load(Relaxed) {
                return;
            }
            if self.state.lock().unwrap().want != want {
                failures = 0;
                continue; // se ha cambiado la calidad o la cámara: se abre otra vez
            }
            if let Err(e) = ended {
                log(format!("Cámara del móvil cortada: {e:#}"));
            }
            while !self.stop.load(Relaxed) && !plugged() {
                self.set(Status::Unplugged);
                failures = 0;
                self.sleep(700);
            }
            self.set(Status::Retrying);
            failures += 1;
            self.sleep(500 * failures.min(6));
        }
    }

    fn session(&self, adb: &Adb, serial: &str, want: Want, child: &mut Option<Child>, port: &mut Option<u16>) -> Result<()> {
        if self.state.lock().unwrap().lenses.is_empty() {
            adb.push(serial, &paths::server_path(), paths::DEVICE_SERVER_PATH)?;
            let out = adb.shell(serial, &format!("{} list_cameras=true list_camera_sizes=true 2>&1", server()))?;
            let lenses = parse_lenses(&out);
            log(format!("Cámaras del móvil: {lenses:?}"));
            if lenses.is_empty() {
                bail!("el móvil no ha dado ninguna cámara: {}", out.trim());
            }
            let mut state = self.state.lock().unwrap();
            state.lenses = lenses;
        }
        let (args, scid) = {
            let state = self.state.lock().unwrap();
            let lens = state.lens().context("el móvil no tiene esa cámara")?;
            let scid = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.subsec_nanos() ^ d.as_secs() as u32) & 0x7fff_ffff;
            (camera_args(scid, want, lens, &state), scid)
        };
        adb.push(serial, &paths::server_path(), paths::DEVICE_SERVER_PATH)?; // cada vez: se borra solo al acabar
        let free = adb.forward_auto(serial, &format!("localabstract:scrcpy_{scid:08x}"))?;
        *port = Some(free);
        log(format!("Cámara: {args}"));
        let mut server = adb.command().args(["-s", serial, "shell", &args]).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().context("no se pudo abrir la cámara del móvil")?;
        let pipes: [Option<Box<dyn Read + Send>>; 2] = [server.stdout.take().map(|p| Box::new(p) as _), server.stderr.take().map(|p| Box::new(p) as _)];
        for pipe in pipes.into_iter().flatten() {
            std::thread::spawn(move || BufReader::new(pipe).lines().map_while(Result::ok).filter(|l| !l.trim().is_empty()).for_each(|l| log(format!("[móvil] {l}"))));
        }
        *child = Some(server);

        let video = self.first_socket(free, child.as_mut().unwrap())?;
        let control = TcpStream::connect(("127.0.0.1", free)).context("no se pudo abrir el canal de control")?;
        control.set_nodelay(true)?;
        {
            // Si justo se ha pedido parar o cambiar, `close` ya no lo vería.
            let mut open = self.open.lock().unwrap();
            if self.stop.load(Relaxed) || self.state.lock().unwrap().want != want {
                return Ok(());
            }
            open.push(video.try_clone()?);
            open.push(control.try_clone()?);
        }
        *self.control.lock().unwrap() = Some(control);
        self.play(video)
    }

    /// adb acepta la conexión antes de que el servidor escuche. El servidor manda un byte cuando está de verdad.
    fn first_socket(&self, port: u16, server: &mut Child) -> Result<TcpStream> {
        for _ in 0..100 {
            if self.stop.load(Relaxed) {
                bail!("cancelado");
            }
            if let Ok(Some(end)) = server.try_wait() {
                bail!("la cámara del móvil no se ha abierto ({end})");
            }
            if let Ok(mut s) = TcpStream::connect(("127.0.0.1", port)) {
                s.set_read_timeout(Some(Duration::from_secs(2)))?;
                if let Ok(1) = s.read(&mut [0]) {
                    s.set_read_timeout(None)?;
                    return Ok(s);
                }
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        bail!("la cámara del móvil no contesta")
    }

    /// Recibe el vídeo hasta que se corta.
    fn play(&self, mut s: TcpStream) -> Result<()> {
        s.set_nodelay(true)?;
        s.read_exact(&mut [0; 64]).context("no llegó el nombre del móvil")?;
        let mut codec = [0; 4];
        s.read_exact(&mut codec).context("no llegó la cabecera del vídeo")?;
        if u32::from_be_bytes(codec) != CODEC_H264 {
            bail!("el móvil no ha podido abrir la cámara");
        }
        let mut player = Player::new(self.by_hand.load(Relaxed))?;
        let (mut header, mut packet) = ([0; 12], Vec::new());
        loop {
            s.read_exact(&mut header)?;
            let StreamHeader::Packet { pts, config, size, .. } = parse_header(&header) else { continue };
            // Los parámetros del vídeo van delante de la imagen siguiente: OpenH264 no los coge solos.
            let start = packet.len();
            if start + size as usize > 32 << 20 {
                bail!("paquete de vídeo imposible");
            }
            packet.resize(start + size as usize, 0);
            s.read_exact(&mut packet[start..])?;
            if config {
                plain_baseline(&mut packet[start..]);
                continue;
            }
            player.show(self, &packet, Duration::from_micros(pts), || waiting(&s))?;
            packet.clear();
        }
    }
}

/// Descodifica lo que llega y lo entrega, venga de donde venga.
struct Player {
    decoder: Box<dyn VideoDecoder>,
    delay: Delay,
    blank: u32,
    started: Instant,
    told: Option<Instant>,
    since: Instant,
    count: u32,
}

impl Player {
    fn new(by_hand: bool) -> Result<Self> {
        // Con el procesador, si el PC va justo se acumulan imágenes y todo se ve con retraso.
        let decoder: Box<dyn VideoDecoder> = if by_hand || cfg!(target_os = "linux") { Box::new(H264Decoder::without_delay()?) } else { best_decoder()? };
        log(format!("Vídeo de la cámara: {}", decoder.name()));
        let now = Instant::now();
        Ok(Self { decoder, delay: Delay::default(), blank: 0, started: now, told: None, since: now, count: 0 })
    }

    /// `more` dice si ya ha llegado otra detrás. `false` si de esta no ha salido imagen.
    fn show(&mut self, to: &Shared, packet: &[u8], taken: Duration, more: impl Fn() -> bool) -> Result<bool> {
        let Some(frame) = self.decoder.decode(packet).1 else {
            self.blank += 1;
            if self.blank == 60 && !to.by_hand.swap(true, Relaxed) {
                bail!("el descodificador no saca imagen, se prueba con el procesador");
            }
            return Ok(false);
        };
        self.blank = 0;
        let size = (frame.width & !1, frame.height & !1);
        let late = self.delay.of(self.started.elapsed(), taken);
        if late > Duration::from_millis(300) && self.told.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            self.told = Some(Instant::now());
            log(format!("La cámara va con {} ms de retraso", late.as_millis()));
        }
        // Si se ha quedado atrás y ya hay otra esperando, esta no se enseña: así se pone al día.
        if late < Duration::from_millis(100) || !more() {
            to.feed.put(Picture::copy(&frame));
        }
        self.count += 1;
        let time = self.since.elapsed();
        if self.count == 1 || time >= Duration::from_secs(1) {
            let mut state = to.state.lock().unwrap();
            state.size = size;
            if time >= Duration::from_secs(1) {
                state.fps = self.count as f32 / time.as_secs_f32();
                (self.since, self.count) = (Instant::now(), 0);
            }
        }
        to.set(Status::Live);
        Ok(true)
    }
}

/// 1080p a 60 con 16 Mbps: por USB y por un wifi normal sobra, y al decodificador le da tiempo.
fn bitrate(height: u32, fps: u32) -> u32 {
    if height > 720 { fps * 16 / 60 } else { fps * 10 / 60 }.max(6) * 1_000_000
}

fn server() -> String {
    format!("CLASSPATH={} app_process / com.genymobile.scrcpy.Server {}", paths::DEVICE_SERVER_PATH, paths::SCRCPY_VERSION)
}

fn camera_args(scid: u32, want: Want, lens: &Lens, state: &State) -> String {
    let (w, h) = size_for(lens, want.height);
    let fps = if want.fps == 60 && lens.fps.contains(&60) { 60 } else { 30 };
    let mut args = format!(
        "{} scid={scid:08x} log_level=info tunnel_forward=true video_codec=h264 audio=false video_source=camera camera_id={} camera_size={w}x{h} camera_fps={fps} video_bit_rate={} stay_awake=true power_off_on_close=false clipboard_autosync=false",
        server(),
        lens.id,
        bitrate(h, fps),
    );
    if (state.zoom - 1.0).abs() > 0.01 {
        args += &format!(" camera_zoom={:.3}", state.zoom);
    }
    if state.torch {
        args += " camera_torch=true";
    }
    args
}

/// El tamaño 16:9 de la altura pedida, o el más parecido que tenga la cámara.
fn size_for(lens: &Lens, height: u32) -> (u32, u32) {
    let wanted = (height * 16 / 9, height);
    if lens.sizes.is_empty() || lens.sizes.contains(&wanted) {
        return wanted;
    }
    let off = |&(w, h): &(u32, u32)| (h > 1088, (w * 9).abs_diff(h * 16) * 4 / h.max(1), h.abs_diff(height));
    *lens.sizes.iter().min_by_key(|s| off(s)).unwrap()
}

/// `    --camera-id=0    (back, 4032x3024, fps={15, 30, 60}, zoom-range=[0.6, 10])` y, debajo, `        - 1920x1080`.
/// Los tamaños de cámara lenta van en otro bloque, que no vale para vídeo normal.
fn parse_lenses(out: &str) -> Vec<Lens> {
    let mut lenses: Vec<Lens> = Vec::new();
    let mut slow_motion = false;
    for line in out.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("--camera-id=") {
            slow_motion = false;
            let Some((id, about)) = rest.split_once('(') else { continue };
            let inside = |open: &str, close: char| about.split_once(open).and_then(|(_, r)| r.split_once(close)).map(|(r, _)| r);
            let fps = inside("fps={", '}').unwrap_or("30").split(',').filter_map(|n| n.trim().parse().ok()).collect();
            // Con el móvil en español el número puede venir como «0,6».
            let zoom: Vec<f32> = inside("zoom-range=[", ']').unwrap_or_default().split(", ").filter_map(|n| n.trim().replace(',', ".").parse().ok()).collect();
            let zoom = if let [low, high] = zoom[..] { (low, high) } else { (1.0, 1.0) };
            if !about.starts_with("external") {
                lenses.push(Lens { id: id.trim().into(), front: about.starts_with("front"), fps, zoom, sizes: Vec::new() });
            }
        } else if line.starts_with("High speed") {
            slow_motion = true;
        } else if let (Some(size), Some(lens), false) = (line.strip_prefix("- "), lenses.last_mut(), slow_motion)
            && let Some((w, h)) = size.split_once('x')
            && let (Ok(w), Ok(h)) = (w.parse(), h.split_whitespace().next().unwrap_or(h).parse())
        {
            lens.sizes.push((w, h));
        }
    }
    lenses
}

fn parse_battery(out: &str) -> Option<u8> {
    out.lines().find_map(|l| l.trim().strip_prefix("level: ")).and_then(|n| n.trim().parse().ok()).filter(|n| *n <= 100)
}

/// Vigila qué móviles hay enchufados.
pub fn watch(adb: Adb, phones: Arc<Mutex<Vec<Phone>>>, wake: Wake) {
    std::thread::Builder::new()
        .name("moviles".into())
        .spawn(move || {
            let mut asked: Vec<Phone> = Vec::new();
            loop {
                let mut now = Vec::new();
                for d in adb.devices().unwrap_or_default().into_iter().filter(|d| !d.is_wireless() && !d.serial.starts_with("emulator-")) {
                    now.push(match d.state.as_str() {
                        "device" => match asked.iter().find(|p| p.serial == d.serial) {
                            Some(p) => p.clone(),
                            None => match ask(&adb, &d.serial, d.label()) {
                                Some(p) => {
                                    asked.push(p.clone());
                                    p
                                }
                                None => Phone { serial: d.serial, name: d.model, ready: Ready::NotYet, make: String::new() },
                            },
                        },
                        "unauthorized" => Phone { serial: d.serial, name: d.model, ready: Ready::NotAccepted, make: String::new() },
                        _ => Phone { serial: d.serial, name: d.model, ready: Ready::NotYet, make: String::new() },
                    });
                }
                let mut list = phones.lock().unwrap();
                if *list != now {
                    *list = now;
                    drop(list);
                    wake();
                } else {
                    drop(list);
                }
                std::thread::sleep(Duration::from_millis(1200));
            }
        })
        .expect("no se pudo crear el hilo de los móviles");
}

fn ask(adb: &Adb, serial: &str, model: String) -> Option<Phone> {
    let out = adb.shell(serial, "getprop ro.build.version.sdk; getprop ro.build.version.release; settings get global device_name; getprop ro.product.brand; getprop ro.product.manufacturer; getprop ro.product.model").ok()?;
    let mut lines = out.lines().map(str::trim);
    let sdk: u32 = lines.next()?.parse().ok()?;
    let version = lines.next().unwrap_or_default().to_string();
    let name = lines.next().filter(|n| !n.is_empty() && *n != "null").map_or(model, str::to_string);
    let make = lines.collect::<Vec<_>>().join(" ").trim().to_string();
    Some(Phone { serial: serial.into(), name, ready: if sdk >= 31 { Ready::Yes } else { Ready::TooOld(version) }, make })
}

#[cfg(test)]
mod tests {
    use super::*;

    const LIST: &str = "[server] INFO: List of cameras:
    --camera-id=0    (back, 4032x3024, fps={15, 30, 60}, zoom-range=[0.6, 10])
        - 3840x2160
        - 1920x1080
        - 1280x720
      High speed capture (--camera-high-speed):
        - 1280x960 (fps=[120, 240])
    --camera-id=1    (front, 3280x2464, fps={15, 30}, zoom-range=[1, 4])
        - 1920x1088
        - 640x480
    --camera-id=7    (external, 640x480, fps={30})";

    #[test]
    fn camera_list() {
        let l = parse_lenses(LIST);
        assert_eq!(l.len(), 2);
        assert_eq!((l[0].id.as_str(), l[0].front, &l[0].fps[..], l[0].zoom), ("0", false, &[15, 30, 60][..], (0.6, 10.0)));
        assert_eq!(l[0].sizes, [(3840, 2160), (1920, 1080), (1280, 720)]);
        assert!(l[1].front);
        assert_eq!(size_for(&l[0], 720), (1280, 720));
        assert_eq!(size_for(&l[1], 1080), (1920, 1088));
        assert_eq!(parse_lenses("--camera-id=0    (back, 1x1, fps={30}, zoom-range=[0,6, 8,0])")[0].zoom, (0.6, 8.0));
    }

    #[test]
    fn what_the_camera_is_asked_for() {
        let lenses = parse_lenses(LIST);
        let want = Want { front: false, height: 1080, fps: 60 };
        let state = State { status: Status::Opening, want, lenses: lenses.clone(), zoom: 1.0, torch: false, battery: None, qr: None, entered: false, size: (0, 0), fps: 0.0, forgotten: false, make: String::new() };
        let a = camera_args(5, want, &lenses[0], &state);
        assert!(a.contains("camera_id=0 camera_size=1920x1080 camera_fps=60 video_bit_rate=16000000"), "{a}");
        assert!(a.contains("audio=false") && !a.contains("camera_zoom") && !a.contains("torch"));
        let state = State { zoom: 2.0, torch: true, ..state };
        // La delantera no llega a 60.
        let a = camera_args(5, Want { front: true, ..want }, &lenses[1], &state);
        assert!(a.contains("camera_fps=30") && a.contains("camera_zoom=2.000") && a.contains("camera_torch=true"), "{a}");
    }

    #[test]
    fn zoom_reaches_the_lenses() {
        let range = (0.6, 10.0);
        let (n, at) = zoom_steps(1.0, 0.6, range);
        assert!((at - 0.6).abs() < 1e-4 && n == 9, "{n} {at}");
        let (n, at) = zoom_steps(at, 1.0, range);
        assert!((at - 1.0).abs() < 1e-4 && n == 9, "{n} {at}");
        let (_, at) = zoom_steps(1.0, 2.0, range);
        assert!((at / 2.0 - 1.0).abs() < 0.035, "{at}");
        assert_eq!(zoom_steps(10.0, 40.0, range), (0, 10.0));
    }

    #[test]
    fn battery() {
        assert_eq!(parse_battery("  AC powered: false\n  level: 82\n  scale: 100"), Some(82));
        assert_eq!(parse_battery("nada"), None);
    }

    #[test]
    fn delay_counts_from_the_fastest() {
        let ms = Duration::from_millis;
        let mut d = Delay::default();
        assert_eq!(d.of(ms(500), ms(90_000)), ms(0));
        assert_eq!(d.of(ms(513), ms(90_033)), ms(0));
        assert!(d.of(ms(1546), ms(90_066)).abs_diff(ms(1000)) < ms(1));
        assert!(d.of(ms(1599), ms(91_099)).abs_diff(ms(20)) < ms(1));
    }

    #[test]
    fn full_baseline_becomes_constrained() {
        let mut realme = [0, 0, 0, 1, 0x67, 0x42, 0x80, 0x2a, 0xe9];
        plain_baseline(&mut realme);
        assert_eq!(realme, [0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x2a, 0xe9]);
        let mut high = [0, 0, 0, 1, 0x67, 0x64, 0x00, 0x2a, 0xe9];
        plain_baseline(&mut high);
        assert_eq!(high[6], 0);
        plain_baseline(&mut [0, 0, 1, 0x67, 66]);
    }

    #[test]
    fn notices_what_is_waiting() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let mut a = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let b = listener.accept().unwrap().0;
        assert!(!waiting(&b));
        a.write_all(&[1]).unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        while !waiting(&b) {
            assert!(Instant::now() < until, "no se entera de que ha llegado algo");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `cargo test --release --bin ReflexWebcam bench_camera -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_camera() {
        use openh264::encoder::{BitRate, Encoder, EncoderConfig};
        use openh264::formats::YUVBuffer;
        let (w, h) = (1920, 1080);
        let config = EncoderConfig::new().bitrate(BitRate::from_bps(8_000_000)).skip_frames(false);
        let mut encoder = Encoder::with_api_config(openh264::OpenH264API::from_source(), config).unwrap();
        let mut seed = 1u32;
        let frames: Vec<Vec<u8>> = (0..60)
            .map(|i| {
                let mut data = vec![128u8; w * h * 3 / 2];
                for (p, v) in data[..w * h].iter_mut().enumerate() {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    *v = 40 + ((p % w + i * 5) / 12 % 150) as u8 + (seed >> 28) as u8;
                }
                encoder.encode(&YUVBuffer::from_vec(data, w, h)).unwrap().to_vec()
            })
            .collect();
        for mut d in [Box::new(H264Decoder::without_delay().unwrap()) as Box<dyn VideoDecoder>, best_decoder().unwrap()] {
            let (mut images, mut worst, start) = (0, Duration::ZERO, Instant::now());
            for f in &frames {
                let one = Instant::now();
                images += usize::from(d.decode(f).1.map(|f| Picture::copy(&f)).is_some());
                worst = worst.max(one.elapsed());
            }
            eprintln!("{}: {:.1} ms de media, {:.1} la peor, {images} de {}", d.name(), start.elapsed().as_secs_f32() * 1000.0 / 60.0, worst.as_secs_f32() * 1000.0, frames.len());
        }
        let p = Picture { w, h, y: vec![90; w * h], u: vec![128; w * h / 4], v: vec![128; w * h / 4] };
        let (mut y, mut uv) = (vec![0; 1280 * 720], vec![0; 1280 * 360]);
        let start = Instant::now();
        (0..30).for_each(|_| p.fit(1280, 720, &mut y, &mut uv));
        let fit = start.elapsed().as_secs_f32() * 1000.0 / 30.0;
        let start = Instant::now();
        (0..30).for_each(|_| drop(std::hint::black_box(crate::picture::rgba(1280, &y, &uv))));
        eprintln!("encajar a 720p: {fit:.1} ms; vista previa a color: {:.1} ms", start.elapsed().as_secs_f32() * 1000.0 / 30.0);
    }

    /// Un trozo de vídeo de un móvil de verdad: `REFLEX_VIDEO=real.bin cargo test --release --bin ReflexWebcam real_video -- --ignored --nocapture`
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_video() {
        let Ok(path) = std::env::var("REFLEX_VIDEO") else { return };
        let data = std::fs::read(path).unwrap();
        for mut d in [Box::new(crate::mf_h264::MfDecoder::new(true).unwrap()) as Box<dyn VideoDecoder>, Box::new(crate::mf_h264::MfDecoder::new(false).unwrap()), Box::new(H264Decoder::without_delay().unwrap())] {
            let (mut rest, mut packet, mut images, mut sent, start) = (&data[..], Vec::new(), 0, 0, Instant::now());
            while let Some((header, after)) = rest.split_first_chunk::<12>() {
                let StreamHeader::Packet { config, size, .. } = parse_header(header) else { panic!() };
                packet.extend_from_slice(&after[..size as usize]);
                rest = &after[size as usize..];
                if !config {
                    sent += 1;
                    images += usize::from(d.decode(&packet).1.map(|f| Picture::copy(&f)).is_some());
                    packet.clear();
                }
            }
            eprintln!("{}: {images} de {sent}, {:.1} ms de media", d.name(), start.elapsed().as_secs_f32() * 1000.0 / sent as f32);
        }
    }

    /// Con la app de Android abierta en un emulador: la encuentra, acepta el número y recibe el vídeo. Deja lo que llega en
    /// `REFLEX_WEBCAM_EMULADOR`, y hace lo que diga el archivo `orden` de esa carpeta.
    #[test]
    #[ignore]
    fn emulator() {
        let folder = std::path::PathBuf::from(std::env::var("REFLEX_WEBCAM_EMULADOR").unwrap());
        let data: &'static str = Box::leak(folder.join("datos").display().to_string().into_boxed_str());
        crate::app_id::set(Box::leak(Box::new(crate::app_id::AppId { data_folder: data, ..crate::app_id::WEBCAM })));
        std::fs::create_dir_all(data).unwrap();
        let radar = Radar::start(Arc::new(|| {})).unwrap();
        let door = Arc::new(wifi::Door::default());
        let (out, feed): (_, Arc<Feed>) = { let f = Arc::<Feed>::default(); (Output::start(f.clone(), Arc::new(|| {})), f) };
        let want = Want { front: false, height: 1080, fps: 30 };
        let saved = folder.join("guardado");
        let mut link: Option<Link> = None;
        let start = Instant::now();
        let (mut last, mut images) = (0, 0u32);
        let mut told = Instant::now();
        while start.elapsed() < Duration::from_secs(std::env::var("SEGUNDOS").map_or(50, |s| s.parse().unwrap())) {
            let key = std::fs::read_to_string(&saved).ok();
            if link.is_none() && let Some(n) = radar.near().into_iter().find(|n| n.wants) {
                match &key {
                    Some(k) => {
                        let phone = Phone { serial: format!("{WIFI}{}", n.id), name: n.name.clone(), ready: Ready::Yes, make: String::new() };
                        link = Some(Link::wifi(radar.clone(), k.clone(), None, &phone, want, out.clone(), feed.clone(), Arc::new(|| {})));
                    }
                    None => door.knock(radar.clone(), n, Arc::new(|| {})),
                }
            }
            if let Some(open) = door.welcome.lock().unwrap().take() {
                std::fs::write(&saved, &open.key).unwrap();
                let phone = Phone { serial: format!("{WIFI}{}", wifi::key_id(&open.key)), name: open.hello.name.clone(), ready: Ready::Yes, make: String::new() };
                link = Some(Link::wifi(radar.clone(), open.key.clone(), Some(open), &phone, want, out.clone(), feed.clone(), Arc::new(|| {})));
            }
            if let Ok(order) = std::fs::read_to_string(folder.join("orden")) {
                let _ = std::fs::remove_file(folder.join("orden"));
                eprintln!("ORDEN {order}");
                match (order.trim(), &link) {
                    ("si", _) => door.answer(true),
                    ("no", _) => door.answer(false),
                    ("frontal", Some(l)) => {
                        out.set_aim(Aim::default()); // como al pulsarlo en la ventana
                        l.change(Want { front: true, ..want });
                    }
                    ("zoom", Some(l)) => l.zoom(2.0),
                    // Como arrastrar en la ventana, y luego el móvil se acerca lo que puede: `mover 4 0.4 0.2` y `acercar 4 0.4 0.2`.
                    (order, Some(l)) if order.starts_with("mover ") || order.starts_with("acercar ") => {
                        let n: Vec<f32> = order.split(' ').skip(1).map(|n| n.parse().unwrap()).collect();
                        let mut aim = Aim { moved: true, zoom: n[0], ..Aim::default() };
                        aim.go(n[1], n[2]);
                        l.aim(aim, if order.starts_with("mover") { 1.0 } else { aim.tightest() });
                    }
                    ("centrar", Some(l)) => l.aim(Aim { zoom: 4.0, ..Aim::default() }, 4.0),
                    ("tapar", _) => out.covered.store(true, Relaxed),
                    ("soltar", _) => link = None,
                    _ => {}
                }
            }
            let (n, picture) = feed.next(last, Duration::from_millis(20));
            images += u32::from(n != last);
            last = n;
            if told.elapsed() > Duration::from_secs(1) {
                told = Instant::now();
                let visit = door.visit().map(|v| wifi::number(v.number));
                let state = link.as_ref().map(|l| l.read(|s| (s.status, s.size, s.battery, s.zoom, s.want.front, s.forgotten)));
                eprintln!("{:3} cerca {:?} número {visit:?} estado {state:?} imágenes {images} giro {} tapada {}", start.elapsed().as_secs(), radar.near().iter().map(|n| (&n.name, n.wants)).collect::<Vec<_>>(), out.turn.load(Relaxed), out.covered.load(Relaxed));
                images = 0;
                if let Some(p) = picture {
                    let (w, h) = (640, 360);
                    let mut room = vec![0; w * h * 3 / 2];
                    let (y, uv) = room.split_at_mut(w * h);
                    let aim = out.aim();
                    let p = if aim.moved { p.cut(&aim, aim.phone) } else { p.cut(&Aim::default(), 1.0) };
                    p.posed(out.pose()).fit(w, h, y, uv);
                    image::RgbaImage::from_raw(w as u32, h as u32, crate::picture::rgba(w, y, uv)).unwrap().save(folder.join("llega.png")).unwrap();
                }
                if link.as_ref().is_some_and(|l| l.read(|s| s.status == Status::Gone)) {
                    if link.take().unwrap().read(|s| s.forgotten) {
                        let _ = std::fs::remove_file(&saved);
                    }
                }
            }
        }
    }

    /// Un servidor de mentira manda vídeo H.264 por TCP como lo hace el móvil.
    #[test]
    fn video_arrives_and_a_cut_is_noticed() {
        use openh264::encoder::Encoder;
        use openh264::formats::YUVBuffer;
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.write_all(&[0; 64]).unwrap();
            s.write_all(&CODEC_H264.to_be_bytes()).unwrap();
            let mut session = [0u8; 12];
            session[0] = 0x80;
            s.write_all(&session).unwrap();
            let mut encoder = Encoder::new().unwrap();
            for i in 0..5u8 {
                let mut data = vec![128u8; 320 * 180 * 3 / 2];
                data[..320 * 180].fill(60 + i * 20);
                let bits = encoder.encode(&YUVBuffer::from_vec(data, 320, 180)).unwrap().to_vec();
                let mut header = [0u8; 12];
                header[..8].copy_from_slice(&(u64::from(i) * 1_000_000).to_be_bytes());
                header[8..].copy_from_slice(&(bits.len() as u32).to_be_bytes());
                s.write_all(&header).unwrap();
                s.write_all(&bits).unwrap();
            }
        });
        let shared = Shared {
            via: Via::Cable { adb: Adb::new("no-existe".into()), serial: String::new() },
            first: Mutex::default(),
            writer: Mutex::default(),
            out: Output::start(Arc::default(), Arc::new(|| {})),
            state: Mutex::new(State {
                status: Status::Opening,
                want: Want { front: false, height: 1080, fps: 30 },
                lenses: Vec::new(),
                zoom: 1.0,
                torch: false,
                battery: None,
                size: (0, 0),
                fps: 0.0,
                forgotten: false,
                make: String::new(),
                qr: None,
                entered: false,
            }),
            feed: Arc::default(),
            wake: Arc::new(|| {}),
            stop: AtomicBool::new(false),
            open: Mutex::default(),
            control: Mutex::default(),
            by_hand: AtomicBool::new(false),
            post: Mutex::default(),
        };
        assert!(shared.play(TcpStream::connect(("127.0.0.1", port)).unwrap()).is_err());
        let (n, last) = shared.feed.next(0, Duration::ZERO);
        let last = last.unwrap();
        assert_eq!((n, last.w, last.h), (5, 320, 180));
        assert!(last.y[320 * 90 + 160].abs_diff(140) < 6);
        assert_eq!(shared.state.lock().unwrap().status, Status::Live);
    }
}
