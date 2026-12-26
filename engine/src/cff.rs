//! Fuentes CFF (Type1C / CIDFontType0C) y su intérprete de charstrings Type 2.
use crate::enc;
use crate::raster::{Path, Seg};
use crate::obj::HashMap;
use std::ops::Range;

type Idx = Vec<Range<usize>>;

struct Fd {
    subrs: Idx,
    mtx: Option<[f64; 6]>,
    /// defaultWidthX, nominalWidthX
    wd: (f64, f64),
}

pub struct Cff {
    b: Vec<u8>,
    chars: Idx,
    gsubr: Idx,
    /// Por FD: subrutinas locales y matriz propia.
    fds: Vec<Fd>,
    fdsel: Vec<u8>,
    pub matrix: [f64; 6],
    pub is_cid: bool,
    pub names: HashMap<String, u16>,
    /// CID → GID (sólo en fuentes CID).
    pub cids: HashMap<u32, u16>,
    pub enc: Vec<u16>,
    std: Vec<u16>,
}

fn u(b: &[u8], p: usize, n: usize) -> Option<usize> {
    Some(b.get(p..p + n)?.iter().fold(0, |a, &x| a << 8 | x as usize))
}
fn index(b: &[u8], p: usize) -> Option<(Idx, usize)> {
    let n = u(b, p, 2)?;
    if n == 0 {
        return Some((vec![], p + 2));
    }
    let sz = u(b, p + 2, 1)?;
    if !(1..=4).contains(&sz) {
        return None;
    }
    let base = p + 3 + (n + 1) * sz - 1;
    let mut v = Vec::with_capacity(n);
    let mut a = u(b, p + 3, sz)?;
    for i in 1..=n {
        let e = u(b, p + 3 + i * sz, sz)?;
        v.push(if e >= a && base + e <= b.len() { base + a..base + e } else { 0..0 });
        a = e;
    }
    Some((v, base + a))
}
fn dict(b: &[u8]) -> HashMap<u16, Vec<f64>> {
    let mut m = HashMap::default();
    let mut st = vec![];
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        i += 1;
        match c {
            0..=21 => {
                let mut k = c as u16;
                if c == 12 {
                    k = 1200 + b.get(i).copied().unwrap_or(0) as u16;
                    i += 1;
                }
                m.insert(k, std::mem::take(&mut st));
            }
            28 => {
                st.push(u(b, i, 2).unwrap_or(0) as u16 as i16 as f64);
                i += 2;
            }
            29 => {
                st.push(u(b, i, 4).unwrap_or(0) as u32 as i32 as f64);
                i += 4;
            }
            30 => {
                let mut s = String::new();
                'r: while i < b.len() {
                    let x = b[i];
                    i += 1;
                    for n in [x >> 4, x & 15] {
                        match n {
                            0..=9 => s.push((b'0' + n) as char),
                            10 => s.push('.'),
                            11 => s.push('E'),
                            12 => s.push_str("E-"),
                            14 => s.push('-'),
                            _ => break 'r,
                        }
                    }
                }
                st.push(s.parse().unwrap_or(0.));
            }
            32..=246 => st.push(c as f64 - 139.),
            247..=250 => {
                st.push((c as f64 - 247.) * 256. + b.get(i).copied().unwrap_or(0) as f64 + 108.);
                i += 1;
            }
            251..=254 => {
                st.push(-(c as f64 - 251.) * 256. - b.get(i).copied().unwrap_or(0) as f64 - 108.);
                i += 1;
            }
            _ => {}
        }
    }
    m
}

