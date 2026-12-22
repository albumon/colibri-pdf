{
'use strict';
const $ = id => document.getElementById(id);
const vista = $('vista'), hoja = $('hoja');
const dpr = () => Math.min(window.devicePixelRatio || 1, 3);
const acota = (v, a, b) => Math.max(a, Math.min(b, v));
const quieto = (f, ms) => { let t; return (...a) => { clearTimeout(t); t = setTimeout(f, ms, ...a); }; };
const guarda = (k, v) => { try { localStorage.setItem(k, JSON.stringify(v)); } catch { /* sin almacenamiento */ } };
const saca = k => { try { return JSON.parse(localStorage.getItem(k)); } catch { return null; } };
const nuevo = (t, p, ...h) => { const e = Object.assign(document.createElement(t), p); e.append(...h); return e; };

/** Foco puesto por el programa: sirve para las flechas, pero no dibuja el contorno. */
const enfoca = e => { e.dataset.callado = ''; e.focus({ preventScroll: true }); e.addEventListener('blur', () => delete e.dataset.callado, { once: true }); };

const PUNTO = 96 / 72;          // px CSS por punto al 100 %
const HUECO = 14, MARGEN = 18;  // px entre páginas y alrededor
const TOPE = 12e6;              // alto máximo del elemento que se desplaza
const MAXBASE = 4.2e6;          // píxeles de una página pintada de una pieza
const TESELA = 768;

// ================= Hilos =================
let doc = null, serie = 0;
const hilos = [], cola = [];
const cifras = { paginas: 0, ms: 0, peor: 0, leidos: 0, abrir: 0, ultima: 0 };

function crea(url, mod) {
  const h = { w: new Worker(url), ocupado: false, doc: 0, giro: 0, esp: null, n: hilos.length, ram: 0 };
  h.w.onmessage = ({ data }) => { cifras.leidos += data.leidos || 0; h.ram = data.ram || h.ram; const f = h.esp; h.esp = null; f?.(data); };
  h.w.onerror = e => { console.error('hilo', e.message); const f = h.esp; h.esp = null; f?.({ err: e.message || 'fallo del hilo' }); };
  h.manda = m => new Promise(r => { h.esp = r; h.w.postMessage(m); });
  h.listo = h.manda({ t: 'init', mod });
  hilos.push(h);
}
async function corre(h, m) {
  const d = doc;
  if (h.doc !== d.id) {
    const r = await h.manda({ t: 'open', file: d.file, clave: d.clave, giro: d.giro });
    if (r.err || r.r) return { err: r.err || 'no abre' };
    h.doc = d.id; h.giro = d.giro;
  } else if (h.giro !== d.giro) { await h.manda({ t: 'turn', giro: d.giro }); h.giro = d.giro; }
  return h.manda(m);
}
/** Encarga algo al motor. Menos prioridad = antes. */
function pide(m, prio) {
  return new Promise(res => { cola.push({ m, prio, res, id: doc.id }); bombea(); });
}
let bombeando = false;
function bombea() {
  if (bombeando) return;
  bombeando = true;
  queueMicrotask(() => {
    bombeando = false;
    for (const h of hilos) if (!h.ocupado && doc) {
      const j = siguiente(h);
      if (!j) continue;
      h.ocupado = true;
      const d = doc;
      corre(h, j.m).then(r => { h.ocupado = false; if (doc === d) j.fin(r); else r.bmp?.close(); bombea(); });
    }
  });
}
/** La lista de pintura se recalcula cada vez: nunca hay trabajo obsoleto esperando. */
function siguiente(h) {
  for (let i = cola.length; i--;) if (cola[i].id !== doc.id) cola.splice(i, 1);
  let k = -1;
  cola.forEach((c, i) => { if (k < 0 || c.prio < cola[k].prio) k = i; });
  const p = k < 0 ? 9 : cola[k].prio;
  const toma = () => { const [c] = cola.splice(k, 1); return { m: c.m, fin: c.res }; };
  if (p < 1) return toma();
  const v = quiere(true);
  if (v) return v;
  if (p < 3) return toma();
  return tanda(h) || quiere(false) || miniQuiere() || (k >= 0 ? toma() : null);
}

// ================= Geometría =================
let tam = new Float32Array(0), acum = new Float64Array(1), altos = new Float64Array(0), nfil = 0, maxw = 612;
let cols = 1, z = PUNTO, modo = 'auto', noche = false, giros = 0, des = 0, ultimo = 0, actual = 0;
const vivas = new Map();
const W = i => tam[i * 2], H = i => tam[i * 2 + 1];
const filaDe = i => cols === 1 ? i : (i + 1) >> 1;             // la portada va sola
const primera = f => cols === 1 ? f : Math.max(0, f * 2 - 1);
const ultimaDe = f => cols === 1 ? f : Math.min(doc.n - 1, f * 2);

function mide() {
  nfil = cols === 1 ? doc.n : filaDe(doc.n - 1) + 1;
  acum = new Float64Array(nfil + 1); altos = new Float64Array(nfil); maxw = 1;
  for (let f = 0; f < nfil; f++) {
    let h = 0, w = 0;
    for (let i = primera(f); i <= ultimaDe(f); i++) { h = Math.max(h, H(i)); w += W(i); }
    altos[f] = h; acum[f + 1] = acum[f] + h;
    if (w > maxw) maxw = w;
  }
}
const yFila = f => MARGEN + acum[f] * z + f * HUECO;
const altoTotal = () => MARGEN * 2 + acum[nfil] * z + (nfil - 1) * HUECO;
const largo = () => altoTotal() > TOPE;
function filaEn(y) {
  let a = 0, b = nfil - 1;
  while (a < b) { const m = (a + b + 1) >> 1; if (yFila(m) <= y) a = m; else b = m - 1; }
  return a;
}
let ancho = 0;
function ajusta() {
  const cw = vista.clientWidth, ch = vista.clientHeight;
  if (!cw || !doc) return;
  const fw = (cw - MARGEN * 2 - (cols - 1) * HUECO) / maxw;
  if (modo === 'auto') z = Math.min(fw, PUNTO * 1.4);
  else if (modo === 'ancho') z = fw;
  else if (modo === 'pagina') z = Math.min(fw, (ch - 24) / altos[filaDe(actual)]);
  else z = modo * PUNTO;
  z = acota(z, 0.06, 64 * PUNTO);
  ancho = Math.max(cw, Math.ceil(maxw * z + (cols - 1) * HUECO + MARGEN * 2));
  hoja.style.width = ancho + 'px';
  hoja.style.height = Math.min(TOPE, altoTotal()) + 'px';
  $('b-zoom').textContent = `${Math.round(z / PUNTO * 100)} %`;
}
// El navegador redondea el desplazamiento a píxeles; `fino` y `finoX` guardan lo perdido
// para que al ampliar en pasos el punto bajo el cursor no se mueva.
let fino = 0, finoX = 0, ultimoX = 0;
const arriba = () => vista.scrollTop + des + (vista.scrollTop === ultimo ? fino : 0);
const izquierda = () => vista.scrollLeft + (vista.scrollLeft === ultimoX ? finoX : 0);
function ponIzquierda(x) { vista.scrollLeft = x; ultimoX = vista.scrollLeft; finoX = Math.abs(x - ultimoX) < 1 ? x - ultimoX : 0; }
/** Documentos larguísimos: el elemento mide como mucho TOPE y `des` guarda la diferencia. */
function ponArriba(v) {
  const vh = vista.clientHeight, t = altoTotal();
  v = acota(v, 0, Math.max(0, t - vh));
  vista.scrollTop = largo() ? v / (t - vh) * (TOPE - vh) : v;
  ultimo = vista.scrollTop;
  des = largo() ? v - ultimo : 0;
  fino = largo() ? 0 : v - ultimo;
  coloca();
}
vista.addEventListener('scroll', () => {
  if (!doc) return;
  if (largo()) {
    const st = vista.scrollTop, d = st - ultimo, vh = vista.clientHeight;
    if (!d) return;
    const v = Math.abs(d) < vh * 3 ? ultimo + des + d : st / (TOPE - vh) * (altoTotal() - vh);
    des = v - st; ultimo = st;
    recentra();
  }
  pideMarco();
}, { passive: true });
const recentra = quieto(() => largo() && ponArriba(arriba()), 160);
let marco = 0;
const pideMarco = () => { marco ||= requestAnimationFrame(() => { marco = 0; coloca(); }); };

function caja(i) {
  const f = filaDe(i), r = dpr(), s = v => Math.round(v * r) / r;
  let x = 0, tot = 0;
  for (let k = primera(f); k <= ultimaDe(f); k++) { if (k < i) x += W(k) * z + HUECO; tot += W(k) * z + (k > primera(f) ? HUECO : 0); }
  return { x: s((ancho - tot) / 2 + x), y: s(yFila(f)), w: s(W(i) * z), h: s(H(i) * z) };
}

// ================= Páginas en pantalla =================
let visibles = [];
function coloca() {
  if (!doc || leyendo) return;
  const v = arriba(), vh = vista.clientHeight;
  const f0 = filaEn(v), f1 = filaEn(v + vh);
  visibles = [];
  const quedan = new Set();
  for (let f = Math.max(0, f0 - 1); f <= Math.min(nfil - 1, f1 + 1); f++) for (let i = primera(f); i <= ultimaDe(f); i++) {
    quedan.add(i);
    const p = vivas.get(i) ?? monta(i), c = caja(i), e = p.el.style;
    e.transform = `translate(${c.x}px,${c.y - des}px)`;
    if (p.w !== c.w || p.h !== c.h) { e.width = c.w + 'px'; e.height = c.h + 'px'; e.setProperty('--z', z); p.w = c.w; p.h = c.h; }
    p.c = c;
    if (f >= f0 && f <= f1 && c.y < v + vh && c.y + c.h > v) visibles.push(i);
  }
  for (const [i, p] of vivas) if (!quedan.has(i)) quita(i, p);
  // La página actual es la que cruza el tercio superior.
  const a = visibles.length ? primera(filaEn(v + vh / 3)) : 0;
  if (a !== actual || !$('total').dataset.n) { actual = a; marcaActual(); }
  capas();
  bombea();
  recuerda();
}
function monta(i) {
  const el = nuevo('div', { className: 'pg' }), cv = nuevo('div'), p = { el, cv, base: null, tes: new Map(), txt: null, falla: 0 };
  el.dataset.p = i;
  el.setAttribute('role', 'region');
  el.setAttribute('aria-label', `Página ${i + 1}`);
  el.append(cv);
  hoja.append(el);
  vivas.set(i, p);
  return p;
}
function suelta(c) { c.width = 0; c.remove(); }
function quita(i, p) {
  for (const t of p.tes.values()) suelta(t.c);
  if (p.base) suelta(p.base.c);
  p.el.remove();
  vivas.delete(i);
}
function vacia() { for (const [i, p] of vivas) quita(i, p); }

/** Siguiente cosa que hay que pintar, de más a menos urgente. */
const vuelo = new Set();
let gesto = false;
const versión = () => `${noche ? 1 : 0}${giros}`;
function quiere(urgente) {
  if (leyendo) return urgente ? lecturaQuiere() : null;
  if (urgente) {
    const v = arriba() + vista.clientHeight / 2;
    const orden = [...visibles].sort((a, b) => dist(a, v) - dist(b, v));
    for (const i of orden) { const j = base(i, gesto); if (j) return j; }
    if (!gesto) for (const i of orden) { const j = teselas(i); if (j) return j; }
    return null;
  }
  if (gesto) return null;
  for (const [i] of vivas) if (!visibles.includes(i)) { const j = base(i, false); if (j) return j; }
  return null;
}
const dist = (i, v) => { const c = vivas.get(i)?.c; return c ? Math.abs(c.y + c.h / 2 - v) : 1e9; };
function base(i, basta) {
  const p = vivas.get(i);
  if (!p || p.falla > 1) return null;
  const S = z * dpr(), ver = versión();
  let s = S;
  if (W(i) * H(i) * S * S > MAXBASE) s = Math.sqrt(MAXBASE / (W(i) * H(i)));
  if (p.base && p.base.ver === ver) {
    if (basta || Math.abs(p.base.s - s) < 1e-9) return null;
    if (s < S && p.base.s > s * 0.45 && p.base.s <= s * 1.01) return null; // ya vale como fondo de las teselas
  }
  const k = `${i}|${s}|${ver}|${doc.id}`;
  if (vuelo.has(k)) return null;
  vuelo.add(k);
  const w = Math.max(1, Math.round(W(i) * s)), h = Math.max(1, Math.round(H(i) * s));
  return { m: { t: 'render', page: i, scale: s, x: 0, y: 0, w, h, night: noche }, fin(r) {
    vuelo.delete(k);
    if (vivas.get(i) !== p) { r.bmp?.close(); return; }
    if (r.err) { if (++p.falla > 1) p.el.append(nuevo('p', { className: 'falla', textContent: 'El motor ha fallado al pintar esta página. El resto del documento sigue funcionando.' })); return; }
    p.falla = 0;
    const c = lienzo(r, w, h);
    c.style.cssText = 'inset:0;width:100%;height:100%';
    if (p.base) suelta(p.base.c);
    p.base = { c, s, ver };
    p.cv.prepend(c);
    if (s === S) for (const [t, v] of p.tes) { suelta(v.c); p.tes.delete(t); }
    mideRitmo(i, r.ms);
  } };
}
function teselas(i) {
  const p = vivas.get(i), S = z * dpr();
  if (!p?.c || p.falla > 1 || W(i) * H(i) * S * S <= MAXBASE) return null;
  const Wp = Math.round(W(i) * S), Hp = Math.round(H(i) * S), r = dpr(), ver = versión(), v = arriba(), id = `${S}|${ver}`;
  const x0 = acota((vista.scrollLeft - p.c.x) * r, 0, Wp - 1), x1 = acota((vista.scrollLeft + vista.clientWidth - p.c.x) * r, 1, Wp);
  const y0 = acota((v - p.c.y) * r, 0, Hp - 1), y1 = acota((v + vista.clientHeight - p.c.y) * r, 1, Hp);
  const cx = (x0 + x1) / 2 / TESELA, cy = (y0 + y1) / 2 / TESELA;
  let mejor = null, faltan = 0;
  const dentro = new Set();
  for (let ty = y0 / TESELA | 0; ty * TESELA < y1; ty++) for (let tx = x0 / TESELA | 0; tx * TESELA < x1; tx++) {
    const k = `${id}|${tx}|${ty}`;
    dentro.add(k);
    if (p.tes.has(k)) continue;
    faltan++;
    if (vuelo.has(`${i}|${k}|${doc.id}`)) continue;
    const d = (tx + .5 - cx) ** 2 + (ty + .5 - cy) ** 2;
    if (!mejor || d < mejor.d) mejor = { d, k, tx, ty };
  }
  if (!faltan) for (const [k, t] of p.tes) if (!k.startsWith(id + '|') || (p.tes.size > 40 && !dentro.has(k))) { suelta(t.c); p.tes.delete(k); }
  if (!mejor) return null;
  const { k, tx, ty } = mejor, x = tx * TESELA, y = ty * TESELA, w = Math.min(TESELA, Wp - x), h = Math.min(TESELA, Hp - y), kv = `${i}|${k}|${doc.id}`;
  vuelo.add(kv);
  return { m: { t: 'render', page: i, scale: S, x, y, w, h, night: noche }, fin(r) {
    vuelo.delete(kv);
    if (r.err || vivas.get(i) !== p || ver !== versión()) { r.bmp?.close(); if (r.err) p.falla++; return; }
    const c = lienzo(r, w, h);
    c.style.cssText = `left:${x / Wp * 100}%;top:${y / Hp * 100}%;width:${w / Wp * 100}%;height:${h / Hp * 100}%`;
    p.tes.set(k, { c });
    p.cv.append(c);
    mideRitmo(i, r.ms);
  } };
}
function lienzo(r, w, h) {
  const c = nuevo('canvas', { width: w, height: h });
  if (r.bmp) c.getContext('bitmaprenderer').transferFromImageBitmap(r.bmp);
  else c.getContext('2d').putImageData(new ImageData(new Uint8ClampedArray(r.buf), w, h), 0, 0);
  return c;
}
function mideRitmo(i, ms) {
  cifras.paginas++; cifras.ms += ms; cifras.peor = Math.max(cifras.peor, ms);
  if (!visibles.includes(i) && !leyendo) return;
  $('ritmo').textContent = `Página ${(i + 1).toLocaleString('es')} pintada en ${ms.toLocaleString('es', { maximumFractionDigits: ms < 10 ? 1 : 0 })} ms`;
  $('ritmo').classList.add('ver'); apaga();
}
const apaga = quieto(() => $('ritmo').classList.remove('ver'), 2200);

// ---------- Texto seleccionable, enlaces y resultados sobre la página ----------
const regla = document.createElement('canvas').getContext('2d');
regla.font = '100px sans-serif';
function capas() {
  if (gesto) return;
  for (const i of visibles) {
    const p = vivas.get(i);
    if (p.txt) continue;
    p.txt = nuevo('div', { className: 'txt' }); p.enl = nuevo('div', { className: 'enl' }); p.mar = nuevo('div', { className: 'mar' });
    p.el.append(p.mar, p.txt, p.enl);
    pintaMarcas(i, p);
    pide({ t: 'text', page: i }, 2).then(r => { if (r.runs && vivas.get(i) === p) { ponTexto(p.txt, i, r.runs); textos.set(i, r.runs); if (textos.size > 200) textos.delete(textos.keys().next().value); } });
    pide({ t: 'links', page: i }, 2).then(r => { if (r.l && vivas.get(i) === p) ponEnlaces(p.enl, i, r.l); });
  }
}
const textos = new Map();
const pc = v => v * 100 + '%';
function ponTexto(el, i, runs) {
  const f = document.createDocumentFragment();
  runs.forEach((r, k) => {
    if (k) f.append(r.c ? ' ' : nuevo('br', { role: 'presentation' }));
    const a = Math.atan2(r.uy, r.ux), m = regla.measureText(r.t).width / 100 * r.s;
    const s = nuevo('span', { textContent: r.t });
    s.style.cssText = `left:${pc(r.x / W(i))};top:${pc((r.y - .8 * r.s) / H(i))};font-size:calc(var(--z)*${r.s}px);transform:${a ? `rotate(${a}rad) ` : ''}scaleX(${m > 0 ? r.w / m : 1})`;
    f.append(s);
  });
  el.replaceChildren(f);
}
function ponEnlaces(el, i, l) {
  el.replaceChildren(...l.map(k => {
    const [x0, y0, x1, y1] = k.r, a = nuevo('a');
    a.style.cssText = `left:${pc(x0 / W(i))};top:${pc(y0 / H(i))};width:${pc((x1 - x0) / W(i))};height:${pc((y1 - y0) / H(i))}`;
    if (k.u !== undefined) {
      if (!/^(https?|mailto):/i.test(k.u)) return '';
      a.href = k.u; a.target = '_blank'; a.rel = 'noopener noreferrer'; a.title = k.u;
      a.setAttribute('aria-label', k.u);
    } else {
      a.href = `#pagina-${k.p + 1}`; a.title = `Ir a la página ${k.p + 1}`;
      a.setAttribute('aria-label', a.title);
      a.onclick = e => { e.preventDefault(); apunta(); irA(k.p, k.y); };
    }
    return a;
  }));
}

// ================= Navegación =================
const atras = [];
const apunta = () => { atras.push({ v: arriba() / altoTotal() }); if (atras.length > 50) atras.shift(); };
function irA(i, y = -1) {
  i = acota(i, 0, doc.n - 1);
  if (leyendo) { lecturaIr(i); return; }
  ponArriba(yFila(filaDe(i)) + (y > 0 ? y * z - 40 : -MARGEN / 2));
}
function marcaActual() {
  $('total').textContent = `/ ${doc.n.toLocaleString('es')}`;
  $('total').dataset.n = doc.n;
  if (document.activeElement !== $('pagina')) $('pagina').value = actual + 1;
  $('b-ant').setAttribute('aria-disabled', actual === 0);
  $('b-sig').setAttribute('aria-disabled', actual >= doc.n - 1);
  pintaMinis(true);
}
/** Cambia el tamaño dejando quieto el punto (cx, cy) de la ventana. */
function zoomA(nz, cx = vista.clientWidth / 2, cy = vista.clientHeight / 2) {
  if (leyendo) { letra(nz > z ? 1 : -1); return; }
  nz = acota(nz, 0.08 * PUNTO, 64 * PUNTO);
  const v = arriba() + cy, f = filaEn(v), fr = (v - yFila(f)) / z, px = (izquierda() + cx - ancho / 2) / z;
  modo = nz / PUNTO;
  ajusta();
  const nv = yFila(f) + fr * z - cy;
  ponIzquierda(px * z + ancho / 2 - cx);
  gesto = true; finGesto();
  ponArriba(nv);
}
const finGesto = quieto(() => { gesto = false; capas(); bombea(); guardaPrefs(); }, 110);
function ponModo(m) {
  const i = actual;
  modo = m; ajusta();
  vista.scrollLeft = (ancho - vista.clientWidth) / 2;
  irA(i); guardaPrefs();
}
function relayout() { const f = filaDe(actual), fr = (arriba() - yFila(f)) / z; ajusta(); ponArriba(yFila(f) + fr * z); }
new ResizeObserver(() => { if (doc && !leyendo && vista.clientWidth) relayout(); }).observe(vista);

vista.addEventListener('wheel', e => {
  if (!e.ctrlKey && !e.metaKey) return;
  e.preventDefault();
  const r = vista.getBoundingClientRect(), d = acota(e.deltaY * (e.deltaMode ? 16 : 1), -60, 60);
  zoomA(z * Math.exp(-d * .0075), e.clientX - r.left, e.clientY - r.top);
}, { passive: false });
{
  let g = null;
  const lee = t => { const [a, b] = t, r = vista.getBoundingClientRect(); return { d: Math.hypot(a.clientX - b.clientX, a.clientY - b.clientY), x: (a.clientX + b.clientX) / 2 - r.left, y: (a.clientY + b.clientY) / 2 - r.top }; };
  vista.addEventListener('touchstart', e => { if (e.touches.length === 2) { g = { ...lee(e.touches), z }; e.preventDefault(); } }, { passive: false });
  vista.addEventListener('touchmove', e => {
    if (!g || e.touches.length !== 2) return;
    e.preventDefault();
    const n = lee(e.touches);
    zoomA(g.z * n.d / g.d, n.x, n.y);
    vista.scrollLeft -= n.x - g.x; ponArriba(arriba() - (n.y - g.y));
    g.x = n.x; g.y = n.y;
  }, { passive: false });
  vista.addEventListener('touchend', e => { if (e.touches.length < 2) g = null; });
}

// ================= Miniaturas e índice =================
const CELDA = 172, MW = 118, MH = 128, minis = new Map();
let lado = false;
function pintaMinis(sigue) {
  const p = $('p-minis');
  if (!doc || !lado || p.hidden || !p.clientHeight) return;
  $('minis').style.height = doc.n * CELDA + 10 + 'px';
  if (sigue) {
    const y = actual * CELDA;
    if (y < p.scrollTop || y + CELDA > p.scrollTop + p.clientHeight) p.scrollTop = y - p.clientHeight / 2 + CELDA / 2;
  }
  const a = Math.max(0, Math.floor(p.scrollTop / CELDA) - 1), b = Math.min(doc.n - 1, Math.ceil((p.scrollTop + p.clientHeight) / CELDA));
  for (const [i, m] of minis) if (i < a || i > b) { m.el.remove(); minis.delete(i); }
  for (let i = a; i <= b; i++) {
    let m = minis.get(i);
    if (!m) {
      const s = Math.min(MW / W(i), MH / H(i)), hueco = nuevo('i');
      hueco.style.cssText = `width:${W(i) * s}px;height:${H(i) * s}px`;
      const el = nuevo('button', { type: 'button', className: 'mini' }, hueco, nuevo('span', { textContent: (i + 1).toLocaleString('es') }));
      el.setAttribute('aria-label', `Página ${i + 1}`);
      el.style.top = i * CELDA + 'px';
      el.onclick = () => { irA(i); if (innerWidth <= 640) ponLado(false); };
      m = { el, s, ver: '' };
      minis.set(i, m); $('minis').append(el);
    }
    m.el.toggleAttribute('aria-current', i === actual);
  }
  bombea();
}
$('p-minis').addEventListener('scroll', () => requestAnimationFrame(() => pintaMinis()), { passive: true });
function miniQuiere() {
  if (!lado || $('p-minis').hidden) return null;
  const ver = versión();
  for (const [i, m] of minis) if (m.ver !== ver) {
    m.ver = ver;
    const s = m.s * dpr(), w = Math.max(1, Math.round(W(i) * s)), h = Math.max(1, Math.round(H(i) * s));
    return { m: { t: 'render', page: i, scale: s, x: 0, y: 0, w, h, night: noche }, fin(r) {
      if (r.err || minis.get(i) !== m) { r.bmp?.close(); return; }
      const c = lienzo(r, w, h);
      c.style.cssText = `width:${w / dpr()}px;height:${h / dpr()}px`;
      m.el.querySelector('i,canvas').replaceWith(c);
    } };
  }
  return null;
}
function ponLado(v, pest) {
  lado = v;
  $('lado').hidden = !v;
  $('b-lado').setAttribute('aria-pressed', v);
  if (pest) pestana(pest);
  pintaMinis(true); guardaPrefs();
}
function pestana(n) {
  for (const k of ['indice', 'minis', 'hits']) { $('t-' + k).setAttribute('aria-selected', k === n); $('p-' + k).hidden = k !== n; }
  pintaMinis(true);
}
for (const k of ['indice', 'minis', 'hits']) $('t-' + k).onclick = () => pestana(k);
function ponIndice(o) {
  const icono = '<svg aria-hidden="true"><use href="#i-baja"/></svg>';
  const rama = l => nuevo('ul', {}, ...l.map(n => {
    const ir = nuevo('button', { type: 'button', className: 'ir', textContent: n.t || 'Sin título' }), fila = nuevo('div'), li = nuevo('li', {}, fila);
    ir.onclick = () => { if (n.p !== undefined) { apunta(); irA(n.p, n.y); if (innerWidth <= 640) ponLado(false); } else if (/^https?:/i.test(n.u || '')) avisa(n.u); };
    if (n.k?.length) {
      const ab = nuevo('button', { type: 'button', className: 'ab', innerHTML: icono });
      ab.setAttribute('aria-label', `Apartados de ${n.t}`);
      let hijos = null;
      const pon = v => { ab.setAttribute('aria-expanded', v); if (v && !hijos) li.append(hijos = rama(n.k)); if (hijos) hijos.hidden = !v; };
      ab.onclick = () => pon(ab.getAttribute('aria-expanded') !== 'true');
      fila.append(ab); pon(!!n.open);
    }
    fila.append(ir);
    return li;
  }));
  $('p-indice').replaceChildren(o?.length ? rama(o) : nuevo('p', { className: 'nada', textContent: 'Este documento no trae índice.' }));
}

// ================= Búsqueda =================
let bus = null;
const norma = t => t.normalize('NFKD').replace(/[\u0300-\u036f]/g, '').toLowerCase().replace(/\s+/g, ' ');
const LOTE = 24, MAXHITS = 5000;
function busca(q) {
  q = norma(q).trimStart();
  if (bus?.q === q) return;
  if (!q.trim()) { bus = null; $('cuenta').textContent = ''; $('t-hits').hidden = true; if (!$('p-hits').hidden) pestana('minis'); remarca(); return; }
  const n = hilos.length;
  bus = { q, por: new Map(), n: 0, sel: null, desde: actual, listas: 0,
    // Cada hilo atiende siempre las mismas páginas: así su texto ya está en memoria en la siguiente búsqueda.
    pend: hilos.map((_, k) => { const l = []; for (let j = 0; j < doc.n; j++) { const i = (actual + j) % doc.n; if ((i / LOTE | 0) % n === k) l.push(i); } return l; }), faltan: doc.n };
  $('cuenta').textContent = 'Buscando…';
  $('t-hits').hidden = false;
  if (innerWidth > 900 && !lado) ponLado(true);
  if (innerWidth > 640) pestana('hits');
  remarca(); listaHits(); bombea();
}
function tanda(h) {
  const b = bus, l = b?.pend[h.n];
  if (!l?.length || b.n >= MAXHITS) return null;
  const pages = l.splice(0, h.visto?.has(doc.id) ? LOTE * 8 : LOTE);
  return { m: { t: 'find', q: b.q, pages, max: 200 }, fin(r) {
    if (bus !== b) return;
    b.faltan -= pages.length;
    for (const { p, h: hs } of r.l ?? []) { b.por.set(p, hs); b.n += hs.length; const v = vivas.get(p); if (v?.mar) pintaMarcas(p, v); }
    if (b.n >= MAXHITS) b.faltan = 0;
    b.listas |= 1 << h.n;
    if (!l.length) (h.visto ??= new Set()).add(doc.id); // ya tiene todo el texto en memoria
    if (!b.sel && b.n && (b.faltan === 0 || b.listas === (1 << hilos.length) - 1)) elige(vecino(b.desde, -1, 1), true);
    refresca();
  } };
}
let tref = 0;
const refresca = () => { tref ||= setTimeout(() => { tref = 0; if (!bus) return; cuenta(); if (pinta400()) listaHits(); if (leyendo) resaltaLectura(); }, 60); };
// La lista enseña 400 como mucho: solo se rehace si ha cambiado algo de lo que enseña.
function pinta400() {
  let n = 0, clave = '';
  for (const p of [...bus.por.keys()].sort((a, b) => a - b)) { n += bus.por.get(p).length; clave = `${p}/${n}`; if (n >= 400) break; }
  clave = `${bus.q}|${clave}|${bus.faltan === 0 && !n}`;
  if (clave === ultimaLista) return false;
  ultimaLista = clave; return true;
}
let ultimaLista = '';
/** Resultado siguiente (paso 1) o anterior (−1) a partir de página y orden. */
function vecino(p, k, paso) {
  const hs = bus.por.get(p);
  if (hs && k + paso >= 0 && k + paso < hs.length && !(k < 0 && paso < 0)) return { p, k: k + paso };
  const ps = [...bus.por.keys()].sort((a, b) => a - b);
  if (!ps.length) return null;
  const sig = paso > 0 ? ps.find(x => x > p) ?? ps[0] : ps.findLast(x => x < p) ?? ps.at(-1);
  return { p: sig, k: paso > 0 ? 0 : bus.por.get(sig).length - 1 };
}
function elige(s, suave) {
  if (!s) return;
  const ant = bus.sel; bus.sel = s;
  const h = bus.por.get(s.p)[s.k], [, y] = h.c[0];
  if (leyendo) lecturaIr(s.p);
  else {
    const c = yFila(filaDe(s.p)) + y * z, v = arriba(), vh = vista.clientHeight;
    if (c < v + 70 || c > v + vh - 60) ponArriba(c - vh * .35);
    const x = caja(s.p).x + h.c[0][0] * z;
    if (x < vista.scrollLeft || x > vista.scrollLeft + vista.clientWidth - 40) vista.scrollLeft = x - vista.clientWidth / 3;
  }
  for (const i of new Set([ant?.p, s.p])) { const p = vivas.get(i); if (p?.mar) pintaMarcas(i, p); }
  cuenta(); marcaHit(!suave);
}
function cuenta() {
  if (!bus) return;
  let o = 0;
  if (bus.sel) { for (const [p, h] of bus.por) if (p < bus.sel.p) o += h.length; o += bus.sel.k + 1; }
  const n = bus.n.toLocaleString('es') + (bus.n >= MAXHITS ? '+' : '');
  $('cuenta').textContent = bus.n ? `${o ? o.toLocaleString('es') + ' de ' : ''}${n}` : bus.faltan ? `Buscando… ${Math.round(100 - bus.faltan / doc.n * 100)} %` : 'Sin resultados';
}
function listaHits() {
  const f = [];
  fuera: for (const p of [...bus.por.keys()].sort((a, b) => a - b)) for (const [k, h] of bus.por.get(p).entries()) {
    const b = nuevo('button', { type: 'button' }, nuevo('small', { textContent: p + 1 }), h.t[0].trimStart(), nuevo('b', { textContent: h.t[1] }), h.t[2]);
    b.dataset.h = `${p}/${k}`;
    b.onclick = () => { elige({ p, k }); if (innerWidth <= 640) ponLado(false); };
    f.push(b);
    if (f.length >= 400) { f.push(nuevo('p', { className: 'nada', textContent: 'La lista enseña los 400 primeros; con las flechas se recorren todos.' })); break fuera; }
  }
  if (!f.length) f.push(nuevo('p', { className: 'nada', textContent: bus.faltan ? 'Buscando…' : 'No aparece en el documento.' }));
  $('p-hits').replaceChildren(...f);
  marcaHit();
}
function marcaHit(ver) {
  const s = bus?.sel;
  for (const b of $('p-hits').children) {
    const on = !!s && b.dataset?.h === `${s.p}/${s.k}`;
    b.toggleAttribute('aria-current', on);
    if (on && ver) b.scrollIntoView({ block: 'nearest' });
  }
}
function pintaMarcas(i, p) {
  const hs = bus?.por.get(i) ?? [], f = [];
  hs.forEach((h, k) => { for (const [x, y, w, s, a] of h.c) {
    const m = nuevo('i', { className: bus.sel?.p === i && bus.sel.k === k ? 'on' : '' });
    m.style.cssText = `left:${pc(x / W(i))};top:${pc((y - .82 * s) / H(i))};width:${pc(w / W(i))};height:${pc(s * 1.08 / H(i))};transform-origin:0 76%${a ? `;transform:rotate(${a}rad)` : ''}`;
    f.push(m);
  } });
  p.mar.replaceChildren(...f);
}
const remarca = () => { for (const [i, p] of vivas) if (p.mar) pintaMarcas(i, p); if (leyendo) resaltaLectura(); };
function abreBusca(v) {
  $('buscador').hidden = !v;
  $('b-busca').setAttribute('aria-expanded', v);
  if (v) { const s = String(getSelection()).trim(); if (s && s.length < 80 && !s.includes('\n')) { $('q').value = s; busca(s); } $('q').focus(); $('q').select(); }
  else { $('q').value = ''; busca(''); enfoca(leyendo ? lec : vista); }
}
$('q').addEventListener('input', quieto(() => busca($('q').value), 90));
$('f-busca').addEventListener('submit', e => { e.preventDefault(); salta(e.submitter ? 1 : 1); });
function salta(p) { if (bus && bus.q !== norma($('q').value).trimStart()) busca($('q').value); else if (bus?.n) elige(bus.sel ? vecino(bus.sel.p, bus.sel.k, p) : vecino(actual, -1, 1)); }
$('q').addEventListener('keydown', e => { if (e.key === 'Enter' && e.shiftKey) { e.preventDefault(); salta(-1); } });
$('b-qant').onclick = () => salta(-1);
$('b-qfin').onclick = () => abreBusca(false);

// ================= Vista de lectura =================
let leyendo = false, cuerpo = saca('colibri-letra') || 18, pendImg = [];
const lec = $('lectura');
const ojo = new IntersectionObserver(es => { for (const e of es) if (e.isIntersecting && !e.target.dataset.ok) { e.target.dataset.ok = 1; componer(e.target); } }, { root: lec, rootMargin: '1600px 0px' });
const pasa = new IntersectionObserver(es => { for (const e of es) if (e.isIntersecting && leyendo) { actual = +e.target.dataset.p; marcaActual(); } }, { root: lec, rootMargin: '-30% 0px -69% 0px' });
function ponLectura(v) {
  if (v === leyendo) return;
  const i = actual;
  leyendo = v;
  $('b-lectura').setAttribute('aria-pressed', v);
  vista.hidden = v; lec.hidden = !v;
  if (v) {
    letra(0);
    const f = document.createDocumentFragment();
    for (let k = 0; k < doc.n; k++) { const s = nuevo('section'); s.dataset.p = k; const b = nuevo('button', { type: 'button', className: 'sep', textContent: `Página ${k + 1}`, title: 'Ver la página original' }); b.onclick = () => { actual = k; ponLectura(false); }; s.append(b); f.append(s); }
    lec.replaceChildren(f);
    for (const s of lec.children) { ojo.observe(s); pasa.observe(s); }
    lecturaIr(i); enfoca(lec);
  } else {
    ojo.disconnect(); pasa.disconnect(); lec.replaceChildren(); CSS.highlights?.delete('hallado'); pendImg = [];
    actual = i; ajusta(); irA(i); enfoca(vista);
  }
}
function lecturaIr(i) { lec.children[i]?.scrollIntoView(); }
function letra(d) { cuerpo = acota(cuerpo + d, 13, 34); lec.style.setProperty('--t', cuerpo + 'px'); if (leyendo) $('b-zoom').textContent = `${cuerpo} px`; guarda('colibri-letra', cuerpo); }
async function componer(s) {
  const i = +s.dataset.p, { runs } = await pide({ t: 'text', page: i }, 1);
  if (!runs || !leyendo) return;
  const ps = parrafos(runs, H(i));
  if (ps.reduce((a, p) => a + p.t.length, 0) < 60) pendImg.push(s); // escaneada o casi sin texto: se enseña la página
  for (const p of ps) {
    const e = document.createElement(p.k);
    for (const [t, sup] of p.partes) e.append(sup ? nuevo('sup', { textContent: t }) : t);
    s.append(e);
  }
  bombea(); if (bus) resaltaLectura();
}
function lecturaQuiere() {
  const s = pendImg.shift();
  if (!s?.isConnected) return null;
  const i = +s.dataset.p, e = Math.min(1400, 760 * dpr()) / W(i), w = Math.round(W(i) * e), h = Math.round(H(i) * e);
  return { m: { t: 'render', page: i, scale: e, x: 0, y: 0, w, h, night: noche }, fin(r) { if (!r.err) { s.append(lienzo(r, w, h)); mideRitmo(i, r.ms); } } };
}
/** De tramos sueltos a párrafos: líneas, superíndices, guiones, títulos y código. */
function parrafos(runs, alto) {
  const ls = [];
  for (const r of runs) {
    if (Math.abs(r.uy) > .2) continue;
    const u = ls.at(-1), x1 = r.x + r.w;
    if (u) {
      const dy = Math.abs(r.y - u.y), pega = r.x >= u.x1 - u.s * .3 && r.x < u.x1 + u.s * (r.c ? 9 : 1.2);
      if (pega && dy < u.s * .6) {
        const sup = r.s < u.s * .82 && r.y < u.y - u.s * .15;
        if (r.x - u.x1 > u.s * .16 && !sup) u.partes.push([' ', false]);
        u.partes.push([r.t, sup]); u.x1 = x1; if (r.s > u.s && !sup) { u.s = r.s; u.y = r.y; }
        continue;
      }
    }
    ls.push({ partes: [[r.t, false]], x: r.x, x1, y: r.y, s: r.s, b: r.f & 1, m: (r.f & 8) > 0 });
  }
  const txt = l => l.partes.map(p => p[0]).join('');
  const pes = new Map();
  for (const l of ls) { l.t = txt(l); const k = Math.round(l.s * 2) / 2; pes.set(k, (pes.get(k) || 0) + l.t.length); }
  const cuerpo = [...pes].sort((a, b) => b[1] - a[1])[0]?.[0] || 10, out = [];
  let u = null, p = null;
  for (const l of ls) {
    if (/^\s*[-–]?\s*\d{1,4}\s*[-–]?\s*$/.test(l.t) && (l.y < alto * .07 || l.y > alto * .92)) continue; // número de página
    const g = l.s > cuerpo * 1.18, k = l.m ? 'pre' : g ? (l.s > cuerpo * 1.55 ? 'h2' : 'h3') : 'p';
    let junta = false;
    if (p && p.k === k) {
      const dy = l.y - u.y, salto = dy < 0 || dy > alto * .5;
      const media = !/[.:!?…»”)]$/.test(u.t.trim()) && /^[\p{Ll}\d(,;]/u.test(l.t);
      if (k === 'pre') junta = !salto && dy < l.s * 2.2;
      else if (Math.abs(l.s - u.s) > l.s * .15) junta = false;
      else if (salto) junta = media;
      else junta = dy < l.s * 1.75 && !(l.x > u.x + l.s * .8 && l.x < u.x + l.s * 4 && !media) && !/^\s*([•▪◦‣·–-]|\d{1,2}[.)])\s/.test(l.t) && !(u.x1 < p.der - l.s * 5 && !media && k === 'p');
    }
    if (junta) {
      const f = p.partes.at(-1);
      if (k === 'pre') f[0] += '\n';
      else if (/\p{L}-$/u.test(f[0]) && /^\p{Ll}/u.test(l.t)) f[0] = f[0].slice(0, -1);
      else if (!/\s$/.test(f[0])) p.partes.push([' ', false]);
      p.partes.push(...l.partes.map(x => [...x])); p.t += ' ' + l.t; p.der = Math.max(p.der, l.x1);
    } else out.push(p = { k, partes: l.partes.map(x => [...x]), t: l.t, der: l.x1 });
    u = l;
  }
  return out;
}
/** Resalta sin tocar el DOM (CSS Custom Highlight); si no existe, la lista de resultados sigue ahí. */
function resaltaLectura() {
  if (!CSS.highlights) return;
  CSS.highlights.delete('hallado');
  if (!bus) return;
  const rs = [];
  for (const s of lec.querySelectorAll('section[data-ok]')) {
    if (!bus.por.has(+s.dataset.p)) continue;
    const w = document.createTreeWalker(s, NodeFilter.SHOW_TEXT);
    while (w.nextNode()) {
      const n = w.currentNode, t = [...n.data].map(c => norma(c)[0] ?? ' ').join('');
      if (t.length !== n.data.length) continue;
      for (let k = t.indexOf(bus.q); k >= 0 && rs.length < 2000; k = t.indexOf(bus.q, k + bus.q.length)) { const r = new Range(); r.setStart(n, k); r.setEnd(n, k + bus.q.length); rs.push(r); }
    }
  }
  if (rs.length) CSS.highlights.set('hallado', new Highlight(...rs));
}

