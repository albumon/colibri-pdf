// Worker: una instancia propia del motor WebAssembly por hilo.
// Lee el archivo a trozos (FileReaderSync), así que abrir 2 GB cuesta lo mismo que abrir 2 MB.
'use strict';
let mod, ex, file, clave = '', giro = 0, lector, abierto = false, leidos = 0;
const utf = new TextDecoder(), enc = new TextEncoder();
const mem = (p, n) => new Uint8Array(ex.memory.buffer, p, n);

// Glifos que el PDF no incrusta y el motor no trae (chino, cirílico…): los dibuja el navegador.
let gc;
function glifo(ch, f, ptr) {
  try {
    gc ??= new OffscreenCanvas(128, 128).getContext('2d', { willReadFrequently: true });
    const fam = f & 8 ? 'monospace' : f & 4 ? 'serif' : 'sans-serif';
    gc.clearRect(0, 0, 128, 128);
    gc.font = `${f & 2 ? 'italic ' : ''}${f & 1 ? 'bold ' : ''}96px ${fam}`;
    gc.fillText(String.fromCodePoint(ch), 16, 96);
    const d = gc.getImageData(0, 0, 128, 128).data, o = mem(ptr, 16384);
    for (let i = 0; i < 16384; i++) o[i] = d[i * 4 + 3];
    return 1;
  } catch { return 0; }
}
// Si el motor va leyendo seguido (buscar, tamaños), se pide 1 MB de una vez.
let tras = -1, previa = null, desde = 0;
function lee(o, p, n) {
  if (!(previa && o >= desde && o + n <= desde + previa.length)) {
    const k = o === tras ? Math.max(n, 1 << 20) : n;
    previa = new Uint8Array(lector.readAsArrayBuffer(file.slice(o, o + k)));
    desde = o; leidos += previa.length;
  }
  tras = o + n;
  mem(p, n).set(previa.subarray(o - desde, o - desde + n));
}
function instancia() {
  previa = null; tras = -1;
  ex = new WebAssembly.Instance(mod, { h: {
    read: lee,
    glyph: glifo,
    log(p, n) { console.warn('motor:', utf.decode(mem(p, n).slice())); },
  } }).exports;
}
function abre() {
  instancia();
  textos.clear();
  const b = enc.encode(clave), p = ex.buf(b.length);
  mem(p, b.length).set(b);
  const r = ex.open(file.size);
  abierto = r === 0;
  if (abierto && giro) ex.turn(giro);
  return r;
}
const bytes = (q, pg = 0) => { const n = ex.query(q, pg); return mem(ex.out(), n).slice(); };
const json = (q, pg) => JSON.parse(utf.decode(bytes(q, pg)) || 'null');

