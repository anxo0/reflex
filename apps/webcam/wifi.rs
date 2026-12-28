//! El móvil por wifi, con la app de Android. El PC pregunta en la red qué móviles tienen la app abierta y es él quien
//! se conecta: así no hace falta abrir nada en el cortafuegos de Windows.
//!
//! La conexión va cifrada (ECDH P-256 y AES-256-GCM) y cada lado firma con su propia clave. La primera vez, los dos
//! enseñan un número de seis cifras que sale de la conexión: si alguien se pone en medio, no coincide. El PC se
//! compromete con su parte antes de ver la del móvil, para que nadie pueda buscar un número igual probando.
//! El detalle está en `docs/reflex-cam/protocolo-wifi.md`.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context as _, Result, anyhow, bail, ensure};
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::{SecureRandom, SystemRandom};
use ring::signature::{ECDSA_P256_SHA256_ASN1, ECDSA_P256_SHA256_ASN1_SIGNING, EcdsaKeyPair, KeyPair};
use ring::{digest, hmac};
use serde::{Deserialize, Serialize};

use crate::cable::Wake;
use crate::logs::log;

/// Puerto en el que el móvil escucha la pregunta del PC.
const PORT: u16 = 27186;
/// Tiempo para contestar a la pregunta de la primera vez.
pub const PATIENCE: Duration = Duration::from_secs(30);

/// Lo que manda el móvil.
pub mod phone {
    pub const HELLO: u8 = 1;
    pub const CONFIG: u8 = 2;
    pub const VIDEO: u8 = 3;
    pub const BATTERY: u8 = 4;
    pub const WISH: u8 = 5;
    pub const TURN: u8 = 6;
    pub const BYE: u8 = 7;
    pub const TROUBLE: u8 = 8;
    pub const PING: u8 = 9;
}

/// Lo que manda el PC.
pub mod pc {
    pub const HELLO: u8 = 1;
    pub const ANSWER: u8 = 2;
    pub const OPEN: u8 = 3;
    pub const SET: u8 = 4;
    pub const STATUS: u8 = 5;
    pub const BYE: u8 = 6;
    pub const PING: u8 = 7;
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn sha(parts: &[&[u8]]) -> [u8; 32] {
    let mut c = digest::Context::new(&digest::SHA256);
    parts.iter().for_each(|p| c.update(p));
    c.finish().as_ref().try_into().unwrap()
}

/// Con qué nombre corto se anuncia una clave. Solo sirve para encontrarse: lo que vale es la clave.
pub fn id_of(key: &[u8]) -> String {
    hex(&sha(&[key])[..8])
}

/// Lo mismo, con la clave como se guarda en los ajustes.
pub fn key_id(key: &str) -> String {
    let bytes: Vec<u8> = (0..key.len() / 2).filter_map(|i| u8::from_str_radix(key.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    id_of(&bytes)
}

/// La clave propia de este PC. Se guarda cifrada con la cuenta de Windows.
pub struct Identity {
    pair: EcdsaKeyPair,
}

impl Identity {
    pub fn load() -> Result<Self> {
        let path = crate::paths::data_dir().join("clave.bin");
        if let Some(me) = std::fs::read(&path).ok().and_then(|b| crate::secret::unprotect(&b).ok()).and_then(|b| Self::from(&b).ok()) {
            return Ok(me);
        }
        let new = Self::fresh()?;
        let _ = std::fs::create_dir_all(path.parent().unwrap());
        #[cfg(windows)]
        let write = std::fs::write::<&std::path::Path, Vec<u8>>;
        #[cfg(target_os = "linux")]
        let write = |path: &std::path::Path, data: Vec<u8>| crate::secret::write_private(path, &data);
        write(&path, crate::secret::protect(&new)?).context("no se pudo guardar la clave de este PC")?;
        Self::from(&new)
    }

    fn fresh() -> Result<Vec<u8>> {
        Ok(EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, &SystemRandom::new()).map_err(|_| anyhow!("no se pudo crear la clave"))?.as_ref().to_vec())
    }

    fn from(pkcs8: &[u8]) -> Result<Self> {
        let pair = EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_ASN1_SIGNING, pkcs8, &SystemRandom::new()).map_err(|e| anyhow!("clave no válida: {e}"))?;
        Ok(Self { pair })
    }

    pub fn key(&self) -> &[u8] {
        self.pair.public_key().as_ref()
    }

    pub fn id(&self) -> String {
        id_of(self.key())
    }
}

/// Un sentido de la conexión: su clave y cuántos mensajes lleva.
struct Seal {
    key: LessSafeKey,
    count: u64,
}

impl Seal {
    fn new(key: &[u8]) -> Self {
        Self { key: LessSafeKey::new(UnboundKey::new(&AES_256_GCM, key).expect("clave de 32 bytes")), count: 0 }
    }