// ================= Abrir =================
let restos = {};
async function abre(file, nombre, { clave = '', recuerdo = true, demo = '' } = {}) {
  const h = hilos[0], t = performance.now();
  await h.listo;
  while (h.ocupado) await new Promise(r => setTimeout(r, 4));
  h.ocupado = true;
  const r = await h.manda({ t: 'open', file, clave, giro: 0 });
  h.ocupado = false; h.doc = 0;
  if (r.r === 2) {
    const c = await pideClave(!!clave);
    return c === null ? (bombea(), false) : abre(file, nombre, { clave: c, recuerdo, demo });
  }
  if (r.err || r.r) {
    avisa(r.r === 3 ? 'Este PDF usa un cifrado que el motor no admite.' : `«${nombre}» no es un PDF, o está demasiado dañado para recuperarlo.`);
    bombea(); return false;
  }
  if (leyendo) ponLectura(false);
  vacia(); minis.clear(); $('minis').replaceChildren(); textos.clear(); atras.length = 0; bus = null; $('q').value = ''; $('cuenta').textContent = ''; $('t-hits').hidden = true;
  Object.assign(cifras, { paginas: 0, ms: 0, peor: 0, leidos: r.leidos, abrir: performance.now() - t });
  giros = 0;
  doc = { id: ++serie, file, clave, giro: 0, n: r.info.pages, info: r.info, nombre, demo };
  h.doc = doc.id; h.giro = 0;
  // Con la primera página basta para empezar; los tamaños reales llegan enseguida.
  tam = new Float32Array(doc.n * 2);
  for (let i = 0; i < doc.n; i++) { tam[i * 2] = r.info.w; tam[i * 2 + 1] = r.info.h; }
  const g = recuerdo && saca(`colibri:${nombre}:${file.size}`);
  modo = g?.modo ?? 'auto'; actual = g?.p ?? 0;
  delete $('total').dataset.n;
  $('titulo').textContent = r.info.title || nombre;
  mide(); ajusta(); vista.scrollLeft = (ancho - vista.clientWidth) / 2;
  if (g) irA(g.p); else ponArriba(0);
  $('p-hits').hidden && !$('p-indice').hidden || pestana($('p-indice').hidden ? 'minis' : 'indice');
  const d = doc;
  pide({ t: 'sizes' }, 0).then(({ s }) => {
    if (!s || doc !== d || s.length !== d.n * 2) return;
    if (s.some((v, i) => v !== tam[i])) { const f = filaDe(actual), fr = (arriba() - yFila(f)) / z; tam = s; mide(); ajusta(); vista.scrollLeft = (ancho - vista.clientWidth) / 2; minis.clear(); $('minis').replaceChildren(); ponArriba(yFila(f) + fr * z); pintaMinis(true); }
  });
  pide({ t: 'outline' }, 2).then(({ o }) => { if (doc === d) { ponIndice(o); if (o?.length && !$('p-minis').hidden) pestana('indice'); } });
  enfoca(vista);
  return true;
}
const abreArchivo = f => f && abre(f, f.name);
$('archivo').onchange = e => { abreArchivo(e.target.files[0]); e.target.value = ''; };
function pideClave(mal) {
  const d = $('d-clave');
  $('clave-mal').hidden = !mal; $('clave').value = ''; d.returnValue = '';
  d.showModal();
  return new Promise(r => d.addEventListener('close', () => { const c = $('clave').value; $('clave').value = ''; r(d.returnValue === 'si' && c ? c : null); }, { once: true }));
}
{ // El botón por defecto con Intro debe ser «Abrir», no «Cancelar».
  $('clave').addEventListener('keydown', e => { if (e.key === 'Enter') { e.preventDefault(); $('d-clave').close('si'); } });
}
{
  let n = 0;
  const conArchivo = e => [...e.dataTransfer?.types ?? []].includes('Files');
  addEventListener('dragenter', e => { if (conArchivo(e)) { n++; $('soltar').hidden = false; } });
  addEventListener('dragleave', e => { if (conArchivo(e) && --n <= 0) { n = 0; $('soltar').hidden = true; } });
  addEventListener('dragover', e => { if (conArchivo(e)) e.preventDefault(); });
  addEventListener('drop', e => { if (conArchivo(e)) { e.preventDefault(); n = 0; $('soltar').hidden = true; abreArchivo(e.dataTransfer.files[0]); } });
}
let tav;
function avisa(t) { $('aviso').textContent = t; $('aviso').hidden = false; clearTimeout(tav); tav = setTimeout(() => { $('aviso').hidden = true; }, 5000); }

