//! Conexión WebRTC directa entre los dos PC (fase 3 del plan), con str0m.
//!
//! Quien ayuda crea la oferta; el ayudado, si acepta, la respuesta. Las dos viajan por
//! el servidor dentro de un mensaje `signal`. Cada lado firma con la clave ed25519 de
//! su equipo la huella de su certificado DTLS (que es nuevo en cada sesión), así que,
//! aunque el servidor quisiera meterse en medio, no podría: la otra punta comprueba la
//! firma con la clave del código que llama, y str0m comprueba que el apretón de manos
//! DTLS usa esa misma huella. Como RustDesk con su `dtls_fingerprint_bound`.
//!
//! Medios:
//! - `ctl`: canal fiable y ordenado (teclas, clics, portapapeles, avisos).
//! - `pos`: canal sin orden ni reenvíos para el movimiento del ratón, que no debe
//!   quedarse esperando detrás de un paquete perdido.
//! - una pista de vídeo H.264 del ayudado al que ayuda.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use serde::{Deserialize, Serialize};
use str0m::bwe::{Bitrate, BweKind};
use str0m::change::{SdpAnswer, SdpOffer, SdpPendingOffer};
use str0m::channel::{ChannelConfig, ChannelId, Reliability};
use str0m::format::Codec;
use str0m::media::{Direction, KeyframeRequestKind, MediaKind, MediaTime, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, IceConnectionState, Input, Output, Rtc};

use crate::i18n::t as tr;
use crate::identity::Identity;
use crate::pace::{Control, Meter, Report};
use crate::router::Door;

/// Tiempo máximo para que ICE y DTLS se pongan de acuerdo.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Cuánto se aguanta una desconexión de ICE antes de dar la sesión por perdida.
const DISCONNECT_GRACE: Duration = Duration::from_secs(10);

/// Canal de datos.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    Ctl,
    Pos,
}

impl Channel {
    fn label(self) -> &'static str {
        match self {
            Channel::Ctl => "ctl",
            Channel::Pos => "pos",
        }
    }

    fn from_label(l: &str) -> Option<Self> {
        match l {
            "ctl" => Some(Channel::Ctl),
            "pos" => Some(Channel::Pos),
            _ => None,
        }
    }
}

/// Envío sin cola (ver `pace.rs`). De momento solo en Windows y en Mac.
const FAST: bool = cfg!(any(windows, target_os = "macos"));

/// Lo que va en `data` de la oferta.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OfferData {
    pub sdp: String,
    /// Identificador aleatorio de esta sesión.
    pub session: String,
    /// Nombre de quien llama, tal como lo pone él (la interfaz lo muestra siempre junto
    /// al código, que sí está comprobado).
    pub name: String,
    pub fp: String,
    pub sig: String,
    /// Sabe medir el retraso del vídeo (ver `pace.rs`). Las versiones antiguas no lo mandan.
    #[serde(default)]
    pub fast: bool,
}

/// Lo que va en `data` de la respuesta (`accept`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnswerData {
    pub sdp: String,
    pub session: String,
    pub name: String,
    pub fp: String,
    pub sig: String,
    /// Sabe medir el retraso del vídeo (ver `pace.rs`). Las versiones antiguas no lo mandan.
    #[serde(default)]
    pub fast: bool,
}

/// Lo que se firma: el papel, la sesión, los dos códigos y la huella DTLS.
fn binding(role: &str, session: &str, from: &str, to: &str, fp: &str) -> String {
    format!("reflex-dtls|{role}|{session}|{from}|{to}|{fp}")
}

fn verify(pubkey_b64: &str, msg: &str, sig_b64: &str) -> Result<()> {
    use ed25519_dalek::{Signature, Verifier, VerifyingKey};
    let pk: [u8; 32] = B64.decode(pubkey_b64)?.try_into().map_err(|_| anyhow!("{}", tr("clave pública de tamaño incorrecto", "public key of the wrong size")))?;
    let sig: [u8; 64] = B64.decode(sig_b64)?.try_into().map_err(|_| anyhow!("{}", tr("firma de tamaño incorrecto", "signature of the wrong size")))?;
    VerifyingKey::from_bytes(&pk)?.verify(msg.as_bytes(), &Signature::from_bytes(&sig)).map_err(|_| anyhow!("{}", tr("la firma de la conexión no es válida", "the connection's signature is not valid")))
}

/// Datos de las dos puntas que la sesión necesita conocer.
pub struct Peers<'a> {
    pub identity: &'a Identity,
    /// Nombre de este PC que verá el otro.
    pub my_name: &'a str,
    /// Código del otro PC.
    pub remote_code: &'a str,
}

/// Oferta hecha, esperando la respuesta del otro PC.
pub struct PendingCall {
    net: Net,
    pending: SdpPendingOffer,
    session: String,
    my_code: String,
    remote_code: String,
}

impl PendingCall {
    /// Quien ayuda: prepara la oferta. Devuelve la llamada pendiente y el `data` que
    /// se manda con `offer`.
    pub fn offer(p: Peers<'_>, use_stun: bool) -> Result<(Self, OfferData)> {
        let mut net = Net::new(use_stun, false)?;
        let mut change = net.rtc.sdp_api();
        change.add_channel_with_config(ChannelConfig { label: "ctl".into(), ..Default::default() });
        change.add_channel_with_config(ChannelConfig {
            label: "pos".into(),
            ordered: false,
            reliability: Reliability::MaxRetransmits { retransmits: 0 },
            ..Default::default()
        });
        let mid = change.add_media(MediaKind::Video, Direction::RecvOnly, None, None, None);
        let (offer, pending) = change.apply().ok_or_else(|| anyhow!("{}", tr("la oferta salió vacía", "the offer came out empty")))?;
        net.video_mid = Some(mid);
        let session = random_hex(8);
        let fp = net.rtc.direct_api().local_dtls_fingerprint().to_string();
        let sig = p.identity.sign_b64(binding("offer", &session, &p.identity.code, p.remote_code, &fp).as_bytes());
        let data = OfferData { sdp: offer.to_sdp_string(), session: session.clone(), name: p.my_name.to_string(), fp, sig, fast: FAST };
        Ok((Self { net, pending, session, my_code: p.identity.code.clone(), remote_code: p.remote_code.to_string() }, data))
    }