    /// Nunca se repite: es el número del mensaje.
    fn nonce(&mut self) -> Nonce {
        let mut n = [0; 12];
        n[4..].copy_from_slice(&self.count.to_be_bytes());
        self.count += 1;
        Nonce::assume_unique_for_key(n)
    }
}

pub struct Writer {
    s: TcpStream,
    seal: Seal,
}

impl Writer {
    pub fn send(&mut self, kind: u8, payload: &[u8]) -> Result<()> {
        let mut body = Vec::with_capacity(payload.len() + 17);
        body.push(kind);
        body.extend_from_slice(payload);
        let nonce = self.seal.nonce();
        self.seal.key.seal_in_place_append_tag(nonce, Aad::empty(), &mut body).map_err(|_| anyhow!("no se pudo cifrar"))?;
        let mut all = (body.len() as u32).to_be_bytes().to_vec();
        all.append(&mut body);
        self.s.write_all(&all)?;
        Ok(())
    }

    pub fn shut(&self) {
        let _ = self.s.shutdown(std::net::Shutdown::Both);
    }

    pub fn json(&mut self, kind: u8, value: &impl Serialize) -> Result<()> {
        self.send(kind, &serde_json::to_vec(value)?)
    }
}

pub struct Reader {
    s: TcpStream,
    seal: Seal,
}

impl Reader {
    /// El tipo del mensaje y lo que trae.
    pub fn read(&mut self) -> Result<(u8, Vec<u8>)> {
        let mut size = [0; 4];
        self.s.read_exact(&mut size)?;
        let size = u32::from_be_bytes(size) as usize;
        ensure!((17..=8 << 20).contains(&size), "mensaje de tamaño imposible");
        let mut body = vec![0; size];
        self.s.read_exact(&mut body)?;
        let nonce = self.seal.nonce();
        let plain = self.seal.key.open_in_place(nonce, Aad::empty(), &mut body).map_err(|_| anyhow!("mensaje alterado"))?.len();
        body.truncate(plain);
        let kind = body.remove(0);
        Ok((kind, body))
    }

    fn expect(&mut self, kind: u8) -> Result<Vec<u8>> {
        let (got, body) = self.read()?;
        ensure!(got == kind, "se esperaba el mensaje {kind} y llegó el {got}");
        Ok(body)
    }

