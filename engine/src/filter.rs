//! Filtros de flujo: Flate, LZW, ASCII85, ASCIIHex, RunLength y predictores.
use crate::obj::*;

// ---------- Inflate ----------
#[cfg(not(target_arch = "wasm32"))]
pub mod gang;
/// Entradas de las tablas de Huffman: bits 0-7, los que consume; el resto depende de la clase.
/// Uno o dos literales ya resueltos: cuántos en los bits 8-9 y sus valores en los 16-31.
const LIT: u32 = 1 << 10;
/// El código sigue en otra tabla: su inicio en los bits 16-31 y su tamaño en los 0-7.
const MORE: u32 = 1 << 11;
/// Cualquier otro símbolo, en los bits 16-31.
const SYM: u32 = 1 << 12;
struct Huff {
    /// Tabla de 2^bits entradas, seguida de las secundarias. 0 = código que no existe.
    t: Vec<u32>,
    bits: u32,
}
impl Huff {
    /// `top`: tamaño máximo de la tabla principal. `lits`: los símbolos menores de 256 son literales.
    fn new(lens: &[u8], top: u32, lits: bool) -> Huff {
        let mut count = [0u32; 16];
        for &l in lens {
            count[l as usize & 15] += 1;
        }
        count[0] = 0;
        let long = (1..16).rev().find(|l| count[*l] > 0).unwrap_or(1) as u32;
        let bits = long.min(top);
        let mut next = [0u32; 17];
        let mut code = 0u32;
        for i in 1..16 {
            next[i] = code;
            code = (code + count[i]) << 1;
        }
        let mut t = vec![0u32; 1 << bits];
        for (s, &l) in lens.iter().enumerate() {
            let l = l as u32;
            if l == 0 {
                continue;
            }
            let c = next[l as usize];
            next[l as usize] += 1;
            // Más códigos de los que caben: la tabla está dañada y sobran.
            if c >> l != 0 {
                continue;
            }
            let r = (c.reverse_bits() >> (32 - l)) as usize;
            let e = if lits && s < 256 { LIT | 1 << 8 | (s as u32) << 16 } else { SYM | (s as u32) << 16 };
            if l <= bits {
                t[r..1 << bits].iter_mut().step_by(1 << l).for_each(|v| *v = e | l);
            } else {
                let sub = long - bits;
                let i = r & ((1 << bits) - 1);
                if t[i] & MORE == 0 {
                    t[i] = MORE | (t.len() as u32) << 16 | sub;
                    t.resize(t.len() + (1 << sub), 0);
                }
                let o = (t[i] >> 16) as usize;
                t[o..o + (1 << sub)][r >> bits..].iter_mut().step_by(1 << (l - bits)).for_each(|v| *v = e | l);
            }
        }
        if lits && top > 10 {
            // Dos literales seguidos que caben en una consulta se dan juntos. De mayor a menor:
            // el segundo se busca en una entrada anterior, que aún está sin juntar.
            for i in (0..1usize << bits).rev() {
                let e = t[i];
                if e & LIT != 0 {
                    let l = e & 255;
                    let f = t[i >> l];
                    if f & LIT != 0 && f >> 8 & 3 == 1 && l + (f & 255) <= bits {
                        t[i] = LIT | 2 << 8 | (l + (f & 255)) | (e & 0xff_0000) | f >> 16 << 24;
                    }
                }
            }
        }
        Huff { t, bits }
    }
}
/// Entrada comprimida: en memoria o por trozos.
trait Feed {
    fn all(&self) -> &[u8];
    /// Trae más datos y descarta lo leído. En memoria no hace nada.
    fn more(&mut self, _p: &mut usize) {}
}
impl Feed for &[u8] {
    #[inline(always)]
    fn all(&self) -> &[u8] {
        self
    }
}
struct Chunks<'a> {
    buf: Vec<u8>,
    next: &'a mut dyn FnMut(&mut Vec<u8>) -> bool,
    end: bool,
}
impl Feed for Chunks<'_> {
    #[inline(always)]
    fn all(&self) -> &[u8] {
        &self.buf
    }
    #[cold]
    fn more(&mut self, p: &mut usize) {
        if !self.end {
            self.buf.drain(..*p);
            *p = 0;
        }
        // Al menos el margen que `Bits` da por hecho, lleguen como lleguen los trozos.
        while !self.end && self.buf.len() < 2048 {
            self.end = !(self.next)(&mut self.buf);
        }
    }
}
struct Bits<B: Feed> {
    b: B,
    p: usize,
    acc: u64,
    n: u32,
    over: u32,
}
impl<B: Feed> Bits<B> {
    #[inline(always)]
    fn fill(&mut self) {
        if self.p + 8 <= self.b.all().len() {
            let w = u64::from_le_bytes(self.b.all()[self.p..self.p + 8].try_into().unwrap());
            self.acc |= w << self.n;
            let k = (63 - self.n) >> 3;
            self.p += k as usize;
            self.n += k * 8;
        } else {
            while self.n <= 56 {
                if let Some(&b) = self.b.all().get(self.p) {
                    self.acc |= (b as u64) << self.n;
                    self.p += 1;
                } else {
                    self.over += 1;
                }
                self.n += 8;
            }
        }
    }
    /// Asegura margen de entrada para un bloque de instrucciones sin comprobar cada vez.
    #[inline(always)]
    fn margin(&mut self) {
        if self.p + 1024 > self.b.all().len() {
            self.b.more(&mut self.p);
        }
    }
    #[inline(always)]
    fn take(&mut self, k: u32) -> u32 {
        let v = (self.acc & ((1u64 << k) - 1)) as u32;
        self.acc >>= k;
        self.n -= k;
        v
    }
    fn bits(&mut self, k: u32) -> u32 {
        if self.n < k {
            self.fill();
        }
        self.take(k)
    }
    /// Entrada del código que viene, sin consumirlo.
    #[inline(always)]
    fn look(&self, h: &Huff) -> u32 {
        let e = h.t[(self.acc & ((1 << h.bits) - 1)) as usize];
        if e & MORE == 0 {
            return e;
        }
        h.t[(e >> 16) as usize + (self.acc >> h.bits & ((1 << (e & 255)) - 1)) as usize]
    }
    #[inline(always)]
    fn sym(&mut self, h: &Huff) -> Option<u32> {
        let e = self.look(h);
        self.take(e & 255);
        (e != 0).then_some(e >> 16)
    }
}
/// Orden en que llegan las longitudes de los códigos de longitud.
const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
const LB: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LX: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DB: [u16; 30] =
    [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];

