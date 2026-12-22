// Documentos de muestra, escritos byte a byte en el momento: nada viene incrustado en la página.
const { presentacion, diezMil } = (() => {
'use strict';
const ANCHOS = {
  H: 'FgEWAWMBLAIsAnkDmwK/AE0BTQGFAUgCFgFNARYBFgEsAiwCLAIsAiwCLAIsAiwCLAIsAhYBFgFIAkgCSAIsAvcDmwKbAtIC0gKbAmMCCgPSAhYB9AGbAiwCQQPSAgoDmwIKA9ICmwJjAtICmwKwA5sCmwJjAhYBFgEWAdUBLAJNASwCLAL0ASwCLAIWASwCLALeAN4A9AHeAEEDLAIsAiwCLAJNAfQBFgEsAvQB0gL0AfQB9AFOAQQBTgFIAiwCLAIsAt4ALAJNAegDLAIsAk0B6AObAk0B6AMsAmMCLAIsAt4A3gBNAU0BXgEsAugDTQHoA/QBTQGwAywC9AGbAiwCTQEsAiwCLAIsAgQBLAJNAeECcgEsAkgCLALhAk0BkAFIAk0BTQFNASwCGQIWAU0BTQFtASwCQgNCA0IDYwKbApsCmwKbApsCmwLoA9ICmwKbApsCmwIWARYBFgEWAdIC0gIKAwoDCgMKAwoDSAIKA9IC0gLSAtICmwKbAmMCLAIsAiwCLAIsAiwCeQP0ASwCLAIsAiwCFgEWARYBFgEsAiwCLAIsAiwCLAIsAkgCYwIsAiwCLAIsAvQBLAL0AQ==',
  B: 'FgFNAdoBLAIsAnkD0gLuAE0BTQGFAUgCFgFNARYBFgEsAiwCLAIsAiwCLAIsAiwCLAIsAk0BTQFIAkgCSAJjAs8D0gLSAtIC0gKbAmMCCgPSAhYBLALSAmMCQQPSAgoDmwIKA9ICmwJjAtICmwKwA5sCmwJjAk0BFgFNAUgCLAJNASwCYwIsAmMCLAJNAWMCYwIWARYBLAIWAXkDYwJjAmMCYwKFASwCTQFjAiwCCgMsAiwC9AGFARgBhQFIAiwCLAIsAhYBLAL0AegDLAIsAk0B6AObAk0B6AMsAmMCLAIsAhYBFgH0AfQBXgEsAugDTQHoAywCTQGwAywC9AGbAiwCTQEsAiwCLAIsAhgBLAJNAeECcgEsAkgCLALhAk0BkAFIAk0BTQFNAWMCLAIWAU0BTQFtASwCQgNCA0IDYwLSAtIC0gLSAtIC0gLoA9ICmwKbApsCmwIWARYBFgEWAdIC0gIKAwoDCgMKAwoDSAIKA9IC0gLSAtICmwKbAmMCLAIsAiwCLAIsAiwCeQMsAiwCLAIsAiwCFgEWARYBFgFjAmMCYwJjAmMCYwJjAkgCYwJjAmMCYwJjAiwCYwIsAg==',
  T: '+gBNAZgB9AH0AUEDCgO0AE0BTQH0ATQC+gBNAfoAFgH0AfQB9AH0AfQB9AH0AfQB9AH0ARYBFgE0AjQCNAK8AZkD0gKbApsC0gJjAiwC0gLSAk0BhQHSAmMCeQPSAtICLALSApsCLAJjAtIC0gKwA9IC0gJjAk0BFgFNAdUB9AFNAbwB9AG8AfQBvAFNAfQB9AEWARYB9AEWAQoD9AH0AfQB9AFNAYUBFgH0AfQB0gL0AfQBvAHgAcgA4AEdAvQB9AH0AU0B9AG8AegD9AH0AU0B6AMsAk0BeQP0AWMC9AH0AU0BTQG8AbwBXgH0AegDTQHUA4UBTQHSAvQBvAHSAvQBTQH0AfQB9AH0AcgA9AFNAfgCFAH0ATQC9AH4Ak0BkAE0AiwBLAFNAfQBxQH6AE0BLAE2AfQB7gLuAu4CvAHSAtIC0gLSAtIC0gJ5A5sCYwJjAmMCYwJNAU0BTQFNAdIC0gLSAtIC0gLSAtICNALSAtIC0gLSAtIC0gIsAvQBvAG8AbwBvAG8AbwBmwK8AbwBvAG8AbwBFgEWARYBFgH0AfQB9AH0AfQB9AH0ATQC9AH0AfQB9AH0AfQB9AH0AQ==',
  I: '+gBNAaQB9AH0AUEDCgPWAE0BTQH0AaMC+gBNAfoAFgH0AfQB9AH0AfQB9AH0AfQB9AH0AU0BTQGjAqMCowL0AZgDYwJjApsC0gJjAmMC0gLSAk0BvAGbAiwCQQObAtICYwLSAmMC9AEsAtICYwJBA2MCLAIsAoUBFgGFAaYB9AFNAfQB9AG8AfQBvAEWAfQB9AEWARYBvAEWAdIC9AH0AfQB9AGFAYUBFgH0AbwBmwK8AbwBhQGQARMBkAEdAvQB9AH0AU0B9AEsAnkD9AH0AU0B6AP0AU0BsAP0ASwC9AH0AU0BTQEsAiwCXgH0AXkDTQHUA4UBTQGbAvQBhQEsAvQBhQH0AfQB9AH0ARMB9AFNAfgCFAH0AaMC9AH4Ak0BkAGjAiwBLAFNAfQBCwL6AE0BLAE2AfQB7gLuAu4C9AFjAmMCYwJjAmMCYwJ5A5sCYwJjAmMCYwJNAU0BTQFNAdICmwLSAtIC0gLSAtICowLSAtIC0gLSAtICLAJjAvQB9AH0AfQB9AH0AfQBmwK8AbwBvAG8AbwBFgEWARYBFgH0AfQB9AH0AfQB9AH0AaMC9AH0AfQB9AH0AbwB9AG8AQ=='
};
const an = {};
for (const k in ANCHOS) { const b = Uint8Array.from(atob(ANCHOS[k]), c => c.charCodeAt(0)); an[k] = new Uint16Array(b.buffer); }
const RAROS = { '€': 128, '…': 133, '‘': 145, '’': 146, '“': 147, '”': 148, '•': 149, '–': 150, '—': 151 };
const cod = c => RAROS[c] ?? (c.charCodeAt(0) < 256 ? c.charCodeAt(0) : 63);
const mide = (t, f, s) => { let w = 0; for (const c of t) w += an[f][cod(c) - 32]; return w * s / 1000; };
const cad = t => '(' + [...t].map(c => { const k = cod(c); return k > 126 || k < 32 ? '\\' + k.toString(8).padStart(3, '0') : '()\\'.includes(c) ? '\\' + c : c; }).join('') + ')';
const n = v => String(Math.round(v * 1000) / 1000);
const azar = s => () => { s = s + 0x6D2B79F5 | 0; let t = Math.imul(s ^ s >>> 15, 1 | s); t = t + Math.imul(t ^ t >>> 7, 61 | t) ^ t; return ((t ^ t >>> 14) >>> 0) / 4294967296; };

/** Escritor mínimo de PDF con tabla de referencias. */
function pdf() {
  const obj = [null, null], enc = new TextEncoder();
  return {
    pon(s) { obj.push(s); return obj.length - 1; },
    en(i, s) { obj[i] = s; },
    flujo(d, s) { return this.pon(`<<${d}/Length ${enc.encode(s).length}>>stream\n${s}\nendstream`); },
    fin(raiz, info) {
      const partes = ['%PDF-1.7\n%\u00e9\u00f1\n']; let pos = enc.encode(partes[0]).length;
      const off = [];
      for (let i = 1; i < obj.length; i++) { const s = `${i} 0 obj\n${obj[i]}\nendobj\n`; off.push(pos); pos += /[^\x00-\x7f]/.test(s) ? enc.encode(s).length : s.length; partes.push(s); }
      partes.push(`xref\n0 ${obj.length}\n0000000000 65535 f \n`, ...off.map(o => String(o).padStart(10, '0') + ' 00000 n \n'), `trailer<</Size ${obj.length}/Root ${raiz} 0 R/Info ${info} 0 R>>\nstartxref\n${pos}\n%%EOF`);
      return new Blob(partes, { type: 'application/pdf' });
    },
  };
}

// ---------- El colibrí ----------
const rgb = (h, s, l) => { const a = s * Math.min(l, 1 - l), f = k => { k = (k + h / 30) % 12; return n(l - a * Math.max(-1, Math.min(k - 3, 9 - k, 1))); }; return `${f(0)} ${f(8)} ${f(4)}`; };
/** Una pluma: punta redondeada, raquis más claro y barbas. */
function pluma(x, y, a, l, w, h, s, lu, barbas = 0) {
  const c = Math.cos(a), q = Math.sin(a), P = (u, v) => `${n(x + u * c - v * q)} ${n(y + u * q + v * c)}`;
  let o = `${rgb(h, s, lu)} rg ${P(0, 0)} m ${P(l * .25, w * .62)} ${P(l * .8, w * .62)} ${P(l, 0)} c ${P(l * .8, -w * .5)} ${P(l * .25, -w * .5)} ${P(0, 0)} c f\n`;
  if (barbas) {
    o += `${rgb(h + 14, s, Math.min(.92, lu + .16))} RG ${n(w * .035)} w `;
    for (let i = 1; i < barbas; i++) { const t = i / barbas, e = w * .44 * Math.sin(Math.PI * Math.min(1, t * 1.05 + .08)); o += `${P(l * t * .9, 0)} m ${P(l * (t * .9 + .07), e)} l ${P(l * t * .9, 0)} m ${P(l * (t * .9 + .07), -e * .82)} l `; }
    o += `S ${rgb(h + 20, s * .7, Math.min(.95, lu + .28))} RG ${n(w * .06)} w ${P(0, 0)} m ${P(l * .97, 0)} l S\n`;
  }
  return o;
}
const bez = (p, t) => { const u = 1 - t; return [0, 1].map(k => u * u * u * p[0][k] + 3 * u * u * t * p[1][k] + 3 * u * t * t * p[2][k] + t * t * t * p[3][k]); };
function interp(l, t) { for (let i = 1; i < l.length; i++) if (t <= l[i][0]) { const [a, x] = l[i - 1], [b, y] = l[i], u = (t - a) / (b - a), k = u * u * (3 - 2 * u); return x + (y - x) * k; } return l.at(-1)[1]; }
/** Vuela mirando a la derecha; caja aproximada de 400 × 400 con el origen abajo a la izquierda. */
function colibri() {
  const r = azar(7), eje = [[96, 96], [150, 150], [196, 214], [268, 262]];
  const ancho = [[0, 5], [.18, 17], [.42, 33], [.62, 36], [.8, 25], [.9, 24], [1, 17]];
  let o = '', cuenta = 0;
  const pon = (...a) => { cuenta++; o += pluma(...a); };
  const ala = (bx, by, a0, a1, L, tono, osc) => {
    for (let i = 0; i < 17; i++) { const t = i / 16, a = a0 + (a1 - a0) * Math.pow(t, .85), l = L * (1 - .62 * Math.pow(t, 1.15)); pon(bx - 26 * t, by - 9 * t, a, l, 19 - 3 * t, tono - 26 * t, .42, .23 + osc + .1 * t, 46); }
    for (let f = 0; f < 6; f++) for (let i = 0; i < 24; i++) { const t = i / 23, a = a0 + (a1 - a0) * t + (r() - .5) * .05, d = 64 - f * 11; pon(bx - 26 * t + Math.cos(a) * d * (1 - .35 * t), by - 9 * t + Math.sin(a) * d * (1 - .35 * t), a, 27 - f * 1.5, 9, tono - 18 - f * 7 + r() * 10, .62, .27 + osc + f * .022 + r() * .05, 9); }
  };
  ala(214, 236, 1.18, 2.5, 196, 200, .1);                                   // ala de detrás
  for (let i = 0; i < 9; i++) { const t = i / 8; pon(110, 112, 3.72 + t * .72, 104 - 26 * Math.abs(t - .3), 15, 176 - t * 40, .5, .2 + .06 * t, 40); } // cola
  // Pico y lengua
  o += `.1 .12 .12 rg 283 279 m 318 292 350 301 393 309 c 352 296 322 284 288 268 c f\n.75 .2 .3 RG .7 w 390 308.500 m 398 310.500 404 312 409 311 c S\n`;
  // Cuerpo: filas de plumas que se pisan de la cola a la cabeza.
  const F = 74;
  for (let f = 0; f < F; f++) {
    const t = f / (F - 1), [x, y] = bez(eje, t), [x2, y2] = bez(eje, Math.min(1, t + .01)), [x1, y1] = bez(eje, Math.max(0, t - .01)), a = Math.atan2(y2 - y1, x2 - x1), w = interp(ancho, t), m = 15 + Math.round(w * .75);
    for (let i = 0; i < m; i++) {
      const v = (i + (f % 2) * .5) / (m - .5) * 2 - 1, e = Math.sin(v * Math.PI / 2) * w, bx = x - Math.sin(a) * e, by = y + Math.cos(a) * e;
      const luz = .5 + .5 * Math.cos((v - .35) * 1.9), vientre = v < -.25 && t < .8;
      let h, s, l;
      if (t > .74 && v < .2) { h = 338 + r() * 16 + v * 12; s = .88; l = .3 + .3 * luz * (.7 + r() * .5); }        // gorguera rubí
      else if (vientre) { h = 150 + r() * 24; s = .16 + r() * .1; l = .6 + .24 * luz + r() * .05; }
      else { h = 172 - 40 * t + r() * 26 - v * 14; s = .72; l = .17 + .27 * luz * (.75 + r() * .45); }
      const g = t > .74 ? 9 : 14;
      pon(bx, by, a + Math.PI + v * (t > .74 ? .5 : .3) + (r() - .5) * .16, g, g * .56, h, s, l, 6);
    }
  }
  // Casquete de la cabeza
  for (let f = 0; f < 10; f++) for (let i = 0; i < 22; i++) { const a = -2.3 + i / 21 * 4.75, d = 19 - f * 1.95, x = 270 + Math.cos(a) * d, y = 266 + Math.sin(a) * d * .92, g = a < .25; pon(x, y, a + Math.PI * (a > 1 ? .8 : .95), 8.5, 5, g ? 340 + r() * 14 : 150 + r() * 22, .8, (g ? .36 : .25) + r() * .12, 5); }
  o += '.03 .05 .05 rg 279 274 m 279 277.300 276.300 280 273 280 c 269.700 280 267 277.300 267 274 c 267 270.700 269.700 268 273 268 c 276.300 268 279 270.700 279 274 c f 1 1 1 rg 276.500 276.300 m 276.500 277.300 275.700 278 274.800 278 c 273.900 278 273.200 277.300 273.200 276.300 c 273.200 275.400 273.900 274.700 274.800 274.700 c 275.700 274.700 276.500 275.400 276.500 276.300 c f\n';
  ala(200, 226, 1.78, 3.02, 206, 188, .03);                                // ala de delante
  return { o, cuenta };
}

// ---------- Maquetación ----------
const NEGRO = '.05 .14 .13 rg', VERDE = '.09 .33 .3 rg', RUBI = '.753 .063 .282 rg', GRIS = '.33 .42 .4 rg';
const texto = (t, x, y, f, s, c = NEGRO, extra = '') => `${c} BT /${f} ${n(s)} Tf ${extra} ${n(x)} ${n(y)} Td ${cad(t)} Tj ET\n`;
function parte(t, f, s, w) {
  const ls = []; let l = '';
  for (const p of t.split(' ')) { const m = l ? l + ' ' + p : p; if (l && mide(m, f, s) > w) { ls.push(l); l = p; } else l = m; }
  if (l) ls.push(l);
  return ls;
}
function parrafo(t, x, y, w, { f = 'T', s = 11.5, i = s * 1.42, c = NEGRO, justo = true } = {}) {
  const ls = parte(t, f, s, w); let o = '';
  ls.forEach((l, k) => { const e = l.split(' ').length - 1, tw = justo && k < ls.length - 1 && e ? (w - mide(l, f, s)) / e : 0; o += texto(l, x, y, f, s, c, `${n(tw)} Tw`); y -= i; });
  return [o + 'BT 0 Tw ET\n', y];
}

function presentacion() {
  const d = pdf(), W = 595, H = 842;
  const cat = d.pon(''), arb = d.pon('');
  const F = {};
  for (const [k, b] of [['H', 'Helvetica'], ['B', 'Helvetica-Bold'], ['T', 'Times-Roman'], ['I', 'Times-Italic'], ['C', 'Courier']]) F[k] = d.pon(`<</Type/Font/Subtype/Type1/BaseFont/${b}/Encoding/WinAnsiEncoding>>`);
  const cid = d.pon('<</Type/Font/Subtype/CIDFontType0/BaseFont/STSong-Light/CIDSystemInfo<</Registry(Adobe)/Ordering(GB1)/Supplement 4>>/DW 1000>>');
  F.Z = d.pon(`<</Type/Font/Subtype/Type0/BaseFont/STSong-Light/Encoding/UniGB-UCS2-H/DescendantFonts[${cid} 0 R]>>`);
  const fuentes = `/Font<<${Object.entries(F).map(([k, v]) => `/${k} ${v} 0 R`).join('')}>>`;
  const pags = [], anot = [];
  const pag = (c, res = '', a = []) => { const s = d.flujo('', c), p = d.pon(''); pags.push(p); anot.push([p, s, res, a]); };
  const cabeza = (t, sub) => texto(t, 56, 752, 'B', 30, VERDE) + (sub ? parrafo(sub, 56, 722, 483, { f: 'H', s: 12.5, i: 18, c: GRIS, justo: false })[0] : '');
  const pie = k => texto(String(k), 297.5 - mide(String(k), 'H', 9) / 2, 34, 'H', 9, GRIS);

  // 1. Portada
  const ave = colibri();
  const ap = d.flujo(`/Type/XObject/Subtype/Form/BBox[-40 -20 440 460]/Resources<<>>`, ave.o);
  const cielo = d.pon('<</ShadingType 2/ColorSpace/DeviceRGB/Coords[0 842 0 0]/Extend[true true]/Function<</FunctionType 3/Domain[0 1]/Bounds[.55]/Encode[0 1 0 1]/Functions[<</FunctionType 2/Domain[0 1]/C0[.93 .97 .95]/C1[1 1 1]/N 1>><</FunctionType 2/Domain[0 1]/C0[1 1 1]/C1[1 1 1]/N 1>>]>>>>');
  let c = `/Sh sh q 1.24 0 0 1.24 40 290 cm /Ave Do Q\n${texto('Colibrí', 54, 196, 'B', 66, VERDE)}${texto('Un lector de PDF con motor propio', 58, 160, 'H', 17, NEGRO)}`;
  c += parrafo(`Abre un archivo con el botón de arriba o suéltalo en la ventana. Mientras tanto, estas seis páginas sirven de prueba: este pájaro son ${ave.cuenta.toLocaleString('es')} plumas vectoriales, cada una con sus barbas. Acércate cuanto quieras.`, 58, 130, 440, { f: 'T', s: 13, i: 18.5, justo: false })[0];
  pag(c, `/XObject<</Ave ${ap} 0 R>>/Shading<</Sh ${cielo} 0 R>>`);

  // 2. Qué puedes hacer
  c = cabeza('Qué puedes hacer', 'Todo ocurre en tu dispositivo. El archivo no se envía a ningún sitio.');
  const temas = [['Buscar sin acentos', 'Escribe «pagina» y aparecerá «página». La búsqueda recorre el documento entero y une las palabras cortadas con guion al final de la línea.', 3],
    ['Ampliar hasta el 6400 %', 'Con Ctrl y la rueda, con dos dedos o con los botones. Se repinta solo la parte visible, siempre nítida.', 2],
    ['Leer de noche', 'La tecla N oscurece el papel y aclara el texto, pero deja las fotos con sus colores.', 4],
    ['Vista de lectura', 'La tecla L rehace los párrafos al ancho de tu pantalla, con la letra al tamaño que quieras. Pruébala en la página siguiente, a dos columnas.', 3],
    ['Archivos enormes', 'Se leen a trozos, solo lo que hace falta. En el menú de opciones hay una prueba de diez mil páginas.', 5],
    ['Archivos rotos', 'Si la tabla interna está dañada, el motor la reconstruye. Si una página falla, las demás siguen funcionando.', 5]];
  let y = 660; const enl = [];
  for (const [t, x, dest] of temas) {
    c += texto(t, 56, y, 'B', 15, VERDE);
    const [o, y2] = parrafo(x, 56, y - 21, 400, { s: 12.5, i: 17.5, justo: false }); c += o;
    const v = `Página ${dest + 1}`, vw = mide(v, 'B', 11);
    c += texto(v, 539 - vw, y, 'B', 11, RUBI) + `.753 .063 .282 RG .6 w ${n(539 - vw)} ${y - 2.5} m 539 ${y - 2.5} l S\n`;
    enl.push([[535 - vw, y - 7, 543, y + 14], dest]);
    y = y2 - 22;
  }
  pag(c + pie(2), '', enl);

  // 3. Ampliación
  c = cabeza('Acércate al punto', 'Dentro de cada círculo rojo cabe la página entera otra vez, a una décima parte de su tamaño.');
  const nivel = ['Al 100 % se lee esta línea.', 'Al 1000 % se lee esta otra.', 'Y a 6400 %, la última.'];
  const cap = (k, x0, y0, e) => {
    const X = v => x0 + v * e, Y = v => y0 + v * e;
    let o = '';
    for (let i = 0; i < 48; i++) { const a = i / 48 * Math.PI * 2, r1 = 232, r0 = 118; o += `${rgb(168 + 190 * (i / 48), .6, .4)} RG ${n2(1.1 * e)} w ${n2(X(240 + Math.cos(a) * r0))} ${n2(Y(250 + Math.sin(a) * r0))} m ${n2(X(240 + Math.cos(a + .9) * r1))} ${n2(Y(250 + Math.sin(a + .9) * r1))} l S\n`; }
    const t = nivel[k], s = 15;
    o += `${NEGRO} BT /B ${n2(s * e)} Tf ${n2(X(240 - mide(t, 'B', s) / 2))} ${n2(Y(300))} Td ${cad(t)} Tj ET\n`;
    o += circ(X(240), Y(228), 27 * e, RUBI) + circ(X(240), Y(228), 25.5 * e, '1 1 1 rg');
    if (k < 2) o += cap(k + 1, X(240 - 24), Y(228 - 25), e * .1);
    return o;
  };
  const n2 = v => String(+v.toFixed(5)), circ = (x, y, r, co) => { const k = r * .5523; return `${co} ${n2(x + r)} ${n2(y)} m ${n2(x + r)} ${n2(y + k)} ${n2(x + k)} ${n2(y + r)} ${n2(x)} ${n2(y + r)} c ${n2(x - k)} ${n2(y + r)} ${n2(x - r)} ${n2(y + k)} ${n2(x - r)} ${n2(y)} c ${n2(x - r)} ${n2(y - k)} ${n2(x - k)} ${n2(y - r)} ${n2(x)} ${n2(y - r)} c ${n2(x + k)} ${n2(y - r)} ${n2(x + r)} ${n2(y - k)} ${n2(x + r)} ${n2(y)} c f\n`; };
  c += cap(0, 57, 130, 1);
  pag(c + pie(3));

  // 4. Dos columnas
  c = cabeza('Cómo se pinta una página', 'Texto a dos columnas para probar la selección, la búsqueda y la vista de lectura.');
  const art = ['Un PDF no guarda párrafos. Guarda órdenes de dibujo: coloca esta letra aquí, rellena esa curva, estira aquella foto. El lector tiene que ejecutarlas todas, en orden, y al final deducir qué texto había.',
    'El motor de Colibrí está escrito en Rust sin ninguna biblioteca externa. Descifra, descomprime, interpreta tipografías y decodifica imágenes JPEG, JPEG 2000, JBIG2 y de fax con código propio. Compilado a WebAssembly y comprimido cabe en poco más de medio megabyte.',
    'Al abrir un archivo se lee primero el final, donde está el índice de objetos. Con eso basta para saber cuántas páginas hay y dónde empieza cada una. El resto se lee cuando hace falta, en bloques de 64 KB.',
    'Cada letra se dibuja una vez por tamaño y se guarda. La siguiente vez que aparece solo hay que copiarla, y por eso una página llena de texto puede costar menos que una con un único dibujo complicado.',
    'Las curvas se rellenan calculando el área exacta que ocupan en cada píxel, no tomando muestras. El borde sale limpio aunque la línea sea finísima.',
    'Las fotos se decodifican ya reducidas. Si una imagen de veinte megapíxeles va a ocupar un cuarto de pantalla, no tiene sentido deshacer los veinte.',
    'El trabajo se reparte entre varios hilos. La página que miras siempre pasa delante; las vecinas se preparan mientras lees, y si sigues avanzando, lo que ya no hace falta se descarta sin llegar a empezar.'];
  let cx = 56; y = 672;
  for (const t of art) {
    const h = parte(t, 'T', 11.5, 228).length * 16.3;
    if (cx < 300 && y - h < 330) { cx = 311; y = 672; }
    const [o, y2] = parrafo(t, cx, y, 228); c += o; y = y2 - 8;
  }
  pag(c + pie(4));

  // 5. Color
  c = cabeza('Color y transparencia', 'Degradados, mezclas y máscaras: lo que suele hacer tropezar a un lector.');
  const mez = ['Normal', 'Multiply', 'Screen', 'Overlay', 'Difference', 'Luminosity'];
  mez.forEach((m, i) => {
    const x = 56 + (i % 3) * 166, yy = 510 - (i / 3 | 0) * 190;
    c += `q ${x} ${yy} 150 150 re W n q 150 0 0 150 ${x} ${yy} cm /Arc sh Q /${m} gs /Fl sh Q\n`.replace('/Fl sh', `q 1 0 0 1 ${x} ${yy} cm ${circ(55, 90, 42, '.88 .07 .37 rg')}${circ(95, 90, 42, '.1 .62 .55 rg')}${circ(75, 55, 42, '1 .77 .1 rg')} Q`);
    c += texto(m, x, yy - 16, 'H', 11, GRIS);
  });
  c += `q 56 70 483 170 re W n /Rad sh Q q /Mas gs ${VERDE} 56 70 483 170 re f Q\n`;
  const fun = l => `<</FunctionType 3/Domain[0 1]/Bounds[${l.slice(1, -1).map((_, i) => n((i + 1) / (l.length - 1))).join(' ')}]/Encode[${l.slice(1).map(() => '0 1').join(' ')}]/Functions[${l.slice(1).map((b, i) => `<</FunctionType 2/Domain[0 1]/C0[${l[i]}]/C1[${b}]/N 1>>`).join('')}]>>`;
  const arco = d.pon(`<</ShadingType 2/ColorSpace/DeviceRGB/Coords[0 0 1 1]/Extend[true true]/Function${fun(['.05 .2 .4', '.2 .65 .7', '.96 .93 .8', '.9 .45 .3', '.35 .1 .3'])}>>`);
  const rad = d.pon(`<</ShadingType 3/ColorSpace/DeviceRGB/Coords[200 190 0 297 150 300]/Extend[true true]/Function${fun(['1 .95 .7', '.98 .55 .35', '.75 .06 .28', '.1 .12 .2'])}>>`);
  const luz = d.pon('<</ShadingType 2/ColorSpace/DeviceGray/Coords[56 0 539 0]/Function<</FunctionType 2/Domain[0 1]/C0[0]/C1[1]/N 1>>/Extend[true true]>>');
  const mas = d.flujo(`/Type/XObject/Subtype/Form/BBox[0 0 595 842]/Group<</S/Transparency/CS/DeviceGray>>/Resources<</Shading<</L ${luz} 0 R>>>>`, '/L sh');
  pag(c + texto('Degradado radial bajo una máscara de luminosidad', 56, 52, 'H', 11, GRIS), `/Shading<</Arc ${arco} 0 R/Rad ${rad} 0 R>>/ExtGState<<${mez.map(m => `/${m}<</BM/${m}/ca .9>>`).join('')}/Mas<</SMask<</S/Luminosity/G ${mas} 0 R>>>>>>`);

  // 6. Alfabetos y diez mil páginas
  c = cabeza('Otros alfabetos y archivos grandes', 'Este documento no lleva dentro las letras chinas ni las rusas: las pone tu navegador.');
  const hex = t => '<' + [...t].map(ch => ch.charCodeAt(0).toString(16).padStart(4, '0')).join('') + '>';
  [['蜂鸟是世界上最小的鸟。', 'Chino: el colibrí es el pájaro más pequeño del mundo.'], ['ハチドリは空中で止まる', 'Japonés: el colibrí se detiene en el aire.'], ['Колибри летает назад', 'Ruso: el colibrí vuela hacia atrás.'], ['Το κολιμπρί πίνει νέκταρ', 'Griego: el colibrí bebe néctar.']].forEach(([a, b], i) => {
    const yy = 640 - i * 70; let x = 56;
    c += NEGRO + ' BT /Z 24 Tf ';
    if (/[\u3000-\u9fff]/.test(a)) c += `56 ${yy} Td ${hex(a)} Tj ET\n`;
    else { c += `56 ${yy} Td -11 Tc ${hex(a)} Tj 0 Tc ET\n`; }
    c += texto(b, 56, yy - 22, 'H', 11.5, GRIS);
  });
  c += texto('La prueba de las diez mil páginas', 56, 330, 'B', 17, VERDE);
  c += parrafo('En el menú de opciones, arriba a la derecha, hay una prueba que crea un PDF de diez mil páginas y lo abre. Arrastra la barra de desplazamiento hasta el final, busca una palabra o escribe un número de página: solo se pinta lo que se ve.', 56, 306, 483, { s: 13, i: 18.5, justo: false })[0];
  c += texto('Qué no hace', 56, 222, 'B', 17, VERDE);
  c += parrafo('No edita ni firma, no rellena formularios y no ejecuta el JavaScript que algunos PDF llevan dentro. Tampoco reconoce el texto de los documentos escaneados.', 56, 198, 483, { s: 13, i: 18.5, justo: false })[0];
  pag(c + pie(6));

  // Árbol, índice y enlaces
  const tit = ['Portada', 'Qué puedes hacer', 'Acércate al punto', 'Cómo se pinta una página', 'Color y transparencia', 'Otros alfabetos y archivos grandes'];
  anot.forEach(([p, s, res, a]) => d.en(p, `<</Type/Page/Parent ${arb} 0 R/MediaBox[0 0 ${W} ${H}]/Contents ${s} 0 R/Resources<<${fuentes}${res}>>${a.length ? `/Annots[${a.map(([r, q]) => `<</Type/Annot/Subtype/Link/Border[0 0 0]/Rect[${r.map(n).join(' ')}]/Dest[${pags[q]} 0 R/XYZ 0 842 0]>>`).join('')}]` : ''}>>`));
  const out = d.pon(''), it = tit.map(() => d.pon(''));
  tit.forEach((t, i) => d.en(it[i], `<</Title${cad(t)}/Parent ${out} 0 R/Dest[${pags[i]} 0 R/XYZ 0 842 0]${i ? `/Prev ${it[i - 1]} 0 R` : ''}${it[i + 1] ? `/Next ${it[i + 1]} 0 R` : ''}>>`));
  d.en(out, `<</Type/Outlines/First ${it[0]} 0 R/Last ${it.at(-1)} 0 R/Count ${it.length}>>`);
  d.en(arb, `<</Type/Pages/Count ${pags.length}/Kids[${pags.map(p => `${p} 0 R`).join(' ')}]>>`);
  d.en(cat, `<</Type/Catalog/Pages ${arb} 0 R/Outlines ${out} 0 R/Lang(es)>>`);
  return d.fin(cat, d.pon(`<</Title${cad('Colibrí: presentación')}/Creator${cad('Colibrí')}>>`));
}

function diezMil(N) {
  const d = pdf(), cat = d.pon(''), arb = d.pon(''), r = azar(42);
  const h = d.pon('<</Type/Font/Subtype/Type1/BaseFont/Helvetica-Bold/Encoding/WinAnsiEncoding>>'), t = d.pon('<</Type/Font/Subtype/Type1/BaseFont/Times-Roman/Encoding/WinAnsiEncoding>>');
  const res = d.pon(`<</Font<</B ${h} 0 R/T ${t} 0 R>>>>`);
  const pal = 'el la un una de en con por sobre pájaro ala pluma vuelo néctar flor viento bosque río piedra luz sombra mañana tarde agua hoja rama nido color verde rubí azul rápido leve claro lejos cerca siempre apenas vuelve bebe gira sube baja espera mira cruza brilla'.split(' ');
  const cods = pal.map(p => cad(p).slice(1, -1)), kids = [];
  for (let i = 0; i < N; i++) {
    const tono = rgb(i * 137.5 % 360, .55, .42);
    let s = `${tono} rg 0 828 595 14 re f BT /B 34 Tf 56 760 Td (P\\341gina ${(i + 1).toLocaleString('es')}) Tj ET 0 0 0 rg BT /T 12 Tf 17 TL 56 720 Td\n`;
    for (let l = 0; l < 37; l++) { let a = '', q = 0; while (q < 74) { const k = r() * pal.length | 0; a += cods[k] + ' '; q += pal[k].length + 1; } s += `(${a}) Tj T*\n`; }
    const c = d.pon(`<</Length ${s.length + 2}>>stream\n${s}ET\nendstream`);
    kids.push(d.pon(`<</Type/Page/Parent ${arb} 0 R/MediaBox[0 0 595 842]/Resources ${res} 0 R/Contents ${c} 0 R>>`));
  }
  d.en(arb, `<</Type/Pages/Count ${N}/Kids[${kids.map(k => `${k} 0 R`).join(' ')}]>>`);
  d.en(cat, `<</Type/Catalog/Pages ${arb} 0 R>>`);
  return d.fin(cat, d.pon(`<</Title${cad(N.toLocaleString('es') + ' páginas de prueba')}>>`));
}
return { presentacion, diezMil };
})();