// ================= Acciones =================
function ponNoche(v) {
  noche = v;
  document.body.classList.toggle('noche', v);
  $('b-noche').setAttribute('aria-pressed', v);
  bombea(); pintaMinis(); guardaPrefs();
}
async function copia() {
  const i = actual, r = textos.get(i) ?? (await pide({ t: 'text', page: i }, 1)).runs ?? [];
  const t = parrafos(r, H(i)).map(p => p.partes.map(x => x[0]).join('')).join('\n\n');
  if (!t) return avisa('Esta página no tiene texto que copiar.');
  try { await navigator.clipboard.writeText(t); avisa(`Texto de la página ${i + 1} copiado.`); } catch { avisa('El navegador no ha dejado copiar.'); }
}
const mb = b => b < 1048576 ? `${Math.max(1, Math.round(b / 1024)).toLocaleString('es')} KB` : `${(b / 1048576).toLocaleString('es', { maximumFractionDigits: 1 })} MB`;
const tabla = (el, f) => el.replaceChildren(...f.filter(x => x[1]).flatMap(([a, b]) => [nuevo('dt', { textContent: a }), nuevo('dd', { textContent: b })]));
const accion = {
  ancho: () => ponModo('ancho'),
  lectura: () => ponLectura(!leyendo),
  noche: () => ponNoche(!noche),
  girar() {
    if (leyendo) return;
    giros = (giros + 1) % 4; doc.giro = giros * 90;
    const i = actual, n = new Float32Array(tam.length);
    for (let k = 0; k < tam.length; k += 2) { n[k] = tam[k + 1]; n[k + 1] = tam[k]; }
    tam = n; textos.clear(); vacia(); minis.clear(); $('minis').replaceChildren();
    mide(); ajusta(); irA(i); pintaMinis(true);
    if (bus) { const q = bus.q; bus = null; busca(q); }
  },
  dobles() { if (leyendo) return; const i = actual; cols = 3 - cols; mide(); ajusta(); vista.scrollLeft = (ancho - vista.clientWidth) / 2; irA(i); guardaPrefs(); },
  completa() { (document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen?.() ?? Promise.reject())?.catch(() => avisa('Aquí no se puede usar la pantalla completa.')); },
  copiar: copia,
  datos() {
    const i = doc.info, f = /^D:(\d{4})(\d\d)?(\d\d)?/.exec(i.created || ''), pt = v => (v / 72 * 25.4).toLocaleString('es', { maximumFractionDigits: 0 });
    tabla($('datos'), [['Archivo', doc.nombre], ['Título', i.title], ['Autor', i.author], ['Asunto', i.subject], ['Páginas', i.pages.toLocaleString('es')], ['Tamaño', mb(i.bytes)], ['Esta página', `${pt(W(actual))} × ${pt(H(actual))} mm`],
      ['Fecha', f && [f[3], f[2], f[1]].filter(Boolean).join('/')], ['Creado con', i.creator], ['Generado por', i.producer], ['Versión', i.version && `PDF ${i.version}`], ['Cifrado', i.encrypted && 'Sí']]);
    $('d-datos').showModal();
  },
  teclas() {
    tabla($('teclas'), [['O', 'Abrir un archivo'], ['Ctrl F  o  /', 'Buscar'], ['+  −  0', 'Ampliar, reducir, automático'], ['Ctrl + rueda', 'Ampliar donde está el puntero'], ['←  →', 'Página anterior y siguiente'], ['Inicio  Fin', 'Primera y última página'], ['G', 'Ir a una página'], ['Retroceso', 'Volver tras seguir un enlace'], ['L', 'Vista de lectura'], ['N', 'Modo noche'], ['T', 'Índice y miniaturas'], ['R', 'Girar'], ['D', 'Una o dos páginas'], ['F', 'Pantalla completa']]);
    $('d-teclas').showModal();
  },
  ritmo() {
    const ms = v => `${v.toLocaleString('es', { maximumFractionDigits: v < 10 ? 1 : 0 })} ms`;
    tabla($('cifras'), [['Abrir el documento', ms(cifras.abrir)], ['Pintadas', `${cifras.paginas.toLocaleString('es')} páginas o teselas`], ['Media por pieza', cifras.paginas && ms(cifras.ms / cifras.paginas)], ['La más lenta', cifras.paginas && ms(cifras.peor)], ['Leído del archivo', `${mb(cifras.leidos)} de ${mb(doc.file.size)}, sumando los ${hilos.length} hilos`], ['Memoria del motor', mb(hilos.reduce((a, h) => a + h.ram, 0))], ['Enviado a internet', 'Nada: el archivo no sale de este dispositivo']]);
    $('d-ritmo').showModal();
  },
  demo: () => presenta(),
  async diezmil() { const t = performance.now(), b = diezMil(10000), g = performance.now() - t; if (await abre(b, 'Diez mil páginas', { recuerdo: false, demo: 'diezmil' })) avisa(`Abierto en ${cifras.abrir.toLocaleString('es', { maximumFractionDigits: 0 })} ms. Crear el PDF de prueba (${mb(b.size)}) ha costado ${g.toLocaleString('es', { maximumFractionDigits: 0 })} ms.`); },
};
const presenta = () => abre(presentacion(), 'Presentación de Colibrí', { recuerdo: false, demo: 'demo' });
const paso = d => irA(cols === 1 || leyendo ? actual + d : primera(acota(filaDe(actual) + d, 0, nfil - 1)));
$('b-lado').onclick = () => ponLado(!lado);
$('b-ant').onclick = () => paso(-1);
$('b-sig').onclick = () => paso(1);
$('b-menos').onclick = () => zoomA(z / 1.2);
$('b-mas').onclick = () => zoomA(z * 1.2);
$('b-busca').onclick = () => abreBusca($('buscador').hidden);
$('b-lectura').onclick = accion.lectura;
$('b-noche').onclick = accion.noche;
$('ritmo').onclick = accion.ritmo;
$('f-pag').addEventListener('submit', e => { e.preventDefault(); const n = parseInt($('pagina').value, 10); if (n) irA(n - 1); $('pagina').blur(); });
$('pagina').addEventListener('focus', e => e.target.select());
$('pagina').addEventListener('blur', () => { $('pagina').value = actual + 1; });
for (const m of [$('m-zoom'), $('m-mas')]) {
  const b = document.querySelector(`[popovertarget=${m.id}]`);
  m.addEventListener('click', e => {
    const x = e.target.closest('button'); if (!x) return;
    m.hidePopover();
    if (x.dataset.a) accion[x.dataset.a](); else if (leyendo) letra(18 - cuerpo); else ponModo(isNaN(x.dataset.z) ? x.dataset.z : +x.dataset.z);
  });
  m.addEventListener('toggle', e => {
    const v = e.newState === 'open';
    b.setAttribute('aria-expanded', v);
    if (!v) return;
    m.querySelector('button:not([hidden])')?.focus();
    if (!CSS.supports('position-area', 'block-end')) {
      const t = b.getBoundingClientRect(), r = m.getBoundingClientRect();
      m.style.top = `${t.bottom + r.height <= innerHeight ? t.bottom + 4 : Math.max(0, t.top - r.height)}px`;
      m.style.left = `${acota(t.right - r.width, 8, Math.max(8, innerWidth - r.width - 8))}px`;
    }
  });
  m.addEventListener('keydown', e => {
    const l = [...m.querySelectorAll('button')].filter(x => x.offsetParent !== null || x.getClientRects().length), k = l.indexOf(document.activeElement);
    const d = { ArrowDown: k + 1, ArrowUp: k - 1, Home: 0, End: l.length - 1 }[e.key];
    if (d !== undefined) { e.preventDefault(); l.at(d % l.length).focus(); }
    if (e.key === 'Tab') m.hidePopover();
  });
}
// Una sola parada de tabulación en la barra; el navegador lo hace solo donde existe `focusgroup`.
if (!('focusGroup' in HTMLElement.prototype)) {
  const barra = document.querySelector('[role=toolbar]'), its = [...barra.querySelectorAll('button')], ve = () => its.filter(b => b.getClientRects().length);
  const pon = a => its.forEach(b => { b.tabIndex = b === a ? 0 : -1; });
  pon($('b-busca'));
  barra.addEventListener('focusin', e => { if (its.includes(e.target)) pon(e.target); });
  barra.addEventListener('keydown', e => {
    const l = ve(), k = l.indexOf(document.activeElement), n = { ArrowRight: k + 1, ArrowLeft: k - 1, Home: 0, End: l.length - 1 }[e.key];
    if (n === undefined) return;
    e.preventDefault(); e.stopPropagation(); l.at(n % l.length).focus();
  });
}
if (!('closedBy' in HTMLDialogElement.prototype)) for (const d of document.querySelectorAll('dialog[closedby=any]')) {
  const fuera = e => { const r = d.getBoundingClientRect(); return e.clientX < r.left || e.clientX > r.right || e.clientY < r.top || e.clientY > r.bottom; };
  let ab = false;
  d.addEventListener('pointerdown', e => { ab = fuera(e); });
  d.addEventListener('pointerup', e => { if (ab && fuera(e)) d.close(); });
}
addEventListener('keydown', e => {
  if (document.querySelector('dialog[open]')) return;
  if ((e.ctrlKey || e.metaKey) && !e.altKey) {
    const k = { f: () => abreBusca(true), '+': () => zoomA(z * 1.2), '=': () => zoomA(z * 1.2), '-': () => zoomA(z / 1.2), 0: () => ponModo('auto'), o: () => $('archivo').click() }[e.key.toLowerCase()];
    if (k) { e.preventDefault(); k(); }
    return;
  }
  if (e.key === 'Escape' && !$('buscador').hidden) return abreBusca(false);
  if (e.key === 'F3' && bus) { e.preventDefault(); return salta(e.shiftKey ? -1 : 1); }
  if (e.altKey || e.target.closest?.('input,[popover]') || !doc) return;
  const enBoton = e.target.closest?.('button,a');
  const horiz = !leyendo && ancho > vista.clientWidth + 1;
  const k = {
    o: () => $('archivo').click(), '/': () => abreBusca(true), '+': () => zoomA(z * 1.2), '=': () => zoomA(z * 1.2), '-': () => zoomA(z / 1.2), 0: () => leyendo ? letra(18 - cuerpo) : ponModo('auto'),
    ArrowLeft: horiz ? null : () => paso(-1), ArrowRight: horiz ? null : () => paso(1), Home: () => irA(0), End: () => irA(doc.n - 1), g: () => $('pagina').focus(),
    Backspace: () => { const a = atras.pop(); if (a) ponArriba(a.v * altoTotal()); }, l: accion.lectura, n: accion.noche, t: () => ponLado(!lado), r: accion.girar, d: accion.dobles, f: accion.completa, '?': accion.teclas,
  }[e.key.length === 1 ? e.key.toLowerCase() : e.key];
  if (k && !(enBoton && /^(Arrow|Home|End)/.test(e.key))) { e.preventDefault(); k(); }
});

