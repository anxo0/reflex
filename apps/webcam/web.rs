//! El móvil que entra por la página web, sin app: iPhone y Android. El PC espera su llamada en un puerto UDP y enseña un
//! QR con todo lo que hace falta para llegar a él. No hay ningún servidor en medio (docs/reflex-cam/web.md).

use std::net::{IpAddr, SocketAddr, UdpSocket};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow};
use str0m::change::SdpOffer;
use str0m::channel::ChannelId;
use str0m::ice::IceCreds;
use str0m::media::{KeyframeRequestKind, Mid};
use str0m::net::{Protocol, Receive};
use str0m::{Candidate, Event, Input, Output, Rtc};

pub const PAGE: &str = "https://reflex-cam.vercel.app/";
/// Lo que dura un QR sin usar.
pub const FRESH: Duration = Duration::from_secs(120);
/// Lo que tiene una llamada para demostrar que viene del QR.
const PATIENCE: Duration = Duration::from_secs(10);
/// Llamadas a la vez, contando las que aún no se han presentado.
const CALLS: usize = 4;

/// La huella y la clave del móvil no se saben al empezar: se le reconoce después, por el secreto.
const NO_PRINT: &str = "sha-256 00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00:00";
const NO_PASS: &str = "elpcsolocontestaynuncapregunta";

/// Lo que va pasando.
pub enum News<'a> {
    /// Un QR nuevo que enseñar: el anterior ya no vale.
    Qr(String),
    /// Ha entrado un móvil con el QR bueno.
    Welcome(SocketAddr),
    Refused(SocketAddr),
    /// Lo que cuenta o pide el móvil que ha entrado.
    Said(&'a serde_json::Value),
    /// H.264, su momento en el reloj del móvil y cuántos cuartos de vuelta pide. `more` dice si ya hay más esperando.
    Video { data: &'a [u8], at: Duration, whole: bool, turn: u8, more: &'a dyn Fn() -> bool },
    Gone,
}

/// La respuesta a una imagen.
#[derive(PartialEq)]
pub enum Got {
    Shown,
    /// No se ha podido enseñar: hace falta una imagen entera.
    Lost,
}

struct Call {
    rtc: Rtc,
    /// Cómo se llama a sí mismo el móvil en esta llamada.
    who: String,
    from: SocketAddr,
    since: Instant,
    trusted: bool,
    channel: Option<ChannelId>,
    mid: Option<Mid>,
    live: bool,
    asked: Option<Instant>,
}

/// Secreto de letras y números.
fn secret(length: usize) -> Result<String> {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789xy";
    let mut bytes = vec![0; length];
    getrandom::fill(&mut bytes).map_err(|e| anyhow!("no hay números al azar: {e}"))?;
    Ok(bytes.iter().map(|b| LETTERS[usize::from(b % 64)] as char).collect())
}

/// Tarda lo mismo acierte o no: el tiempo no da pistas.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

fn escaped(name: &str) -> String {
    name.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'-' { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// Quién llama, según la primera pregunta STUN, que dice «el mío:el suyo».
fn caller<'a>(packet: &'a [u8], me: &str) -> Option<&'a str> {
    if packet.len() < 20 || packet[..2] != [0, 1] {
        return None;
    }
    let mut rest = &packet[20..];
    while rest.len() >= 4 {
        let (kind, length) = (u16::from_be_bytes([rest[0], rest[1]]), usize::from(u16::from_be_bytes([rest[2], rest[3]])));
        let value = rest.get(4..4 + length)?;
        if kind == 6 {
            let (mine, theirs) = std::str::from_utf8(value).ok()?.split_once(':')?;
            let good = mine == me && (4..=256).contains(&theirs.len()) && theirs.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/-_=".contains(&b));
            return good.then_some(theirs);
        }
        rest = rest.get(4 + length.next_multiple_of(4)..)?;
    }
    None
}

/// La oferta del móvil sin los datos con los que se comprobaría su certificado, que aquí no se usan.
fn neutral(offer: &str) -> String {
    let line = |l: &str| match l.split_once(':') {
        Some(("a=ice-pwd", _)) => format!("a=ice-pwd:{NO_PASS}\r\n"),
        Some(("a=fingerprint", _)) => format!("a=fingerprint:{NO_PRINT}\r\n"),
        _ => format!("{l}\r\n"),
    };
    offer.lines().map(line).collect()
}