    /// Llega la respuesta. `remote_pubkey` es la que puso el servidor (la del código
    /// que contesta, ya autenticado).
    pub fn complete(mut self, answer: &AnswerData, remote_pubkey: &str, wake: impl Fn() + Send + 'static) -> Result<RtcSession> {
        if answer.session != self.session {
            bail!("{}", tr("la respuesta es de otra sesión", "the answer belongs to another session"));
        }
        verify(remote_pubkey, &binding("answer", &self.session, &self.remote_code, &self.my_code, &answer.fp), &answer.sig)?;
        let sdp = SdpAnswer::from_sdp_string(&answer.sdp).context(tr("respuesta SDP no válida", "invalid SDP answer"))?;
        self.net.rtc.sdp_api().accept_answer(self.pending, sdp).context(tr("str0m rechazó la respuesta", "str0m rejected the answer"))?;
        Ok(RtcSession::spawn(self.net, answer.fp.clone(), FAST && answer.fast, wake))
    }
}

/// El ayudado acepta: comprueba la oferta y prepara la respuesta. Devuelve la sesión
/// (ya intentando conectar) y el `data` que se manda con `accept`.
pub fn answer(p: Peers<'_>, offer: &OfferData, remote_pubkey: &str, use_stun: bool, wake: impl Fn() + Send + 'static) -> Result<(RtcSession, AnswerData)> {
    verify(remote_pubkey, &binding("offer", &offer.session, p.remote_code, &p.identity.code, &offer.fp), &offer.sig)?;
    let fast = FAST && offer.fast;
    let mut net = Net::new(use_stun, fast)?;
    let sdp = SdpOffer::from_sdp_string(&offer.sdp).context(tr("oferta SDP no válida", "invalid SDP offer"))?;
    let answer = net.rtc.sdp_api().accept_offer(sdp).context(tr("str0m rechazó la oferta", "str0m rejected the offer"))?;
    let fp = net.rtc.direct_api().local_dtls_fingerprint().to_string();
    let sig = p.identity.sign_b64(binding("answer", &offer.session, &p.identity.code, p.remote_code, &fp).as_bytes());
    let data = AnswerData { sdp: answer.to_sdp_string(), session: offer.session.clone(), name: p.my_name.to_string(), fp, sig, fast };
    Ok((RtcSession::spawn(net, offer.fp.clone(), fast, wake), data))
}

/// Atiende mensajes en un hilo de la sesión, sin pasar por la interfaz (que
/// no se pinta con la ventana minimizada): ratón, teclado y portapapeles.
pub trait DataHook: Send {
    /// Devuelve `true` si el mensaje era suyo; las respuestas van en `reply`.
    fn on_data(&mut self, ch: Channel, data: &[u8], reply: &mut Vec<(Channel, Vec<u8>)>) -> bool;
    /// Si con `newer` ya no hace falta `older`, que iba justo antes y aún no se ha atendido:
    /// quien va atrasado se pone al día en vez de acumular.
    fn replaces(&self, _newer: &[u8], _older: &[u8]) -> bool {
        false
    }
    /// Se llama a menudo (cada pocos milisegundos o con cada paquete).
    fn tick(&mut self, _reply: &mut Vec<(Channel, Vec<u8>)>) {}
}

/// Recibe en el hilo de la red el vídeo, las peticiones de fotograma clave y la
/// estimación de ancho de banda: así no esperan a que se pinte la ventana.
pub type MediaSink = Box<dyn FnMut(RtcEvent) + Send>;

/// Órdenes al hilo de la sesión.
pub enum RtcCommand {
    Send(Channel, Vec<u8>),
    /// Pone (o quita) el gancho de datos.
    Hook(Option<Box<dyn DataHook>>),
    /// Pone el destino del vídeo y pide un fotograma clave si aquí se recibe.
    Media(MediaSink),
    /// Fotograma H.264 (Annex B) con su marca de tiempo a 90 kHz.
    Video(Vec<u8>, u64),
    /// Pedir al otro lado un fotograma clave (falta una referencia).
    RequestKeyframe,
    Close,
}

/// Lo que cuenta el hilo de la sesión.
#[derive(Debug, Clone, PartialEq)]
pub enum RtcEvent {
    /// ICE, DTLS y los canales listos, y la huella comprobada.
    Connected,
    Data(Channel, Vec<u8>),
    /// Fotograma H.264 recibido (Annex B).
    Video(Vec<u8>),
    /// El otro lado pide un fotograma clave.
    KeyframeRequested,
    /// Estimación del ancho de banda de salida, en bits por segundo.
    Bitrate(u64),
    /// Imágenes por segundo que el otro lado puede descomprimir.
    MaxFps(u32),
    /// Fin de la sesión, con el motivo para el registro y la interfaz.
    Closed(CloseReason),
}

#[derive(Debug, Clone, PartialEq)]
pub enum CloseReason {
    /// Se cortó desde aquí.
    Local,
    /// No se encontró camino directo entre los dos PC.
    NoRoute,
    /// Se perdió la conexión a mitad de sesión.
    Lost,
    /// La huella DTLS no es la firmada: posible intercepción.
    Tampered,
    Error(String),
}

pub struct RtcSession {
    commands: Sender<RtcCommand>,
    pub events: Receiver<RtcEvent>,
}

impl RtcSession {
    fn spawn(net: Net, expected_fp: String, fast: bool, wake: impl Fn() + Send + 'static) -> Self {
        let (cmd_tx, cmd_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        std::thread::Builder::new()
            .name("desk-rtc".into())
            .spawn(move || {
                let emit = |e: RtcEvent| {
                    let _ = ev_tx.send(e);
                    wake();
                };
                let reason = run(net, &expected_fp, fast, &cmd_rx, &emit);
                crate::logs::log(format!("Sesión WebRTC terminada: {reason:?}"));
                emit(RtcEvent::Closed(reason));
            })
            .expect("no se pudo crear el hilo de la sesión");
        Self { commands: cmd_tx, events: ev_rx }
    }

    pub fn send(&self, ch: Channel, data: Vec<u8>) {
        let _ = self.commands.send(RtcCommand::Send(ch, data));
    }

    pub fn close(&self) {
        let _ = self.commands.send(RtcCommand::Close);
    }

    pub fn set_hook(&self, hook: Option<Box<dyn DataHook>>) {
        let _ = self.commands.send(RtcCommand::Hook(hook));
    }

    /// Para mandar desde otros hilos (gancho de teclado, portapapeles).
    pub fn data_sink(&self) -> impl Fn(Channel, Vec<u8>) + Send + Sync + Clone + 'static {
        let tx = self.commands.clone();
        move |ch, data| {
            let _ = tx.send(RtcCommand::Send(ch, data));
        }
    }

