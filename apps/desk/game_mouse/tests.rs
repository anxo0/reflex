use super::*;

#[test]
fn si_va_atrasado_vale_el_ultimo_movimiento() {
    let mv = |seq| InputEvent::Move { x: 0.5, y: 0.5, seq }.encode();
    assert!(Game::replaces(&mv(8), &mv(7)));
    // Llegaron cambiados de orden, o hay un clic en medio: no se pierde nada.
    assert!(!Game::replaces(&mv(7), &mv(8)));
    let click = InputEvent::Button { button: crate::input::MouseButton::Left, down: true }.encode();
    assert!(!Game::replaces(&click, &mv(7)) && !Game::replaces(&mv(8), &click));
    let mut t = Totals::new(1);
    let (a, b) = (t.next(), t.next());
    assert!(Game::replaces(&b, &a) && !Game::replaces(&a, &b) && !Game::replaces(&b, &mv(7)));
}

const T: u64 = 8;

/// Pasa al detector una mirada cada 8 ms y dice en qué momento cambia.
struct Run {
    d: Detector,
    start: Instant,
    t: u64,
}

impl Run {
    fn new() -> Self {
        Self { d: Detector::default(), start: Instant::now(), t: 0 }
    }

    /// `look` recibe los milisegundos desde que empieza esta parte.
    fn play(&mut self, long: u64, look: impl Fn(u64) -> Look) -> Vec<(u64, bool)> {
        let (mut out, mut was) = (Vec::new(), self.d.on);
        for t in (0..long).step_by(T as usize) {
            self.t += T;
            let on = self.d.push(look(t), self.start + ms(self.t));
            if on != was {
                out.push((t, on));
                was = on;
            }
        }
        out
    }
}

fn base() -> Look {
    Look { window: 1, hidden: Some(false), at: (500, 500), ..Default::default() }
}

fn moving(t: u64) -> (i32, i32) {
    (300 + (t as i32 / 8) * 7 % 900, 400 + (t as i32 / 8) * 3 % 500)
}

#[test]
fn escritorio_normal_no_es_un_juego() {
    let mut r = Run::new();
    assert!(r.play(5000, |t| Look { at: moving(t), asked: Some(moving(t + 8)), ..base() }).is_empty());
    // Un juego de estrategia: encerrado en su ventana, pero con el puntero a la vista.
    assert!(r.play(5000, |t| Look { clip: Clip::Zone, full: true, at: moving(t), ..base() }).is_empty());
    // Un programa que lo deja clavado en un punto, a la vista: tampoco.
    assert!(r.play(5000, |t| Look { clip: Clip::Point, asked: Some(moving(t)), ..base() }).is_empty());
}

#[test]
fn video_y_escribir_no_cuentan() {
    let mut r = Run::new();
    // Vídeo a pantalla completa: escondido y quieto; al moverlo tarda 200 ms en salir.
    let video = |t: u64| {
        let m = t % 3000;
        Look { full: true, hidden: Some(m < 2200), at: if m >= 2000 { moving(m) } else { (500, 500) }, ..base() }
    };
    assert!(r.play(12_000, video).is_empty());
    // Escribir lo esconde, también a pantalla completa y con algún toque suelto al ratón.
    assert!(r.play(8000, |t| Look { hidden: Some(true), full: true, at: (500 + (t / 1000) as i32 * 3, 500), ..base() }).is_empty());
}

#[test]
fn juego_que_lo_devuelve_al_centro() {
    let mut r = Run::new();
    // Se pide un sitio cada 16 ms y casi siempre se ve ya en el centro.
    let game = |t: u64| Look { hidden: Some(true), at: if t % 40 == 0 { moving(t) } else { (960, 540) }, asked: Some(moving(t / 16 * 16)), ..base() };
    let on = r.play(1000, game);
    assert!(on.len() == 1 && on[0].1 && on[0].0 <= 250, "{on:?}");
}

#[test]
fn juego_encerrado_y_juego_a_pantalla_completa() {
    let mut r = Run::new();
    let on = r.play(1000, |_| Look { hidden: Some(true), clip: Clip::Zone, ..base() });
    assert!(on.len() == 1 && (240..280).contains(&on[0].0), "{on:?}");
    let mut r = Run::new();
    assert!(r.play(1000, |_| Look { hidden: Some(true), clip: Clip::Point, ..base() })[0].0 < 100);
    // Sin encierro ni centro, pero sigue escondido por mucho que se mueva.
    let mut r = Run::new();
    let on = r.play(1000, |t| Look { hidden: Some(true), full: true, at: moving(t), ..base() });
    assert!(on.len() == 1 && (400..500).contains(&on[0].0), "{on:?}");
    // En una ventana, un programa de dibujo puede esconderlo: no basta.
    let mut r = Run::new();
    assert!(r.play(3000, |t| Look { hidden: Some(true), at: moving(t), ..base() }).is_empty());
}