    pub fn stream(&self) -> &TcpStream {
        &self.s
    }
}

/// Presentación cifrada y firmada. Devuelve también la clave del otro y el número que deben enseñar los dos.
fn greet(mut s: TcpStream, me: &Identity, phone: bool) -> Result<(Reader, Writer, Vec<u8>, u32)> {
    let rng = SystemRandom::new();
    let bad = |_| anyhow!("fallo de cifrado");
    let secret = EphemeralPrivateKey::generate(&ECDH_P256, &rng).map_err(bad)?;
    let mut mine = [0; 97];
    mine[..65].copy_from_slice(secret.compute_public_key().map_err(bad)?.as_ref());
    rng.fill(&mut mine[65..]).map_err(bad)?;
    let (mut promise, mut theirs) = ([0; 36], [0; 97]);
    if phone {
        s.read_exact(&mut promise)?;
        ensure!(promise.starts_with(b"RWC1"), "no es Reflex Webcam");
        s.write_all(&mine)?;
        s.read_exact(&mut theirs)?;
        ensure!(promise[4..] == sha(&[&theirs]), "el PC ha cambiado su parte");
    } else {
        promise[..4].copy_from_slice(b"RWC1");
        promise[4..].copy_from_slice(&sha(&[&mine]));
        s.write_all(&promise)?;
        s.read_exact(&mut theirs)?;
        s.write_all(&mine)?;
    }
    let (of_phone, of_pc) = if phone { (&mine, &theirs) } else { (&theirs, &mine) };
    let all = sha(&[b"reflex-webcam-1", &promise, of_phone, of_pc]);
    let root = agree_ephemeral(secret, &UnparsedPublicKey::new(&ECDH_P256, &theirs[..65]), |z| hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &all), z)).map_err(bad)?;
    let derive = |what: &[u8]| hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, root.as_ref()), what);
    let (to_pc, to_phone) = (derive(b"phone\x01"), derive(b"pc\x01"));
    let number = (u64::from_be_bytes(derive(b"number\x01").as_ref()[..8].try_into().unwrap()) % 1_000_000) as u32;
    let (out, into) = if phone { (to_pc, to_phone) } else { (to_phone, to_pc) };
    let mut reader = Reader { s: s.try_clone()?, seal: Seal::new(into.as_ref()) };
    let mut writer = Writer { s, seal: Seal::new(out.as_ref()) };

    let (my_role, their_role): (&[u8], &[u8]) = if phone { (b"phone", b"pc") } else { (b"pc", b"phone") };
    let proof = me.pair.sign(&rng, &[my_role, &all].concat()).map_err(bad)?;
    let card = [me.key(), proof.as_ref()].concat();
    if phone {
        writer.send(0, &card)?;
    }
    let other = reader.expect(0)?;
    ensure!(other.len() > 65, "presentación incompleta");
    let (key, proof) = other.split_at(65);
    ring::signature::UnparsedPublicKey::new(&ECDSA_P256_SHA256_ASN1, key).verify(&[their_role, &all].concat(), proof).map_err(|_| anyhow!("la firma no es suya"))?;
    if !phone {
        writer.send(0, &card)?;
    }
    Ok((reader, writer, key.to_vec(), number))
}

/// Una cámara, contada por el móvil.
#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Eye {
    pub id: String,
    pub front: bool,
    pub fps: Vec<u32>,
    pub zoom: (f32, f32),
    pub sizes: Vec<(u32, u32)>,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
pub struct Hello {
    pub name: String,
    /// El móvil ya tiene guardado este PC.
    pub known: bool,
    /// La marca, el fabricante y el modelo. Las primeras versiones de la app no lo decían.
    #[serde(default)]
    pub make: String,
    pub cameras: Vec<Eye>,
}

impl Hello {
    pub fn make(&self) -> String {
        self.make.chars().filter(|c| !c.is_control()).take(80).collect()
    }
}

/// Lo que se pide desde el móvil.
#[derive(Deserialize, Serialize, Default, Debug)]
#[serde(default)]
pub struct Wish {
    pub front: Option<bool>,
    pub zoom: Option<f32>,
    pub covered: Option<bool>,
}

/// Una conexión abierta y comprobada.
pub struct Open {
    pub reader: Reader,
    pub writer: Writer,
    pub key: String,
    pub number: u32,
    pub hello: Hello,
}