    pub fn set_media(&self, sink: MediaSink) {
        let _ = self.commands.send(RtcCommand::Media(sink));
    }

    /// Para pedir un fotograma clave desde el hilo que decodifica.
    /// Para el hilo de vídeo: dice al otro PC cuántas imágenes por segundo da abasto.
    pub fn max_fps_sink(&self) -> impl Fn(u32) + Send + 'static {
        let tx = self.commands.clone();
        move |fps| {
            let _ = tx.send(RtcCommand::Send(Channel::Pos, max_fps(fps)));
        }
    }

    pub fn keyframe_request(&self) -> impl Fn() + Send + 'static {
        let tx = self.commands.clone();
        move || {
            let _ = tx.send(RtcCommand::RequestKeyframe);
        }
    }

    /// Para el hilo que codifica: manda fotogramas sin pasar por la interfaz.
    pub fn video_sink(&self) -> impl Fn(Vec<u8>, u64) + Send + Clone + 'static {
        let tx = self.commands.clone();
        move |data, t| {
            let _ = tx.send(RtcCommand::Video(data, t));
        }
    }
}

impl Drop for RtcSession {
    fn drop(&mut self) {
        self.close();
    }
}

// --- Red ---------------------------------------------------------------------

struct Net {
    /// La entrada del router se cierra con la conexión.
    _door: Option<Door>,
    rtc: Rtc,
    sockets: Vec<UdpSocket>,
    video_mid: Option<Mid>,
}

impl Net {
    /// `fast`: sin el reparto de WebRTC, que guarda el vídeo en cola.
    fn new(use_stun: bool, fast: bool) -> Result<Self> {
        str0m::crypto::from_feature_flags().install_process_default();
        let mut rtc = Rtc::builder().clear_codecs().enable_h264(true).enable_bwe((!fast).then(|| Bitrate::kbps(5000))).build(Instant::now());
        let (sockets, door) = gather(&mut rtc, use_stun)?;
        Ok(Self { rtc, sockets, video_mid: None, _door: door })
    }
}

/// Un socket UDP por cada dirección útil de este PC, con su candidato local, los que ve el
/// STUN desde fuera y el de la entrada que abra el router.
fn gather(rtc: &mut Rtc, use_stun: bool) -> Result<(Vec<UdpSocket>, Option<Door>)> {
    let mut sockets = Vec::new();
    let mut v6 = 0;
    for iface in if_addrs::get_if_addrs().context(tr("no se pudieron leer las interfaces de red", "couldn't read the network interfaces"))? {
        let ip = iface.ip();
        match ip {
            IpAddr::V4(ip) if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() => continue,
            IpAddr::V4(_) => {}
            // De IPv6, solo las públicas (2000::/3): no necesitan nada del router. Windows
            // tiene varias a la vez, y con dos basta.
            IpAddr::V6(ip) if !use_stun || ip.segments()[0] & 0xe000 != 0x2000 || v6 >= 2 => continue,
            IpAddr::V6(_) => v6 += 1,
        }
        let Ok(sock) = UdpSocket::bind((ip, 0)) else { continue };
        let local = sock.local_addr()?;
        if let Ok(c) = Candidate::host(local, "udp") {
            rtc.add_local_candidate(c);
            sock.set_nonblocking(true)?;
            grow_buffers(&sock);
            sockets.push(sock);
        }
    }
    if sockets.is_empty() {
        bail!("{}", tr("este PC no tiene ninguna red conectada", "this PC isn't connected to a network"));
    }
    let mut door = None;
    if use_stun {
        let locals = sockets.iter().filter_map(|s| s.local_addr().ok()).filter(|a| a.is_ipv4()).collect();
        let (asked, begin) = (crate::router::open(locals), Instant::now());
        let seen = stun_all(&sockets);
        door = asked.recv_timeout(Duration::from_millis(1500).saturating_sub(begin.elapsed())).ok();
        let moves = seen.iter().any(|(m, b)| seen.iter().any(|(m2, b2)| b == b2 && m != m2));
        let note = if seen.is_empty() { "no se sabe la dirección pública" } else if moves { "cambia de puerto con cada destino" } else { "normal" };
        crate::logs::log(format!("Red: {note}; entrada en el router: {}; IPv6: {}", if door.is_some() { "sí" } else { "no" }, if v6 > 0 { "sí" } else { "no" }));
        for (mapped, base) in door.iter().map(|d| (d.outside, d.inside)).chain(seen) {
            if mapped != base {
                if let Ok(c) = Candidate::server_reflexive(mapped, base, "udp") {
                    rtc.add_local_candidate(c);
                }
            }
        }
    }
    Ok((sockets, door))
}

/// Una imagen entera llega de golpe y no cabe en el búfer que pone Windows (64 KB).
fn grow_buffers(sock: &UdpSocket) {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket as _;
        use windows_sys::Win32::Networking::WinSock::{SO_RCVBUF, SO_SNDBUF, SOL_SOCKET, setsockopt};
        let size: i32 = 2 << 20;
        for opt in [SO_RCVBUF, SO_SNDBUF] {
            unsafe { setsockopt(sock.as_raw_socket() as _, SOL_SOCKET, opt, (&raw const size).cast(), 4) };
        }
    }
    // En Mac el de recibir ya es grande, pero el de enviar es de 9 KB.
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd as _;
        let size: libc::c_int = 2 << 20;
        for opt in [libc::SO_RCVBUF, libc::SO_SNDBUF] {
            unsafe { libc::setsockopt(sock.as_raw_fd(), libc::SOL_SOCKET, opt, (&raw const size).cast(), 4) };
        }
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    let _ = sock;
}

/// Pregunta a dos servidores STUN por la dirección pública de cada socket, y repite si no
/// contestan. Devuelve (pública, local), sin repetidas.
fn stun_all(sockets: &[UdpSocket]) -> Vec<(SocketAddr, SocketAddr)> {
    let servers: Vec<SocketAddr> = crate::config::STUN_SERVERS.iter().filter_map(|s| s.to_socket_addrs().ok()?.find(|a| a.is_ipv4())).collect();
    if servers.is_empty() {
        crate::logs::log("STUN: no se encuentra ningún servidor");
        return Vec::new();
    }
    ask_stun(sockets, &servers)
}

