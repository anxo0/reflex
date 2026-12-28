import { Link, readQr, type End } from './link';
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

function show(name: string) {
  for (const s of all<HTMLElement>('[data-screen]')) s.hidden = s.dataset.screen !== name;
  document.documentElement.dataset.now = name;
  scrollTo(0, 0);
  one<HTMLElement>(`[data-screen="${name}"] h1`).focus({ preventScroll: true });
}

function stop() {
  turn++;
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
    const got = await navigator.mediaDevices.getUserMedia({
      audio: false,
      video: { facingMode: 'environment', width: { ideal: 1920 }, height: { ideal: 1080 }, frameRate: { ideal: 30 } },
    });
    if (mine !== turn) return got.getTracks().forEach((t) => t.stop());
    stream = got;
  } catch (e) {
    note(String(e));
    return halt((e as Error).name === 'NotAllowedError' ? 'denied' : 'stopped');
  }
  stream.getVideoTracks()[0].onended = () => halt('stopped');
  video.srcObject = stream;
  video.play().catch(() => {});
  show('connecting');
  connect();
}

function connect() {
  const mine = turn;
  link = new Link(pc!, stream!, live, (why: End) => {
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
  // Si el navegador no deja mantener la pantalla encendida, sigue funcionando.
  awake = (await navigator.wakeLock?.request('screen').catch(() => null)) ?? null;
}

const acts: Record<string, (b: HTMLElement) => void> = {
  start,
  finish: () => halt('off'),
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
