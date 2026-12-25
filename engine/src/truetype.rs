//! Fuentes TrueType / OpenType (sfnt).
use crate::hint::{Hinter, Zone, PPEM};
use crate::raster::{Path, Seg};
use crate::obj::HashMap;

pub struct TrueType {
    b: Vec<u8>,
    tabs: HashMap<[u8; 4], (usize, usize)>,
    pub upem: f64,
    long: bool,
    pub count: usize,
    nhm: usize,
    /// (plataforma, codificación, desplazamiento)
    cmaps: Vec<(u16, u16, usize)>,
    pub names: HashMap<String, u16>,
    /// Dónde empieza `glyf` en el archivo, si se lee a trozos.
    #[cfg_attr(target_arch = "wasm32", allow(dead_code))]
    far: usize,
    /// Programas de la fuente, si sus contornos no están completos sin ellos.
    hint: Option<Hinter>,
}
/// Glifo sin componentes, en unidades de la fuente.
struct Simple<'a> {
    at: Vec<[f64; 2]>,
    on: Vec<bool>,
    ends: Vec<usize>,
    code: &'a [u8],
}
/// Familias cuyo programa coloca los trazos: DynaLab, MingLiU, HuaTian y las de NEC. La relación es
/// la de FreeType.
const TRICKY: [&[u8]; 22] = [
    b"cpop", b"DFGirl-W6-WIN-BF", b"DFGothic-EB", b"DFGyoSho-Lt", b"DFHei", b"DFHSGothic-W5", b"DFHSMincho-W", b"DFKaiSho-SB", b"DFKaiShu", b"DFKai-SB",
    b"DFMing", b"DLCMing", b"DLCFongSung", b"DLCHay", b"DLCKai", b"DLCLiShu", b"DLCRound", b"HuaTian", b"Ming(for ISO10646)", b"MingLi43", b"MingLiU", b"MingMedium",
];
/// Longitud y suma del programa común de esas mismas, que a menudo pierden el nombre al incrustarse.
const TRICKY_SUMS: [(usize, u32); 26] = [
    (0x87c4, 0x28233bf1), (0x87a7, 0xb680ee64), (0xbc85, 0xce5956e9), (0x715f, 0xf699d160), (0x7940, 0xe86a5d64), (0x859b, 0x3d16328a),
    (0x7ee1, 0xa5acc982), (0x9063, 0x5a30ca3b), (0x8998, 0xa6e78c01), (0xc06e, 0x9db282b2), (0x74ad, 0xba0a8c30), (0x8e2a, 0x40fe7c90),
    (0x676f, 0xd2e4dcd4), (0xbea2, 0x9c9e48b8), (0x17c39, 0x0a5a0483), (0xe5, 0x40c92555), (0xe5, 0x33c41652), (0x19d, 0x6db1651d),
    (0xe5, 0x85e47664), (0x19d, 0x2d891cfd), (0x1cb, 0x40aa774c), (0x141, 0x0d3de9cb), (0x1f0, 0x4a692698), (0x166, 0xcd34c604),
    (0x19d, 0x5da75315), (0x1c2, 0xf055fc48),
];

