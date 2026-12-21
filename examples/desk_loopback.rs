//! Prueba de concepto de la conexión de Reflex Desk (fase 0 del plan): dos `Rtc` de
//! str0m en el mismo proceso, cada uno con su socket UDP en 127.0.0.1, intercambian
//! oferta y respuesta en memoria (en Reflex Desk irán por el servidor), abren un canal
//! de datos y se mandan un «hola». También comprueba que la huella DTLS que cada lado
//! ve del otro es la que el otro anuncia: es lo que se firmará con la clave del equipo.
//!
//! ```text
//! cargo run --example desk_loopback
//! ```

#[cfg(windows)]
fn main() {
    if let Err(e) = imp::run() {
        eprintln!("FALLO: {e}");
        std::process::exit(1);
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("Reflex Desk solo funciona en Windows.");
}

#[cfg(windows)]
mod imp {
    use std::io::ErrorKind;
    use std::net::UdpSocket;
    use std::time::{Duration, Instant};

    use str0m::channel::ChannelId;
    use str0m::net::{Protocol, Receive};
    use str0m::{Candidate, Event, Input, Output, Rtc};

    struct Peer {
        name: &'static str,
        rtc: Rtc,
        sock: UdpSocket,
        next_timeout: Instant,
        channel: Option<ChannelId>,
        received: Option<String>,
        sent: bool,
    }

    impl Peer {
        fn new(name: &'static str) -> Result<Self, String> {
            let sock = UdpSocket::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
            sock.set_nonblocking(true).map_err(|e| e.to_string())?;
            let mut rtc = Rtc::new(Instant::now());
            let addr = sock.local_addr().map_err(|e| e.to_string())?;
            let cand = Candidate::host(addr, "udp").map_err(|e| e.to_string())?;
            rtc.add_local_candidate(cand);
            Ok(Peer { name, rtc, sock, next_timeout: Instant::now(), channel: None, received: None, sent: false })
        }

        /// Saca todo lo pendiente hasta el siguiente `Timeout` (regla de str0m: tras
        /// cada cambio, vaciar `poll_output` antes del siguiente).
        fn drain(&mut self) -> Result<(), String> {
            loop {
                match self.rtc.poll_output().map_err(|e| e.to_string())? {
                    Output::Timeout(t) => {
                        self.next_timeout = t;
                        return Ok(());
                    }
                    Output::Transmit(t) => {
                        let _ = self.sock.send_to(&t.contents, t.destination);
                    }
                    Output::Event(e) => self.on_event(e)?,
                }
            }
        }

        fn on_event(&mut self, e: Event) -> Result<(), String> {
            match e {
                Event::IceConnectionStateChange(s) => println!("[{}] ICE: {s:?}", self.name),
                Event::Connected => println!("[{}] DTLS conectado", self.name),
                Event::ChannelOpen(id, label) => {
                    println!("[{}] canal «{label}» abierto", self.name);
                    self.channel = Some(id);
                    // Se escribe dentro del vaciado: str0m lo permite y lo envía en este mismo bucle.
                    let msg = format!("hola desde {}", self.name);
                    if let Some(mut ch) = self.rtc.channel(id) {
                        ch.write(false, msg.as_bytes()).map_err(|e| e.to_string())?;
                        self.sent = true;
                    }
                }
                Event::ChannelData(d) => {
                    let text = String::from_utf8_lossy(&d.data).into_owned();
                    println!("[{}] recibido: «{text}»", self.name);
                    self.received = Some(text);
                }
                _ => {}
            }
            Ok(())
        }

        /// Lee lo que haya llegado al socket y avanza el reloj si toca.
        fn pump(&mut self) -> Result<(), String> {
            let mut buf = vec![0u8; 2000];
            loop {
                match self.sock.recv_from(&mut buf) {
                    Ok((n, source)) => {
                        let input = Input::Receive(
                            Instant::now(),
                            Receive {
                                proto: Protocol::Udp,
                                source,
                                destination: self.sock.local_addr().map_err(|e| e.to_string())?,
                                contents: buf[..n].try_into().map_err(|e| format!("{e:?}"))?,
                            },
                        );
                        self.rtc.handle_input(input).map_err(|e| e.to_string())?;
                        self.drain()?;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                    // Windows avisa con ConnectionReset si un datagrama anterior no tenía
                    // destino: no es un fallo de la conexión.
                    Err(e) if e.kind() == ErrorKind::ConnectionReset => continue,
                    Err(e) => return Err(e.to_string()),
                }
            }
            let now = Instant::now();
            if now >= self.next_timeout {
                self.rtc.handle_input(Input::Timeout(now)).map_err(|e| e.to_string())?;
                self.drain()?;
            }
            Ok(())
        }
    }

    pub fn run() -> Result<(), String> {
        str0m::crypto::from_feature_flags().install_process_default();

        let mut a = Peer::new("A (el que ayuda)")?;
        let mut b = Peer::new("B (el ayudado)")?;

        // A crea la oferta con el canal de control.
        let mut change = a.rtc.sdp_api();
        change.add_channel("ctl".into());
        let (offer, pending) = change.apply().ok_or("la oferta salió vacía")?;
        a.drain()?;

        // En Reflex Desk esto viaja por el servidor; aquí, en memoria.
        let answer = b.rtc.sdp_api().accept_offer(offer).map_err(|e| e.to_string())?;
        b.drain()?;
        a.rtc.sdp_api().accept_answer(pending, answer).map_err(|e| e.to_string())?;
        a.drain()?;

        let start = Instant::now();
        while a.received.is_none() || b.received.is_none() {
            if start.elapsed() > Duration::from_secs(10) {
                return Err("no se completó el intercambio en 10 s".into());
            }
            a.pump()?;
            b.pump()?;
            std::thread::sleep(Duration::from_millis(1));
        }
        println!("Intercambio completo en {} ms", start.elapsed().as_millis());

        // Lo que se firmará con ed25519: la huella que cada lado anuncia debe ser la
        // que el otro ha visto en el apretón de manos DTLS.
        let a_local = a.rtc.direct_api().local_dtls_fingerprint().clone();
        let b_local = b.rtc.direct_api().local_dtls_fingerprint().clone();
        let a_sees = a.rtc.direct_api().remote_dtls_fingerprint().cloned().ok_or("A no ve la huella de B")?;
        let b_sees = b.rtc.direct_api().remote_dtls_fingerprint().cloned().ok_or("B no ve la huella de A")?;
        if a_sees != b_local || b_sees != a_local {
            return Err("las huellas DTLS no coinciden".into());
        }
        println!("Huellas DTLS comprobadas: A {a_local}, B {b_local}");
        assert!(a.sent && b.sent);
        Ok(())
    }
}