/// Llama a un móvil. `known` dice si una clave está guardada en este PC.
pub fn open(me: &Identity, name: &str, addr: SocketAddr, known: impl Fn(&str) -> bool) -> Result<Open> {
    let s = TcpStream::connect_timeout(&addr, Duration::from_secs(3)).context("el móvil no contesta")?;
    s.set_nodelay(true)?;
    s.set_read_timeout(Some(Duration::from_secs(5)))?;
    s.set_write_timeout(Some(Duration::from_secs(2)))?;
    let (mut reader, mut writer, key, number) = greet(s, me, false)?;
    let key = hex(&key);
    let hello: Hello = serde_json::from_slice(&reader.expect(phone::HELLO)?).context("el móvil no se ha presentado bien")?;
    writer.json(pc::HELLO, &serde_json::json!({ "name": name, "known": known(&key) }))?;
    Ok(Open { reader, writer, key, number, hello })
}

/// Un móvil con la app abierta.
#[derive(Clone, Debug)]
pub struct Near {
    pub id: String,
    pub name: String,
    pub addr: SocketAddr,
    /// En el móvil se ha elegido este PC.
    pub wants: bool,
    heard: Instant,
}

/// Busca móviles sin parar.
pub struct Radar {
    pub me: Identity,
    pub pc: String,
    near: Mutex<Vec<Near>>,
    /// Dónde estaban la última vez: hay routers que no dejan preguntar a todos a la vez.
    pub last: Mutex<Vec<Ipv4Addr>>,
}

impl Radar {
    pub fn start(wake: Wake) -> Result<Arc<Self>> {
        let pc = std::env::var("COMPUTERNAME").ok().filter(|n| !n.is_empty()).unwrap_or_else(|| "PC".into());
        let radar = Arc::new(Self { me: Identity::load()?, pc, near: Mutex::default(), last: Mutex::default() });
        let r = radar.clone();
        std::thread::Builder::new().name("buscar".into()).spawn(move || r.run(&wake))?;
        Ok(radar)
    }

    pub fn near(&self) -> Vec<Near> {
        self.near.lock().unwrap().clone()
    }

    pub fn find(&self, id: &str) -> Option<Near> {
        self.near.lock().unwrap().iter().find(|n| n.id == id).cloned()
    }

