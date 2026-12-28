//! Permisos de administrador para el ratón y el teclado que llegan del otro PC.
//!
//! Reflex Desk corre como usuario normal y Windows (UIPI) no le deja tocar ventanas de
//! administrador. Cuando la persona que está delante pulsa «Dar permisos de
//! administrador» en su panel y acepta el aviso de Windows (UAC), se abre una segunda
//! copia del mismo exe como administrador (`--admin <puerto> <clave>`) que solo inyecta:
//! la app le pasa cada evento por un socket local y ella lo aplica con `SendInput`.
//!
//! - La elevación solo sale de un clic de la persona de delante: sin estos permisos el
//!   panel no se puede tocar desde el otro PC (ver `input_inject`), y el UAC lo acepta
//!   ella. Una vez dados, el otro PC sí puede usar el panel.
//! - El socket escucha solo en 127.0.0.1 y la copia elevada tiene que mandar primero una
//!   clave aleatoria de un solo uso; cualquier otra conexión se cierra.
//! - La copia elevada se cierra sola cuando se cierra el socket: al cortar la sesión, al
//!   quitar el permiso o si la app se cierra. No se instala nada.
//! - Si solo se quitan el ratón y el teclado, se queda en pausa: suelta lo pulsado y no
//!   le llega nada. Al devolverlos sigue sin otro aviso de Windows (el otro PC no puede
//!   devolvérselos él mismo).
//! - Aún no cubre el escritorio seguro (el propio aviso de UAC, la pantalla de bloqueo
//!   ni Ctrl+Alt+Supr): eso necesita un servicio de Windows.

use std::io::{BufRead, BufReader, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::capture::Monitor;
use super::input::InputEvent;
use super::input_inject::Injector;
use super::local_mouse::{Activity, MouseWatch};

/// Si este sistema necesita permisos aparte para tocar las ventanas de administrador. En
/// Linux el ratón y el teclado entran por el escritorio y no hay esa barrera.
pub const NEEDED: bool = cfg!(windows);

/// En qué punto está la copia elevada.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminState {
    /// Esperando a que la persona acepte el aviso de Windows.
    Asking,
    /// Conectada: el ratón y el teclado van por ella.
    Active,
    /// La persona dijo que no al aviso, o algo falló.
    Refused,
    /// Se cerró (sesión cortada o permiso quitado).
    Closed,
}

impl AdminState {
    fn from_u8(v: u8) -> Self {
        match v {
            0 => AdminState::Asking,
            1 => AdminState::Active,
            2 => AdminState::Refused,
            _ => AdminState::Closed,
        }
    }
}

/// Un evento para la copia elevada. Sin evento significa «suelta todo lo pulsado».
#[derive(serde::Serialize, serde::Deserialize)]
struct Forwarded {
    #[serde(rename = "e")]
    ev: Option<InputEvent>,
    #[serde(rename = "m")]
    monitor: Option<Monitor>,
}

fn line_of(f: &Forwarded) -> Vec<u8> {
    let mut line = serde_json::to_vec(f).unwrap_or_default();
    line.push(b'\n');
    line
}

/// Enlace con la copia elevada, del lado de la app.
pub struct AdminLink {
    state: AtomicU8,
    stream: Mutex<Option<TcpStream>>,
    /// Lo que ve la copia elevada del ratón de la persona (también sobre ventanas de
    /// administrador, donde la app no lo ve).
    person: Arc<Activity>,
}

impl AdminLink {
    /// Pide el aviso de Windows y espera a la copia elevada en otro hilo.
    pub fn start() -> Arc<Self> {
        let link = Arc::new(Self { state: AtomicU8::new(0), stream: Mutex::new(None), person: Default::default() });
        let l = link.clone();
        std::thread::Builder::new()
            .name("desk-admin".into())
            .spawn(move || {
                if let Err(e) = l.connect() {
                    crate::logs::log(format!("Administrador: {e:#}"));
                    l.state.store(2, Ordering::Release);
                }
            })
            .ok();
        link
    }