// ================= Memoria y arranque =================
let listo = false;
function guardaPrefs() { if (listo) guarda('colibri', { noche, lado: lado && innerWidth > 640, cols }); }
const recuerda = quieto(() => { if (doc && !doc.demo) guarda(`colibri:${doc.nombre}:${doc.file.size}`, { p: actual, modo }); }, 500);
addEventListener('claude:export', e => {
  if (!doc) return;
  e.detail.setRows('#hoja', [...textos].sort((a, b) => a[0] - b[0]).map(([i, r]) => ({ Página: String(i + 1), Texto: parrafos(r, H(i)).map(p => p.t).join('\n') })));
});
async function arranca(antes = {}) {
  const p = saca('colibri') ?? {};
  cols = p.cols === 2 ? 2 : 1;
  ponNoche(antes.noche ?? !!p.noche);
  try {
    const b = Uint8Array.from(atob($('motor-wasm').textContent), c => c.charCodeAt(0));
    const w = await new Response(new Blob([b]).stream().pipeThrough(new DecompressionStream('gzip'))).arrayBuffer();
    $('motor-wasm').remove();
    const mod = await WebAssembly.compile(w), url = URL.createObjectURL(new Blob([$('motor-js').textContent], { type: 'text/javascript' }));
    const n = acota((navigator.hardwareConcurrency || 4) - 1, 2, 4);
    for (let i = 0; i < n; i++) crea(url, mod);
    await Promise.all(hilos.map(h => h.listo));
  } catch (e) { console.error(e); avisa('Este navegador no puede arrancar el motor: necesita WebAssembly con SIMD (cualquier versión de 2023 o posterior).'); return; }
  await presenta();
  if (antes.modo) { modo = antes.modo; ajusta(); }
  if (antes.p) irA(antes.p);
  if (antes.lectura) ponLectura(true);
  if (antes.lado ?? (p.lado && innerWidth > 640)) ponLado(true);
  listo = true;
  window.colibri = { abre, irA, zoomA, estado: () => ({ actual, z, modo, n: doc.n, leyendo, noche, vuelo: vuelo.size, cola: cola.length, ocupados: hilos.filter(h => h.ocupado).length, bus: bus && { n: bus.n, faltan: bus.faltan }, cifras }) };
}
const hot = window.claude?.hot;
hot?.snapshot?.(() => ({ p: doc?.demo === 'demo' ? actual : 0, noche, lectura: leyendo, lado, modo }));
if (hot?.ready) hot.ready(arranca); else arranca(hot?.data ?? {});
}