// ---------- Texto y búsqueda ----------
const textos = new Map();
const SIN = /[\u0300-\u036f]/g;
/** Aplana los tramos en una cadena buscable; con `mapa` guarda de dónde sale cada letra. */
function plano(runs, mapa) {
  if (!mapa) return corrido(runs);
  let s = '';
  const pon = (t, r, i) => { s += t; if (mapa) for (let k = 0; k < t.length; k++) mapa.push(r, i); };
  runs.forEach((run, r) => {
    if (r) {
      // Una palabra partida con guion a final de línea se busca entera.
      const corta = !run.c && s.at(-1) === '-' && /^\p{L}/u.test(run.t) && /\p{L}/u.test(s.at(-2) ?? '');
      if (corta) { s = s.slice(0, -1); if (mapa) mapa.length -= 2; }
      else if (s.at(-1) !== ' ') pon(' ', r, -1);
    }
    for (let i = 0; i < run.t.length; i++) pon(norma(run.t[i]), r, i);
  });
  return s;
}
/** Lo mismo que `plano` sin mapa, pero tramo a tramo. */
const ASCII = /^[\x00-\x7f]*$/, RARA = /[^\x00-\x7f]/g, LETRA = /^\p{L}/u;
function corrido(runs) {
  const o = [];
  let fin = '', antes = '';
  for (let r = 0; r < runs.length; r++) {
    const { t, c } = runs[r];
    if (r) {
      if (!c && fin === '-' && LETRA.test(t) && LETRA.test(antes)) {
        const k = o.length - 1;
        o[k] = o[k].slice(0, -1);
      } else if (fin !== ' ') o.push(' ');
    }
    // `norma` ya deja en minúscula lo que no es ASCII, unidad a unidad como `plano`.
    const n = ASCII.test(t) ? t.toLowerCase() : t.replace(RARA, norma).replace(/[A-Z]+/g, x => x.toLowerCase());
    if (!n) { const s = o.join(''); o.length = 0; o.push(s); fin = s.at(-1) ?? ''; antes = s.at(-2) ?? ''; continue; }
    o.push(n);
    fin = n.at(-1);
    antes = n.length > 1 ? n.at(-2) : (o.length > 1 ? o.at(-2).at(-1) ?? '' : '');
  }
  return o.join('');
}
// Letra a letra, recordando las que no son ASCII: `normalize` es lento y se repiten mucho.
const vistas = new Map();
function norma(t) {
  const c = t.charCodeAt(0);
  if (c < 128) return c > 64 && c < 91 ? String.fromCharCode(c + 32) : t;
  let v = vistas.get(t);
  if (v === undefined) { v = t.normalize('NFKD').replace(SIN, '').toLowerCase(); if (vistas.size < 5000) vistas.set(t, v); }
  return v;
}
function busca(q, pgs, max) {
  const out = [];
  for (const pg of pgs) {
    let s = textos.get(pg), runs;
    if (s === undefined) {
      const f = json(5, pg), l = [];
      for (let i = 0; i < f.length; i += 2) l.push({ t: f[i], c: f[i + 1] });
      s = plano(l); textos.set(pg, s);
    }
    let k = s.indexOf(q);
    if (k < 0) continue;
    const mapa = [], hits = [];
    runs ??= json(3, pg);
    plano(runs, mapa);
    for (; k >= 0 && hits.length < max; k = s.indexOf(q, k + q.length)) {
      const cajas = [];
      for (let j = k; j < k + q.length; j++) {
        const r = mapa[j * 2], i = mapa[j * 2 + 1], u = cajas.at(-1);
        if (i < 0) continue;
        if (u && u.r === r) u.b = Math.max(u.b, i + 1); else cajas.push({ r, a: i, b: i + 1 });
      }
      if (!cajas.length) continue;
      hits.push({
        c: cajas.map(({ r, a, b }) => {
          const R = runs[r], x = R.p[a] ?? 0, w = (R.p[b] ?? R.w) - x;
          return [R.x + R.ux * x, R.y + R.uy * x, w, R.s, Math.atan2(R.uy, R.ux)];
        }),
        // Contexto con el texto original alrededor.
        t: contexto(runs, mapa, k, q.length),
      });
    }
    out.push({ p: pg, h: hits });
  }
  return out;
}
function contexto(runs, mapa, k, n) {
  const n2 = mapa.length / 2, lee = (a, b) => {
    let o = '', pr = -1, pi = -1;
    for (let j = Math.max(0, a); j < Math.min(n2, b); j++) {
      const r = mapa[j * 2], i = mapa[j * 2 + 1];
      if (r === pr && i === pi) continue;
      o += i < 0 ? ' ' : runs[r].t[i]; pr = r; pi = i;
    }
    return o;
  };
  return [lee(k - 34, k), lee(k, k + n), lee(k + n, k + n + 60)];
}

// ---------- Pintura ----------
let lienzo, ctx;
function pinta({ page, scale, x, y, w, h, night }) {
  const t = performance.now(), p = ex.render(page, scale, x, y, w, h, night ? 1 : 0);
  if (!p) throw Error('sin página');
  const px = new Uint8ClampedArray(ex.memory.buffer, p, w * h * 4), ms = performance.now() - t;
  try {
    lienzo ??= new OffscreenCanvas(w, h);
    if (lienzo.width !== w || lienzo.height !== h || !ctx) { lienzo.width = w; lienzo.height = h; ctx ??= lienzo.getContext('2d', { alpha: false }); }
    ctx.putImageData(new ImageData(px, w, h), 0, 0);
    const bmp = lienzo.transferToImageBitmap();
    return [{ bmp, ms }, [bmp]];
  } catch {
    const b = px.slice().buffer;
    return [{ buf: b, ms }, [b]];
  }
}

const hace = {
  init(m) { mod = m.mod instanceof WebAssembly.Module ? m.mod : new WebAssembly.Module(m.mod); return {}; },
  open(m) { ({ file } = m); clave = m.clave ?? ''; giro = m.giro ?? 0; lector ??= new FileReaderSync(); const r = abre(); return r ? { r } : { r, info: json(0) }; },
  turn(m) { giro = m.giro; textos.clear(); if (abierto) ex.turn(giro); return {}; },
  sizes() { const b = bytes(1); return [{ s: new Float32Array(b.buffer) }, [b.buffer]]; },
  outline: () => ({ o: json(2) }),
  text: m => ({ runs: json(3, m.page) }),
  links: m => ({ l: json(4, m.page) }),
  find: m => ({ l: busca(m.q, m.pages, m.max) }),
  render: pinta,
};
onmessage = ({ data: m }) => {
  let r;
  for (let intento = 0; ; intento++) {
    try { r = hace[m.t](m); break; }
    catch (e) {
      // Un fallo del motor no tumba el visor: instancia nueva y, si repite, página en blanco.
      const fatal = e instanceof WebAssembly.RuntimeError || e instanceof RangeError;
      if (fatal && file && m.t !== 'open') { try { abre(); } catch { /* sigue */ } }
      if (!fatal || intento || m.t === 'open') { r = { err: String(e?.message ?? e) }; break; }
    }
  }
  const [d, tr] = Array.isArray(r) ? r : [r, []];
  postMessage({ id: m.id, leidos, ram: ex?.memory.buffer.byteLength ?? 0, ...d }, tr);
  leidos = 0;
};