    fn connect(&self) -> anyhow::Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let mut key = [0u8; 16];
        getrandom::fill(&mut key).map_err(|e| anyhow::anyhow!("sin aleatoriedad: {e}"))?;
        let key: String = key.iter().map(|b| format!("{b:02x}")).collect();
        run_elevated(&format!("--admin {port} {key}"))?;
        // La copia elevada tiene 30 s para conectarse; solo vale la que trae la clave.
        listener.set_nonblocking(true)?;
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        while std::time::Instant::now() < deadline {
            match listener.accept() {
                Ok((s, addr)) if addr.ip().is_loopback() => {
                    s.set_nonblocking(false)?;
                    s.set_read_timeout(Some(Duration::from_secs(5)))?;
                    let mut line = String::new();
                    BufReader::new(s.try_clone()?).read_line(&mut line)?;
                    if line.trim() == key {
                        s.set_nodelay(true)?;
                        // Cada línea que manda es que la persona ha usado su ratón.
                        s.set_read_timeout(None)?;
                        let (back, person) = (BufReader::new(s.try_clone()?), self.person.clone());
                        std::thread::Builder::new().name("desk-admin-raton".into()).spawn(move || back.lines().map_while(Result::ok).for_each(|_| person.note()))?;
                        *self.stream.lock().unwrap() = Some(s);
                        self.state.store(1, Ordering::Release);
                        crate::logs::log("Administrador: permisos dados, el ratón y el teclado van como administrador");
                        return Ok(());
                    }
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(50)),
                Err(e) => return Err(e.into()),
            }
        }
        anyhow::bail!("la copia con permisos de administrador no llegó a conectarse")
    }

    pub fn state(&self) -> AdminState {
        AdminState::from_u8(self.state.load(Ordering::Acquire))
    }

    /// Última vez que la copia elevada vio a la persona usar su ratón.
    pub fn person_mouse(&self) -> Option<std::time::Instant> {
        self.person.last()
    }

    /// Manda un evento a la copia elevada. `false` si no está activa (entonces lo
    /// aplica la app como siempre).
    pub fn forward(&self, ev: &InputEvent, monitor: &Monitor) -> bool {
        if self.state() != AdminState::Active {
            return false;
        }
        self.send(&Forwarded { ev: Some(ev.clone()), monitor: Some(monitor.clone()) })
    }

    /// Sin permiso de ratón y teclado: suelta lo pulsado y deja la copia elevada
    /// abierta, a la espera. Quien llama deja de mandarle eventos.
    pub fn pause(&self) {
        if self.state() == AdminState::Active {
            self.send(&Forwarded { ev: None, monitor: None });
        }
    }

    fn send(&self, f: &Forwarded) -> bool {
        let mut guard = self.stream.lock().unwrap();
        let Some(s) = guard.as_mut() else { return false };
        if s.write_all(&line_of(f)).is_err() {
            crate::logs::log("Administrador: la copia elevada se ha cerrado");
            *guard = None;
            self.state.store(3, Ordering::Release);
            return false;
        }
        true
    }

    /// Cierra la copia elevada (suelta antes lo que tuviera pulsado).
    pub fn close(&self) {
        if let Some(mut s) = self.stream.lock().unwrap().take() {
            let _ = s.write_all(&line_of(&Forwarded { ev: None, monitor: None }));
            let _ = s.shutdown(std::net::Shutdown::Both);
        }
        self.state.store(3, Ordering::Release);
    }
}

impl Drop for AdminLink {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(not(windows))]
fn run_elevated(_: &str) -> anyhow::Result<()> {
    anyhow::bail!("en este sistema no hace falta")
}

