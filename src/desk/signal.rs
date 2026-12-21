//! Conexión con el servidor de Reflex Desk, en un hilo propio.
//!
//! Mantiene un WebSocket abierto mientras la app está abierta: se autentica con la
//! clave de este PC, manda el latido y reconecta sola con espera creciente (cada
//! despliegue del Worker corta todos los sockets a la vez, así que se añade azar para
//! que no vuelvan todos en el mismo segundo). La interfaz le manda órdenes por un
//! canal y recibe eventos por otro.

use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow};
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

use crate::identity::Identity;
use crate::protocol::{ClientMessage, ErrorCode, ServerMessage, SignalKind, auth_payload};

/// Lo que la interfaz pide al hilo.
#[derive(Debug)]
pub enum Command {
    /// ¿Cuáles de estos códigos tienen Reflex Desk abierto?
    Presence(Vec<String>),
    /// Mensaje de señalización para otro código.
    Signal { to: String, kind: SignalKind, data: Option<serde_json::Value> },
    /// «Código nuevo»: suelta el actual y se registra con otro.
    NewCode,
    /// «Reintentar ahora» sin conexión: deja de esperar y prueba ya.
    RetryNow,
    Shutdown,
}

/// Lo que el hilo cuenta a la interfaz.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// Conectado y autenticado con este código.
    Ready { code: String },
    /// Sin conexión; se reintenta en `retry_in`.
    Offline { retry_in: Duration },
    Presence { online: Vec<String> },
    Signal { from: String, pubkey: String, kind: SignalKind, data: Option<serde_json::Value> },
    Error { code: ErrorCode, to: Option<String> },
}

pub struct SignalClient {
    commands: Sender<Command>,
    pub events: Receiver<Event>,
}

impl SignalClient {
    /// Arranca el hilo. `wake` se llama con cada evento, para despertar la interfaz.
    pub fn start(identity: Arc<Mutex<Identity>>, wake: impl Fn() + Send + 'static) -> Self {
        let (cmd_tx, cmd_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        std::thread::Builder::new()
            .name("desk-signal".into())
            .spawn(move || run(identity, cmd_rx, ev_tx, wake))
            .expect("no se pudo crear el hilo del servidor");
        Self { commands: cmd_tx, events: ev_rx }
    }

    pub fn send(&self, cmd: Command) {
        let _ = self.commands.send(cmd);
    }
}

impl Drop for SignalClient {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Shutdown);
    }
}

/// Cómo acabó una conexión.
enum Exit {
    Shutdown,
    /// Volver a conectar ya (por ejemplo, tras cambiar de código).
    Reconnect,
    /// Fallo de red o del servidor: esperar antes de volver.
    Failed(anyhow::Error),
}

fn run(identity: Arc<Mutex<Identity>>, commands: Receiver<Command>, events: Sender<Event>, wake: impl Fn()) {
    let emit = |e: Event| {
        let _ = events.send(e);
        wake();
    };
    let mut failures = 0u32;
    loop {
        let started = Instant::now();
        match session(&identity, &commands, &emit) {
            Exit::Shutdown => return,
            Exit::Reconnect => failures = 0,
            Exit::Failed(e) => {
                // Si la conexión aguantó un rato, el fallo no es de arranque: se
                // vuelve a empezar la espera desde abajo.
                if started.elapsed() > Duration::from_secs(120) {
                    failures = 0;
                }
                let wait = backoff(failures);
                failures += 1;
                crate::logs::log(format!("Servidor de Reflex Desk: {e:#}. Reintento en {} s", wait.as_secs()));
                emit(Event::Offline { retry_in: wait });
                if wait_or_shutdown(&commands, wait) {
                    return;
                }
            }
        }
    }
}

/// 1, 2, 4... hasta 60 s, más hasta un 30 % de azar.
fn backoff(failures: u32) -> Duration {
    let base = 1u64 << failures.min(6);
    let base_ms = base.min(60) * 1000;
    let mut r = [0u8; 2];
    let _ = getrandom::fill(&mut r);
    let jitter = u16::from_le_bytes(r) as u64 % (base_ms * 3 / 10 + 1);
    Duration::from_millis(base_ms + jitter)
}