/// WRAP[d][i] = i % d.
const WRAP: [[u8; 16]; 16] = {
    let mut t = [[0; 16]; 16];
    let mut d = 1;
    while d < 16 {
        let mut i = 0;
        while i < 16 {
            t[d][i] = (i % d) as u8;
            i += 1;
        }
        d += 1;
    }
    t
};

const MAX_OUT: usize = 1 << 30;

/// Descomprime zlib o deflate crudo; ante datos dañados devuelve lo recuperado.
pub fn inflate(b: &[u8]) -> Vec<u8> {
    let mut o: Vec<u8> = Vec::with_capacity((b.len() * 4).min(1 << 26));
    core(b, &mut o, MAX_OUT, &mut |_, _| None);
    o
}
/// Descomprime sin tener nunca todo en memoria: `next` añade entrada (false al acabar) y `out`
/// recibe la salida por orden (false para parar).
pub fn inflate_chunks(next: &mut dyn FnMut(&mut Vec<u8>) -> bool, out: &mut dyn FnMut(&[u8]) -> bool) {
    let mut c = Chunks { buf: vec![], next, end: false };
    c.more(&mut 0);
    let p = header(&c.buf);
    resume(c, p as u64 * 8, &[], out);
}
/// Lo mismo desde el bit `from` de lo que haya en `c`, con `back` recién sacado.
fn resume(c: Chunks, from: u64, back: &[u8], out: &mut dyn FnMut(&[u8]) -> bool) {
    const CAP: usize = 1 << 21;
    let mut o = Vec::with_capacity(CAP + 70_000);
    o.extend_from_slice(back);
    let mut w = o.len();
    let mut done = w;
    let mut stop = false;
    let mut r = Bits { b: c, p: (from / 8) as usize, acc: 0, n: 0, over: 0 };
    r.bits((from % 8) as u32);
    let mut full = |o: &mut [u8], w: usize| {
        stop = !out(&o[done..w]);
        // Solo hacen falta los últimos 32 KB como diccionario.
        o.copy_within(w - 32768..w, 0);
        done = 32768;
        (!stop).then_some(32768)
    };
    blocks(&mut r, 12, &mut o, &mut w, CAP, &mut full, &mut |_, _, _| true);
    if !stop {
        out(&o[done.min(w)..w]);
    }
}
/// `full` recibe la salida y cuántos bytes son válidos cuando pasan de `cap`; devuelve cuántos
/// deja al principio, o None para parar.
fn core<B: Feed>(b: B, o: &mut Vec<u8>, cap: usize, full: &mut dyn FnMut(&mut [u8], usize) -> Option<usize>) {
    let d = b.all();
    let p = header(d);
    let top = top(d.len());
    let mut r = Bits { b, p, acc: 0, n: 0, over: 0 };
    let mut w = 0;
    blocks(&mut r, top, o, &mut w, cap, full, &mut |_, _, _| true);
    o.truncate(w);
}
/// Lo que ocupa la cabecera de zlib, si la hay.
fn header(d: &[u8]) -> usize {
    let mut p = 0;
    while p < d.len() && is_ws(d[p]) && d[p] != 0 {
        p += 1;
    }
    let zlib = d.len() >= p + 2 && d[p] & 15 == 8 && (d[p] as u32 * 256 + d[p + 1] as u32) % 31 == 0;
    if zlib || (d.len() >= p + 2 && d[p] & 15 == 8 && d[p] >> 4 <= 7) {
        p += 2;
    }
    p
}
/// Tablas pequeñas para los flujos cortos, que no amortizan otra cosa.
fn top(len: usize) -> u32 {
    if len > 1 << 14 { 12 } else { 10 }
}
/// Lo que se va descomprimiendo: bytes, o bytes y huecos por rellenar (véase `gang`).
trait Elem: Copy + Default {
    fn lit(v: u8) -> Self;
}
impl Elem for u8 {
    #[inline(always)]
    fn lit(v: u8) -> u8 {
        v
    }
}
/// Sitio que se asegura en la salida antes de cada vuelta: seis literales y una copia entera.
const ROOM: usize = 6 + 258 + 16;
/// `edge` se consulta antes de cada bloque, con el bit donde empieza y lo que ya ha salido; para si
/// devuelve false. El resultado es si se ha llegado bien hasta ahí o hasta el final.
fn blocks<B: Feed, E: Elem>(r: &mut Bits<B>, top: u32, o: &mut Vec<E>, w: &mut usize, cap: usize, full: &mut dyn FnMut(&mut [E], usize) -> Option<usize>, edge: &mut dyn FnMut(u64, &[E], usize) -> bool) -> bool {
    loop {
        r.margin();
        if *w > cap {
            let Some(k) = full(o, *w) else { return false };
            *w = k;
        }
        if !edge((r.p as u64 + r.over as u64) * 8 - r.n as u64, o, *w) {
            return true;
        }
        let last = r.bits(1);
        match r.bits(2) {
            0 => {
                let k = r.n % 8;
                r.take(k);
                let len = r.bits(16) as usize;
                r.bits(16);
                // Devolver a la entrada los bytes ya cargados.
                let back = (r.n / 8).saturating_sub(r.over) as usize;
                r.p -= back.min(r.p);
                r.acc = 0;
                r.n = 0;
                let mut len = len;
                while len > 0 {
                    if r.p >= r.b.all().len() {
                        r.b.more(&mut r.p);
                    }
                    let e = (r.p + len).min(r.b.all().len());
                    if e == r.p {
                        return false;
                    }
                    let k = e - r.p;
                    if o.len() < *w + k {
                        o.resize(*w + k, E::default());
                    }
                    o[*w..*w + k].iter_mut().zip(&r.b.all()[r.p..e]).for_each(|(o, v)| *o = E::lit(*v));
                    *w += k;
                    len -= k;
                    r.p = e;
                }
            }
            t @ (1 | 2) => {
                let (lh, dh);
                if t == 1 {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    lh = Huff::new(&l, top, true);
                    dh = Huff::new(&[5; 30], 9, false);
                } else {
                    let nl = r.bits(5) as usize + 257;
                    let nd = r.bits(5) as usize + 1;
                    let nc = r.bits(4) as usize + 4;
                    let mut cl = [0u8; 19];
                    for &i in ORDER.iter().take(nc) {
                        cl[i] = r.bits(3) as u8;
                    }
                    let ch = Huff::new(&cl, 7, false);
                    let mut l = [0u8; 340];
                    let mut i = 0;
                    while i < nl + nd {
                        r.fill();
                        let Some(s) = r.sym(&ch) else { return false };
                        let (v, n) = match s {
                            0..=15 => (s as u8, 1),
                            16 => (if i > 0 { l[i - 1] } else { 0 }, 3 + r.bits(2)),
                            17 => (0, 3 + r.bits(3)),
                            _ => (0, 11 + r.bits(7)),
                        };
                        for _ in 0..n {
                            if i < 340 {
                                l[i] = v;
                                i += 1;
                            }
                        }
                    }
                    lh = Huff::new(&l[..nl], top, true);
                    dh = Huff::new(&l[nl..nl + nd], 9, false);
                }
                loop {
                    r.margin();
                    if *w > cap {
                        let Some(k) = full(o, *w) else { return false };
                        *w = k;
                    }
                    if o.len() < *w + ROOM {
                        o.resize((*w * 2).clamp(1 << 12, (*w).max(cap)) + ROOM, E::default());
                    }
                    r.fill();
                    let mut e = r.look(&lh);
                    // Con 56 bits caben dos consultas de literales y un código de longitud entero.
                    for _ in 0..2 {
                        if e & LIT == 0 {
                            break;
                        }
                        r.take(e & 255);
                        o[*w..*w + 2].copy_from_slice(&[E::lit((e >> 16) as u8), E::lit((e >> 24) as u8)]);
                        *w += (e >> 8 & 3) as usize;
                        e = r.look(&lh);
                    }
                    if e & LIT != 0 {
                        if r.over > 8 {
                            return false;
                        }
                        continue;
                    }
                    r.take(e & 255);
                    let s = (e >> 16) as usize;
                    if s == 256 {
                        break;
                    }
                    if e == 0 || s >= 257 + 29 || r.over > 8 {
                        return false;
                    }
                    let s = s - 257;
                    let len = LB[s] as usize + r.take(LX[s] as u32) as usize;
                    r.fill();
                    let Some(d) = r.sym(&dh) else { return false };
                    if d >= 30 {
                        return false;
                    }
                    let dist = DB[d as usize] as usize + r.take((d / 2).saturating_sub(1)) as usize;
                    if dist > *w {
                        return false;
                    }
                    let (st, e) = (*w - dist, *w + len);
                    if dist >= 16 {
                        // De 16 en 16; lo que sobra lo pisa lo siguiente.
                        for i in (0..len).step_by(16) {
                            o.copy_within(st + i..st + i + 16, *w + i);
                        }
                    } else {
                        // Los `dist` bytes anteriores, repetidos.
                        let from: [E; 16] = o[st..st + 16].try_into().unwrap();
                        let pat: [E; 16] = std::array::from_fn(|i| from[WRAP[dist][i] as usize]);
                        let step = 16 - 16 % dist;
                        for i in (0..len).step_by(step) {
                            o[*w + i..*w + i + 16].copy_from_slice(&pat);
                        }
                    }
                    *w = e;
                }
            }
            _ => return false,
        }
        if r.over > 8 {
            return false;
        }
        if last == 1 {
            return true;
        }
    }
}