/// Abre este mismo exe como administrador con el aviso de Windows.
#[cfg(windows)]
fn run_elevated(args: &str) -> anyhow::Result<()> {
    // Solo en depuración: `REFLEX_DESK_UAC=si|no|espera` contesta por la persona, sin
    // aviso de Windows y sin elevar nada.
    if let Some(v) = std::env::var("REFLEX_DESK_UAC").ok().filter(|_| cfg!(debug_assertions)) {
        match v.as_str() {
            "no" => anyhow::bail!("no se dieron los permisos (prueba)"),
            "espera" => std::thread::sleep(Duration::from_secs(60)),
            _ => std::thread::sleep(Duration::from_secs(1)),
        }
        std::process::Command::new(std::env::current_exe()?).args(args.split(' ')).spawn()?;
        return Ok(());
    }
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::SW_HIDE;
    let exe = std::env::current_exe()?;
    let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
    let (verb, file, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(args));
    // Bloquea hasta que la persona responde al aviso.
    let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), params.as_ptr(), std::ptr::null(), SW_HIDE) };
    if (r as isize) <= 32 {
        anyhow::bail!("no se dieron los permisos (código {})", r as isize);
    }
    Ok(())
}

/// Modo `--admin <puerto> <clave>`: la copia elevada. Se conecta, manda la clave y
/// aplica lo que le llega hasta que se cierra el socket.
pub fn run_helper(port: &str, key: &str) {
    let Ok(port) = port.parse::<u16>() else { return };
    let Ok(mut s) = TcpStream::connect((Ipv4Addr::LOCALHOST, port)) else { return };
    if s.write_all(format!("{key}\n").as_bytes()).is_err() {
        return;
    }
    let mut inj = Injector::new();
    inj.set_enabled(true);
    let _watch = report_mouse(&s);
    let reader = BufReader::new(s);
    for line in reader.lines() {
        let Ok(line) = line else { break };
        match serde_json::from_str::<Forwarded>(&line) {
            Ok(Forwarded { ev: Some(ev), monitor: Some(m) }) => {
                let _ = inj.apply(&ev, &m);
            }
            Ok(_) => inj.release_all(),
            Err(_) => {}
        }
        inj.tick();
    }
    inj.release_all();
}

/// La copia elevada avisa a la app (una línea) cuando la persona usa su ratón.
fn report_mouse(s: &TcpStream) -> Option<MouseWatch> {
    let mut out = s.try_clone().ok()?;
    let activity = Arc::new(Activity::default());
    let watch = MouseWatch::start(activity.clone()).ok()?;
    std::thread::spawn(move || {
        let mut told = None;
        loop {
            let last = activity.last();
            if last != told {
                told = last;
                if out.write_all(b"raton\n").is_err() {
                    return;
                }
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });
    Some(watch)
}

#[cfg(test)]
impl AdminLink {
    /// Un enlace ya activo con un socket de prueba, y el otro extremo.
    pub fn fake() -> (Arc<Self>, BufReader<TcpStream>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let far = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        far.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let near = listener.accept().unwrap().0;
        (Arc::new(Self { state: AtomicU8::new(1), stream: Mutex::new(Some(near)), person: Default::default() }), BufReader::new(far))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn events_and_release_travel_as_lines() {
        let m = Monitor { name: "A".into(), left: -1920, top: 0, width: 1920, height: 1080, primary: false };
        let ev = InputEvent::Key { sc: 0x1E, extended: false, down: true };
        let line = line_of(&Forwarded { ev: Some(ev.clone()), monitor: Some(m.clone()) });
        assert_eq!(line.last(), Some(&b'\n'));
        let back: Forwarded = serde_json::from_slice(&line[..line.len() - 1]).unwrap();
        assert_eq!(back.ev, Some(ev));
        assert_eq!(back.monitor, Some(m));
        let rel: Forwarded = serde_json::from_slice(&line_of(&Forwarded { ev: None, monitor: None })).unwrap();
        assert!(rel.ev.is_none() && rel.monitor.is_none());
    }
}