#[test]
fn el_menu_lo_suelta_y_un_parpadeo_no() {
    let mut r = Run::new();
    let game = Look { hidden: Some(true), clip: Clip::Zone, ..base() };
    r.play(500, |_| game);
    assert!(r.d.on);
    assert!(r.play(100, |_| Look { hidden: Some(false), ..game }).is_empty() && r.play(100, |_| game).is_empty());
    let off = r.play(1000, |_| Look { hidden: Some(false), ..game });
    assert!(off.len() == 1 && !off[0].1 && (140..180).contains(&off[0].0), "{off:?}");
    // Otra ventana delante (o ninguna que cuente): al momento.
    r.play(500, |_| game);
    assert!(r.d.on);
    assert_eq!(r.play(8, |_| Look::default()), [(0, false)]);
}

#[test]
fn sin_raton_enchufado_hacen_falta_dos_señales() {
    let look = |t: u64, clip| Look { hidden: None, clip, at: (960, 540), asked: Some(moving(t / 16 * 16)), ..base() };
    assert!(Run::new().play(3000, |t| look(t, Clip::None)).is_empty());
    assert!(Run::new().play(3000, |t| Look { asked: None, ..look(t, Clip::Zone) }).is_empty());
    let mut r = Run::new();
    assert_eq!(r.play(3000, |t| look(t, Clip::Zone)).len(), 1);
    assert_eq!(r.play(1000, |t| look(t, Clip::None)).len(), 1);
}

#[test]
fn los_totales_no_pierden_nada() {
    let (mut t, mut r) = (Totals::new(1), Receiver::default());
    let read = |d: Vec<u8>| serde_json::from_slice::<Totals>(&d).unwrap();
    let mut step = |dx, dy| {
        t.add(dx, dy);
        read(t.next())
    };
    let m: Vec<Totals> = (1..=5).map(|i| step(i * 10, -i)).collect();
    // El primero se pierde y los del medio llegan cambiados de orden.
    assert_eq!(r.take(m[1]), Some((30, -3)));
    assert_eq!((r.take(m[3]), r.take(m[2])), (Some((70, -7)), None));
    assert_eq!((r.take(m[4]), r.take(m[4])), (Some((50, -5)), None));
    // Repetido al parar: no mueve.
    assert_eq!(r.take(step(0, 0)), Some((0, 0)));
    // Otra vez que se atrapa: empieza de cero, y lo que quede de la anterior no vale.
    let mut t2 = Totals::new(2);
    t2.add(4, 4);
    assert_eq!(r.take(read(t2.next())), Some((4, 4)));
    assert_eq!(r.take(step(9, 9)), None);
}

#[test]
fn ritmo_sin_cola_y_con_repeticiones() {
    let (mut p, t) = (Pacer::default(), Instant::now());
    assert_eq!(p.wait(t), None);
    p.moved();
    assert_eq!(p.wait(t), Some(Duration::ZERO));
    p.sent(t);
    p.moved();
    assert_eq!(p.wait(t + ms(1)), Some(ms(3)));
    p.sent(t + ms(4));
    let mut at = t + ms(4);
    for gap in REPEAT {
        assert_eq!(p.wait(at), Some(gap));
        at += gap;
        p.sent(at);
    }
    assert_eq!(p.wait(at + ms(500)), None);
}

#[test]
fn atajo_de_escape() {
    let set = |k: &[(u16, bool)]| k.iter().copied().collect::<HashSet<_>>();
    let (ctrl, alt, altgr) = ((0x1D, false), (0x38, false), (0x38, true));
    assert!(is_escape(&set(&[ctrl, alt]), 0x5A) && is_escape(&set(&[(0x1D, true), alt, (0x11, false)]), 0x5A));
    // AltGr llega como Ctrl izquierdo y Alt derecho: con él se escribe.
    assert!(!is_escape(&set(&[ctrl, altgr]), 0x5A) && !is_escape(&set(&[ctrl]), 0x5A) && !is_escape(&set(&[alt]), 0x5A));
    assert!(!is_escape(&set(&[ctrl, alt]), 0x58));
}

#[test]
fn cuando_se_encierra() {
    let mut p = Policy::default();
    assert!(!p.hold(true, true, false, false));
    p.set_captured(true);
    // Solo entra desde la imagen, y ya dentro no hace falta.
    assert!(!p.hold(true, false, false, false) && p.hold(true, true, false, false) && p.hold(true, false, true, false));
    // Sin foco, o con la persona usando su ratón, se suelta.
    assert!(!p.hold(false, true, true, false));
    // Con el atajo no vuelve solo, aunque el puntero siga encima.
    assert!(!p.hold(true, true, true, true) && !p.hold(true, true, false, false));
    // Salir del juego y volver a entrar sí.
    p.set_captured(false);
    p.set_captured(true);
    assert!(p.hold(true, true, false, false));
}