pub fn lzw(b: &[u8], early: bool) -> Vec<u8> {
    let mut o: Vec<u8> = Vec::with_capacity(b.len() * 3);
    // Cada código es un rango ya presente en la salida.
    let mut tab: Vec<(u32, u32)> = Vec::with_capacity(4096);
    let (mut acc, mut n, mut w) = (0u32, 0, 9);
    let mut prev: Option<(u32, u32)> = None;
    let e = early as usize;
    for &x in b {
        acc = acc << 8 | x as u32;
        n += 8;
        if n < w {
            continue;
        }
        n -= w;
        let c = (acc >> n & ((1 << w) - 1)) as usize;
        if c == 256 {
            tab.clear();
            w = 9;
            prev = None;
            continue;
        }
        if c == 257 {
            break;
        }
        let st = o.len() as u32;
        if c < 256 {
            o.push(c as u8);
        } else if let Some(&(s, l)) = tab.get(c - 258) {
            for i in s..s + l {
                let v = o[i as usize];
                o.push(v);
            }
        } else if let Some((s, l)) = prev {
            for i in s..s + l {
                let v = o[i as usize];
                o.push(v);
            }
            let v = o[s as usize];
            o.push(v);
        } else {
            break;
        }
        if let Some((s, l)) = prev {
            if tab.len() < 4096 - 258 {
                tab.push((s, l + 1));
            }
        }
        prev = Some((st, o.len() as u32 - st));
        let k = tab.len() + 258 + e;
        w = if k >= 2048 { 12 } else if k >= 1024 { 11 } else if k >= 512 { 10 } else { 9 };
    }
    o
}