impl TrueType {
    fn u8(&self, p: usize) -> usize {
        self.b.get(p).copied().unwrap_or(0) as usize
    }
    fn u16(&self, p: usize) -> usize {
        self.u8(p) << 8 | self.u8(p + 1)
    }
    fn i16(&self, p: usize) -> f64 {
        self.u16(p) as u16 as i16 as f64
    }
    fn u32(&self, p: usize) -> usize {
        self.u16(p) << 16 | self.u16(p + 2)
    }
    fn tab(&self, t: &[u8; 4]) -> Option<(usize, usize)> {
        self.tabs.get(t).copied()
    }
    /// Tabla CFF de un OpenType, si la hay.
    pub fn cff(b: &[u8]) -> Option<Vec<u8>> {
        let f = Self::dir(b.to_vec())?;
        let (o, l) = f.tab(b"CFF ")?;
        Some(f.b.get(o..(o + l).min(f.b.len()))?.to_vec())
    }
    fn dir(b: Vec<u8>) -> Option<TrueType> {
        let mut f = TrueType { b, tabs: HashMap::default(), upem: 1000., long: false, count: 0, nhm: 0, cmaps: vec![], names: HashMap::default(), far: 0, hint: None };
        let mut p = 0;
        if f.b.get(..4)? == b"ttcf" {
            p = f.u32(12);
        }
        let n = f.u16(p + 4);
        if n == 0 || n > 200 {
            return None;
        }
        for i in 0..n {
            let e = p + 12 + i * 16;
            let t: [u8; 4] = f.b.get(e..e + 4)?.try_into().ok()?;
            let (o, l) = (f.u32(e + 8), f.u32(e + 12));
            if o < f.b.len() {
                f.tabs.insert(t, (o, l.min(f.b.len() - o)));
            }
        }
        Some(f)
    }
    pub fn parse(b: Vec<u8>) -> Option<TrueType> {
        let mut f = Self::dir(b)?.ready()?;
        f.hint = f.needs_hints().then(|| f.hinter()).flatten();
        Some(f)
    }
    /// Abre una fuente leyendo solo sus índices: los contornos quedan a cero hasta pedirlos con
    /// `fetch`. `read` da los bytes de una posición. Si los contornos son CFF, van aparte.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn sparse(read: &mut dyn FnMut(usize, usize) -> Option<Vec<u8>>) -> Option<(TrueType, Option<Vec<u8>>)> {
        let n = |b: &[u8], p: usize, k: usize| b.get(p..p + k).map(|b| b.iter().fold(0, |a, v| a << 8 | *v as usize));
        let h = read(0, 16)?;
        let p = if h.starts_with(b"ttcf") { n(&h, 12, 4)? } else { 0 };
        let k = n(&read(p, 12)?, 4, 2)?.min(200);
        let dir = read(p + 12, k * 16)?;
        let find = |t: &[u8; 4]| dir.chunks_exact(16).find(|e| e.starts_with(t)).and_then(|e| Some((n(e, 8, 4)?, n(e, 12, 4)?)));
        let mut f = TrueType { b: vec![], tabs: HashMap::default(), upem: 1000., long: false, count: 0, nhm: 0, cmaps: vec![], names: HashMap::default(), far: 0, hint: None };
        for t in [b"cmap", b"head", b"hhea", b"maxp", b"hmtx", b"loca"] {
            let Some((o, l)) = find(t) else { continue };
            f.tabs.insert(*t, (f.b.len(), l));
            f.b.extend(read(o, l)?);
        }
        if let Some((o, l)) = find(b"CFF ") {
            f.upem = (f.u16(f.tab(b"head")?.0 + 18) as f64).max(1.);
            f.index();
            return Some((f, Some(read(o, l)?)));
        }
        let (o, l) = find(b"glyf")?;
        let from = f.b.len();
        // Memoria a cero, que el sistema no reparte hasta que se escribe en ella.
        let mut b = vec![0; from + l];
        b[..from].copy_from_slice(&f.b);
        f.b = b;
        f.tabs.insert(*b"glyf", (from, l));
        f.far = o;
        Some((f.ready()?, None))
    }
    /// Lee el contorno de un glifo de una fuente abierta con `sparse`, y los que lo componen.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn fetch(&mut self, g: usize, read: &mut dyn FnMut(u64, &mut [u8]) -> bool, depth: u32) {
        let (Some((from, l)), Some((a, b))) = (self.tab(b"glyf"), self.span(g)) else { return };
        if b <= a || b > l || depth > 6 || !read((self.far + a) as u64, &mut self.b[from + a..from + b]) {
            return;
        }
        let mut q = from + a + 10;
        if self.i16(from + a) >= 0. {
            return;
        }
        while q < from + b {
            let (fl, g) = (self.u16(q), self.u16(q + 2));
            self.fetch(g, read, depth + 1);
            q += 4 + if fl & 1 != 0 { 4 } else { 2 } + if fl & 8 != 0 { 2 } else if fl & 0x40 != 0 { 4 } else if fl & 0x80 != 0 { 8 } else { 0 };
            if fl & 0x20 == 0 {
                break;
            }
        }
    }
    /// Dónde están los datos de un glifo dentro de `glyf`.
    fn span(&self, g: usize) -> Option<(usize, usize)> {
        let (loca, _) = self.tab(b"loca")?;
        (g < self.count).then(|| if self.long {
            (self.u32(loca + g * 4), self.u32(loca + g * 4 + 4))
        } else {
            (self.u16(loca + g * 2) * 2, self.u16(loca + g * 2 + 2) * 2)
        })
    }
    fn index(&mut self) {
        let Some((c, _)) = self.tab(b"cmap") else { return };
        for i in 0..self.u16(c + 2).min(64) {
            let e = c + 4 + i * 8;
            self.cmaps.push((self.u16(e) as u16, self.u16(e + 2) as u16, c + self.u32(e + 4)));
        }
        self.nhm = self.tab(b"hhea").map_or(0, |(h, _)| self.u16(h + 34));
    }
    fn ready(mut self) -> Option<TrueType> {
        let f = &mut self;
        let (h, _) = f.tab(b"head")?;
        f.tab(b"glyf")?;
        let (_, ll) = f.tab(b"loca")?;
        f.upem = (f.u16(h + 18) as f64).max(1.);
        f.long = f.u16(h + 50) != 0;
        let by_loca = (ll / if f.long { 4 } else { 2 }).saturating_sub(1);
        f.count = f.tab(b"maxp").map_or(by_loca, |(m, _)| f.u16(m + 4).min(by_loca.max(1)));
        // Fichero truncado o desplazado: mejor una fuente de reserva que garabatos.
        let (l, gl) = (f.tab(b"loca")?.0, f.tab(b"glyf")?.1);
        let bad = (0..f.count).filter(|i| if f.long { f.u32(l + i * 4) } else { f.u16(l + i * 2) * 2 } > gl).count();
        if bad * 2 > f.count {
            return None;
        }
        f.index();
        f.post();
        Some(self)
    }
    fn post(&mut self) {
        let Some((p, l)) = self.tab(b"post") else { return };
        let mg = &crate::enc::t().macglyphs;
        match self.u32(p) {
            0x10000 => {
                for (i, n) in mg.iter().enumerate() {
                    self.names.entry(n.to_string()).or_insert(i as u16);
                }
            }
            0x20000 => {
                let n = self.u16(p + 32);
                let mut strs = vec![];
                let mut q = p + 34 + n * 2;
                while q < p + l {
                    let k = self.u8(q);
                    let Some(s) = self.b.get(q + 1..q + 1 + k) else { break };
                    strs.push(s.iter().map(|&c| c as char).collect::<String>());
                    q += k + 1;
                }
                for g in 0..n {
                    let i = self.u16(p + 34 + g * 2);
                    let nm = if i < 258 { mg.get(i).map(|s| s.to_string()) } else { strs.get(i - 258).cloned() };
                    if let Some(nm) = nm {
                        self.names.entry(nm).or_insert(g as u16);
                    }
                }
            }
            _ => {}
        }
    }
    pub fn cmap(&self, pl: u16, en: u16) -> Option<usize> {
        self.cmaps.iter().find(|c| c.0 == pl && c.1 == en).map(|c| c.2)
    }
    /// Mejor tabla Unicode disponible.
    pub fn uni_cmap(&self) -> Option<usize> {
        self.cmap(3, 10).or_else(|| self.cmap(3, 1)).or_else(|| self.cmaps.iter().filter(|c| c.0 == 0 && c.1 != 5).map(|c| c.2).last())
    }
    pub fn any_cmap(&self) -> Option<usize> {
        self.cmaps.first().map(|c| c.2)
    }
    pub fn lookup(&self, t: usize, c: u32) -> usize {
        let c = c as usize;
        match self.u16(t) {
            0 if c < 256 => self.u8(t + 6 + c),
            2 => {
                // Mixto de 8/16 bits (CJK antiguo).
                let (hi, lo) = (c >> 8, c & 255);
                let k = self.u16(t + 6 + hi * 2) / 8;
                let sh = t + 518 + k * 8;
                let (first, n, delta, ro) = (self.u16(sh), self.u16(sh + 2), self.u16(sh + 4), self.u16(sh + 6));
                if lo < first || lo >= first + n {
                    return 0;
                }
                let g = self.u16(sh + 6 + ro + (lo - first) * 2);
                if g == 0 { 0 } else { (g + delta) & 0xffff }
            }
            4 => {
                if c > 0xffff {
                    return 0;
                }
                let n = self.u16(t + 6) / 2;
                let (mut lo, mut hi) = (0, n);
                while lo < hi {
                    let m = (lo + hi) / 2;
                    if self.u16(t + 14 + m * 2) < c { lo = m + 1 } else { hi = m }
                }
                // Tablas mal ordenadas: repaso lineal.
                let ok = |i: usize| i < n && self.u16(t + 14 + i * 2) >= c && self.u16(t + 16 + n * 2 + i * 2) <= c;
                let i = if ok(lo) { lo } else { match (0..n).find(|&i| ok(i)) { Some(i) => i, None => return 0 } };
                let s = self.u16(t + 16 + n * 2 + i * 2);
                let d = self.u16(t + 16 + n * 4 + i * 2);
                let rp = t + 16 + n * 6 + i * 2;
                let r = self.u16(rp);
                if r == 0 || r == 0xffff {
                    return (c + d) & 0xffff;
                }
                let g = self.u16(rp + r + (c - s) * 2);
                if g == 0 { 0 } else { (g + d) & 0xffff }
            }
            6 => {
                let (f, n) = (self.u16(t + 6), self.u16(t + 8));
                if c >= f && c < f + n { self.u16(t + 10 + (c - f) * 2) } else { 0 }
            }
            12 => {
                let n = self.u32(t + 12).min(1 << 20);
                for i in 0..n {
                    let e = t + 16 + i * 12;
                    let (a, b) = (self.u32(e), self.u32(e + 4));
                    if c >= a && c <= b {
                        return self.u32(e + 8) + c - a;
                    }
                }
                0
            }
            _ => 0,
        }
    }
    /// Ancho de avance en unidades em.
    pub fn advance(&self, g: usize) -> Option<f64> {
        let (h, l) = self.tab(b"hmtx")?;
        if self.nhm == 0 {
            return None;
        }
        let p = g.min(self.nhm - 1) * 4;
        (p + 2 <= l).then(|| self.u16(h + p) as f64 / self.upem)
    }
    fn table(&self, t: &[u8; 4]) -> &[u8] {
        self.tab(t).map_or(&[], |(o, l)| &self.b[o..o + l])
    }
    fn needs_hints(&self) -> bool {
        // Sin los ceros, da igual que el nombre vaya en 8 o en 16 bits.
        let name: Vec<u8> = self.table(b"name").iter().copied().filter(|c| *c != 0).collect();
        let f = self.table(b"fpgm");
        let sum = || f.chunks(4).fold(0u32, |a, c| a.wrapping_add((0..4).fold(0, |v, i| v << 8 | c.get(i).copied().unwrap_or(0) as u32)));
        let known = TRICKY_SUMS.iter().any(|t| t.0 == f.len()) && TRICKY_SUMS.contains(&(f.len(), sum()));
        known || TRICKY.iter().any(|t| name.windows(t.len()).any(|w| w == *t))
    }
    fn hinter(&self) -> Option<Hinter> {
        let cvt: Vec<i32> = self.table(b"cvt ").chunks_exact(2).map(|c| i16::from_be_bytes([c[0], c[1]]) as i32).collect();
        let (m, _) = self.tab(b"maxp")?;
        Hinter::new(self.table(b"fpgm").to_vec(), self.table(b"prep").to_vec(), &cvt, self.u16(m + 18), self.u16(m + 16), self.upem)
    }
    /// Un glifo con sus instrucciones ejecutadas. Al final lleva los cuatro puntos de los márgenes.
    fn hinted(&self, h: &Hinter, g: usize, depth: u32, left: &mut u32) -> Option<Zone> {
        let ((a, b), (glyf, gl)) = (self.span(g)?, self.tab(b"glyf")?);
        if depth > 6 || *left == 0 {
            return None;
        }
        *left -= 1;
        let p = glyf + a;
        let side = self.tab(b"hmtx").filter(|_| self.nhm > 0).map_or(0., |(t, _)| self.i16(if g < self.nhm { t + g * 4 + 2 } else { t + self.nhm * 4 + (g - self.nhm) * 2 }));
        let empty = b == a || a + 10 > gl;
        let (x, y) = if empty { (0., 0.) } else { (self.i16(p + 2) - side, self.i16(p + 8)) };
        let edge = [[x, 0.], [x + self.advance(g).unwrap_or(0.) * self.upem, 0.], [0., y], [0., y - self.upem]];
        let whole = |v: &[f64; 2]| v.map(|v| v as i32);
        let big = |v: &[i32; 2]| v.map(|v| h.scaled(v));
        let mut q = p + 10;
        let nc = if empty { 0 } else { self.i16(p) as i32 };
        if nc >= 0 {
            let s = if nc > 0 { self.simple(q, nc as usize)? } else { Simple { at: vec![], on: vec![], ends: vec![], code: &[] } };
            let unit: Vec<_> = s.at.iter().chain(&edge).map(whole).collect();
            let on = [&s.on[..], &[true; 4]].concat();
            return h.run(s.code, Zone::new(unit.clone(), unit.iter().map(big).collect(), on, s.ends));
        }
        let (mut at, mut on, mut ends) = (vec![], vec![], vec![]);
        let mut edge = edge.map(|v| big(&whole(&v)));
        let fl = loop {
            let (fl, gi, c) = self.part(&mut q);
            let z = self.hinted(h, gi, depth + 1, left)?;
            let n = z.cur.len() - 4;
            let k = h.scaled(1 << 14) as f64 / 16384.;
            ends.extend(z.ends.iter().map(|e| e + at.len()));
            at.extend(z.cur[..n].iter().map(|v| [0, 1].map(|i| (v[0] as f64 * c[i] + v[1] as f64 * c[i + 2] + c[i + 4] * k).round() as i32)));
            on.extend(&z.on[..n]);
            if fl & 0x200 != 0 {
                edge.copy_from_slice(&z.cur[n..]);
            }
            if fl & 0x20 == 0 || q >= self.b.len() || at.len() > 100_000 {
                break fl;
            }
        };
        at.extend(edge);
        on.extend([true; 4]);
        let code = if fl & 0x100 != 0 { self.b.get(q + 2..q + 2 + self.u16(q))? } else { &[] };
        let mut z = Zone::new(at.clone(), at, on, ends);
        z.done = true;
        h.run(code, z)
    }
    pub fn glyph(&self, g: usize) -> Path {
        let mut o = vec![];
        if let Some(z) = self.hint.as_ref().and_then(|h| self.hinted(h, g, 0, &mut 4096)) {
            let m = z.cur.len() - 4;
            let (dx, k) = (z.cur[m][0] - z.org[m][0], 1. / (PPEM * 64) as f64);
            trace(&z.ends, |i| (((z.cur[i][0] - dx) as f64 * k, z.cur[i][1] as f64 * k), z.on[i]), &mut o);
            return o;
        }
        self.outline(g, [1. / self.upem, 0., 0., 1. / self.upem, 0., 0.], &mut o, 0, &mut 4096);
        o
    }
    /// Lee una pieza de un glifo compuesto: opciones, glifo y matriz.
    fn part(&self, q: &mut usize) -> (usize, usize, [f64; 6]) {
        let (fl, gi) = (self.u16(*q), self.u16(*q + 2));
        *q += 4;
        let (dx, dy);
        if fl & 1 != 0 {
            (dx, dy) = (self.i16(*q), self.i16(*q + 2));
            *q += 4;
        } else {
            (dx, dy) = (self.u8(*q) as u8 as i8 as f64, self.u8(*q + 1) as u8 as i8 as f64);
            *q += 2;
        }
        let mut f = || {
            *q += 2;
            self.i16(*q - 2) / 16384.
        };
        let c = if fl & 8 != 0 {
            let s = f();
            [s, 0., 0., s]
        } else if fl & 0x40 != 0 {
            [f(), 0., 0., f()]
        } else if fl & 0x80 != 0 {
            [f(), f(), f(), f()]
        } else {
            [1., 0., 0., 1.]
        };
        let (dx, dy) = if fl & 2 != 0 { (dx, dy) } else { (0., 0.) };
        (fl, gi, [c[0], c[1], c[2], c[3], dx, dy])
    }
    /// Lee un glifo de `nc` contornos que empieza en `q`.
    fn simple(&self, mut q: usize, nc: usize) -> Option<Simple<'_>> {
        let end = self.b.len();
        let mut ends: Vec<usize> = (0..nc).map(|i| self.u16(q + i * 2)).collect();
        let np = ends.last()? + 1;
        q += nc * 2;
        let code = q + 2;
        q = code + self.u16(q);
        if q + np / 256 > end {
            return None;
        }
        let code = &self.b[code..q];
        let mut fl = Vec::with_capacity(np);
        while fl.len() < np {
            let f = self.u8(q);
            q += 1;
            fl.push(f);
            if f & 8 != 0 {
                for _ in 0..self.u8(q) {
                    fl.push(f);
                }
                q += 1;
            }
            if q > end {
                return None;
            }
        }
        let mut at = vec![[0.; 2]; np];
        for (i, short, same) in [(0, 2, 16), (1, 4, 32)] {
            let mut v = 0.;
            for (p, f) in at.iter_mut().zip(&fl) {
                if f & short != 0 {
                    let d = self.u8(q) as f64;
                    q += 1;
                    v += if f & same != 0 { d } else { -d };
                } else if f & same == 0 {
                    v += self.i16(q);
                    q += 2;
                }
                p[i] = v;
            }
        }
        // Un contorno que no avanza o que se sale no cuenta.
        let mut s = 0;
        ends.retain(|&e| {
            let ok = e >= s && e < np;
            if ok {
                s = e + 1;
            }
            ok
        });
        Some(Simple { at, on: fl[..np].iter().map(|f| f & 1 != 0).collect(), ends, code })
    }
    /// `left`: piezas que quedan. Pocos niveles bastan para que se multipliquen sin fin.
    fn outline(&self, g: usize, m: [f64; 6], o: &mut Path, depth: u32, left: &mut u32) {
        let (Some((a, b)), Some((glyf, gl))) = (self.span(g), self.tab(b"glyf")) else { return };
        if depth > 6 || *left == 0 {
            return;
        }
        *left -= 1;
        // Hay subconjuntos con la tabla desordenada: basta con el inicio.
        if b == a || a + 10 > gl {
            return;
        }
        let p = glyf + a;
        let end = self.b.len();
        let nc = self.i16(p) as i32;
        let mut q = p + 10;
        let tr = |x: f64, y: f64| (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5]);
        if nc < 0 {
            loop {
                let (fl, gi, c) = self.part(&mut q);
                let e = tr(c[4], c[5]);
                let n = [
                    c[0] * m[0] + c[1] * m[2],
                    c[0] * m[1] + c[1] * m[3],
                    c[2] * m[0] + c[3] * m[2],
                    c[2] * m[1] + c[3] * m[3],
                    e.0,
                    e.1,
                ];
                self.outline(gi, n, o, depth + 1, left);
                if fl & 0x20 == 0 || *left == 0 || q >= end || o.len() > 100_000 {
                    break;
                }
            }
            return;
        }
        let Some(g) = self.simple(q, nc as usize) else { return };
        trace(&g.ends, |k| (tr(g.at[k][0], g.at[k][1]), g.on[k]), o);
    }
}
/// Pasa a trazos los contornos que acaban en `ends`, con los puntos que da `at`.
fn trace(ends: &[usize], at: impl Fn(usize) -> ((f64, f64), bool), o: &mut Path) {
    let mut s = 0;
    for &e in ends {
        let n = e - s + 1;
        let pt = |i: usize| at(s + i % n);
        let mid = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2., (a.1 + b.1) / 2.);
        // Punto inicial sobre la curva (puede ser implícito).
        let st = (0..n).find(|&i| pt(i).1);
        let (p0, k) = match st {
            Some(i) => (pt(i).0, i + 1),
            None => (mid(pt(0).0, pt(n - 1).0), 0),
        };
        o.push(Seg::M(p0.0, p0.1));
        let mut cur = p0;
        let mut ctl: Option<(f64, f64)> = None;
        let mut quad = |c: (f64, f64), e: (f64, f64), cur: &mut (f64, f64)| {
            if c == e {
                o.push(Seg::L(e.0, e.1));
                *cur = e;
                return;
            }
            let l = |a: f64, b: f64| a + (b - a) * 2. / 3.;
            o.push(Seg::C(l(cur.0, c.0), l(cur.1, c.1), l(e.0, c.0), l(e.1, c.1), e.0, e.1));
            *cur = e;
        };
        let total = if st.is_some() { n - 1 } else { n };
        for i in 0..total {
            let (p, on) = pt(k + i);
            match (ctl, on) {
                (None, true) => quad(p, p, &mut cur),
                (None, false) => ctl = Some(p),
                (Some(c), true) => {
                    quad(c, p, &mut cur);
                    ctl = None;
                }
                (Some(c), false) => {
                    quad(c, mid(c, p), &mut cur);
                    ctl = Some(p);
                }
            }
        }
        if let Some(c) = ctl {
            quad(c, p0, &mut cur);
        }
        o.push(Seg::Z);
        s = e + 1;
    }
}

#[cfg(test)]
impl TrueType {
    /// Cuántos glifos cambian más de un par de píxeles al ejecutar sus instrucciones, o fallan, y de cuántos.
    pub fn far_from_hinted(&self) -> Option<(usize, usize)> {
        let h = self.hinter()?;
        let far = |g: &usize| {
            let Some(z) = self.hinted(&h, *g, 0, &mut 4096) else { return true };
            z.cur.iter().zip(&z.org).any(|(a, b)| (0..2).any(|i| (a[i] - b[i]).abs() > 160))
        };
        let n = self.count.min(2000);
        Some(((0..n).filter(far).count(), n))
    }
}