#[test]
fn que_se_manda_del_raton_dentro_del_juego() {
    let mv = |seq| InputEvent::Move { x: 0.5, y: 0.5, seq };
    let btn = |down| InputEvent::Button { button: MouseButton::Left, down };
    let mut g = Grab::default();
    assert_eq!(g.filter(mv(1)), Some(mv(1)));
    g.policy.set_captured(true);
    // Las posiciones no van; los clics y la rueda, sí.
    assert_eq!((g.filter(mv(2)), g.filter(btn(true)), g.filter(btn(false))), (None, Some(btn(true)), Some(btn(false))));
    assert!(g.filter(InputEvent::Wheel { dx: 0, dy: 120 }).is_some());
    // Suelto con el atajo: el clic que vuelve a entrar no dispara en el juego.
    g.policy.paused = true;
    assert_eq!((g.filter(btn(true)), g.policy.paused, g.filter(btn(false)), g.filter(btn(true))), (None, false, None, Some(btn(true))));
    // Al salir del juego, el puntero va a donde está el nuestro.
    let sent = Mutex::new(Vec::new());
    g.begin(None, &|ev| sent.lock().unwrap().push(ev));
    g.begin(None, &|ev| sent.lock().unwrap().push(ev));
    assert_eq!(*sent.lock().unwrap(), [mv(2)]);
}

#[test]
fn el_ayudado_mueve_solo_con_el_raton_atrapado() {
    let g = Game::default();
    let mut t = Totals::new(1);
    let mut total = |dx| {
        t.add(dx, 0);
        g.decode(&t.next())
    };
    let abs = InputEvent::Move { x: 0.1, y: 0.1, seq: 1 };
    // Sin juego no mueve, pero lo descontado no vuelve de golpe después.
    assert_eq!((total(50), g.decode(&abs.encode())), (Some(None), Some(Some(abs.clone()))));
    let mut reply = Vec::new();
    let now = Instant::now();
    let game = Look { hidden: Some(true), clip: Clip::Point, ..base() };
    let play = |from: u64, look, reply: &mut _| (0..20).for_each(|i| g.helped.lock().unwrap().step(look, now + ms(from + i * T), reply));
    play(0, game, &mut reply);
    assert_eq!(reply.iter().map(|(_, d)| decode_state(d)).collect::<Vec<_>>(), [Some(true)]);
    assert!(captured_here());
    // Mientras quien ayuda no sepa mandar movimiento, las posiciones siguen valiendo.
    assert_eq!(g.decode(&abs.encode()), Some(Some(abs.clone())));
    assert_eq!(total(7), Some(Some(InputEvent::MoveBy { dx: 7, dy: 0 })));
    assert_eq!(g.decode(&abs.encode()), Some(None));
    // Suelto por la red no se admite.
    assert_eq!(g.decode(&InputEvent::MoveBy { dx: 5, dy: 5 }.encode()), Some(None));
    play(1000, Look { hidden: Some(false), ..base() }, &mut reply);
    play(1200, Look { hidden: Some(false), ..base() }, &mut reply);
    assert_eq!(decode_state(&reply.last().unwrap().1), Some(false));
    assert_eq!((g.decode(&abs.encode()), total(9), captured_here()), (Some(Some(abs)), Some(None), false));
}

/// Una versión anterior tiene que ignorar los mensajes nuevos: ninguno de los lectores que
/// ya había los toma por suyos.
#[test]
fn los_mensajes_nuevos_no_se_confunden_con_los_de_antes() {
    let mut t = Totals::new(3);
    t.add(-4, 900);
    for m in [encode_state(true), encode_state(false), t.next()] {
        assert_eq!(InputEvent::decode(&m), None);
        assert_eq!(crate::input::InputNotice::decode(&m), None);
        assert_eq!(crate::session_io::decode_perms(&m), None);
        assert_eq!(crate::local_mouse::decode_busy(&m), None);
        assert!(!crate::cursor::decode_can(&m) && !crate::cursor::Remote::default().on_data(&m));
        assert!(crate::clipboard::decode(&m).is_none() && crate::sound::decode_packet(&m).is_none());
    }
    assert_eq!(decode_state(br#"{"t":"mouse","on":true}"#), None);
    assert!(serde_json::from_slice::<Totals>(br#"{"in":"mv","x":0.5,"y":0.5,"n":1}"#).is_err());
}

#[test]
fn el_turno_de_la_persona_vale_tambien_dentro_del_juego() {
    use crate::local_mouse::{HOLD, Turn};
    let (t, mut turn) = (Instant::now(), Turn::default());
    let by = InputEvent::MoveBy { dx: 3, dy: 0 };
    let click = InputEvent::Button { button: MouseButton::Left, down: true };
    turn.filter(InputEvent::Move { x: 0.5, y: 0.5, seq: 1 });
    assert_eq!(turn.filter(by.clone()), vec![by.clone()]);
    turn.update(Some(t), t);
    assert!(turn.filter(by).is_empty());
    turn.update(Some(t), t + HOLD);
    // El clic no lleva antes la cámara a una posición de cuando no se jugaba.
    assert_eq!(turn.filter(click.clone()), vec![click]);
}