fn a85(b: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(b.len() * 4 / 5);
    let (mut v, mut n) = (0u32, 0);
    let b = b.strip_prefix(b"<~").unwrap_or(b);
    for &c in b {
        match c {
            b'z' if n == 0 => o.extend([0; 4]),
            b'!'..=b'u' => {
                v = v.wrapping_mul(85).wrapping_add((c - 33) as u32);
                n += 1;
                if n == 5 {
                    o.extend(v.to_be_bytes());
                    v = 0;
                    n = 0;
                }
            }
            b'~' => break,
            _ => {}
        }
    }
    if n > 1 {
        for _ in n..5 {
            v = v.wrapping_mul(85).wrapping_add(84);
        }
        o.extend(&v.to_be_bytes()[..n - 1]);
    }
    o
}
fn ahx(b: &[u8]) -> Vec<u8> {
    let mut o = Vec::with_capacity(b.len() / 2);
    let mut hi = None;
    for &c in b {
        if c == b'>' {
            break;
        }
        if let Some(v) = hexv(c) {
            match hi.take() {
                None => hi = Some(v),
                Some(h) => o.push(h * 16 + v),
            }
        }
    }
    if let Some(h) = hi {
        o.push(h * 16);
    }
    o
}
fn rle(b: &[u8]) -> Vec<u8> {
    let mut o = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let n = b[i] as usize;
        i += 1;
        if n < 128 {
            let e = (i + n + 1).min(b.len());
            o.extend(&b[i..e]);
            i = e;
        } else if n > 128 {
            let Some(&v) = b.get(i) else { break };
            o.resize(o.len() + 257 - n, v);
            i += 1;
        } else {
            break;
        }
    }
    o
}