/// Espera sin dejar de atender órdenes. `true` si hay que cerrar. Las órdenes que
/// llegan sin conexión se descartan: la interfaz ya sabe que estamos desconectados.
fn wait_or_shutdown(commands: &Receiver<Command>, wait: Duration) -> bool {
    let until = Instant::now() + wait;
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        match commands.recv_timeout(left) {
            Ok(Command::Shutdown) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return true,
            Ok(Command::RetryNow) => return false,
            Ok(_) | Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

type Socket = WebSocket<MaybeTlsStream<TcpStream>>;

fn session(identity: &Arc<Mutex<Identity>>, commands: &Receiver<Command>, emit: &impl Fn(Event)) -> Exit {
    let code = identity.lock().unwrap().code.clone();
    let mut ws = match connect(&code) {
        Ok(ws) => ws,
        Err(e) => return Exit::Failed(e),
    };

    // Reto y firma.
    match read_message(&mut ws, Duration::from_secs(15)) {
        Ok(Some(ServerMessage::Challenge { nonce })) => {
            let id = identity.lock().unwrap();
            let msg = ClientMessage::Auth { code: code.clone(), pubkey: id.pubkey_b64(), sig: id.sign_b64(auth_payload(&code, &nonce).as_bytes()) };
            drop(id);
            if let Err(e) = send(&mut ws, &msg) {
                return Exit::Failed(e);
            }
        }
        Ok(other) => return Exit::Failed(anyhow!("se esperaba el reto y llegó {other:?}")),
        Err(e) => return Exit::Failed(e),
    }
    match read_message(&mut ws, Duration::from_secs(15)) {
        Ok(Some(ServerMessage::Ready { code })) => {
            crate::logs::log("Conectado al servidor de Reflex Desk");
            emit(Event::Ready { code });
        }
        Ok(Some(ServerMessage::Error { code: ErrorCode::CodeTaken, .. })) => {
            // Otro equipo registró este código antes (muy raro con 900 millones):
            // se elige otro y se vuelve a intentar.
            crate::logs::log("El código ya era de otro equipo: se genera otro");
            if let Err(e) = identity.lock().unwrap().new_code() {
                return Exit::Failed(e);
            }
            return Exit::Reconnect;
        }
        Ok(other) => return Exit::Failed(anyhow!("autenticación rechazada: {other:?}")),
        Err(e) => return Exit::Failed(e),
    }

    // Bucle normal: órdenes de la interfaz, mensajes del servidor y latido.
    let mut last_ping = Instant::now();
    loop {
        loop {
            match commands.try_recv() {
                Ok(Command::Shutdown) | Err(TryRecvError::Disconnected) => {
                    let _ = ws.close(None);
                    let _ = ws.flush();
                    return Exit::Shutdown;
                }
                Ok(Command::NewCode) => {
                    let _ = send(&mut ws, &ClientMessage::Release);
                    let _ = ws.close(None);
                    if let Err(e) = identity.lock().unwrap().new_code() {
                        return Exit::Failed(e);
                    }
                    return Exit::Reconnect;
                }
                Ok(Command::Presence(codes)) => {
                    for chunk in codes.chunks(50) {
                        if let Err(e) = send(&mut ws, &ClientMessage::Presence { codes: chunk.to_vec() }) {
                            return Exit::Failed(e);
                        }
                    }
                }
                Ok(Command::Signal { to, kind, data }) => {
                    if let Err(e) = send(&mut ws, &ClientMessage::Signal { to, kind, data }) {
                        return Exit::Failed(e);
                    }
                }
                Ok(Command::RetryNow) => {}
                Err(TryRecvError::Empty) => break,
            }
        }
        if last_ping.elapsed() >= crate::config::HEARTBEAT {
            if let Err(e) = ws.send(Message::text("ping")) {
                return Exit::Failed(e.into());
            }
            last_ping = Instant::now();
        }
        match read_message(&mut ws, Duration::from_millis(100)) {
            Ok(None) => {}
            Ok(Some(msg)) => match msg {
                ServerMessage::Presence { online } => emit(Event::Presence { online }),
                ServerMessage::Signal { from, pubkey, kind, data } => emit(Event::Signal { from, pubkey, kind, data }),
                ServerMessage::Error { code: ErrorCode::Replaced, .. } => {
                    // Otro Reflex Desk con la misma identidad (la misma carpeta de
                    // datos abierta dos veces). No se pelea por el código.
                    emit(Event::Error { code: ErrorCode::Replaced, to: None });
                    return Exit::Failed(anyhow!("otra conexión con el mismo código ha tomado el relevo"));
                }
                ServerMessage::Error { code, to } => emit(Event::Error { code, to }),
                ServerMessage::Challenge { .. } | ServerMessage::Ready { .. } => {}
            },
            Err(e) => return Exit::Failed(e),
        }
    }
}

fn connect(code: &str) -> Result<Socket> {
    let base = crate::config::server_url();
    let url = format!("{}/ws?code={code}", base.trim_end_matches('/'));
    let uri: tungstenite::http::Uri = url.parse().context("dirección del servidor no válida")?;
    let host = uri.host().ok_or_else(|| anyhow!("la dirección del servidor no tiene host"))?;
    let port = uri.port_u16().unwrap_or(if uri.scheme_str() == Some("ws") { 80 } else { 443 });
    let addr = (host, port).to_socket_addrs().context("no se encuentra el servidor")?.next().ok_or_else(|| anyhow!("el servidor no tiene dirección"))?;
    let tcp = TcpStream::connect_timeout(&addr, Duration::from_secs(10)).context("no se pudo conectar con el servidor")?;
    tcp.set_nodelay(true)?;
    tcp.set_read_timeout(Some(Duration::from_secs(15)))?;
    let (ws, _) = tungstenite::client_tls_with_config(url.as_str(), tcp, None, None).map_err(|e| anyhow!("apretón de manos con el servidor: {e}"))?;
    Ok(ws)
}

fn send(ws: &mut Socket, msg: &ClientMessage) -> Result<()> {
    ws.send(Message::text(serde_json::to_string(msg)?))?;
    Ok(())
}

fn set_timeout(ws: &mut Socket, t: Duration) {
    let tcp = match ws.get_mut() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => s.get_mut(),
        _ => return,
    };
    let _ = tcp.set_read_timeout(Some(t));
}

/// Lee un mensaje del servidor. `Ok(None)` si no llegó nada en `timeout` o si llegó
/// algo que no es un mensaje (el «pong», un ping de WebSocket).
fn read_message(ws: &mut Socket, timeout: Duration) -> Result<Option<ServerMessage>> {
    set_timeout(ws, timeout);
    match ws.read() {
        Ok(Message::Text(text)) => {
            if text.as_str() == "pong" {
                return Ok(None);
            }
            match serde_json::from_str(text.as_str()) {
                Ok(m) => Ok(Some(m)),
                Err(e) => {
                    crate::logs::log(format!("Mensaje del servidor que no se entiende ({e}): {}", text.as_str().chars().take(200).collect::<String>()));
                    Ok(None)
                }
            }
        }
        Ok(Message::Close(frame)) => Err(anyhow!("el servidor cerró la conexión: {frame:?}")),
        Ok(_) => Ok(None),
        Err(tungstenite::Error::Io(e)) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn espera_creciente_con_tope() {
        let a = super::backoff(0).as_millis();
        assert!((1000..=1300).contains(&a), "{a}");
        let b = super::backoff(3).as_millis();
        assert!((8000..=10400).contains(&b), "{b}");
        let c = super::backoff(30).as_millis();
        assert!((60000..=78000).contains(&c), "{c}");
    }
}
