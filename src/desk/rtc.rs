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
}

/// Lo que va en `data` de la respuesta (`accept`).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct AnswerData {
    pub sdp: String,
    pub session: String,
    pub name: String,
    pub fp: String,
    pub sig: String,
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
        let mut net = Net::new(use_stun)?;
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
        let data = OfferData { sdp: offer.to_sdp_string(), session: session.clone(), name: p.my_name.to_string(), fp, sig };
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
        Ok(RtcSession::spawn(self.net, answer.fp.clone(), wake))
    }
}

/// El ayudado acepta: comprueba la oferta y prepara la respuesta. Devuelve la sesión
/// (ya intentando conectar) y el `data` que se manda con `accept`.
pub fn answer(p: Peers<'_>, offer: &OfferData, remote_pubkey: &str, use_stun: bool, wake: impl Fn() + Send + 'static) -> Result<(RtcSession, AnswerData)> {
    verify(remote_pubkey, &binding("offer", &offer.session, p.remote_code, &p.identity.code, &offer.fp), &offer.sig)?;
    let mut net = Net::new(use_stun)?;
    let sdp = SdpOffer::from_sdp_string(&offer.sdp).context(tr("oferta SDP no válida", "invalid SDP offer"))?;
    let answer = net.rtc.sdp_api().accept_offer(sdp).context(tr("str0m rechazó la oferta", "str0m rejected the offer"))?;
    let fp = net.rtc.direct_api().local_dtls_fingerprint().to_string();
    let sig = p.identity.sign_b64(binding("answer", &offer.session, &p.identity.code, p.remote_code, &fp).as_bytes());
    let data = AnswerData { sdp: answer.to_sdp_string(), session: offer.session.clone(), name: p.my_name.to_string(), fp, sig };
    Ok((RtcSession::spawn(net, offer.fp.clone(), wake), data))
}

/// Atiende mensajes en el propio hilo de la sesión, sin pasar por la interfaz (que
/// no se pinta con la ventana minimizada): ratón, teclado y portapapeles.
pub trait DataHook: Send {
    /// Devuelve `true` si el mensaje era suyo; las respuestas van en `reply`.
    fn on_data(&mut self, ch: Channel, data: &[u8], reply: &mut Vec<(Channel, Vec<u8>)>) -> bool;
    /// Se llama a menudo (cada pocos milisegundos o con cada paquete).
    fn tick(&mut self, _reply: &mut Vec<(Channel, Vec<u8>)>) {}
}