/// Deshace el filtro PNG `kind` de los `len` primeros bytes de una fila. `up`: la anterior ya
/// deshecha, o vacía si es la primera.
pub fn unpng(kind: u8, cur: &mut [u8], up: &[u8], len: usize, bpp: usize) {
    match bpp {
        1 => unpng_n::<1>(kind, cur, up, len),
        3 => unpng_n::<3>(kind, cur, up, len),
        4 => unpng_n::<4>(kind, cur, up, len),
        _ => unpng_any(kind, cur, up, len, bpp),
    }
}
/// Con el número de canales conocido, los filtros que dependen del píxel anterior lo llevan en
/// registros y tratan todos los canales a la vez.
fn unpng_n<const B: usize>(kind: u8, cur: &mut [u8], up: &[u8], len: usize) {
    if up.is_empty() || !matches!(kind, 1 | 3 | 4) || len % B != 0 {
        return unpng_any(kind, cur, up, len, B);
    }
    let (cur, up) = (cur[..len].chunks_exact_mut(B), up[..len].chunks_exact(B));
    let mut a = [0u8; B];
    match kind {
        1 => {
            for p in cur {
                for k in 0..B {
                    a[k] = a[k].wrapping_add(p[k]);
                }
                p.copy_from_slice(&a);
            }
        }
        3 => {
            for (p, u) in cur.zip(up) {
                for k in 0..B {
                    a[k] = p[k].wrapping_add(((a[k] as u16 + u[k] as u16) / 2) as u8);
                }
                p.copy_from_slice(&a);
            }
        }
        _ => {
            let mut c = [0u8; B];
            for (p, u) in cur.zip(up) {
                for k in 0..B {
                    let (x, y, z) = (a[k] as i16, u[k] as i16, c[k] as i16);
                    let (pa, pb, pc) = ((y - z).abs(), (x - z).abs(), (x + y - 2 * z).abs());
                    let v = if pb <= pc { y } else { z };
                    let v = if pa <= pb && pa <= pc { x } else { v };
                    a[k] = p[k].wrapping_add(v as u8);
                    c[k] = u[k];
                }
                p.copy_from_slice(&a);
            }
        }
    }
}
#[inline(always)]
fn unpng_any(kind: u8, cur: &mut [u8], up: &[u8], len: usize, bpp: usize) {
    let cur = &mut cur[..len];
    let first = up.is_empty();
    let up = if first { up } else { &up[..len] };
    match kind {
        1 => {
            for i in bpp..len {
                cur[i] = cur[i].wrapping_add(cur[i - bpp]);
            }
        }
        2 if !first => {
            for (c, u) in cur.iter_mut().zip(up) {
                *c = c.wrapping_add(*u);
            }
        }
        3 => {
            for i in 0..len {
                let l = if i >= bpp { cur[i - bpp] as u32 } else { 0 };
                let u = if first { 0 } else { up[i] as u32 };
                cur[i] = cur[i].wrapping_add(((l + u) / 2) as u8);
            }
        }
        4 => {
            for i in 0..len {
                let a = if i >= bpp { cur[i - bpp] as i32 } else { 0 };
                let u = if first { 0 } else { up[i] as i32 };
                let c = if i >= bpp && !first { up[i - bpp] as i32 } else { 0 };
                let (pa, pb, pc) = ((u - c).abs(), (a - c).abs(), (a + u - 2 * c).abs());
                let v = if pa <= pb && pa <= pc { a } else if pb <= pc { u } else { c };
                cur[i] = cur[i].wrapping_add(v as u8);
            }
        }
        _ => {}
    }
}