fn ask_stun(sockets: &[UdpSocket], servers: &[SocketAddr]) -> Vec<(SocketAddr, SocketAddr)> {
    let mut pending: Vec<(usize, SocketAddr, [u8; 12])> = Vec::new();
    for (i, s) in sockets.iter().enumerate() {
        if s.local_addr().is_ok_and(|a| a.is_ipv4()) {
            for server in servers {
                let mut tx = [0u8; 12];
                let _ = getrandom::fill(&mut tx);
                pending.push((i, *server, tx));
            }
        }
    }
    let mut out: Vec<(SocketAddr, SocketAddr)> = Vec::new();
    let begin = Instant::now();
    let mut deadline = begin + Duration::from_millis(1500);
    let mut ask_at = begin;
    let mut buf = [0u8; 1500];
    while !pending.is_empty() && Instant::now() < deadline {
        if Instant::now() >= ask_at {
            ask_at += Duration::from_millis(250);
            for (i, server, tx) in &pending {
                let mut req = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42];
                req.extend_from_slice(tx);
                let _ = sockets[*i].send_to(&req, server);
            }
        }
        for (i, s) in sockets.iter().enumerate() {
            while let Ok((n, _)) = s.recv_from(&mut buf) {
                let Some(at) = pending.iter().position(|(j, _, tx)| *j == i && parse_stun_response(&buf[..n], tx).is_some()) else { continue };
                let (_, _, tx) = pending.swap_remove(at);
                let found = (parse_stun_response(&buf[..n], &tx).unwrap(), s.local_addr().unwrap());
                if !out.contains(&found) {
                    out.push(found);
                }
                // Ya hay una: a las redes sin salida (máquinas virtuales) no se las espera.
                deadline = deadline.min(Instant::now() + Duration::from_millis(350));
            }
        }
        std::thread::sleep(Duration::from_millis(3));
    }
    out
}

/// Lee la dirección de una respuesta STUN Binding (XOR-MAPPED-ADDRESS o MAPPED-ADDRESS).
fn parse_stun_response(b: &[u8], tx: &[u8; 12]) -> Option<SocketAddr> {
    if b.len() < 20 || b[0..2] != [0x01, 0x01] || b[4..8] != [0x21, 0x12, 0xA4, 0x42] || &b[8..20] != tx {
        return None;
    }
    let len = u16::from_be_bytes([b[2], b[3]]) as usize;
    let attrs = b.get(20..20 + len)?;
    let mut i = 0;
    let mut plain = None;
    while i + 4 <= attrs.len() {
        let kind = u16::from_be_bytes([attrs[i], attrs[i + 1]]);
        let alen = u16::from_be_bytes([attrs[i + 2], attrs[i + 3]]) as usize;
        let v = attrs.get(i + 4..i + 4 + alen)?;
        if v.len() >= 8 && v[1] == 0x01 {
            let port = u16::from_be_bytes([v[2], v[3]]);
            let ip = [v[4], v[5], v[6], v[7]];
            match kind {
                0x0020 => {
                    let port = port ^ 0x2112;
                    let ip = [ip[0] ^ 0x21, ip[1] ^ 0x12, ip[2] ^ 0xA4, ip[3] ^ 0x42];
                    return Some(SocketAddr::from((ip, port)));
                }
                0x0001 => plain = Some(SocketAddr::from((ip, port))),
                _ => {}
            }
        }
        i += 4 + alen.div_ceil(4) * 4;
    }
    plain
}

// --- El gancho de datos, en su hilo -------------------------------------------

enum HookOut {
    Reply(Channel, Vec<u8>),
    /// No era para el gancho: que siga hacia la interfaz.
    NotMine(Channel, Vec<u8>),
}

/// El gancho va en un hilo aparte: mover el ratón depende de los demás programas del PC, y
/// si alguno lo frena no puede parar ni la imagen ni la conexión.
struct HookThread {
    give: Option<Sender<(Channel, Vec<u8>)>>,
    out: Receiver<HookOut>,
    ended: Receiver<()>,
    /// La sesión ha terminado: lo que quede por atender ya no vale.
    stop: Arc<AtomicBool>,
    /// Mensajes por atender.
    queued: Arc<AtomicUsize>,
}

/// Con tantos por atender, el hilo no va a ponerse al día: se deja de controlar.
const MAX_QUEUED: usize = 20_000;

impl HookThread {
    fn start(mut hook: Box<dyn DataHook>) -> Self {
        let (give, rx) = channel::<(Channel, Vec<u8>)>();
        let (tx, out) = channel();
        let (end, ended) = channel();
        let (stop, queued) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicUsize::new(0)));
        let (stopped, left) = (stop.clone(), queued.clone());
        std::thread::Builder::new()
            .name("desk-datos".into())
            .spawn(move || {
                let mut waiting: std::collections::VecDeque<(Channel, Vec<u8>)> = Default::default();
                let mut replies = Vec::new();
                while !stopped.load(Ordering::Acquire) {
                    if waiting.is_empty() {
                        match rx.recv_timeout(Duration::from_millis(1)) {
                            Ok(m) => waiting.push_back(m),
                            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                        }
                    }
                    waiting.extend(rx.try_iter());
                    // Se mira otra vez: ha podido cortarse mientras esperaba.
                    if stopped.load(Ordering::Acquire) {
                        break;
                    }
                    if let Some((ch, data)) = waiting.pop_front() {
                        left.fetch_sub(1, Ordering::Relaxed);
                        // Si va atrasado, de los movimientos seguidos basta con el último.
                        if !waiting.front().is_some_and(|(c, newer)| *c == ch && hook.replaces(newer, &data)) && !hook.on_data(ch, &data, &mut replies) {
                            let _ = tx.send(HookOut::NotMine(ch, data));
                        }
                    }
                    hook.tick(&mut replies);
                    for (ch, data) in replies.drain(..) {
                        let _ = tx.send(HookOut::Reply(ch, data));
                    }
                }
                drop(hook);
                let _ = end.send(());
            })
            .expect("no se pudo crear el hilo de datos");
        Self { give: Some(give), out, ended, stop, queued }
    }

    fn give(&self, ch: Channel, data: Vec<u8>) {
        let Some(g) = self.give.as_ref().filter(|_| !self.stop.load(Ordering::Acquire)) else { return };
        if self.queued.fetch_add(1, Ordering::Relaxed) >= MAX_QUEUED {
            crate::logs::log("Ratón y teclado: demasiado atraso, se deja de controlar en esta conexión");
            self.stop.store(true, Ordering::Release);
            return;
        }
        let _ = g.send((ch, data));
    }
}