/// El navegador empieza con muy poca calidad y tarda medio minuto en subirla. En la red de casa sobra sitio: que empiece alto.
fn quick(answer: &str) -> String {
    let line = |l: &str| if l.starts_with("a=fmtp:") && l.contains("profile-level-id") { format!("{l};x-google-start-bitrate=6000\r\n") } else { format!("{l}\r\n") };
    answer.lines().map(line).collect()
}

impl Call {
    fn new(creds: &IceCreds, cert: &str0m::crypto::dtls::DtlsCert, me: SocketAddr, who: &str, from: SocketAddr) -> Result<Self> {
        let now = Instant::now();
        let mut setup = Rtc::builder()
            .set_ice_lite(true)
            .set_fingerprint_verification(false)
            .set_dtls_cert(cert.clone())
            .set_local_ice_credentials(creds.clone())
            .clear_codecs();
        // Sin el perfil Baseline a secas (42001f), que es el primero que ofrece Chrome y no lo decodifica la tarjeta gráfica.
        for (at, profile) in [0x640c1f, 0x64001f, 0x4d001f, 0x42e01f].into_iter().enumerate() {
            let pt = 100 + 2 * at as u8;
            setup.codec_config().add_h264(pt.into(), Some((pt + 1).into()), true, profile);
        }
        let mut rtc = setup.build(now);
        rtc.add_local_candidate(Candidate::host(me, "udp")?);
        let offer = format!(
            "v=0\r\no=- 1 2 IN IP4 0.0.0.0\r\ns=-\r\nt=0 0\r\na=group:BUNDLE 0\r\nm=application 9 UDP/DTLS/SCTP webrtc-datachannel\r\nc=IN IP4 0.0.0.0\r\na=ice-ufrag:{who}\r\na=ice-pwd:{NO_PASS}\r\na=fingerprint:{NO_PRINT}\r\na=setup:active\r\na=mid:0\r\na=sctp-port:5000\r\na=max-message-size:262144\r\n"
        );
        rtc.sdp_api().accept_offer(SdpOffer::from_sdp_string(&offer)?)?;
        Ok(Self { rtc, who: who.into(), from, since: now, trusted: false, channel: None, mid: None, live: false, asked: None })
    }

    fn say(&mut self, what: &serde_json::Value) {
        if let Some(mut c) = self.channel.and_then(|c| self.rtc.channel(c)) {
            let _ = c.write(false, what.to_string().as_bytes());
        }
    }

    /// Pide una imagen entera, como mucho una vez por segundo.
    fn ask_whole(&mut self) {
        if self.asked.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
            return;
        }
        let Some(mid) = self.mid else { return };
        if let Some(rx) = self.rtc.direct_api().stream_rx_by_mid(mid, None) {
            rx.request_keyframe(KeyframeRequestKind::Pli);
            self.asked = Some(Instant::now());
        }
    }
}