pub fn predictor(mut b: Vec<u8>, p: &Dict) -> Vec<u8> {
    let gi = |k: &str, d: i64| p.get(k).and_then(|o| o.int()).unwrap_or(d).max(1) as usize;
    let pred = gi("Predictor", 1);
    if pred < 2 {
        return b;
    }
    let (colors, bpc, cols) = (gi("Colors", 1).min(64), gi("BitsPerComponent", 8).min(16), gi("Columns", 1).min(1 << 24));
    let bpp = (colors * bpc).div_ceil(8);
    let row = (colors * bpc * cols).div_ceil(8);
    if pred == 2 {
        for r in b.chunks_mut(row) {
            match bpc {
                8 => {
                    for i in colors..r.len() {
                        r[i] = r[i].wrapping_add(r[i - colors]);
                    }
                }
                16 => {
                    for i in (colors * 2..r.len().saturating_sub(1)).step_by(2) {
                        let a = u16::from_be_bytes([r[i], r[i + 1]]);
                        let c = u16::from_be_bytes([r[i - colors * 2], r[i - colors * 2 + 1]]);
                        r[i..i + 2].copy_from_slice(&a.wrapping_add(c).to_be_bytes());
                    }
                }
                _ => {
                    let m = (1u32 << bpc) - 1;
                    let mut prev = vec![0u32; colors];
                    for i in 0..cols * colors {
                        let (by, sh) = (i * bpc / 8, 8 - bpc - i * bpc % 8);
                        if by >= r.len() {
                            break;
                        }
                        let v = ((r[by] as u32 >> sh) + prev[i % colors]) & m;
                        prev[i % colors] = v;
                        r[by] = r[by] & !((m << sh) as u8) | (v << sh) as u8;
                    }
                }
            }
        }
        return b;
    }
    // PNG: se decodifica sobre el propio búfer.
    let n = b.len().div_ceil(row + 1);
    let mut o = vec![0u8; n * row];
    for (y, src) in b.chunks(row + 1).enumerate() {
        let (done, cur) = o.split_at_mut(y * row);
        let cur = &mut cur[..row];
        let up: &[u8] = if y > 0 { &done[(y - 1) * row..] } else { &[] };
        let s = &src[1..];
        cur[..s.len()].copy_from_slice(s);
        let len = s.len();
        unpng(src[0], cur, up, len, bpp);
    }
    let last = b.len() % (row + 1);
    if last > 0 {
        o.truncate((n - 1) * row + last - 1);
    }
    o
}

