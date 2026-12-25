//! Fuentes TrueType / OpenType (sfnt).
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
}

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
        let mut f = TrueType { b, tabs: HashMap::default(), upem: 1000., long: false, count: 0, nhm: 0, cmaps: vec![], names: HashMap::default(), far: 0 };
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
        Self::dir(b)?.ready()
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
        let mut f = TrueType { b: vec![], tabs: HashMap::default(), upem: 1000., long: false, count: 0, nhm: 0, cmaps: vec![], names: HashMap::default(), far: 0 };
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
    pub fn glyph(&self, g: usize) -> Path {
        let mut o = vec![];
        self.outline(g, [1. / self.upem, 0., 0., 1. / self.upem, 0., 0.], &mut o, 0, &mut 4096);
        o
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
                let (fl, gi) = (self.u16(q), self.u16(q + 2));
                q += 4;
                let (dx, dy);
                if fl & 1 != 0 {
                    (dx, dy) = (self.i16(q), self.i16(q + 2));
                    q += 4;
                } else {
                    (dx, dy) = (self.u8(q) as u8 as i8 as f64, self.u8(q + 1) as u8 as i8 as f64);
                    q += 2;
                }
                let f = |p: usize| self.i16(p) / 16384.;
                let mut c = [1., 0., 0., 1.];
                if fl & 8 != 0 {
                    c[0] = f(q);
                    c[3] = c[0];
                    q += 2;
                } else if fl & 0x40 != 0 {
                    c[0] = f(q);
                    c[3] = f(q + 2);
                    q += 4;
                } else if fl & 0x80 != 0 {
                    c = [f(q), f(q + 2), f(q + 4), f(q + 6)];
                    q += 8;
                }
                let (dx, dy) = if fl & 2 != 0 { (dx, dy) } else { (0., 0.) };
                let e = tr(dx, dy);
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
        let nc = nc as usize;
        if nc == 0 {
            return;
        }
        let ends: Vec<usize> = (0..nc).map(|i| self.u16(q + i * 2)).collect();
        let np = ends[nc - 1] + 1;
        q += nc * 2;
        q += 2 + self.u16(q);
        if q + np / 256 > end {
            return;
        }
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
                return;
            }
        }
        let mut coords = |short: usize, same: usize| -> Vec<f64> {
            let mut v = 0.;
            (0..np)
                .map(|i| {
                    let f = fl[i];
                    if f & short != 0 {
                        let d = self.u8(q) as f64;
                        q += 1;
                        v += if f & same != 0 { d } else { -d };
                    } else if f & same == 0 {
                        v += self.i16(q);
                        q += 2;
                    }
                    v
                })
                .collect()
        };
        let xs = coords(2, 16);
        let ys = coords(4, 32);
        let mut s = 0;
        for e in ends {
            if e < s || e >= np {
                continue;
            }
            let n = e - s + 1;
            let pt = |i: usize| {
                let k = s + i % n;
                (tr(xs[k], ys[k]), fl[k] & 1 != 0)
            };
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
}
