import { Link, readQr, type End, type Status, type Wish } from './link';
import { texts, type Key } from './texts';

const all = <T extends Element>(what: string) => [...document.querySelectorAll<T>(what)];
const one = <T extends Element>(what: string) => document.querySelector<T>(what)!;

// El enlace entero se queda en la memoria de la página y se quita de la barra y del historial: era de un solo uso.
const address = location.href;
const pc = readQr(location.hash);
if (location.hash) history.replaceState(null, '', location.pathname);

const android = /android/i.test(navigator.userAgent);
document.documentElement.dataset.os = android ? 'android' : 'ios';
const lang = /^(es|ca|gl|eu)\b/i.test(navigator.language) ? 0 : 1;
document.documentElement.lang = lang ? 'en' : 'es';
for (const e of all<HTMLElement>('[data-t]')) e.textContent = texts[e.dataset.t as Key][lang].replace('{pc}', pc?.name ?? 'PC');

const video = one<HTMLVideoElement>('video');
let stream: MediaStream | null = null;
let link: Link | null = null;
let awake: WakeLockSentinel | null = null;
let tries = 0;
let turn = 0;
let front = false;
let cameras = 1;
let flipping = false;
let now: Status | null = null;
let pinched = 0;
const root = document.documentElement;
const view = one<HTMLElement>('.view');
const night = one<HTMLElement>('.night');
const button = (act: string) => one<HTMLButtonElement>(`[data-act="${act}"]`);
const say = (k: Key, by = '') => texts[k][lang].replace('{pc}', pc?.name ?? 'PC').replace('{by}', by);

function show(name: string) {
  for (const s of all<HTMLElement>('[data-screen]')) s.hidden = s.dataset.screen !== name;
  document.documentElement.dataset.now = name;
  scrollTo(0, 0);
  one<HTMLElement>(`[data-screen="${name}"] h1`).focus({ preventScroll: true });
}

function stop() {
  turn++;
  now = null;
  night.hidden = true;
  link?.close();
  link = null;
  for (const t of stream?.getTracks() ?? []) t.stop();
  stream = null;
  video.srcObject = null;
  awake?.release().catch(() => {});
  awake = null;
}

function halt(name: string) {
  stop();
  show(name);
}

async function start() {
  stop();
  tries = 0;
  const mine = turn;
  try {
    const got = await camera(front);
    if (mine !== turn) return got.getTracks().forEach((t) => t.stop());
    stream = got;
  } catch (e) {
    note(String(e));
    return halt((e as Error).name === 'NotAllowedError' ? 'denied' : 'stopped');
  }
  cameras = (await navigator.mediaDevices.enumerateDevices().catch(() => [])).filter((d) => d.kind === 'videoinput').length;
  if (mine !== turn) return;
  watch();
  show('connecting');
  connect();
}

const camera = (front: boolean) =>
  navigator.mediaDevices.getUserMedia({
    audio: false,
    video: { facingMode: front ? 'user' : 'environment', width: { ideal: 1920 }, height: { ideal: 1080 }, frameRate: { ideal: 30 } },
  });

function watch() {
  stream!.getVideoTracks()[0].onended = () => halt('stopped');
  video.srcObject = stream;
  video.play().catch(() => {});
}

/** Cambiar de cámara sin cortar la conexión. Muchos móviles no dejan abrir dos a la vez: primero se suelta la que hay. */
async function flip(to: boolean) {
  if (flipping) return;
  if (to === front || cameras < 2) return link?.tell();
  const mine = turn;
  flipping = true;
  paint();
  try {
    for (const t of stream!.getTracks()) t.stop();
    let got: MediaStream;
    try {
      got = await camera(to);
      front = to;
    } catch {
      got = await camera(front);
    }
    if (mine !== turn) return got.getTracks().forEach((t) => t.stop());
    stream = got;
    watch();
    await link?.swap(got.getVideoTracks()[0]);
    link?.tell();
  } catch {
    if (mine === turn) halt('stopped');
  } finally {
    flipping = false;
    if (mine === turn) paint();
  }
}

/** La pantalla enseña lo que dice el PC, nunca lo que se le acaba de pedir. */
function paint() {
  one<HTMLElement>('.tools').hidden = !now;
  if (!now) {
    delete root.dataset.air;
    one('#title').textContent = say('liveTitle');
    one('#text').textContent = say('liveText');
    return fit();
  }
  const { covered, seen, by, zoom, mirror } = now;
  root.dataset.air = covered ? 'covered' : seen ? 'seen' : 'ready';
  const title = covered ? say('coveredTitle') : seen ? (by ? say('seenBy', by) : say('seen')) : say('liveTitle');
  one('#title').textContent = one('.night strong').textContent = title;
  one('#text').textContent = say(covered ? 'coveredText' : seen ? 'liveText' : 'noOne');
  button('cover').setAttribute('aria-pressed', `${covered}`);
  button('cover').querySelector('span')!.textContent = say(covered ? 'uncover' : 'cover');
  button('flip').setAttribute('aria-pressed', `${front}`);
  button('flip').disabled = flipping || cameras < 2;
  button('mirror').setAttribute('aria-pressed', `${mirror}`);
  button('unzoom').hidden = zoom <= 1.01;
  button('unzoom').textContent = `${zoom.toFixed(1).replace('.', lang ? '.' : ',')}×`;
  button('unzoom').setAttribute('aria-label', say('unzoom'));
  fit();
}