impl Cff {
    pub fn parse(b: Vec<u8>) -> Option<Cff> {
        // Algunos productores anteponen basura: buscar la cabecera.
        let st = (0..b.len().min(64)).find(|&i| b[i] == 1 && b.get(i + 1).is_some_and(|x| *x < 4) && b.get(i + 3).is_some_and(|x| (1..=4).contains(x)))?;
        let b = if st > 0 { b[st..].to_vec() } else { b };
        let hs = b[2] as usize;
        let (_, p) = index(&b, hs)?;
        let (tops, p) = index(&b, p)?;
        let (strs, p) = index(&b, p)?;
        let (gsubr, _) = index(&b, p).unwrap_or_default();
        let top = dict(&b[tops.first()?.clone()]);
        let off = |k: u16| top.get(&k).and_then(|v| v.last()).map(|v| *v as usize);
        let (chars, _) = index(&b, off(17)?)?;
        let n = chars.len();
        let mtx = |d: &HashMap<u16, Vec<f64>>| d.get(&1207).filter(|v| v.len() == 6 && v[0] != 0.).map(|v| [v[0], v[1], v[2], v[3], v[4], v[5]]);
        let private = |d: &HashMap<u16, Vec<f64>>, mtx: Option<[f64; 6]>| -> Fd {
            let mut fd = Fd { subrs: vec![], mtx, wd: (0., 0.) };
            let _ = (|| {
                let v = d.get(&18)?;
                let (sz, o) = (*v.first()? as usize, *v.get(1)? as usize);
                let pd = dict(b.get(o..o.checked_add(sz)?)?);
                let g = |k: u16| pd.get(&k).and_then(|v| v.first()).copied().unwrap_or(0.);
                fd.wd = (g(20), g(21));
                fd.subrs = index(&b, o + *pd.get(&19)?.first()? as usize)?.0;
                Some(())
            })();
            fd
        };
        let is_cid = top.contains_key(&1230);
        let mut fds = vec![];
        let mut fdsel = vec![];
        let mut matrix = mtx(&top);
        if is_cid {
            for r in index(&b, off(1236)?)?.0 {
                let d = dict(&b[r]);
                fds.push(private(&d, mtx(&d)));
            }
            if matrix.is_none() {
                // La matriz puede estar sólo en los FD.
                if fds.iter().all(|f| f.mtx.is_some()) && !fds.is_empty() {
                    matrix = Some([1., 0., 0., 1., 0., 0.]);
                } else {
                    fds.iter_mut().for_each(|f| f.mtx = None);
                }
            }
            fdsel = vec![0; n];
            if let Some(p) = off(1237) {
                match b.get(p) {
                    Some(0) => {
                        for i in 0..n {
                            fdsel[i] = b.get(p + 1 + i).copied().unwrap_or(0);
                        }
                    }
                    Some(3) => {
                        let nr = u(&b, p + 1, 2)?;
                        for i in 0..nr {
                            let q = p + 3 + i * 3;
                            let (Some(a), Some(f), Some(e)) = (u(&b, q, 2), u(&b, q + 2, 1), u(&b, q + 3, 2)) else { break };
                            if a < e.min(n) {
                                fdsel[a..e.min(n)].fill(f as u8);
                            }
                        }
                    }
                    _ => {}
                }
            }
        } else {
            fds.push(private(&top, None));
        }
        // charset
        let mut cs = vec![0u16; n];
        let t = enc::t();
        let mut fixed: Option<Vec<&str>> = None;
        match off(15).unwrap_or(0) {
            0 if !is_cid => fixed = Some(t.cff[..229].to_vec()),
            1 if !is_cid => fixed = Some(t.expert.clone()),
            2 if !is_cid => fixed = Some(t.expsub.clone()),
            0..=2 => cs.iter_mut().enumerate().for_each(|(i, c)| *c = i as u16),
            p => {
                let f = *b.get(p)?;
                let mut q = p + 1;
                let mut i = 1;
                while i < n {
                    let Some(s) = u(&b, q, 2) else { break };
                    q += 2;
                    let mut k = 0;
                    if f > 0 {
                        k = u(&b, q, f.min(2) as usize).unwrap_or(0).min(n);
                        q += f as usize;
                    }
                    for j in 0..=k {
                        if i < n {
                            cs[i] = (s + j) as u16;
                            i += 1;
                        }
                    }
                }
            }
        }
        let mut names = HashMap::default();
        let mut cids = HashMap::default();
        let mut sid2gid = HashMap::default();
        for i in 0..n {
            if is_cid {
                cids.entry(cs[i] as u32).or_insert(i as u16);
                continue;
            }
            let nm = if let Some(f) = &fixed {
                f.get(i).copied().unwrap_or("").to_string()
            } else {
                sid2gid.entry(cs[i]).or_insert(i as u16);
                match t.cff.get(cs[i] as usize) {
                    Some(s) => s.to_string(),
                    None => strs.get(cs[i] as usize - 391).map(|r| b[r.clone()].iter().map(|&c| c as char).collect()).unwrap_or_default(),
                }
            };
            names.entry(nm).or_insert(i as u16);
        }
        let gids = |e: &[&str]| -> Vec<u16> { e.iter().map(|s| if s.is_empty() { 0 } else { names.get(*s).copied().unwrap_or(0) }).collect() };
        let std = gids(&t.std);
        let mut encv = vec![0u16; 256];
        match off(16).unwrap_or(0) {
            0 => encv.copy_from_slice(&std),
            1 => encv.copy_from_slice(&gids(&t.expenc)),
            p if !is_cid => {
                let f = b.get(p).copied().unwrap_or(0);
                let cnt = b.get(p + 1).copied().unwrap_or(0) as usize;
                let mut q = p + 2;
                let mut g = 1;
                for _ in 0..cnt {
                    let Some(&c) = b.get(q) else { break };
                    q += 1;
                    let mut left = 0;
                    if f & 127 == 1 {
                        left = b.get(q).copied().unwrap_or(0) as usize;
                        q += 1;
                    }
                    for j in 0..=left {
                        if c as usize + j < 256 {
                            encv[c as usize + j] = g;
                        }
                        g += 1;
                    }
                }
                if f & 128 != 0 {
                    let k = b.get(q).copied().unwrap_or(0) as usize;
                    for i in 0..k {
                        if let (Some(&c), Some(s)) = (b.get(q + 1 + i * 3), u(&b, q + 2 + i * 3, 2)) {
                            if let Some(g) = sid2gid.get(&(s as u16)) {
                                encv[c as usize] = *g;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        Some(Cff { matrix: matrix.unwrap_or([0.001, 0., 0., 0.001, 0., 0.]), b, chars, gsubr, fds, fdsel, is_cid, names, cids, enc: encv, std })
    }
    pub fn count(&self) -> usize {
        self.chars.len()
    }
    /// Contorno en unidades de fuente, matriz a unidades em y avance (em).
    pub fn glyph(&self, g: usize) -> (Path, [f64; 6], f64) {
        let mut c = Cs { f: self, fd: 0, st: vec![], x: 0., y: 0., hints: 0, open: false, first: true, o: vec![], steps: 0, tr: [0.; 32], width: None };
        let fdi = self.fdsel.get(g).copied().unwrap_or(0) as usize;
        c.fd = fdi.min(self.fds.len().saturating_sub(1));
        if let Some(r) = self.chars.get(g) {
            c.run(&self.b[r.clone()], 0);
        }
        if c.open {
            c.o.push(Seg::Z);
        }
        let mut m = self.matrix;
        if let Some(f) = self.fds.get(c.fd).and_then(|f| f.mtx) {
            m = crate::raster::Mat(f).then(&crate::raster::Mat(m)).0;
        }
        let (d, n) = self.fds.get(c.fd).map_or((0., 0.), |f| f.wd);
        (c.o, m, c.width.map_or(d, |w| w + n) * m[0])
    }
}

struct Cs<'a> {
    f: &'a Cff,
    fd: usize,
    st: Vec<f64>,
    x: f64,
    y: f64,
    hints: usize,
    open: bool,
    first: bool,
    o: Path,
    steps: u32,
    tr: [f64; 32],
    width: Option<f64>,
}
impl Cs<'_> {
    fn mv(&mut self, dx: f64, dy: f64) {
        if self.open {
            self.o.push(Seg::Z);
        }
        self.open = true;
        self.x += dx;
        self.y += dy;
        self.o.push(Seg::M(self.x, self.y));
    }
    fn ln(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        self.o.push(Seg::L(self.x, self.y));
    }
    fn cv(&mut self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) {
        let (x1, y1) = (self.x + a, self.y + b);
        let (x2, y2) = (x1 + c, y1 + d);
        self.x = x2 + e;
        self.y = y2 + f;
        self.o.push(Seg::C(x1, y1, x2, y2, self.x, self.y));
    }
    /// El primer operador puede llevar delante el ancho.
    fn wd(&mut self, n: usize, even: bool) {
        if self.first {
            self.first = false;
            if (even && self.st.len() % 2 == 1) || (!even && self.st.len() > n) {
                self.width = Some(self.st.remove(0));
            }
        }
    }
    fn run(&mut self, b: &[u8], depth: u32) -> bool {
        let mut i = 0;
        while i < b.len() {
            self.steps += 1;
            if self.steps > 200_000 || self.st.len() > 512 {
                return true;
            }
            let c = b[i];
            i += 1;
            match c {
                28 => {
                    self.st.push(u(b, i, 2).unwrap_or(0) as u16 as i16 as f64);
                    i += 2;
                }
                32..=246 => self.st.push(c as f64 - 139.),
                247..=250 => {
                    self.st.push((c as f64 - 247.) * 256. + b.get(i).copied().unwrap_or(0) as f64 + 108.);
                    i += 1;
                }
                251..=254 => {
                    self.st.push(-(c as f64 - 251.) * 256. - b.get(i).copied().unwrap_or(0) as f64 - 108.);
                    i += 1;
                }
                255 => {
                    self.st.push(u(b, i, 4).unwrap_or(0) as u32 as i32 as f64 / 65536.);
                    i += 4;
                }
                1 | 3 | 18 | 23 => {
                    self.wd(0, true);
                    self.hints += self.st.len() / 2;
                    self.st.clear();
                }
                19 | 20 => {
                    self.wd(0, true);
                    self.hints += self.st.len() / 2;
                    self.st.clear();
                    i += self.hints.div_ceil(8);
                }
                21 => {
                    self.wd(2, false);
                    let n = self.st.len();
                    if n >= 2 {
                        self.mv(self.st[n - 2], self.st[n - 1]);
                    }
                    self.st.clear();
                }
                22 | 4 => {
                    self.wd(1, false);
                    if let Some(&v) = self.st.last() {
                        if c == 22 { self.mv(v, 0.) } else { self.mv(0., v) }
                    }
                    self.st.clear();
                }
                5 => {
                    let s = std::mem::take(&mut self.st);
                    s.chunks_exact(2).for_each(|p| self.ln(p[0], p[1]));
                }
                6 | 7 => {
                    let s = std::mem::take(&mut self.st);
                    for (k, v) in s.iter().enumerate() {
                        if (k % 2 == 0) == (c == 6) { self.ln(*v, 0.) } else { self.ln(0., *v) }
                    }
                }
                8 => {
                    let s = std::mem::take(&mut self.st);
                    s.chunks_exact(6).for_each(|p| self.cv(p[0], p[1], p[2], p[3], p[4], p[5]));
                }
                24 => {
                    let s = std::mem::take(&mut self.st);
                    let n = s.len().saturating_sub(2) / 6 * 6;
                    s[..n].chunks_exact(6).for_each(|p| self.cv(p[0], p[1], p[2], p[3], p[4], p[5]));
                    if s.len() >= n + 2 {
                        self.ln(s[n], s[n + 1]);
                    }
                }
                25 => {
                    let s = std::mem::take(&mut self.st);
                    let n = s.len().saturating_sub(6) / 2 * 2;
                    s[..n].chunks_exact(2).for_each(|p| self.ln(p[0], p[1]));
                    if let Some(p) = s.get(n..n + 6) {
                        self.cv(p[0], p[1], p[2], p[3], p[4], p[5]);
                    }
                }
                26 | 27 => {
                    let s = std::mem::take(&mut self.st);
                    let k = s.len() % 4 % 2;
                    let mut e = if k == 1 { s[0] } else { 0. };
                    for p in s[k..].chunks_exact(4) {
                        if c == 26 { self.cv(e, p[0], p[1], p[2], 0., p[3]) } else { self.cv(p[0], e, p[1], p[2], p[3], 0.) }
                        e = 0.;
                    }
                }
                30 | 31 => {
                    let s = std::mem::take(&mut self.st);
                    let mut h = c == 31;
                    let n = s.len() / 4;
                    for k in 0..n {
                        let p = &s[k * 4..];
                        let l = if k == n - 1 && s.len() % 4 == 1 { p[4] } else { 0. };
                        if h { self.cv(p[0], 0., p[1], p[2], l, p[3]) } else { self.cv(0., p[0], p[1], p[2], p[3], l) }
                        h = !h;
                    }
                }
                10 | 29 => {
                    let none = vec![];
                    let t = if c == 10 { self.f.fds.get(self.fd).map_or(&none, |f| &f.subrs) } else { &self.f.gsubr };
                    let bias = if t.len() < 1240 { 107 } else if t.len() < 33900 { 1131 } else { 32768 };
                    let k = self.st.pop().unwrap_or(0.) as i64 + bias;
                    if depth < 12 && k >= 0 {
                        if let Some(r) = t.get(k as usize) {
                            let r = r.clone();
                            let f = self.f;
                            if self.run(&f.b[r], depth + 1) {
                                return true;
                            }
                        }
                    }
                }
                11 => return false,
                14 => {
                    self.wd(if self.st.len() >= 4 { 4 } else { 0 }, false);
                    if self.st.len() >= 4 && depth < 12 {
                        // seac heredado de Type 1
                        let s = std::mem::take(&mut self.st);
                        let g = |v: f64| self.f.std.get(v as usize).copied().unwrap_or(0) as usize;
                        let (bg, ag) = (g(s[2]), g(s[3]));
                        for (g, dx, dy) in [(bg, 0., 0.), (ag, s[0], s[1])] {
                            if let Some(r) = self.f.chars.get(g).filter(|_| g > 0) {
                                if self.open {
                                    self.o.push(Seg::Z);
                                }
                                self.open = false;
                                self.x = dx;
                                self.y = dy;
                                self.hints = 0;
                                self.first = true;
                                self.st.clear();
                                let f = self.f;
                                self.run(&f.b[r.clone()], depth + 6);
                            }
                        }
                    }
                    return true;
                }
                12 => {
                    let k = b.get(i).copied().unwrap_or(0);
                    i += 1;
                    self.esc(k);
                }
                _ => self.st.clear(),
            }
        }
        false
    }
    fn esc(&mut self, k: u8) {
        match k {
            34..=37 => {
                let s = std::mem::take(&mut self.st);
                match k {
                    35 if s.len() >= 12 => {
                        self.cv(s[0], s[1], s[2], s[3], s[4], s[5]);
                        self.cv(s[6], s[7], s[8], s[9], s[10], s[11]);
                    }
                    34 if s.len() >= 7 => {
                        self.cv(s[0], 0., s[1], s[2], s[3], 0.);
                        self.cv(s[4], 0., s[5], -s[2], s[6], 0.);
                    }
                    36 if s.len() >= 9 => {
                        self.cv(s[0], s[1], s[2], s[3], s[4], 0.);
                        self.cv(s[5], 0., s[6], s[7], s[8], -(s[1] + s[3] + s[7]));
                    }
                    37 if s.len() >= 11 => {
                        let (dx, dy) = (s[0] + s[2] + s[4] + s[6] + s[8], s[1] + s[3] + s[5] + s[7] + s[9]);
                        self.cv(s[0], s[1], s[2], s[3], s[4], s[5]);
                        if dx.abs() > dy.abs() { self.cv(s[6], s[7], s[8], s[9], s[10], -dy) } else { self.cv(s[6], s[7], s[8], s[9], -dx, s[10]) }
                    }
                    _ => {}
                }
            }
            _ => {
                let mut pop = || self.st.pop().unwrap_or(0.);
                let r = match k {
                    3 => { let (b, a) = (pop(), pop()); (a != 0. && b != 0.) as u8 as f64 }
                    4 => { let (b, a) = (pop(), pop()); (a != 0. || b != 0.) as u8 as f64 }
                    5 => (pop() == 0.) as u8 as f64,
                    9 => pop().abs(),
                    10 => { let (b, a) = (pop(), pop()); a + b }
                    11 => { let (b, a) = (pop(), pop()); a - b }
                    12 => { let (b, a) = (pop(), pop()); if b != 0. { a / b } else { 0. } }
                    14 => -pop(),
                    15 => { let (b, a) = (pop(), pop()); (a == b) as u8 as f64 }
                    18 => { pop(); return }
                    20 => { let (i, v) = (pop(), pop()); if let Some(t) = self.tr.get_mut(i as usize) { *t = v } return }
                    21 => { let i = pop(); self.tr.get(i as usize).copied().unwrap_or(0.) }
                    22 => { let (v2, v1, s2, s1) = (pop(), pop(), pop(), pop()); if v1 <= v2 { s1 } else { s2 } }
                    23 => 0.5,
                    24 => { let (b, a) = (pop(), pop()); a * b }
                    26 => pop().max(0.).sqrt(),
                    27 => { let a = pop(); self.st.push(a); a }
                    28 => { let (b, a) = (pop(), pop()); self.st.push(b); a }
                    29 => { let i = pop().max(0.) as usize; let n = self.st.len(); if i < n { self.st[n - 1 - i] } else { 0. } }
                    30 => {
                        let (j, n) = (pop() as i64, pop() as usize);
                        let l = self.st.len();
                        if n > 0 && n <= l { self.st[l - n..].rotate_right(j.rem_euclid(n as i64) as usize) }
                        return;
                    }
                    _ => { self.st.clear(); return }
                };
                self.st.push(r);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Con la codificación de expertos de la norma, cada código da su letra: el 33 es `exclamsmall`.
    #[test]
    fn codificacion_de_expertos() {
        let mut b = vec![1, 0, 4, 1, 0, 1, 1, 1, 2, b'A'];
        // Juego de caracteres 1, codificación 1 y los contornos en el byte 27.
        b.extend([0, 1, 1, 1, 9, 0x8c, 15, 0x8c, 16, 0x1c, 0, 27, 17]);
        b.extend([0, 0, 0, 0]);
        b.extend([0, 3, 1, 1, 2, 3, 4, 14, 14, 14]);
        let f = Cff::parse(b).unwrap();
        assert_eq!((f.names["space"], f.names["exclamsmall"]), (1, 2));
        assert_eq!((f.enc[32], f.enc[33], f.enc[34]), (1, 2, 0));
        let t = enc::t();
        assert_eq!((t.expenc[0x61], t.expenc[0x57], t.macexp[0x61], t.macexp[0x57]), ("Asmall", "fi", "Asmall", "fi"));
        // Las dos usan solo letras del juego de expertos.
        assert!(t.expenc.iter().chain(&t.macexp).all(|n| n.is_empty() || t.expert.contains(n)));
        assert!([&t.expenc, &t.macexp].iter().all(|e| e.iter().filter(|n| !n.is_empty()).count() == 165));
    }
}
