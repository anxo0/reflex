//! Pide al router (UPnP) que abra una entrada mientras dura la conexión.
//!
//! Con el STUN basta casi siempre, pero hay redes que usan un puerto distinto para cada
//! destino: el otro PC llama a una puerta que ya no es. Con la entrada abierta en
//! cualquiera de los dos lados, se encuentran. Va con caducidad y se cierra al acabar.

use std::io::{Read as _, Write as _};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs as _, UdpSocket};
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail};

/// Lo que dura la entrada si nadie la cierra, en segundos. Una conexión ya hecha sigue.
const LEASE: u32 = 7200;
const SERVICES: [&str; 3] = ["WANIPConnection:1", "WANIPConnection:2", "WANPPPConnection:1"];

/// El router y dónde se le piden las cosas.
#[derive(Clone, Debug, PartialEq)]
struct Gateway {
    host: SocketAddr,
    path: String,
    service: String,
    /// Dirección de este PC en la red del router.
    me: Ipv4Addr,
}

/// El último router encontrado: buscarlo tarda, y la llamada no puede esperar.
static KNOWN: Mutex<Option<Gateway>> = Mutex::new(None);

/// Entradas abiertas y sin cerrar todavía.
static OPEN: Mutex<Vec<(Gateway, u16)>> = Mutex::new(Vec::new());

/// Al cerrar la app: cierra lo que quede, sin esperar más de un segundo.
pub fn finish() {
    let left = OPEN.lock().unwrap().clone();
    let (tx, rx) = channel();
    for (g, port) in left.iter().cloned() {
        let tx = tx.clone();
        let _ = std::thread::Builder::new().name("desk-router".into()).spawn(move || {
            g.close(port);
            let _ = tx.send(());
        });
    }
    let end = Instant::now() + Duration::from_secs(1);
    for _ in left {
        let _ = rx.recv_timeout(end.saturating_duration_since(Instant::now()));
    }
}

/// Una entrada abierta. Al soltarla se cierra.
pub struct Door {
    gateway: Gateway,
    port: u16,
    pub outside: SocketAddr,
    pub inside: SocketAddr,
}

impl Drop for Door {
    fn drop(&mut self) {
        let (g, port) = (self.gateway.clone(), self.port);
        // Aparte: el router puede tardar en contestar.
        let _ = std::thread::Builder::new().name("desk-router".into()).spawn(move || g.close(port));
    }
}

/// Busca ya el router, para tenerlo listo cuando haya una llamada.
pub fn prepare() {
    let _ = std::thread::Builder::new().name("desk-router".into()).spawn(|| {
        let found = find();
        *KNOWN.lock().unwrap() = found;
    });
}

/// Abre una entrada hacia uno de estos sockets. Si nadie recoge la respuesta a tiempo, se
/// cierra sola.
pub fn open(locals: Vec<SocketAddr>) -> Receiver<Door> {
    let (tx, rx) = channel();
    let _ = std::thread::Builder::new().name("desk-router".into()).spawn(move || {
        let known = KNOWN.lock().unwrap().clone();
        let mut result = known.context("aún no se ha encontrado").and_then(|g| g.open(&locals));
        if result.is_err() {
            // Otra red, u otro router: se busca otra vez.
            let found = find();
            *KNOWN.lock().unwrap() = found.clone();
            result = found.context("ninguno contesta").and_then(|g| g.open(&locals));
        }
        match result {
            Ok(door) => drop(tx.send(door)),
            Err(e) => crate::logs::log(format!("Router: no abre la entrada ({e:#})")),
        }
    });
    rx
}