/// Atiende móviles hasta que `stop`. `page` es la dirección de la página e `ip` la de este PC en la red local.
/// Lo que se deje en `post` se le manda al que ha entrado.
#[allow(clippy::too_many_arguments)]
pub fn serve(page: &str, name: &str, ip: IpAddr, fresh: Duration, test: bool, stop: &AtomicBool, post: &Mutex<Vec<serde_json::Value>>, mut tell: impl FnMut(News) -> Got) -> Result<()> {
    static CRYPTO: std::sync::Once = std::sync::Once::new();
    CRYPTO.call_once(|| str0m::crypto::from_feature_flags().install_process_default());
    let udp = UdpSocket::bind((ip, 0)).context("no se puede escuchar en la red")?;
    let me = udp.local_addr()?;
    // Windows solo pregunta si se deja entrar a los móviles cuando un programa escucha por TCP. Lo que se conteste vale
    // también para UDP. Por aquí no se atiende a nadie.
    #[cfg(windows)]
    let _ask = std::net::TcpListener::bind(me);
    let creds = IceCreds { ufrag: secret(8)?, pass: secret(32)? };
    let cert = str0m::crypto::from_feature_flags().dtls_provider.generate_certificate().context("no se pudo crear el certificado")?;
    let print = Rtc::builder().set_dtls_cert(cert.clone()).build(Instant::now()).direct_api().local_dtls_fingerprint().to_string();
    let print = print.rsplit(' ').next().unwrap_or_default().replace(':', "").to_uppercase();
    let link = |once: &str| format!("{page}#1~{ip}~{}~{}~{}~{print}~{once}~{}{}", me.port(), creds.ufrag, creds.pass, escaped(name), if test { "~p" } else { "" });

    let (mut once, mut made) = (secret(24)?, Instant::now());
    // El que se le da al móvil que ya entró, para volver si se corta.
    let mut again: Option<String> = None;
    tell(News::Qr(link(&once)));
    let mut calls: Vec<Call> = Vec::new();
    let mut buf = vec![0; 2048];
    while !stop.load(Relaxed) {
        if made.elapsed() > fresh {
            (once, made) = (secret(24)?, Instant::now());
            tell(News::Qr(link(&once)));
        }
        let mut wait = Instant::now() + Duration::from_millis(30);
        for what in std::mem::take(&mut *post.lock().unwrap()) {
            calls.iter_mut().filter(|c| c.trusted).for_each(|c| c.say(&what));
        }
        let mut newest: Option<String> = None;
        for call in &mut calls {
            loop {
                let event = match call.rtc.poll_output() {
                    Ok(Output::Timeout(t)) => {
                        wait = wait.min(t);
                        break;
                    }
                    Ok(Output::Transmit(t)) => {
                        let _ = udp.send_to(&t.contents, t.destination);
                        continue;
                    }
                    Ok(Output::Event(e)) => e,
                    Err(_) => {
                        call.rtc.disconnect();
                        break;
                    }
                };
                match event {
                    Event::ChannelOpen(id, _) if call.channel.is_none() => call.channel = Some(id),
                    Event::ChannelData(d) if Some(d.id) == call.channel => {
                        let Ok(said) = serde_json::from_slice::<serde_json::Value>(&d.data) else { continue };
                        if said["bye"] == true {
                            call.rtc.disconnect();
                            break;
                        }
                        if call.trusted {
                            tell(News::Said(&said));
                            continue;
                        }
                        let (Some(key), Some(offer)) = (said["secret"].as_str(), said["offer"].as_str()) else { continue };
                        let first = same(key, &once) && made.elapsed() <= fresh;
                        if !first && !again.as_deref().is_some_and(|a| same(key, a)) {
                            call.say(&serde_json::json!({ "no": true }));
                            tell(News::Refused(call.from));
                            continue; // se le deja leerlo; la paciencia lo cierra
                        }
                        let Ok(answer) = SdpOffer::from_sdp_string(&neutral(offer)).map_err(anyhow::Error::from).and_then(|o| Ok(call.rtc.sdp_api().accept_offer(o)?)) else {
                            call.rtc.disconnect();
                            break;
                        };
                        call.trusted = true;
                        let next = secret(24)?;
                        call.say(&serde_json::json!({ "answer": quick(&answer.to_sdp_string()), "again": next }));
                        again = Some(next);
                        if first {
                            (once, made) = (secret(24)?, Instant::now());
                            tell(News::Qr(link(&once)));
                        }
                        newest = Some(call.who.clone());
                        tell(News::Welcome(call.from));
                        tell(News::Said(&said));
                    }
                    Event::MediaAdded(m) => {
                        call.mid = Some(m.mid);
                        call.ask_whole();
                    }
                    Event::MediaData(d) if call.trusted => {
                        let turn = d.ext_vals.video_orientation.map_or(0, |v| v as u8 & 3);
                        if tell(News::Video { data: &d.data, at: d.time.into(), whole: d.contiguous, turn, more: &|| waiting(&udp) }) == Got::Shown {
                            if !call.live {
                                call.live = true;
                                call.say(&serde_json::json!({ "live": true }));
                            }
                        } else {
                            call.ask_whole();
                        }
                    }
                    _ => {}
                }
            }
        }
        // El que acaba de entrar sustituye al anterior.
        if let Some(who) = newest {
            for old in calls.iter_mut().filter(|c| c.trusted && c.who != who) {
                old.rtc.disconnect();
            }
        }
        let was = calls.iter().any(|c| c.trusted);
        calls.retain(|c| c.rtc.is_alive() && (c.trusted || c.since.elapsed() < PATIENCE));
        if was && !calls.iter().any(|c| c.trusted) {
            tell(News::Gone);
        }

        let wait = wait.saturating_duration_since(Instant::now()).clamp(Duration::from_millis(1), Duration::from_millis(100));
        udp.set_read_timeout(Some(wait))?;
        if let Ok((n, from)) = udp.recv_from(&mut buf) {
            let packet = &buf[..n];
            if let Some(who) = caller(packet, &creds.ufrag)
                && calls.len() < CALLS
                && !calls.iter().any(|c| c.who == who)
            {
                match Call::new(&creds, &cert, me, who, from) {
                    Ok(c) => calls.push(c),
                    Err(e) => crate::logs::log(format!("No se pudo atender una llamada de la web: {e:#}")),
                }
            }
            if let Ok(contents) = packet.try_into() {
                let input = Input::Receive(Instant::now(), Receive { proto: Protocol::Udp, source: from, destination: me, contents });
                if let Some(c) = calls.iter_mut().find(|c| c.rtc.accepts(&input))
                    && c.rtc.handle_input(input).is_err()
                {
                    c.rtc.disconnect();
                }
            }
        }
        for c in &mut calls {
            if c.rtc.handle_input(Input::Timeout(Instant::now())).is_err() {
                c.rtc.disconnect();
            }
        }
    }
    for c in &mut calls {
        c.say(&serde_json::json!({ "bye": true }));
        while let Ok(Output::Transmit(t)) = c.rtc.poll_output() {
            let _ = udp.send_to(&t.contents, t.destination);
        }
    }
    Ok(())
}