    fn run(&self, wake: &Wake) {
        let ask = format!("RWC?1\n{}\n{}", self.me.id(), self.pc);
        let mine = self.me.id();
        let mut nets: Vec<(UdpSocket, Ipv4Addr)> = Vec::new();
        let mut looked: Option<Instant> = None;
        loop {
            // Las redes cambian: se entra en otro wifi, se enchufa un cable.
            if looked.is_none_or(|t| t.elapsed() > Duration::from_secs(8)) {
                looked = Some(Instant::now());
                nets = networks();
            }
            for (s, all) in &nets {
                let _ = s.send_to(ask.as_bytes(), (*all, PORT));
                for last in self.last.lock().unwrap().iter() {
                    let _ = s.send_to(ask.as_bytes(), (*last, PORT));
                }
            }
            let until = Instant::now() + Duration::from_secs(1);
            while Instant::now() < until {
                let mut buf = [0; 512];
                for (s, _) in &nets {
                    while let Ok((n, from)) = s.recv_from(&mut buf) {
                        if let Some(found) = parse_reply(&buf[..n], from.ip(), &mine) {
                            self.heard(found, wake);
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(60));
            }
            let mut near = self.near.lock().unwrap();
            let before = near.len();
            near.retain(|n| n.heard.elapsed() < Duration::from_secs(5));
            if near.len() != before {
                drop(near);
                wake();
            }
        }
    }

    fn heard(&self, found: Near, wake: &Wake) {
        let mut near = self.near.lock().unwrap();
        let news = match near.iter_mut().find(|n| n.id == found.id) {
            Some(n) => {
                let news = (n.wants, &n.name, n.addr) != (found.wants, &found.name, found.addr);
                *n = found;
                news
            }
            None => {
                near.push(found);
                true
            }
        };
        drop(near);
        if news {
            wake();
        }
    }
}

/// Un hueco por cada red, con la dirección que llega a todos los de esa red.
fn networks() -> Vec<(UdpSocket, Ipv4Addr)> {
    // Para probar con un emulador, que no está en la red: solo se mira en este PC.
    if cfg!(debug_assertions) && std::env::var_os("REFLEX_WEBCAM_EMULADOR").is_some() {
        let s = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        s.set_nonblocking(true).unwrap();
        return vec![(s, Ipv4Addr::LOCALHOST)];
    }
    let all = if_addrs::get_if_addrs().unwrap_or_default();
    all.iter()
        .filter_map(|i| if let if_addrs::IfAddr::V4(v) = &i.addr { Some(v) } else { None })
        .filter(|v| !v.ip.is_loopback() && !v.ip.is_link_local() && !v.ip.is_unspecified())
        .filter_map(|v| {
            let s = UdpSocket::bind((v.ip, 0)).ok()?;
            s.set_broadcast(true).ok()?;
            s.set_nonblocking(true).ok()?;
            Some((s, Ipv4Addr::from(u32::from(v.ip) | !u32::from(v.netmask))))
        })
        .collect()
}

/// `RWC!1`, su identificador, el puerto, el PC que ha elegido (o `-`) y su nombre.
fn parse_reply(bytes: &[u8], ip: IpAddr, mine: &str) -> Option<Near> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut l = text.splitn(5, '\n');
    if l.next()? != "RWC!1" {
        return None;
    }
    let (id, port, target, name) = (l.next()?, l.next()?.parse().ok()?, l.next()?, l.next()?);
    if id.len() != 16 || !id.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    Some(Near { id: id.into(), name: tidy(name), addr: SocketAddr::new(ip, port), wants: target == mine, heard: Instant::now() })
}

/// El nombre lo pone el otro: sin saltos de línea y que quepa.
pub fn tidy(name: &str) -> String {
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    let name = name.trim();
    if name.is_empty() { "Android".into() } else { name.into() }
}

/// La puerta: un móvil nuevo a la vez, con su pregunta.
#[derive(Default)]
pub struct Door {
    busy: AtomicBool,
    visit: Mutex<Option<Visit>>,
    pub welcome: Mutex<Option<Open>>,
}

#[derive(Clone)]
pub struct Visit {
    pub name: String,
    pub number: u32,
    pub until: Instant,
    answer: Option<bool>,
}

impl Door {
    pub fn visit(&self) -> Option<Visit> {
        self.visit.lock().unwrap().clone().filter(|v| v.answer.is_none())
    }

    pub fn answer(&self, yes: bool) {
        if let Some(v) = self.visit.lock().unwrap().as_mut() {
            v.answer = Some(yes);
        }
    }

    /// Se conecta con un móvil que ha elegido este PC y no está guardado, y espera la respuesta del usuario.
    pub fn knock(self: &Arc<Self>, radar: Arc<Radar>, who: Near, wake: Wake) {
        if self.busy.swap(true, Relaxed) {
            return;
        }
        let door = self.clone();
        std::thread::spawn(move || {
            let done = door.ask(&radar, &who, &wake);
            *door.visit.lock().unwrap() = None;
            match done {
                Ok(open) => *door.welcome.lock().unwrap() = open,
                Err(e) => log(format!("Un móvil nuevo no ha podido entrar: {e:#}")),
            }
            wake();
            // Un respiro antes de atender a otro: el móvil tarda un momento en decir que ya no quiere.
            std::thread::sleep(Duration::from_secs(2));
            door.busy.store(false, Relaxed);
        });
    }