impl Drop for HookThread {
    fn drop(&mut self) {
        // Suelta lo pulsado y los ganchos antes de seguir; si está atascado, no se le espera,
        // pero al despertar no aplica nada de lo que quedara: la persona ya ha cortado.
        self.stop.store(true, Ordering::Release);
        self.give = None;
        if self.ended.recv_timeout(Duration::from_millis(500)).is_err() {
            crate::logs::log("Ratón y teclado: no terminan, se sigue sin ellos");
        }
    }
}

// --- Bucle de la sesión -------------------------------------------------------

fn run(mut net: Net, expected_fp: &str, fast: bool, commands: &Receiver<RtcCommand>, emit: &impl Fn(RtcEvent)) -> CloseReason {
    let started = Instant::now();
    let mut next_timeout = Instant::now();
    let mut wound = started;
    let mut channels: HashMap<Channel, ChannelId> = HashMap::new();
    let mut connected = false;
    let mut announced = false;
    let mut disconnected_since: Option<Instant> = None;
    let mut buf = vec![0u8; 2000];
    let mut hook: Option<HookThread> = None;
    let mut replies: Vec<(Channel, Vec<u8>)> = Vec::new();
    let mut media: Option<MediaSink> = None;
    let mut meter = Meter::new(started);
    let mut control = Control::new(started);
    // Falta una referencia: se pide el fotograma clave hasta que llega.
    let mut wants_key: Option<Instant> = None;
    let emit_media = |media: &mut Option<MediaSink>, e: RtcEvent| match media {
        Some(m) => m(e),
        None => emit(e),
    };

    macro_rules! drain {
        () => {
            match drain(&mut net, &mut next_timeout) {
                Ok(events) => {
                    for e in events {
                        match e {
                            Event::Connected => {
                                connected = true;
                                // Margen para el estimador: de 300 kbps a 16 Mbps.
                                net.rtc.bwe().set_bitrate(Bitrate::kbps(300), Bitrate::kbps(16000));
                                let seen = net.rtc.direct_api().remote_dtls_fingerprint().map(|f| f.to_string());
                                if seen.as_deref() != Some(expected_fp) {
                                    crate::logs::log(format!("Huella DTLS distinta de la firmada: {seen:?}"));
                                    net.rtc.disconnect();
                                    return CloseReason::Tampered;
                                }
                            }
                            Event::IceConnectionStateChange(IceConnectionState::Disconnected) => {
                                disconnected_since.get_or_insert_with(Instant::now);
                            }
                            Event::IceConnectionStateChange(IceConnectionState::Connected | IceConnectionState::Completed) => {
                                disconnected_since = None;
                            }
                            Event::ChannelOpen(id, label) => {
                                if let Some(ch) = Channel::from_label(&label) {
                                    channels.insert(ch, id);
                                }
                            }
                            Event::ChannelData(d) => {
                                if let Some(fps) = read_max_fps(&d.data) {
                                    emit_media(&mut media, RtcEvent::MaxFps(fps));
                                    continue;
                                }
                                if let Some(r) = fast.then(|| read_report(&d.data)).flatten() {
                                    if let Some(bps) = control.report(r, Instant::now()) {
                                        emit_media(&mut media, RtcEvent::Bitrate(bps));
                                    }
                                    continue;
                                }
                                if let Some((&ch, _)) = channels.iter().find(|(_, id)| **id == d.id) {
                                    match &hook {
                                        Some(h) => h.give(ch, d.data),
                                        None => emit(RtcEvent::Data(ch, d.data)),
                                    }
                                }
                            }
                            Event::MediaAdded(m) if m.kind == MediaKind::Video => net.video_mid = Some(m.mid),
                            Event::MediaData(d) => {
                                meter.frame(Instant::now(), d.time.as_seconds() * 1000.0, d.data.len(), !d.contiguous);
                                if !d.contiguous {
                                    request_keyframe(&mut net);
                                    wants_key = Some(Instant::now());
                                } else if wants_key.is_some() && has_idr(&d.data) {
                                    wants_key = None;
                                }
                                emit_media(&mut media, RtcEvent::Video(d.data.to_vec()));
                            }
                            Event::KeyframeRequest(_) => emit_media(&mut media, RtcEvent::KeyframeRequested),
                            Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => emit_media(&mut media, RtcEvent::Bitrate(estimate.as_u64())),
                            Event::ChannelClose(id) => {
                                if channels.get(&Channel::Ctl) == Some(&id) {
                                    return CloseReason::Lost;
                                }
                            }
                            _ => {}
                        }
                    }
                }
                Err(e) => return CloseReason::Error(format!("{e:#}")),
            }
        };
    }

    drain!();
    loop {
        let mut busy = false;

        if fast {
            let now = Instant::now();
            if let Some(r) = meter.report(now) {
                replies.push((Channel::Pos, serde_json::to_vec(&r).unwrap_or_default()));
            }
            if let Some(bps) = control.tick(now) {
                emit_media(&mut media, RtcEvent::Bitrate(bps));
            }
        }
        if wants_key.is_some_and(|t| t.elapsed() > Duration::from_millis(250)) {
            wants_key = Some(Instant::now());
            request_keyframe(&mut net);
            drain!();
        }

        // Lo que el gancho quiera contestar o mandar.
        for out in hook.iter().flat_map(|h| h.out.try_iter()) {
            match out {
                HookOut::Reply(ch, data) => replies.push((ch, data)),
                HookOut::NotMine(ch, data) => emit(RtcEvent::Data(ch, data)),
            }
        }
        let mut full = false;
        for (ch, data) in std::mem::take(&mut replies) {
            // Con el canal lleno no se pierden los de `ctl`: se guardan, en orden.
            if full && ch == Channel::Ctl {
                replies.push((ch, data));
                continue;
            }
            let sent = channels.get(&ch).copied().and_then(|id| net.rtc.channel(id)).map(|mut c| c.write(true, &data));
            if matches!(sent, Some(Ok(false))) && ch == Channel::Ctl {
                full = true;
                replies.push((ch, data));
                continue;
            }
            busy = true;
            drain!();
        }

        // Órdenes de la interfaz.
        loop {
            match commands.try_recv() {
                Ok(RtcCommand::Hook(h)) => {
                    // Primero se cierra el que había: el siguiente usa las mismas cosas.
                    drop(hook.take());
                    hook = h.map(HookThread::start);
                }
                Ok(RtcCommand::Media(m)) => {
                    media = Some(m);
                    if fast {
                        emit_media(&mut media, RtcEvent::Bitrate(control.bps as u64));
                    }
                    request_keyframe(&mut net);
                    drain!();
                }
                Ok(RtcCommand::Send(ch, data)) => {
                    busy = true;
                    if let Some(id) = channels.get(&ch).copied() {
                        if let Some(mut c) = net.rtc.channel(id) {
                            if let Err(e) = c.write(true, &data) {
                                crate::logs::log(format!("Canal {}: {e}", ch.label()));
                            }
                        }
                    }
                    drain!();
                }
                Ok(RtcCommand::Video(data, t)) => {
                    busy = true;
                    control.sent(data.len());
                    if let Some(mid) = net.video_mid {
                        if let Some(w) = net.rtc.writer(mid) {
                            let pt = w.payload_params().find(|p| p.spec().codec == Codec::H264).map(|p| p.pt());
                            if let Some(pt) = pt {
                                if let Err(e) = w.write(pt, Instant::now(), MediaTime::from_90khz(t), data) {
                                    crate::logs::log(format!("Vídeo: {e}"));
                                }
                            }
                        }
                    }
                    drain!();
                }
                Ok(RtcCommand::RequestKeyframe) => {
                    request_keyframe(&mut net);
                    drain!();
                }
                Ok(RtcCommand::Close) | Err(TryRecvError::Disconnected) => {
                    net.rtc.disconnect();
                    let _ = drain(&mut net, &mut next_timeout);
                    return CloseReason::Local;
                }
                Err(TryRecvError::Empty) => break,
            }
        }

        // Paquetes de la red.
        for i in 0..net.sockets.len() {
            // Con tope: por mucho que llegue, lo que hay que mandar también sale.
            for _ in 0..256 {
                let sock = &net.sockets[i];
                match sock.recv_from(&mut buf) {
                    Ok((n, source)) => {
                        busy = true;
                        let destination = sock.local_addr().unwrap();
                        let Ok(contents) = buf[..n].try_into() else { continue };
                        let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source, destination, contents });
                        if net.rtc.accepts(&input) {
                            if let Err(e) = net.rtc.handle_input(input) {
                                return CloseReason::Error(e.to_string());
                            }
                            drain!();
                        }
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    // Windows avisa así si un datagrama anterior no tenía destino.
                    Err(e) if e.kind() == ErrorKind::ConnectionReset => continue,
                    // Un datagrama que no cabe (Windows, WSAEMSGSIZE) no es nuestro.
                    Err(e) if e.raw_os_error() == Some(10040) => continue,
                    Err(e) => return CloseReason::Error(e.to_string()),
                }
            }
        }

        // Reloj.
        let now = Instant::now();
        // Sin el estimador, str0m no pide la primera cuerda (dice «dentro de diez años») y nadie
        // sale a buscar al otro PC: mientras no haya conexión se le da siempre.
        if now >= next_timeout || !announced && now - wound > Duration::from_millis(10) {
            wound = now;
            if let Err(e) = net.rtc.handle_input(Input::Timeout(now)) {
                return CloseReason::Error(e.to_string());
            }
            drain!();
        }

        if connected && !announced && channels.contains_key(&Channel::Ctl) && channels.contains_key(&Channel::Pos) {
            announced = true;
            crate::logs::log(format!("Sesión WebRTC conectada en {} ms", started.elapsed().as_millis()));
            emit(RtcEvent::Connected);
        }
        if !announced && started.elapsed() > CONNECT_TIMEOUT {
            return CloseReason::NoRoute;
        }
        if disconnected_since.is_some_and(|t| t.elapsed() > DISCONNECT_GRACE) || !net.rtc.is_alive() {
            return CloseReason::Lost;
        }
        if !busy {
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}

/// Vacía `poll_output` hasta el siguiente `Timeout` (regla de str0m) y devuelve los
/// eventos para que el bucle los atienda.
fn drain(net: &mut Net, next_timeout: &mut Instant) -> Result<Vec<Event>> {
    let mut events = Vec::new();
    loop {
        match net.rtc.poll_output()? {
            Output::Timeout(t) => {
                *next_timeout = t;
                return Ok(events);
            }
            Output::Transmit(t) => {
                if let Some(s) = net.sockets.iter().find(|s| s.local_addr().ok() == Some(t.source)) {
                    let _ = s.send_to(&t.contents, t.destination);
                }
            }
            Output::Event(e) => events.push(e),
        }
    }
}

fn request_keyframe(net: &mut Net) {
    if let Some(mid) = net.video_mid {
        if let Some(mut w) = net.rtc.writer(mid) {
            let _ = w.request_keyframe(None, KeyframeRequestKind::Pli);
        }
    }
}

fn read_report(data: &[u8]) -> Option<Report> {
    data.starts_with(b"{\"fbq\"").then(|| serde_json::from_slice(data).ok()).flatten()
}

/// Quien ayuda no puede descomprimir más imágenes por segundo que estas.
fn max_fps(fps: u32) -> Vec<u8> {
    format!("{{\"maxfps\":{fps}}}").into_bytes()
}

fn read_max_fps(data: &[u8]) -> Option<u32> {
    std::str::from_utf8(data).ok()?.strip_prefix("{\"maxfps\":")?.strip_suffix('}')?.parse().ok()
}

pub fn has_idr(data: &[u8]) -> bool {
    data.windows(4).any(|w| w[..3] == [0, 0, 1] && w[3] & 31 == 5)
}

fn random_hex(bytes: usize) -> String {
    let mut b = vec![0u8; bytes];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wait(s: &RtcSession, pred: impl Fn(&RtcEvent) -> bool) -> RtcEvent {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let e = s.events.recv_timeout(left).expect("no llegó el evento esperado");
            if pred(&e) {
                return e;
            }
        }
    }

    #[test]
    fn dos_pc_se_conectan_y_hablan() {
        let helper = Identity::ephemeral("111111111");
        let helped = Identity::ephemeral("222222222");
        let (call, offer) = PendingCall::offer(Peers { identity: &helper, my_name: "Alejandro", remote_code: &helped.code }, false).unwrap();
        let (b, answer) = answer(Peers { identity: &helped, my_name: "Mamá", remote_code: &helper.code }, &offer, &helper.pubkey_b64(), false, || {}).unwrap();
        let a = call.complete(&answer, &helped.pubkey_b64(), || {}).unwrap();
        wait(&a, |e| *e == RtcEvent::Connected);
        wait(&b, |e| *e == RtcEvent::Connected);
        a.send(Channel::Ctl, b"hola".to_vec());
        assert_eq!(wait(&b, |e| matches!(e, RtcEvent::Data(..))), RtcEvent::Data(Channel::Ctl, b"hola".to_vec()));
        b.send(Channel::Pos, b"x=1".to_vec());
        assert_eq!(wait(&a, |e| matches!(e, RtcEvent::Data(..))), RtcEvent::Data(Channel::Pos, b"x=1".to_vec()));
        a.close();
        assert_eq!(wait(&a, |e| matches!(e, RtcEvent::Closed(_))), RtcEvent::Closed(CloseReason::Local));
    }

    /// Atiende cada mensaje tan despacio como se le diga, y cuenta los que atiende.
    struct Slow(Duration, std::sync::Arc<std::sync::Mutex<Vec<Vec<u8>>>>);

    impl DataHook for Slow {
        fn on_data(&mut self, _: Channel, data: &[u8], _: &mut Vec<(Channel, Vec<u8>)>) -> bool {
            std::thread::sleep(self.0);
            self.1.lock().unwrap().push(data.to_vec());
            true
        }

        fn replaces(&self, _: &[u8], _: &[u8]) -> bool {
            true
        }
    }

    /// Lo que estaba en cola al cortar no se aplica después.
    #[test]
    fn al_cortar_no_se_aplica_lo_que_quedaba() {
        struct Clicks(std::sync::Arc<std::sync::Mutex<u32>>);
        impl DataHook for Clicks {
            fn on_data(&mut self, _: Channel, _: &[u8], _: &mut Vec<(Channel, Vec<u8>)>) -> bool {
                std::thread::sleep(Duration::from_millis(700));
                *self.0.lock().unwrap() += 1;
                true
            }
        }
        let done = std::sync::Arc::new(std::sync::Mutex::new(0));
        let h = HookThread::start(Box::new(Clicks(done.clone())));
        (0..100).for_each(|_| h.give(Channel::Ctl, b"clic".to_vec()));
        std::thread::sleep(Duration::from_millis(100));
        drop(h);
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!(*done.lock().unwrap(), 1, "solo el que ya estaba a medias");
    }

    /// Si al PC ayudado le cuesta mover el ratón, la imagen tiene que seguir llegando.
    #[test]
    fn un_raton_atascado_no_para_la_imagen() {
        for stuck in [Duration::from_millis(20), Duration::from_secs(4)] {
            let (helper, helped) = (Identity::ephemeral("111111111"), Identity::ephemeral("222222222"));
            let (call, offer) = PendingCall::offer(Peers { identity: &helper, my_name: "A", remote_code: &helped.code }, false).unwrap();
            let (b, ans) = answer(Peers { identity: &helped, my_name: "B", remote_code: &helper.code }, &offer, &helper.pubkey_b64(), false, || {}).unwrap();
            let a = call.complete(&ans, &helped.pubkey_b64(), || {}).unwrap();
            wait(&a, |e| *e == RtcEvent::Connected);
            wait(&b, |e| *e == RtcEvent::Connected);
            let moves = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
            b.set_hook(Some(Box::new(Slow(stuck, moves.clone()))));
            let (tx, rx) = channel();
            a.set_media(Box::new(move |e| {
                if let RtcEvent::Video(_) = e {
                    let _ = tx.send(());
                }
            }));
            let out = b.video_sink();
            let mut picture = vec![0, 0, 0, 1, 0x65];
            picture.resize(3000, 0x5A);
            // Dos segundos: el ratón cada 4 ms y la imagen a 60 por segundo.
            let begin = Instant::now();
            for i in 0..500u32 {
                a.send(Channel::Pos, i.to_string().into_bytes());
                if i % 4 == 0 {
                    out(picture.clone(), i as u64 * 360);
                }
                std::thread::sleep((begin + Duration::from_millis(i as u64 * 4)).saturating_duration_since(Instant::now()));
            }
            let seen = rx.try_iter().count();
            assert!(seen > 100, "con el ratón a {stuck:?} solo llegan {seen} imágenes de 125");
            if stuck < Duration::from_secs(1) {
                // Y el ratón va por donde toca, no con segundos de retraso.
                std::thread::sleep(Duration::from_millis(150));
                assert_eq!(moves.lock().unwrap().last().unwrap(), b"499");
            }
        }
    }

    /// Pone un «internet» de mentira entre los dos: con retardo, pérdidas, y sin que ninguno
    /// sepa la dirección real del otro. Devuelve las dos SDP con las direcciones cambiadas.
    fn internet(offer: &str, answer: &str, delay: Duration, loss: u32) -> (String, String) {
        let ip = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("1.1.1.1:80").and(s.local_addr())).unwrap().ip();
        // El candidato de la red buena; los demás se quitan.
        let cut = |sdp: &str, to: SocketAddr| {
            let (mut real, mut out) = (None, Vec::new());
            for l in sdp.lines() {
                if l.starts_with("a=candidate:") {
                    let mut f: Vec<String> = l.split(' ').map(Into::into).collect();
                    if f[4] != ip.to_string() || real.is_some() {
                        continue;
                    }
                    real = Some(format!("{}:{}", f[4], f[5]).parse::<SocketAddr>().unwrap());
                    (f[4], f[5]) = (to.ip().to_string(), to.port().to_string());
                    out.push(f.join(" "));
                } else {
                    out.push(l.to_string());
                }
            }
            (out.join("\r\n") + "\r\n", real.unwrap())
        };
        let (pa, pb) = (UdpSocket::bind((ip, 0)).unwrap(), UdpSocket::bind((ip, 0)).unwrap());
        let (o, ra) = cut(offer, pa.local_addr().unwrap());
        let (a, rb) = cut(answer, pb.local_addr().unwrap());
        // Lo que llega a `pb` (lo manda A) sale por `pa` hacia B, y al revés.
        for (inp, out, to, seed) in [(pb.try_clone().unwrap(), pa.try_clone().unwrap(), rb, 1u32), (pa, pb, ra, 2)] {
            let (tx, rx) = channel::<(Instant, Vec<u8>)>();
            std::thread::spawn(move || {
                let (mut buf, mut r) = ([0u8; 2048], seed);
                while let Ok((n, _)) = inp.recv_from(&mut buf) {
                    r = r.wrapping_mul(1_103_515_245).wrapping_add(12345);
                    if (r >> 16) % 100 >= loss && tx.send((Instant::now() + delay, buf[..n].to_vec())).is_err() {
                        break;
                    }
                }
            });
            std::thread::spawn(move || {
                for (at, d) in rx {
                    std::thread::sleep(at.saturating_duration_since(Instant::now()));
                    let _ = out.send_to(&d, to);
                }
            });
        }
        (o, a)
    }

    /// Dos PC con internet en medio. Devuelve cuánto tardan en conectar, si conectan.
    fn connect_over_internet(fast: bool, delay: u64, loss: u32) -> Option<u128> {
        let (helper, helped) = (Identity::ephemeral("111111111"), Identity::ephemeral("222222222"));
        let (call, mut offer) = PendingCall::offer(Peers { identity: &helper, my_name: "A", remote_code: &helped.code }, false).unwrap();
        offer.fast = fast;
        // Las direcciones cambiadas hay que saberlas antes de contestar: se reserva el sitio.
        let ip = UdpSocket::bind("0.0.0.0:0").and_then(|s| s.connect("1.1.1.1:80").and(s.local_addr())).unwrap().ip();
        let begin = Instant::now();
        let hidden: String = offer.sdp.lines().filter(|l| !l.starts_with("a=candidate:")).map(|l| format!("{l}\r\n")).collect();
        let real = std::mem::replace(&mut offer.sdp, hidden);
        let _ = ip;
        let (b, mut answer) = answer(Peers { identity: &helped, my_name: "B", remote_code: &helper.code }, &offer, &helper.pubkey_b64(), false, || {}).unwrap();
        let (_, a_sdp) = internet(&real, &answer.sdp, Duration::from_millis(delay), loss);
        answer.sdp = a_sdp;
        std::thread::sleep(Duration::from_millis(delay * 2));
        let a = call.complete(&answer, &helped.pubkey_b64(), || {}).unwrap();
        for s in [&a, &b] {
            loop {
                match s.events.recv_timeout(Duration::from_secs(20)) {
                    Ok(RtcEvent::Connected) => break,
                    Ok(RtcEvent::Closed(r)) => {
                        println!("  no conecta: {r:?}");
                        return None;
                    }
                    Ok(_) => {}
                    Err(_) => return None,
                }
            }
        }
        Some(begin.elapsed().as_millis())
    }

    /// Saliendo por el router de verdad y volviendo a entrar: solo con direcciones públicas.
    #[test]
    #[ignore]
    fn conectan_por_el_router() {
        for fast in [false, true, true, true] {
            let (helper, helped) = (Identity::ephemeral("111111111"), Identity::ephemeral("222222222"));
            let public = |sdp: &str| {
                let mut kinds = Vec::new();
                let out: String = sdp
                    .lines()
                    .filter(|l| {
                        if l.starts_with("a=candidate:") {
                            kinds.push(l.split(' ').skip_while(|w| *w != "typ").nth(1).unwrap_or("?").to_string());
                        }
                        !l.starts_with("a=candidate:") || l.contains("typ srflx")
                    })
                    .map(|l| format!("{l}\r\n"))
                    .collect();
                (out, kinds)
            };
            let (call, mut offer) = PendingCall::offer(Peers { identity: &helper, my_name: "A", remote_code: &helped.code }, true).unwrap();
            offer.fast = fast;
            let (sdp, k) = public(&offer.sdp);
            println!("candidatos: {k:?}");
            offer.sdp = sdp;
            let begin = Instant::now();
            let (b, mut answer) = answer(Peers { identity: &helped, my_name: "B", remote_code: &helper.code }, &offer, &helper.pubkey_b64(), true, || {}).unwrap();
            answer.sdp = public(&answer.sdp).0;
            let a = call.complete(&answer, &helped.pubkey_b64(), || {}).unwrap();
            let ok = [&a, &b].iter().all(|s| loop {
                match s.events.recv_timeout(Duration::from_secs(20)) {
                    Ok(RtcEvent::Connected) => break true,
                    Ok(RtcEvent::Closed(_)) | Err(_) => break false,
                    Ok(_) => {}
                }
            });
            println!("RESULTADO {}: conecta {ok} en {} ms", if fast { "nuevo" } else { "publicado" }, begin.elapsed().as_millis());
        }
    }

    #[test]
    #[ignore]
    fn conectan_por_internet() {
        let jobs: Vec<_> = [(false, 20, 0), (true, 20, 0), (false, 60, 2), (true, 60, 2), (false, 120, 5), (true, 120, 5)]
            .into_iter()
            .flat_map(|j| [j; 3])
            .map(|(f, d, l)| std::thread::spawn(move || (f, d, l, connect_over_internet(f, d, l))))
            .collect();
        for j in jobs {
            let (f, d, l, r) = j.join().unwrap();
            println!("{} con {d} ms y {l} % perdido: {r:?} ms", if f { "nuevo    " } else { "publicado" });
        }
    }

    #[test]
    fn rechaza_firmas_que_no_son_del_que_llama() {
        let helper = Identity::ephemeral("111111111");
        let helped = Identity::ephemeral("222222222");
        let impostor = Identity::ephemeral("333333333");
        let (_call, offer) = PendingCall::offer(Peers { identity: &helper, my_name: "A", remote_code: &helped.code }, false).unwrap();
        // La clave que dice el servidor no es la que firmó.
        assert!(answer(Peers { identity: &helped, my_name: "B", remote_code: &helper.code }, &offer, &impostor.pubkey_b64(), false, || {}).is_err());
        // Huella cambiada por el camino.
        let mut bad = offer.clone();
        bad.fp = bad.fp.replace(':', "-");
        assert!(answer(Peers { identity: &helped, my_name: "B", remote_code: &helper.code }, &bad, &helper.pubkey_b64(), false, || {}).is_err());
    }

    #[test]
    fn lee_respuestas_stun() {
        let tx = [7u8; 12];
        let mut r = vec![0x01, 0x01, 0x00, 0x0c, 0x21, 0x12, 0xA4, 0x42];
        r.extend_from_slice(&tx);
        // XOR-MAPPED-ADDRESS de 203.0.113.5:40000.
        let port = 40000u16 ^ 0x2112;
        let ip = [203 ^ 0x21, 0 ^ 0x12, 113 ^ 0xA4, 5 ^ 0x42];
        r.extend_from_slice(&[0x00, 0x20, 0x00, 0x08, 0x00, 0x01]);
        r.extend_from_slice(&port.to_be_bytes());
        r.extend_from_slice(&ip);
        assert_eq!(parse_stun_response(&r, &tx), Some("203.0.113.5:40000".parse().unwrap()));
        assert_eq!(parse_stun_response(&r, &[0u8; 12]), None);
    }
}
