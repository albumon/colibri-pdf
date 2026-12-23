//! Filtros de flujo: Flate, LZW, ASCII85, ASCIIHex, RunLength y predictores.
use crate::obj::*;

// ---------- Inflate ----------
const FAST: u32 = 10;
struct Huff {
    /// Entrada: símbolo << 4 | longitud; 0 = ruta lenta.
    fast: Vec<u16>,
    count: [u16; 16],
    syms: Vec<u16>,
}
impl Huff {
    fn new(lens: &[u8]) -> Huff {
        let mut count = [0u16; 16];
        for &l in lens {
            count[l as usize] += 1;
        }
        count[0] = 0;
        let mut offs = [0u16; 17];
        let mut next = [0u32; 17];
        let mut code = 0u32;
        for i in 1..16 {
            offs[i + 1] = offs[i] + count[i];
            next[i] = code;
            code = (code + count[i] as u32) << 1;
        }
        let mut syms = vec![0u16; lens.len()];
        let mut fast = vec![0u16; 1 << FAST];
        for (s, &l) in lens.iter().enumerate() {
            if l == 0 {
                continue;
            }
            syms[offs[l as usize] as usize] = s as u16;
            offs[l as usize] += 1;
            let c = next[l as usize];
            next[l as usize] += 1;
            if l as u32 <= FAST {
                let mut r = (c.reverse_bits() >> (32 - l as u32)) as usize;
                while r < 1 << FAST {
                    fast[r] = (s as u16) << 4 | l as u16;
                    r += 1 << l;
                }
            }
        }
        Huff { fast, count, syms }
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
    #[inline(always)]
    fn sym(&mut self, h: &Huff) -> Option<u32> {
        let e = h.fast[(self.acc & ((1 << FAST) - 1)) as usize];
        if e != 0 {
            self.take((e & 15) as u32);
            return Some((e >> 4) as u32);
        }
        let (mut code, mut first, mut idx) = (0i32, 0i32, 0i32);
        for l in 1..16 {
            code |= (self.acc >> (l - 1) & 1) as i32;
            let c = h.count[l as usize] as i32;
            if code - c < first {
                self.take(l);
                return Some(h.syms[(idx + code - first) as usize] as u32);
            }
            idx += c;
            first = (first + c) << 1;
            code <<= 1;
        }
        None
    }
}
const LB: [u16; 29] = [3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131, 163, 195, 227, 258];
const LX: [u8; 29] = [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0];
const DB: [u16; 30] =
    [1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577];

const MAX_OUT: usize = 1 << 30;

/// Descomprime zlib o deflate crudo; ante datos dañados devuelve lo recuperado.
pub fn inflate(b: &[u8]) -> Vec<u8> {
    let mut o: Vec<u8> = Vec::with_capacity((b.len() * 4).min(1 << 26));
    core(b, &mut o, MAX_OUT, &mut |_| false);
    o
}
/// Descomprime sin tener nunca todo en memoria: `next` añade entrada (false al acabar) y `out`
/// recibe la salida por orden (false para parar).
pub fn inflate_chunks(next: &mut dyn FnMut(&mut Vec<u8>) -> bool, out: &mut dyn FnMut(&[u8]) -> bool) {
    const CAP: usize = 1 << 21;
    let mut o = Vec::with_capacity(CAP + 70_000);
    let mut c = Chunks { buf: vec![], next, end: false };
    c.more(&mut 0);
    let mut done = 0;
    let mut stop = false;
    core(c, &mut o, CAP, &mut |o: &mut Vec<u8>| {
        stop = !out(&o[done..]);
        // Solo hacen falta los últimos 32 KB como diccionario.
        let k = o.len() - 32768;
        o.copy_within(k.., 0);
        o.truncate(32768);
        done = 32768;
        !stop
    });
    if !stop {
        out(&o[done.min(o.len())..]);
    }
}
fn core<B: Feed>(b: B, o: &mut Vec<u8>, cap: usize, full: &mut dyn FnMut(&mut Vec<u8>) -> bool) {
    let d = b.all();
    let mut p = 0;
    while p < d.len() && is_ws(d[p]) && d[p] != 0 {
        p += 1;
    }
    let zlib = d.len() >= p + 2 && d[p] & 15 == 8 && (d[p] as u32 * 256 + d[p + 1] as u32) % 31 == 0;
    if zlib || (d.len() >= p + 2 && d[p] & 15 == 8 && d[p] >> 4 <= 7) {
        p += 2;
    }
    let mut r = Bits { b, p, acc: 0, n: 0, over: 0 };
    loop {
        r.margin();
        if o.len() > cap && !full(o) {
            return;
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
                        return;
                    }
                    o.extend_from_slice(&r.b.all()[r.p..e]);
                    len -= e - r.p;
                    r.p = e;
                }
            }
            t @ (1 | 2) => {
                let (lh, dh);
                if t == 1 {
                    let mut l = [8u8; 288];
                    l[144..256].fill(9);
                    l[256..280].fill(7);
                    lh = Huff::new(&l);
                    dh = Huff::new(&[5; 30]);
                } else {
                    let nl = r.bits(5) as usize + 257;
                    let nd = r.bits(5) as usize + 1;
                    let nc = r.bits(4) as usize + 4;
                    let mut cl = [0u8; 19];
                    for &i in [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15].iter().take(nc) {
                        cl[i] = r.bits(3) as u8;
                    }
                    let ch = Huff::new(&cl);
                    let mut l = [0u8; 340];
                    let mut i = 0;
                    while i < nl + nd {
                        r.fill();
                        let Some(s) = r.sym(&ch) else { return };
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
                    lh = Huff::new(&l[..nl]);
                    dh = Huff::new(&l[nl..nl + nd]);
                }
                loop {
                    r.margin();
                    r.fill();
                    let Some(mut s) = r.sym(&lh) else { return };
                    if s < 256 {
                        // Tras un fill caben al menos dos literales más.
                        o.push(s as u8);
                        let Some(s2) = r.sym(&lh) else { return };
                        if s2 < 256 {
                            o.push(s2 as u8);
                            if r.over > 8 {
                                return;
                            }
                            continue;
                        }
                        s = s2;
                    }
                    if s == 256 {
                        break;
                    }
                    s -= 257;
                    if s >= 29 || r.over > 8 || o.len() > cap && !full(o) {
                        return;
                    }
                    let len = LB[s as usize] as usize + r.bits(LX[s as usize] as u32) as usize;
                    r.fill();
                    let Some(d) = r.sym(&dh) else { return };
                    if d >= 30 {
                        return;
                    }
                    let dist = DB[d as usize] as usize + r.bits((d / 2).saturating_sub(1)) as usize;
                    if dist > o.len() {
                        return;
                    }
                    let st = o.len() - dist;
                    if dist >= len {
                        o.extend_from_within(st..st + len);
                    } else {
                        for i in 0..len {
                            let v = o[st + i];
                            o.push(v);
                        }
                    }
                }
            }
            _ => break,
        }
        if last == 1 || r.over > 8 {
            break;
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