    fn ask(&self, radar: &Radar, who: &Near, wake: &Wake) -> Result<Option<Open>> {
        let mut open = open(&radar.me, &radar.pc, who.addr, |_| false)?;
        log("Un móvil nuevo pide conectarse por wifi");
        let until = Instant::now() + PATIENCE;
        *self.visit.lock().unwrap() = Some(Visit::new(&tidy(&open.hello.name), open.number, PATIENCE));
        wake();
        let s = open.reader.stream().try_clone()?;
        let yes = loop {
            if let Some(yes) = self.visit.lock().unwrap().as_ref().and_then(|v| v.answer) {
                break yes;
            }
            if Instant::now() > until {
                break false;
            }
            if gone(&s) {
                bail!("se ha cancelado en el móvil");
            }
            std::thread::sleep(Duration::from_millis(80));
        };
        open.writer.send(pc::ANSWER, &[u8::from(yes)])?;
        Ok(yes.then_some(open))
    }
}

impl Visit {
    pub fn new(name: &str, number: u32, time: Duration) -> Self {
        Self { name: name.into(), number, until: Instant::now() + time, answer: None }
    }
}

/// El otro ha cerrado.
fn gone(s: &TcpStream) -> bool {
    let _ = s.set_nonblocking(true);
    let end = match s.peek(&mut [0]) {
        Ok(n) => n == 0,
        Err(e) => e.kind() != std::io::ErrorKind::WouldBlock,
    };
    let _ = s.set_nonblocking(false);
    end
}

/// «482 915».
pub fn number(n: u32) -> String {
    format!("{:03} {:03}", n / 1000, n % 1000)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::net::TcpListener;

    fn identity() -> Identity {
        Identity::from(&Identity::fresh().unwrap()).unwrap()
    }

    fn pair() -> (TcpStream, TcpStream) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let a = TcpStream::connect(l.local_addr().unwrap()).unwrap();
        (a, l.accept().unwrap().0)
    }

    #[test]
    fn both_see_the_same_number() {
        let (pc_side, phone_side) = pair();
        let (me, it) = (identity(), identity());
        let (my_key, its_key) = (me.key().to_vec(), it.key().to_vec());
        let other = std::thread::spawn(move || greet(phone_side, &it, true).unwrap());
        let (mut r, mut w, key, n) = greet(pc_side, &me, false).unwrap();
        let (mut r2, mut w2, key2, n2) = other.join().unwrap();
        assert_eq!((n, &key, &key2), (n2, &its_key, &my_key));
        for i in 0..3u8 {
            w.send(7, &[i; 5]).unwrap();
            w2.send(3, &vec![i; 70_000]).unwrap();
            assert_eq!(r2.read().unwrap(), (7, vec![i; 5]));
            assert_eq!(r.read().unwrap(), (3, vec![i; 70_000]));
        }
    }

    #[test]
    fn someone_in_the_middle_shows_another_number() {
        let ((a, b), (c, d)) = (pair(), pair());
        let (me, it, evil) = (identity(), identity(), identity());
        let pc = std::thread::spawn(move || greet(a, &me, false).unwrap().3);
        let phone = std::thread::spawn(move || greet(d, &it, true).unwrap().3);
        greet(b, &evil, true).unwrap();
        greet(c, &evil, false).unwrap();
        assert_ne!(pc.join().unwrap(), phone.join().unwrap());
    }

    #[test]
    fn a_changed_message_is_refused() {
        let (a, b) = pair();
        let key = [7; 32];
        let mut w = Writer { s: a, seal: Seal::new(&key) };
        let mut r = Reader { s: b, seal: Seal::new(&[8; 32]) };
        w.send(1, b"hola").unwrap();
        assert!(r.read().is_err());
    }

    #[test]
    fn replies() {
        let ip = IpAddr::V4(Ipv4Addr::new(192, 168, 1, 20));
        let r = parse_reply(b"RWC!1\n0123456789abcdef\n40123\naaaa\nPixel 9", ip, "aaaa").unwrap();
        assert_eq!((r.name.as_str(), r.wants, r.addr.port()), ("Pixel 9", true, 40123));
        assert!(!parse_reply(b"RWC!1\n0123456789abcdef\n40123\n-\nx", ip, "aaaa").unwrap().wants);
        assert!(parse_reply(b"RWC!1\nno\n40123\n-\nx", ip, "aaaa").is_none());
        assert!(parse_reply(b"REFLEX\nx", ip, "aaaa").is_none());
        assert_eq!((number(482_915), number(42)), ("482 915".into(), "000 042".into()));
        assert_eq!(tidy("a\nb"), "ab");
    }
}