/// Ya ha llegado algo más por leer.
fn waiting(udp: &UdpSocket) -> bool {
    let _ = udp.set_nonblocking(true);
    // En Windows, mirar un paquete más grande que el hueco da un error que no es «no hay nada».
    let some = udp.peek(&mut [0]).map_or_else(|e| e.kind() != std::io::ErrorKind::WouldBlock, |_| true);
    let _ = udp.set_nonblocking(false);
    some
}

/// Lo que hace falta para llegar a este PC desde la página. En pruebas se puede cambiar.
pub fn place() -> Result<(String, IpAddr)> {
    let var = |name: &str| if cfg!(debug_assertions) { std::env::var(name).ok() } else { None };
    let ip = match var("WEB_IP") {
        Some(ip) => ip.parse()?,
        None => my_ip()?,
    };
    Ok((var("WEB_PAGINA").unwrap_or(PAGE.into()), ip))
}

/// Si Windows deja entrar a los móviles en este programa. Nada si aún no lo ha preguntado: después no vuelve a hacerlo.
#[cfg(windows)]
pub fn allowed() -> Option<bool> {
    let exe = std::env::current_exe().ok()?;
    ruled(&crate::install::values(r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules"), &exe.to_string_lossy())
}

#[cfg(target_os = "linux")]
pub fn allowed() -> Option<bool> {
    Some(true)
}

/// Las reglas son «v2.33|Action=Block|Active=TRUE|Dir=In|Protocol=17|App=C:\...|...». Manda la que bloquea.
#[cfg(windows)]
fn ruled(rules: &[String], exe: &str) -> Option<bool> {
    let app = format!("app={exe}").to_lowercase();
    let mine = rules.iter().map(|r| r.to_lowercase()).filter(|r| {
        let has = |what: &str| r.split('|').any(|p| p == what);
        has("active=true") && has("dir=in") && has(&app) && !has("protocol=6")
    });
    mine.map(|r| r.contains("|action=allow|")).min()
}

/// La dirección con la que este PC sale a la red. No se manda nada.
pub fn my_ip() -> Result<IpAddr> {
    let s = UdpSocket::bind(("0.0.0.0", 0))?;
    s.connect(("192.0.2.1", 9)).context("este PC no tiene red")?;
    Ok(s.local_addr()?.ip())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::h264::best_decoder;
    use crate::picture::Picture;

    #[test]
    fn who_calls() {
        let ask = |text: &str| {
            let mut p = vec![0, 1, 0, 0];
            p.extend([0; 16]);
            p.extend([0, 6, 0, text.len() as u8]);
            p.extend(text.bytes());
            p.resize(p.len().next_multiple_of(4), 0);
            p
        };
        assert_eq!(caller(&ask("reflexpc:abCD+/"), "reflexpc"), Some("abCD+/"));
        assert_eq!(caller(&ask("otro:abCD"), "reflexpc"), None);
        assert_eq!(caller(&ask("reflexpc:a\r\nb="), "reflexpc"), None, "no puede meter líneas en la oferta");
        assert_eq!(caller(&[0, 1, 0], "reflexpc"), None);
        let mut cut = ask("reflexpc:abCD");
        cut.truncate(26);
        assert_eq!(caller(&cut, "reflexpc"), None);
    }

    #[test]
    #[cfg(windows)]
    fn what_windows_says() {
        let rule = |action: &str, proto: u8, app: &str| format!(r"v2.33|Action={action}|Active=TRUE|Dir=In|Protocol={proto}|Profile=Public|App={app}|Name=x|");
        let me = r"C:\Reflex\ReflexWebcam.exe";
        assert_eq!(ruled(&[rule("Allow", 17, r"C:\otro.exe")], me), None);
        assert_eq!(ruled(&[rule("Allow", 6, me), rule("Allow", 17, r"c:\reflex\reflexwebcam.exe")], me), Some(true));
        assert_eq!(ruled(&[rule("Allow", 17, me), rule("Block", 17, me)], me), Some(false));
        assert!(crate::install::values(r"SYSTEM\CurrentControlSet\Services\SharedAccess\Parameters\FirewallPolicy\FirewallRules").len() > 50);
    }

    #[test]
    fn starts_high() {
        let said = quick("a=fmtp:100 packetization-mode=1;profile-level-id=640c1f\r\na=fmtp:101 apt=100\r\n");
        assert_eq!(said, "a=fmtp:100 packetization-mode=1;profile-level-id=640c1f;x-google-start-bitrate=6000\r\na=fmtp:101 apt=100\r\n");
    }

    #[test]
    fn the_link() {
        assert_eq!(escaped("PC de José~1"), "PC%20de%20Jos%C3%A9%7E1");
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "abcd"));
        assert_ne!(secret(24).unwrap(), secret(24).unwrap());
    }

    /// Como `real_web`, pero con lo mismo que usa la app: lo que se enseña es lo que saldría por la cámara. En `orden.txt`
    /// se le puede pedir lo que harían los botones del PC: `front`, `back`, `cover`, `uncover`, `zoom 2` o `foto nombre`.
    #[test]
    #[ignore]
    fn real_link() {
        use crate::cable::{Link, Status, Want};
        use crate::output::Output;
        let env = |name: &str| std::env::var(name).unwrap();
        let folder = std::path::PathBuf::from(env("WEB_CARPETA"));
        let feed = std::sync::Arc::<crate::cable::Feed>::default();
        let out = Output::start(feed.clone(), std::sync::Arc::new(|| {}));
        let link = Link::web("PC de prueba".into(), "Móvil sin app", Want { front: false, height: 1080, fps: 30 }, out.clone(), feed, std::sync::Arc::new(|| {}));
        let (start, mut before, mut qr, mut paused) = (Instant::now(), String::new(), None, None::<Instant>);
        while start.elapsed() < Duration::from_secs(env("SEGUNDOS").parse().unwrap()) {
            std::thread::sleep(Duration::from_millis(50));
            if let Ok(order) = std::fs::read_to_string(folder.join("orden.txt")) {
                std::fs::remove_file(folder.join("orden.txt")).unwrap();
                match order.trim().split_once(' ').unwrap_or((order.trim(), "")) {
                    ("front", _) => link.change(Want { front: true, height: 1080, fps: 30 }),
                    ("back", _) => link.change(Want { front: false, height: 1080, fps: 30 }),
                    ("cover", _) => out.covered.store(true, Relaxed),
                    ("uncover", _) => out.covered.store(false, Relaxed),
                    ("zoom", to) => link.aim(crate::picture::Aim { zoom: to.parse().unwrap(), at: (0.9, 0.9), ..out.aim() }, 1.0),
                    ("foto", name) => {
                        let (_, i) = out.preview.lock().unwrap().clone().unwrap();
                        let bytes: Vec<u8> = i.pixels.iter().flat_map(|c| c.to_array()).collect();
                        image::RgbaImage::from_raw(i.size[0] as u32, i.size[1] as u32, bytes).unwrap().save(folder.join(format!("{name}.png"))).unwrap();
                    }
                    other => panic!("no conozco {other:?}"),
                }
            }
            let (now, link_now, status) = link.read(|s| {
                let set = format!("frontal={} cámaras={} zoom={:.1} tapada={} {:?}", s.want.front, s.lenses.len(), s.zoom, out.covered.load(Relaxed), out.pose());
                (format!("{:?} dentro={} qr={} {:?} {:.0} fps {set}", s.status, s.entered, s.qr.is_some(), s.size, s.fps), s.qr.clone(), s.status)
            });
            if link_now != qr {
                std::fs::write(folder.join("enlace.txt"), link_now.clone().unwrap_or_default()).unwrap();
                qr = link_now;
            }
            if now != before {
                println!("{:.1} {now} vista={}", start.elapsed().as_secs_f32(), out.preview.lock().unwrap().is_some());
                before = now;
            }
            if status == Status::Retrying && paused.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(4) {
                link.show_qr();
                std::thread::sleep(Duration::from_millis(300));
                println!("{:.1} QR otra vez: {:?}, vista={}", start.elapsed().as_secs_f32(), link.read(|s| s.status), out.preview.lock().unwrap().is_some());
                paused = None;
            } else if status == Status::Live {
                paused = None;
                if let Some((_, i)) = out.preview.lock().unwrap().clone().filter(|_| !folder.join("llega.png").exists()) {
                    let bytes: Vec<u8> = i.pixels.iter().flat_map(|c| c.to_array()).collect();
                    image::RgbaImage::from_raw(i.size[0] as u32, i.size[1] as u32, bytes).unwrap().save(folder.join("llega.png")).unwrap();
                }
            }
        }
    }

    /// Con un móvil de verdad y la página puesta en `WEB_PAGINA`. Deja en la carpeta `WEB_CARPETA` el QR (`qr.png`), su
    /// enlace y lo último que ha llegado (`llega.png`).
    #[test]
    #[ignore]
    fn real_web() {
        let env = |name: &str| std::env::var(name).ok();
        let folder = std::path::PathBuf::from(env("WEB_CARPETA").unwrap());
        let ip = env("WEB_IP").map_or_else(|| my_ip().unwrap(), |ip| ip.parse().unwrap());
        let time = Duration::from_secs(env("SEGUNDOS").map_or(60, |s| s.parse().unwrap()));
        let name = env("COMPUTERNAME").unwrap_or("PC".into());
        let (start, stop) = (Instant::now(), std::sync::Arc::new(AtomicBool::new(false)));
        let end = stop.clone();
        std::thread::spawn(move || {
            std::thread::sleep(time);
            end.store(true, Relaxed);
        });
        let mut decoder = best_decoder().unwrap();
        let (mut count, mut bytes, mut lost, mut told) = (0u32, 0, 0, Instant::now());
        serve(&env("WEB_PAGINA").unwrap(), &name, ip, time, true, &stop, &Mutex::default(), |news| {
            let at = start.elapsed().as_secs_f32();
            match news {
                News::Qr(link) => {
                    let code = qrcode::QrCode::new(link.as_bytes()).unwrap();
                    let (n, zoom, edge) = (code.width() as u32, 8, 4);
                    let dots = code.to_colors();
                    let side = (n + edge * 2) * zoom;
                    let dark = |x: u32, y: u32| {
                        let (x, y) = ((x / zoom).wrapping_sub(edge), (y / zoom).wrapping_sub(edge));
                        x < n && y < n && dots[(y * n + x) as usize] == qrcode::Color::Dark
                    };
                    image::GrayImage::from_fn(side, side, |x, y| image::Luma([if dark(x, y) { 0 } else { 255 }])).save(folder.join("qr.png")).unwrap();
                    std::fs::write(folder.join("enlace.txt"), &link).unwrap();
                    println!("{at:.1} QR nuevo de {n} puntos y {} letras", link.len());
                }
                News::Welcome(from) => {
                    decoder = best_decoder().unwrap();
                    (count, bytes, lost) = (0, 0, 0);
                    println!("{at:.1} entra un móvil desde {from}");
                }
                News::Refused(from) => println!("{at:.1} rechazado {from}: el secreto no vale"),
                News::Said(_) => {}
                News::Gone => println!("{at:.1} el móvil se ha ido"),
                News::Video { data, whole, turn, .. } => {
                    bytes += data.len();
                    lost += u32::from(!whole);
                    let Some(frame) = decoder.decode(data).1 else { return Got::Lost };
                    count += 1;
                    if count == 1 || told.elapsed() > Duration::from_secs(2) {
                        let time = std::mem::replace(&mut told, Instant::now()).elapsed().as_secs_f32();
                        println!("{at:.1} {}x{}, giro {turn}, {count} imágenes en {time:.1} s, {} KB, {lost} cortes", frame.width, frame.height, bytes / 1024);
                        let p = Picture::copy(&frame);
                        let (w, h) = (1280, 720);
                        let mut room = vec![0; w * h * 3 / 2];
                        let (y, uv) = room.split_at_mut(w * h);
                        p.fit(w, h, y, uv);
                        image::RgbaImage::from_raw(w as u32, h as u32, crate::picture::rgba(w, y, uv)).unwrap().save(folder.join("llega.png")).unwrap();
                        (count, bytes, lost) = (1, 0, 0);
                    }
                    if !whole {
                        return Got::Lost;
                    }
                }
            }
            Got::Shown
        })
        .unwrap();
    }
}