/** La misma imagen que se ve en el PC: su zoom, su giro y su espejo. */
function fit() {
  const [w, h] = [video.videoWidth, video.videoHeight];
  if (!w || !view.clientWidth) return;
  const { zoom = 1, x = 0, y = 0, mirror = false, turned = 0 } = now ?? {};
  const [wide, high] = turned % 2 ? [h, w] : [w, h];
  const size = Math.max(view.clientWidth / wide, view.clientHeight / high);
  video.style.width = `${w * size}px`;
  video.style.height = `${h * size}px`;
  video.style.transform = `translate(-50%, -50%) scaleX(${mirror ? -1 : 1}) rotate(${turned * 90}deg) scale(${zoom}) translate(${-x * 50}%, ${-y * 50}%)`;
}
video.addEventListener('resize', fit);
new ResizeObserver(fit).observe(view);

const wish = (what: Wish) => link?.wish(what);

// Zoom con dos dedos.
const fingers = new Map<number, PointerEvent>();
let pinch = { apart: 1, zoom: 1 };
const apart = () => {
  const [a, b] = [...fingers.values()];
  return Math.max(Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY), 1);
};
view.onpointerdown = (e) => {
  fingers.set(e.pointerId, e);
  if (fingers.size === 2 && now) pinch = { apart: apart(), zoom: now.zoom };
};
view.onpointermove = (e) => {
  if (!fingers.has(e.pointerId)) return;
  fingers.set(e.pointerId, e);
  if (fingers.size !== 2 || !now || now.covered) return;
  const zoom = Math.min(Math.max((pinch.zoom * apart()) / pinch.apart, 1), 5);
  if (performance.now() - pinched < 30) return;
  pinched = performance.now();
  wish({ zoom });
};
for (const off of ['pointerup', 'pointercancel', 'pointerleave'] as const) view.addEventListener(off, (e) => fingers.delete(e.pointerId));

function connect() {
  const mine = turn;
  const told = (s: Status) => {
    if (mine !== turn) return;
    now = s;
    paint();
  };
  link = new Link(pc!, stream!, () => (cameras > 1 ? front : null), live, told, flip, (why: End) => {
    if (mine !== turn) return;
    // Alguna vez el navegador conecta pero no manda imagen, o el wifi parpadea: se prueba otra vez antes de decir nada.
    if (why === 'lost' && tries++ < 1) {
      show('connecting');
      return connect();
    }
    halt({ lost: 'lost', old: 'old', bye: 'off' }[why]);
  });
}

async function live() {
  tries = 0;
  show('live');
  paint();
  // Si el navegador no deja mantener la pantalla encendida, sigue funcionando.
  awake = (await navigator.wakeLock?.request('screen').catch(() => null)) ?? null;
}

const acts: Record<string, (b: HTMLElement) => unknown> = {
  start,
  finish: () => halt('off'),
  cover: () => now && wish({ covered: !now.covered }),
  mirror: () => now && wish({ mirror: !now.mirror }),
  turn: () => wish({ turn: true }),
  flip: () => flip(!front),
  unzoom: () => wish({ zoom: 1 }),
  dim: () => (night.hidden = false),
  light: () => (night.hidden = true),
  cancel: () => halt('start'),
  data: () => show('data'),
  home: () => show(pc ? 'start' : 'empty'),
  copy: (b) =>
    navigator.clipboard?.writeText(address).then(
      () => (b.textContent = texts.copied[lang]),
      () => {},
    ),
};
for (const b of all<HTMLElement>('[data-act]')) b.onclick = () => acts[b.dataset.act!](b);

// Al salir de la página o bloquear el móvil, el navegador corta la cámara. Se dice al volver.
document.addEventListener('visibilitychange', () => {
  if (document.hidden && (link || stream)) halt('stopped');
});
addEventListener('pagehide', stop);

function note(text: string) {
  if (!pc?.test) return;
  const o = one<HTMLElement>('#prueba');
  o.hidden = false;
  o.textContent = text;
}
if (pc?.test) setInterval(async () => link && note(await link.state()), 1000);

const able = !!navigator.mediaDevices?.getUserMedia && 'RTCPeerConnection' in window;
show(!pc ? 'empty' : able ? 'start' : 'browser');
