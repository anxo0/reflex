// La conexión directa con el PC. No hay ningún servidor en medio: todo lo que hace falta venía en el QR.

/** Lo que trae el QR detrás de «#»: 1~ip,ip~puerto~usuario~clave~huella~secreto~nombre del PC[~p] */
export interface Pc {
  ips: string[];
  port: number;
  ufrag: string;
  pwd: string;
  print: string;
  secret: string;
  name: string;
  /** Es una prueba: se enseñan los datos de la conexión. */
  test: boolean;
}

export function readQr(hash: string): Pc | null {
  const [version, ips, port, ufrag, pwd, print, secret, name, test] = hash.replace(/^#/, '').split('~');
  const good =
    version === '1' &&
    /^[\d.]+(,[\d.]+)*$/.test(ips ?? '') &&
    /^\d{1,5}$/.test(port ?? '') &&
    /^[A-Za-z0-9+/]{4,64}$/.test(ufrag ?? '') &&
    /^[A-Za-z0-9+/]{22,128}$/.test(pwd ?? '') &&
    /^[0-9A-F]{64}$/.test(print ?? '') &&
    /^[A-Za-z0-9]{16,64}$/.test(secret ?? '');
  if (!good) return null;
  let title = '';
  try {
    title = decodeURIComponent(name ?? '').replace(/\p{C}/gu, '').trim().slice(0, 40);
  } catch {
    // Un nombre mal escrito no impide conectar.
  }
  return { ips: ips.split(','), port: +port, ufrag, pwd, print: print.match(/../g)!.join(':'), secret, name: title || 'PC', test: test === 'p' };
}

/** La respuesta que daría el PC, escrita aquí con lo del QR. */
function answerOf(pc: Pc): string {
  const ways = pc.ips.map((ip, i) => `a=candidate:${i + 1} 1 udp ${2130706431 - i} ${ip} ${pc.port} typ host`);
  return [
    'v=0', 'o=- 1 2 IN IP4 0.0.0.0', 's=-', 't=0 0', 'a=ice-lite', 'a=group:BUNDLE 0',
    'm=application 9 UDP/DTLS/SCTP webrtc-datachannel', 'c=IN IP4 0.0.0.0',
    `a=ice-ufrag:${pc.ufrag}`, `a=ice-pwd:${pc.pwd}`, `a=fingerprint:sha-256 ${pc.print}`,
    'a=setup:passive', 'a=mid:0', 'a=sctp-port:5000', 'a=max-message-size:262144', ...ways, 'a=end-of-candidates', '',
  ].join('\r\n');
}

export type End = 'lost' | 'old' | 'bye';

/** Lo que cuenta el PC. `x` e `y` van de -1 a 1: hacia dónde se ha movido la imagen con zoom. */
export interface Status {
  covered: boolean;
  seen: boolean;
  by: string | null;
  zoom: number;
  x: number;
  y: number;
  mirror: boolean;
  turned: number;
}

export interface Wish {
  covered?: boolean;
  zoom?: number;
  mirror?: boolean;
  turn?: true;
}

export class Link {
  private rtc = new RTCPeerConnection({ iceServers: [] });
  private channel = this.rtc.createDataChannel('reflex');
  private over = false;
  private live = false;
  private timer = 0;
  private way: RTCRtpTransceiver | null = null;

  constructor(
    private pc: Pc,
    private stream: MediaStream,
    /** La cámara que está puesta; null si el móvil solo tiene una. */
    private front: () => boolean | null,
    private onLive: () => void,
    private onStatus: (now: Status) => void,
    private onFlip: (front: boolean) => void,
    private onEnd: (why: End) => void,
  ) {
    this.rtc.onconnectionstatechange = () => this.rtc.connectionState === 'failed' && this.end('lost');
    this.channel.onclose = () => this.end('lost');
    this.channel.onopen = () => this.offer().catch(() => this.end('lost'));
    this.channel.onmessage = (e) => this.hear(e.data).catch(() => this.end('lost'));
    this.timer = window.setTimeout(() => this.end('lost'), 12_000);
    this.call().catch(() => this.end('lost'));
  }

  private async call() {
    await this.rtc.setLocalDescription(await this.rtc.createOffer());
    await this.rtc.setRemoteDescription({ type: 'answer', sdp: answerOf(this.pc) });
  }

  /** Ya cifrado: el secreto y la oferta de vídeo van por dentro. */
  private async offer() {
    const track = this.stream.getVideoTracks()[0];
    const way = this.rtc.addTransceiver(track, { direction: 'sendonly', streams: [this.stream], sendEncodings: [{ maxBitrate: 10_000_000 }] });
    this.way = way;
    const h264 = RTCRtpSender.getCapabilities('video')?.codecs.filter((c) => c.mimeType === 'video/H264') ?? [];
    if (h264.length) way.setCodecPreferences?.(h264);
    await this.rtc.setLocalDescription(await this.rtc.createOffer());
    this.say({ secret: this.pc.secret, offer: this.rtc.localDescription!.sdp, ...this.eye() });
  }

  private async hear(data: string | ArrayBuffer) {
    const said = JSON.parse(typeof data === 'string' ? data : new TextDecoder().decode(data));
    if (said.no) return this.end('old');
    if (said.bye) return this.end('bye');
    if (said.answer) {
      // El del QR era de un solo uso; este vale mientras siga abierta la página.
      this.pc.secret = said.again;
      await this.rtc.setRemoteDescription({ type: 'answer', sdp: said.answer });
    }
    if (said.status) this.onStatus(said.status);
    if (typeof said.set?.front === 'boolean') this.onFlip(said.set.front);
    if (said.live && !this.live) {
      this.live = true;
      clearTimeout(this.timer);
      this.onLive();
    }
  }

  private eye() {
    const front = this.front();
    return front === null ? {} : { front };
  }

  /** Decirle al PC qué cámara está puesta. */
  tell() {
    this.say(this.eye());
  }

  wish(wish: Wish) {
    this.say({ wish });
  }

  async swap(track: MediaStreamTrack) {
    await this.way?.sender.replaceTrack(track);
  }

  private say(what: object) {
    if (this.channel.readyState === 'open') this.channel.send(JSON.stringify(what));
  }

  private end(why: End) {
    if (this.over) return;
    this.close();
    this.onEnd(why);
  }

  /** Despedirse y cerrar, sin avisar a la página. */
  close() {
    if (this.over) return;
    this.over = true;
    clearTimeout(this.timer);
    this.say({ bye: true });
    window.setTimeout(() => this.rtc.close(), 200);
  }

  /** Para las pruebas: cómo va. */
  async state(): Promise<string> {
    const parts = [`ice ${this.rtc.iceConnectionState}`, `dtls ${this.rtc.connectionState}`, `canal ${this.channel.readyState}`];
    (await this.rtc.getStats()).forEach((r) => {
      if (r.type === 'outbound-rtp' && r.kind === 'video') parts.push(`${r.frameWidth ?? 0}x${r.frameHeight ?? 0}`, `${r.framesPerSecond ?? 0} fps`, `${r.framesEncoded ?? 0} imágenes`, `${Math.round((r.bytesSent ?? 0) / 1024)} KB`);
    });
    return parts.join(' · ');
  }
}