/// Pregunta en la red local qué router hay.
fn find() -> Option<Gateway> {
    let mut socks = Vec::new();
    for i in if_addrs::get_if_addrs().ok()? {
        let IpAddr::V4(ip) = i.ip() else { continue };
        if !ip.is_private() {
            continue;
        }
        let Ok(s) = UdpSocket::bind((ip, 0)) else { continue };
        let _ = s.set_nonblocking(true);
        socks.push(s);
    }
    let mut seen = std::collections::HashSet::new();
    let begin = Instant::now();
    let mut sent = 0;
    let mut buf = [0u8; 2048];
    while begin.elapsed() < Duration::from_millis(2500) {
        // Dos veces, por si se pierde.
        if sent < 2 && begin.elapsed() >= Duration::from_millis(400 * sent) {
            sent += 1;
            for s in &socks {
                for version in [1, 2] {
                    let q = format!("M-SEARCH * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nMAN: \"ssdp:discover\"\r\nMX: 1\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:{version}\r\n\r\n");
                    let _ = s.send_to(q.as_bytes(), "239.255.255.250:1900");
                }
            }
        }
        for s in &socks {
            while let Ok((n, from)) = s.recv_from(&mut buf) {
                let Some(url) = location(&String::from_utf8_lossy(&buf[..n])) else { continue };
                // Solo se habla con quien ha contestado, no con quien diga la respuesta.
                if !seen.insert(url.clone()) || split_url(&url).is_none_or(|(h, _)| h.ip() != from.ip()) {
                    continue;
                }
                if let Ok(g) = Gateway::read(&url) {
                    return Some(g);
                }
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    None
}

fn location(answer: &str) -> Option<String> {
    answer.lines().find_map(|l| l.split_once(':').filter(|(k, _)| k.trim().eq_ignore_ascii_case("location")).map(|(_, v)| v.trim().to_string()))
}

/// `http://192.168.1.1:5000/a.xml` en dirección y ruta. Solo direcciones, sin nombres.
fn split_url(url: &str) -> Option<(SocketAddr, String)> {
    let rest = url.strip_prefix("http://")?;
    let (host, path) = rest.find('/').map_or((rest, "/"), |i| rest.split_at(i));
    let ip: SocketAddr = host.parse().ok().or_else(|| Some(SocketAddr::new(host.parse().ok()?, 80)))?;
    Some((ip, path.to_string()))
}

fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let len = xml[start..].find(&format!("</{name}>"))?;
    Some(xml[start..start + len].trim())
}

/// Una petición HTTP sencilla. Devuelve el estado, el cuerpo y desde qué dirección se hizo.
fn http(host: SocketAddr, head: &str, body: &str) -> Result<(u16, String, IpAddr)> {
    let end = Instant::now() + Duration::from_secs(3);
    let host = host.to_socket_addrs()?.next().context("sin dirección")?;
    let mut s = TcpStream::connect_timeout(&host, Duration::from_millis(1500))?;
    s.set_read_timeout(Some(Duration::from_millis(1500)))?;
    s.set_write_timeout(Some(Duration::from_millis(1500)))?;
    let me = s.local_addr()?.ip();
    s.write_all(format!("{head}\r\nHost: {host}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes())?;
    let mut all = Vec::new();
    let mut buf = [0u8; 4096];
    while all.len() < 300_000 && Instant::now() < end {
        match s.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => all.extend_from_slice(&buf[..n]),
            // Algunos no cierran la conexión: vale lo que haya llegado.
            Err(_) if !all.is_empty() => break,
            Err(e) => return Err(e.into()),
        }
        let text = String::from_utf8_lossy(&all);
        if text.contains("</root>") || text.contains("Envelope>") && text.trim_end().ends_with("Envelope>") {
            break;
        }
    }
    let text = String::from_utf8_lossy(&all).into_owned();
    let status = text.split_whitespace().nth(1).and_then(|s| s.parse().ok()).context("respuesta rara del router")?;
    Ok((status, text, me))
}

impl Gateway {
    /// Lee la descripción del router y se queda con el servicio que abre entradas.
    fn read(url: &str) -> Result<Self> {
        let (host, path) = split_url(url).context("dirección rara")?;
        let (_, xml, me) = http(host, &format!("GET {path} HTTP/1.1"), "")?;
        let IpAddr::V4(me) = me else { bail!("sin IPv4") };
        for part in xml.split("<service>").skip(1) {
            let (Some(service), Some(control)) = (tag(part, "serviceType"), tag(part, "controlURL")) else { continue };
            if !SERVICES.iter().any(|s| service.ends_with(s)) {
                continue;
            }
            let path = match split_url(control) {
                Some((h, p)) if h.ip() == host.ip() => return Ok(Self { host: h, path: p, service: service.into(), me }),
                Some(_) => continue,
                None if control.starts_with('/') => control.to_string(),
                None => format!("/{control}"),
            };
            return Ok(Self { host, path, service: service.into(), me });
        }
        bail!("no sabe abrir entradas")
    }

    fn call(&self, action: &str, args: &str) -> Result<String> {
        let service = &self.service;
        let body = format!(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{service}\">{args}</u:{action}></s:Body></s:Envelope>"
        );
        let head = format!("POST {} HTTP/1.1\r\nContent-Type: text/xml; charset=\"utf-8\"\r\nSOAPAction: \"{service}#{action}\"", self.path);
        let (status, text, _) = http(self.host, &head, &body)?;
        if status != 200 {
            return Err(anyhow!("{action}: {status}, error {}", tag(&text, "errorCode").unwrap_or("?")));
        }
        Ok(text)
    }

    fn open(self, locals: &[SocketAddr]) -> Result<Door> {
        let inside = *locals.iter().find(|a| a.ip() == IpAddr::V4(self.me)).context("está en otra red")?;
        let ip = self.call("GetExternalIPAddress", "")?;
        let ip: Ipv4Addr = tag(&ip, "NewExternalIPAddress").and_then(|s| s.parse().ok()).context("no dice su dirección")?;
        // Si el router tampoco tiene dirección pública, abrirlo no sirve de nada.
        if !is_public(ip) {
            bail!("la operadora comparte la dirección entre varios clientes");
        }
        let mut last = anyhow!("sin intentos");
        for (port, lease) in [(inside.port(), LEASE), (inside.port() ^ 0x155, LEASE), (inside.port(), 0)] {
            // Sin caducidad, solo si el router no la admite: podría quedarse abierta para siempre.
            if lease == 0 && !last.to_string().contains(", error 725") {
                break;
            }
            let args = format!(
                "<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>UDP</NewProtocol><NewInternalPort>{}</NewInternalPort><NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>Reflex Desk</NewPortMappingDescription><NewLeaseDuration>{lease}</NewLeaseDuration>",
                inside.port(),
                self.me
            );
            match self.call("AddPortMapping", &args) {
                Ok(_) => {
                    OPEN.lock().unwrap().push((self.clone(), port));
                    return Ok(Door { gateway: self, port, outside: (ip, port).into(), inside });
                }
                // 718: ese puerto ya está cogido. 725: el router no admite caducidad.
                Err(e) => {
                    // No se sabe si la ha abierto: ha tardado demasiado en contestar.
                    if !e.to_string().contains(", error ") {
                        self.close(port);
                        return Err(e);
                    }
                    last = e;
                }
            }
        }
        Err(last)
    }

    fn close(&self, port: u16) {
        let _ = self.call("DeletePortMapping", &format!("<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>UDP</NewProtocol>"));
        OPEN.lock().unwrap().retain(|(g, p)| (g, *p) != (self, port));
    }
}

fn is_public(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || ip.is_unspecified() || ip.is_multicast() || ip.is_broadcast() || (o[0] == 100 && o[1] & 0xC0 == 64))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::sync::Arc;

    /// Un router de mentira en este PC. `answers`: qué contesta a cada `AddPortMapping`.
    fn fake(ip: &'static str, answers: Vec<u32>) -> (String, Arc<Mutex<Vec<String>>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/desc.xml", l.local_addr().unwrap());
        let log = Arc::new(Mutex::new(Vec::new()));
        let seen = log.clone();
        std::thread::spawn(move || {
            let mut answers = answers.into_iter();
            for s in l.incoming() {
                let mut s = s.unwrap();
                let mut got = String::new();
                let mut buf = [0u8; 4096];
                while !(got.starts_with("GET") && got.ends_with("\r\n\r\n") || got.ends_with("Envelope>")) {
                    let n = s.read(&mut buf).unwrap();
                    got.push_str(&String::from_utf8_lossy(&buf[..n]));
                }
                let (code, body) = if got.starts_with("GET") {
                    (200, "<root><service><serviceType>urn:x:service:Layer3Forwarding:1</serviceType><controlURL>/no</controlURL></service><service><serviceType>urn:schemas-upnp-org:service:WANIPConnection:1</serviceType><controlURL>/ctl/ip</controlURL></service></root>".to_string())
                } else if got.contains("#GetExternalIPAddress") {
                    (200, format!("<s:Envelope><NewExternalIPAddress>{ip}</NewExternalIPAddress></s:Envelope>"))
                } else {
                    match if got.contains("#AddPortMapping") { answers.next().unwrap_or(0) } else { 0 } {
                        0 => (200, "<s:Envelope></s:Envelope>".into()),
                        e => (500, format!("<s:Envelope><errorCode>{e}</errorCode></s:Envelope>")),
                    }
                };
                seen.lock().unwrap().push(got);
                let _ = s.write_all(format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (url, log)
    }

    #[test]
    fn abre_y_cierra_la_entrada() {
        let (url, log) = fake("8.8.4.4", vec![718, 0]);
        let g = Gateway::read(&url).unwrap();
        assert_eq!(g.path, "/ctl/ip");
        let inside: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        let door = g.open(&["10.0.0.2:4".parse().unwrap(), inside]).unwrap();
        // El primer puerto estaba cogido.
        assert_eq!(door.outside, format!("8.8.4.4:{}", 50000 ^ 0x155).parse().unwrap());
        assert_eq!(door.inside, inside);
        drop(door);
        let end = Instant::now() + Duration::from_secs(3);
        while !log.lock().unwrap().iter().any(|r| r.contains("#DeletePortMapping") && r.contains(&format!("<NewExternalPort>{}<", 50000 ^ 0x155))) {
            assert!(Instant::now() < end, "no se cierra");
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(log.lock().unwrap().iter().any(|r| r.contains("<NewInternalPort>50000<") && r.contains("<NewLeaseDuration>7200<")));
    }

    #[test]
    fn al_salir_se_cierra_y_sin_caducidad_solo_si_hace_falta() {
        let me: SocketAddr = "127.0.0.1:50010".parse().unwrap();
        let (url, log) = fake("8.8.4.4", vec![725, 725, 0]);
        let door = Gateway::read(&url).unwrap().open(&[me]).unwrap();
        assert!(log.lock().unwrap().last().unwrap().contains("<NewLeaseDuration>0<"));
        // La app se cierra sin soltar la conexión.
        finish();
        assert!(log.lock().unwrap().last().unwrap().contains("#DeletePortMapping"));
        std::mem::forget(door);
        let (url, log) = fake("8.8.4.4", vec![718, 718, 0]);
        assert!(Gateway::read(&url).unwrap().open(&[me]).is_err());
        assert!(!log.lock().unwrap().iter().any(|r| r.contains("<NewLeaseDuration>0<")));
    }

    #[test]
    fn no_abre_si_no_sirve() {
        let me: SocketAddr = "127.0.0.1:50000".parse().unwrap();
        // Sin dirección pública, y con el PC en otra red.
        assert!(Gateway::read(&fake("100.70.1.2", vec![]).0).unwrap().open(&[me]).is_err());
        assert!(Gateway::read(&fake("8.8.4.4", vec![]).0).unwrap().open(&["10.0.0.2:4".parse().unwrap()]).is_err());
        // Uno que dice que no a todo.
        assert!(Gateway::read(&fake("8.8.4.4", vec![606; 9]).0).unwrap().open(&[me]).is_err());
    }

    /// Con el router de verdad: abre una entrada unos segundos, llama desde fuera y la cierra.
    #[test]
    #[ignore]
    fn entrada_de_verdad() {
        let t = Instant::now();
        let g = find().expect("ningún router contesta");
        println!("router encontrado en {} ms", t.elapsed().as_millis());
        let s = UdpSocket::bind((g.me, 0)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let t = Instant::now();
        let door = g.clone().open(&[s.local_addr().unwrap()]).unwrap();
        println!("entrada abierta en {} ms", t.elapsed().as_millis());
        let port = door.port;
        let entry = |g: &Gateway| g.call("GetSpecificPortMappingEntry", &format!("<NewRemoteHost></NewRemoteHost><NewExternalPort>{port}</NewExternalPort><NewProtocol>UDP</NewProtocol>"));
        println!("el router la tiene apuntada: {}", entry(&g).is_ok());
        // Otro socket, al que este nunca ha escrito, llamando a la dirección pública.
        let other = UdpSocket::bind((g.me, 0)).unwrap();
        other.send_to(b"hola", door.outside).unwrap();
        let mut buf = [0u8; 16];
        println!("llega lo que viene por la dirección pública: {}", s.recv_from(&mut buf).is_ok_and(|(n, _)| &buf[..n] == b"hola"));
        drop(door);
        std::thread::sleep(Duration::from_secs(2));
        let left = entry(&g);
        println!("cerrada después: {}", left.is_err());
        assert!(left.is_err());
    }

    #[test]
    fn direcciones() {
        assert_eq!(split_url("http://192.168.1.1/a"), Some(("192.168.1.1:80".parse().unwrap(), "/a".into())));
        assert_eq!(split_url("http://192.168.1.1:5000"), Some(("192.168.1.1:5000".parse().unwrap(), "/".into())));
        assert_eq!(split_url("http://ejemplo.com/a"), None);
        assert_eq!(location("HTTP/1.1 200 OK\r\nLOCATION: http://1.2.3.4:5/x\r\n").as_deref(), Some("http://1.2.3.4:5/x"));
    }
}