/// Órdenes al hilo de la sesión.
pub enum RtcCommand {
    Send(Channel, Vec<u8>),
    /// Pone (o quita) el gancho de datos.
    Hook(Option<Box<dyn DataHook>>),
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
    fn spawn(net: Net, expected_fp: String, wake: impl Fn() + Send + 'static) -> Self {
        let (cmd_tx, cmd_rx) = channel();
        let (ev_tx, ev_rx) = channel();
        std::thread::Builder::new()
            .name("desk-rtc".into())
            .spawn(move || {
                let emit = |e: RtcEvent| {
                    let _ = ev_tx.send(e);
                    wake();
                };
                let reason = run(net, &expected_fp, &cmd_rx, &emit);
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

    pub fn request_keyframe(&self) {
        let _ = self.commands.send(RtcCommand::RequestKeyframe);
    }

    /// Para el hilo que codifica: manda fotogramas sin pasar por la interfaz.
    pub fn video_sink(&self) -> impl Fn(Vec<u8>, u64) + Send + 'static {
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
    rtc: Rtc,
    sockets: Vec<UdpSocket>,
    video_mid: Option<Mid>,
}

impl Net {
    fn new(use_stun: bool) -> Result<Self> {
        str0m::crypto::from_feature_flags().install_process_default();
        let mut rtc = Rtc::builder().clear_codecs().enable_h264(true).enable_bwe(Some(Bitrate::kbps(5000))).build(Instant::now());
        let sockets = gather(&mut rtc, use_stun)?;
        Ok(Self { rtc, sockets, video_mid: None })
    }
}

/// Un socket UDP por cada interfaz IPv4 útil, con su candidato local y, si el STUN
/// contesta, el candidato con la dirección pública.
fn gather(rtc: &mut Rtc, use_stun: bool) -> Result<Vec<UdpSocket>> {
    let mut sockets = Vec::new();
    for iface in if_addrs::get_if_addrs().context(tr("no se pudieron leer las interfaces de red", "couldn't read the network interfaces"))? {
        let IpAddr::V4(ip) = iface.ip() else { continue };
        if ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() {
            continue;
        }
        let Ok(sock) = UdpSocket::bind((ip, 0)) else { continue };
        let local = sock.local_addr()?;
        if let Ok(c) = Candidate::host(local, "udp") {
            rtc.add_local_candidate(c);
            sock.set_nonblocking(true)?;
            sockets.push(sock);
        }
    }
    if sockets.is_empty() {
        bail!("{}", tr("este PC no tiene ninguna red conectada", "this PC isn't connected to a network"));
    }
    if use_stun {
        for (mapped, base) in stun_all(&sockets) {
            if mapped != base {
                if let Ok(c) = Candidate::server_reflexive(mapped, base, "udp") {
                    rtc.add_local_candidate(c);
                }
            }
        }
    }
    Ok(sockets)
}

/// Pregunta al STUN por la dirección pública de cada socket. Devuelve (pública, local).
fn stun_all(sockets: &[UdpSocket]) -> Vec<(SocketAddr, SocketAddr)> {
    let Some(server) = crate::config::STUN_SERVER.to_socket_addrs().ok().and_then(|mut a| a.find(|a| a.is_ipv4())) else {
        crate::logs::log("STUN: no se encuentra el servidor");
        return Vec::new();
    };
    let mut pending: Vec<(usize, [u8; 12])> = Vec::new();
    for (i, s) in sockets.iter().enumerate() {
        let mut tx = [0u8; 12];
        let _ = getrandom::fill(&mut tx);
        let mut req = vec![0x00, 0x01, 0x00, 0x00, 0x21, 0x12, 0xA4, 0x42];
        req.extend_from_slice(&tx);
        if s.send_to(&req, server).is_ok() {
            pending.push((i, tx));
        }
    }
    let mut out = Vec::new();
    let deadline = Instant::now() + Duration::from_millis(800);
    let mut buf = [0u8; 1500];
    while !pending.is_empty() && Instant::now() < deadline {
        let mut got = false;
        pending.retain(|(i, tx)| {
            let s = &sockets[*i];
            match s.recv_from(&mut buf) {
                Ok((n, _)) => {
                    got = true;
                    match parse_stun_response(&buf[..n], tx) {
                        Some(mapped) => {
                            out.push((mapped, s.local_addr().unwrap()));
                            false
                        }
                        None => true,
                    }
                }
                Err(_) => true,
            }
        });
        if !got {
            std::thread::sleep(Duration::from_millis(5));
        }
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

// --- Bucle de la sesión -------------------------------------------------------

fn run(mut net: Net, expected_fp: &str, commands: &Receiver<RtcCommand>, emit: &impl Fn(RtcEvent)) -> CloseReason {
    let started = Instant::now();
    let mut next_timeout = Instant::now();
    let mut channels: HashMap<Channel, ChannelId> = HashMap::new();
    let mut connected = false;
    let mut announced = false;
    let mut disconnected_since: Option<Instant> = None;
    let mut buf = vec![0u8; 2000];
    let mut hook: Option<Box<dyn DataHook>> = None;
    let mut replies: Vec<(Channel, Vec<u8>)> = Vec::new();

    macro_rules! drain {
        () => {
            match drain(&mut net, &mut next_timeout) {
                Ok(events) => {
                    for e in events {
                        match e {
                            Event::Connected => {
                                connected = true;
                                // Margen para el estimador: de 300 kbps a 8 Mbps.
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
                                if let Some((&ch, _)) = channels.iter().find(|(_, id)| **id == d.id) {
                                    let taken = hook.as_mut().is_some_and(|h| h.on_data(ch, &d.data, &mut replies));
                                    if !taken {
                                        emit(RtcEvent::Data(ch, d.data));
                                    }
                                }
                            }
                            Event::MediaAdded(m) if m.kind == MediaKind::Video => net.video_mid = Some(m.mid),
                            Event::MediaData(d) => {
                                if !d.contiguous {
                                    request_keyframe(&mut net);
                                }
                                emit(RtcEvent::Video(d.data.to_vec()));
                            }
                            Event::KeyframeRequest(_) => emit(RtcEvent::KeyframeRequested),
                            Event::EgressBitrateEstimate(BweKind::Twcc { estimate, .. }) => emit(RtcEvent::Bitrate(estimate.as_u64())),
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

        // Lo que el gancho quiera contestar o mandar.
        if let Some(h) = hook.as_mut() {
            h.tick(&mut replies);
        }
        for (ch, data) in std::mem::take(&mut replies) {
            busy = true;
            if let Some(id) = channels.get(&ch).copied() {
                if let Some(mut c) = net.rtc.channel(id) {
                    let _ = c.write(true, &data);
                }
            }
            drain!();
        }

        // Órdenes de la interfaz.
        loop {
            match commands.try_recv() {
                Ok(RtcCommand::Hook(h)) => hook = h,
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
            loop {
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
                    Err(e) => return CloseReason::Error(e.to_string()),
                }
            }
        }

        // Reloj.
        let now = Instant::now();
        if now >= next_timeout {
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