/// Aplica un filtro genérico. `None` si es de imagen (lo trata `image.rs`).
pub fn apply(name: &str, parms: &Dict, b: &[u8]) -> Option<Vec<u8>> {
    Some(match name {
        "FlateDecode" | "Fl" => predictor(inflate(b), parms),
        "LZWDecode" | "LZW" => predictor(lzw(b, parms.get("EarlyChange").and_then(|o| o.int()) != Some(0)), parms),
        "ASCII85Decode" | "A85" => a85(b),
        "ASCIIHexDecode" | "AHx" => ahx(b),
        "RunLengthDecode" | "RL" => rle(b),
        "Crypt" => b.to_vec(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Copias con todas las distancias cortas, literales sueltos y códigos largos: de golpe, por
    /// trozos y con las tablas grandes de los flujos largos sale lo mismo.
    #[test]
    fn inflate_de_todas_las_formas() {
        const Z: &str = "\
            78da8d535b6b544910aeaaee3e7d2e736626672e19334427099a5d5c0545515111e2ed41822e8a826044617d5a1075713782e043f0928788573482280aa2a828fa204a2079d0057df11215\
            4474614110711195151684adeac90fe89e337dbaaabeeefaeaab3efdfd3ea367c4ebf7b923f07a3e0dfcbed5ebffe9cba3dedd5e53ef9fb6f173c56b1e2e1cfafce0d543afd7dfcbeecdca\
            967fdfeef51e783bfcf2feadc7bbaf7a2df287d75e9afbebc1234b1a5eab7fbfcdb8d1f9b4373ef96adc6bb9a8da3a7679e88fecacea9ee7b52efef2f8c4fed5956be7eeac181bf5323edc\
            9f33f8ba7ff8edc0996b66fcbc97158f2e9b7ce59fdbb787fe4ba6c423fbbcccf7a72e6cbcdb776ee4c0e9b1b9e9d2b33bbcec437b2e6d7e336bcec52b3bff5affc3d5edef06bd1cbb16b7\
            6c39bf69e8faf41b3d2f4f0c7ebcf9fcb897e7c593ecd9ea6df4f5cd8ee2fb63d77feb3cba78af97ab0b705a29041989065e20122808d8fe112b89f85143c901161a00e287b458a94c14eb\
            c8f216d9a3c102bf4ac53405e4581c05e40ed011401638b80da716288302847246c038b4061dbc1712a210520351c6e64f2e097224cf3915e744e33c000614aa22c7db2365c493abcb8c50\
            97782287a1e3a810ba43253664497b6c2d10868ceb0143a842cecfcc8cca8aec8b62a90da0a520b5c57c6e992b472e884764405635c693d3a652857a5e914556a12d1248ceba2a1216a103\
            02e7320cd626cad56228eab495f28e0917c45201b6f08ac9a1839658756c12907d2129572a8703c14365a69835444b511304b64a4babd01910d4536ca2bb3007f56e64d1ca2c476c152185\
            c6b58a825cd2e13234727a220f69746571559ca5859cb8ae253ae29e62cee6350405472b0f2107db57093c98028d98594e0b1a7119faeab22b6aeac21701a47b423fbf4edac705b0811d72\
            702bc815e1546b00f8d14d1a8e42086a3277587a6244c57294838c1cd158942dc37c949b6852cb58e344019a0a31df5f10ed16104cc8cb28a8db889a52daa6576e6b51b6d416a09a905a2e\
            174ddfc06ce56233898a664e93984c95cc6c01aca412876c98e72f80c56a52a599590d6533d323c966a1ab4b6a29bb4319c15f840e24a2b562534910adb06e0bda1248131261ca22531b47\
            fe070cf4db25";
        let mut z: Vec<u8> = (0..Z.len()).step_by(2).map(|i| u8::from_str_radix(&Z[i..i + 2], 16).unwrap()).collect();
        let adler = |b: &[u8]| {
            let (a, c) = b.iter().fold((1u32, 0u32), |(a, c), v| ((a + *v as u32) % 65521, (c + a + *v as u32) % 65521));
            c << 16 | a
        };
        for _ in 0..2 {
            let o = inflate(&z);
            assert_eq!((o.len(), adler(&o)), (1793, 217373477));
            for cut in [1, 7, 1000] {
                let (mut p, mut got) = (0, vec![]);
                let mut next = |b: &mut Vec<u8>| {
                    let e = (p + cut).min(z.len());
                    b.extend_from_slice(&z[p..e]);
                    p = e;
                    p < z.len()
                };
                inflate_chunks(&mut next, &mut |b| {
                    got.extend_from_slice(b);
                    true
                });
                assert!(got == o, "trozos de {cut}");
            }
            // Lo que sobra tras el final no se lee, pero hace el flujo largo.
            z.resize(20_000, 0);
        }
        // Cortado a medias: lo recuperado es el principio.
        let o = inflate(&z);
        for n in [3, 60, 300, 700] {
            let p = inflate(&z[..n]);
            let k = p.len().saturating_sub(16);
            assert!(p[..k] == o[..k], "cortado en {n}");
        }
    }
}
