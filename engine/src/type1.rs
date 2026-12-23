//! Fuentes Type 1 clásicas: eexec, subrutinas y charstrings.
use crate::doc::find;
use crate::enc;
use crate::obj::{hexv, is_ws, Lexer, Obj};
use crate::raster::{Path, Seg};
use std::collections::HashMap;

pub struct Type1 {
    pub matrix: [f64; 6],
    pub enc: Vec<String>,
    pub chars: HashMap<String, Vec<u8>>,
    subrs: Vec<Vec<u8>>,
}

fn decrypt(b: &[u8], mut r: u16, skip: usize) -> Vec<u8> {
    let mut o = Vec::with_capacity(b.len());
    for &c in b {
        o.push(c ^ (r >> 8) as u8);
        r = (c as u16).wrapping_add(r).wrapping_mul(52845).wrapping_add(22719);
    }
    o.drain(..skip.min(o.len()));
    o
}

impl Type1 {
    pub fn parse(b: &[u8]) -> Option<Type1> {
        // Quitar cabeceras de segmento PFB.
        let mut buf = vec![];
        let b = if b.first() == Some(&0x80) {
            let mut p = 0;
            while p + 6 <= b.len() && b[p] == 0x80 && b[p + 1] != 3 {
                let n = u32::from_le_bytes(b[p + 2..p + 6].try_into().unwrap()) as usize;
                let e = (p + 6).saturating_add(n).min(b.len());
                buf.extend(&b[p + 6..e]);
                p = e;
            }
            &buf[..]
        } else {
            b
        };
        let ee = find(b, b"eexec");
        let clear = &b[..ee.unwrap_or(b.len())];
        let mut matrix = [0.001, 0., 0., 0.001, 0., 0.];
        if let Some(p) = find(clear, b"/FontMatrix") {
            let mut l = Lexer::new(clear, p + 11);
            l.skip_ws();
            if let Some(Obj::Arr(a)) = l.obj() {
                let v: Vec<f64> = a.iter().filter_map(|o| o.num()).collect();
                if v.len() == 6 && v[0] != 0. {
                    matrix.copy_from_slice(&v);
                }
            }
        }
        let mut en: Vec<String> = vec![String::new(); 256];
        match find(clear, b"/Encoding") {
            Some(p) if find(&clear[p..(p + 40).min(clear.len())], b"StandardEncoding").is_none() => {
                let mut l = Lexer::new(clear, p + 9);
                l.content = true;
                let mut last = [None, None];
                while let Some(o) = l.obj() {
                    if o.op().is_some_and(|k| k == b"def" || k == b"readonly") && last[1].is_none() {
                        break;
                    }
                    if let (Some(Obj::Int(i)), Some(n)) = (&last[1], o.name()) {
                        if (0..256).contains(i) && matches!(last[0], Some(Obj::Op(..))) {
                            en[*i as usize] = n.to_string();
                        }
                    }
                    if o.op().is_some_and(|k| k == b"def") {
                        break;
                    }
                    last = [last[1].take(), Some(o)];
                }
            }
            _ => en = enc::t().std.iter().map(|s| s.to_string()).collect(),
        }
        let priv_ = if let Some(e) = ee {
            let mut p = e + 5;
            while p < b.len() && is_ws(b[p]) {
                p += 1;
            }
            let d = &b[p..];
            if d.len() >= 4 && d[..4].iter().all(|&c| hexv(c).is_some()) {
                let h: Vec<u8> = d.iter().filter_map(|&c| hexv(c)).collect();
                let v: Vec<u8> = h.chunks_exact(2).map(|c| c[0] * 16 + c[1]).collect();
                decrypt(&v, 55665, 4)
            } else {
                decrypt(d, 55665, 4)
            }
        } else {
            b.to_vec()
        };
        let d = &priv_[..];
        let leniv = find(d, b"/lenIV").and_then(|p| Lexer::new(d, p + 6).obj()).and_then(|o| o.int()).unwrap_or(4);
        let dec = |c: &[u8]| if leniv < 0 { c.to_vec() } else { decrypt(c, 4330, leniv as usize) };
        // "n RD <bytes>": tras el número, un token y exactamente un espacio.
        let bin = |p: usize| -> Option<(Vec<u8>, usize)> {
            let mut l = Lexer::new(d, p);
            let n = l.uint()? as usize;
            l.skip_ws();
            while l.p < d.len() && !is_ws(d[l.p]) {
                l.p += 1;
            }
            let s = l.p + 1;
            Some((d.get(s..s.checked_add(n)?)?.to_vec(), s + n))
        };
        let cp = find(d, b"/CharStrings").unwrap_or(d.len());
        let mut subrs = vec![];
        if let Some(mut p) = find(d, b"/Subrs") {
            while let Some(i) = find(&d[p..], b"dup") {
                // Un "dup" lejano ya no pertenece a /Subrs.
                if p + i > cp && find(d, b"/Subrs").unwrap() < cp || i > 200 && !subrs.is_empty() {
                    break;
                }
                let mut l = Lexer::new(d, p + i + 3);
                let Some(k) = l.uint() else {
                    p += i + 3;
                    continue;
                };
                let Some((c, e)) = bin(l.p) else { break };
                if k > 65535 {
                    break;
                }
                if subrs.len() <= k as usize {
                    subrs.resize(k as usize + 1, vec![]);
                }
                // Con dos juegos (alta y baja resolución) vale el primero.
                if subrs[k as usize].is_empty() {
                    subrs[k as usize] = dec(&c);
                }
                p = e;
            }
        }
        let mut chars = HashMap::new();
        let mut p = (cp + 12).min(d.len());
        while p < d.len() {
            match d[p] {
                b'/' => {
                    let mut l = Lexer::new(d, p);
                    let n = l.name();
                    match bin(l.p) {
                        Some((c, e)) => {
                            chars.entry(n.to_string()).or_insert_with(|| dec(&c));
                            p = e;
                        }
                        None => p = l.p,
                    }
                }
                b'e' if d[p..].starts_with(b"end") && !chars.is_empty() => break,
                _ => p += 1,
            }
        }
        if chars.is_empty() {
            return None;
        }
        Some(Type1 { matrix, enc: en, chars, subrs })
    }
    pub fn glyph(&self, n: &str) -> Option<(Path, f64)> {
        let c = self.chars.get(n)?;
        let mut r = T1 { f: self, st: vec![], ps: vec![], x: 0., y: 0., w: 0., o: vec![], open: false, flex: None, steps: 0, sbx: 0. };
        r.run(c, 0);
        if r.open {
            r.o.push(Seg::Z);
        }
        Some((r.o, r.w))
    }
}

struct T1<'a> {
    f: &'a Type1,
    st: Vec<f64>,
    ps: Vec<f64>,
    x: f64,
    y: f64,
    w: f64,
    o: Path,
    open: bool,
    flex: Option<Vec<(f64, f64)>>,
    steps: u32,
    sbx: f64,
}
impl T1<'_> {
    fn mv(&mut self, dx: f64, dy: f64) {
        self.x += dx;
        self.y += dy;
        if let Some(f) = &mut self.flex {
            f.push((self.x, self.y));
            return;
        }
        if self.open {
            self.o.push(Seg::Z);
        }
        self.open = true;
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
    fn run(&mut self, b: &[u8], depth: u32) -> bool {
        let mut i = 0;
        while i < b.len() {
            self.steps += 1;
            if self.steps > 100_000 {
                return true;
            }
            let c = b[i];
            i += 1;
            match c {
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
                    let v = b.get(i..i + 4).map_or(0, |b| i32::from_be_bytes(b.try_into().unwrap()));
                    self.st.push(v as f64);
                    i += 4;
                }
                10 => {
                    let k = self.st.pop().unwrap_or(-1.);
                    if depth < 12 && k >= 0. {
                        if let Some(s) = self.f.subrs.get(k as usize) {
                            if self.run(s, depth + 1) {
                                return true;
                            }
                        }
                    }
                }
                11 => return false,
                14 => return true,
                12 => {
                    let k = b.get(i).copied().unwrap_or(0);
                    i += 1;
                    match k {
                        12 => {
                            let (b, a) = (self.st.pop().unwrap_or(1.), self.st.pop().unwrap_or(0.));
                            self.st.push(if b != 0. { a / b } else { 0. });
                        }
                        16 => self.other(),
                        17 => {
                            let v = self.ps.pop().unwrap_or(0.);
                            self.st.push(v);
                        }
                        6 => {
                            let s = std::mem::take(&mut self.st);
                            if s.len() >= 5 && depth < 12 {
                                let t = enc::t();
                                let (w, sbx) = (self.w, self.sbx);
                                let (bn, an) = (t.std[s[3] as usize & 255], t.std[s[4] as usize & 255]);
                                for (n, dx, dy) in [(bn, 0., 0.), (an, sbx - s[0] + s[1], s[2])] {
                                    if let Some((p, _)) = (depth < 6).then(|| self.f.chars.get(n)).flatten().map(|c| {
                                        let mut r = T1 { f: self.f, st: vec![], ps: vec![], x: 0., y: 0., w: 0., o: vec![], open: false, flex: None, steps: 0, sbx: 0. };
                                        r.run(c, depth + 6);
                                        if r.open {
                                            r.o.push(Seg::Z);
                                        }
                                        (r.o, r.w)
                                    }) {
                                        self.o.extend(p.iter().map(|g| match *g {
                                            Seg::M(x, y) => Seg::M(x + dx, y + dy),
                                            Seg::L(x, y) => Seg::L(x + dx, y + dy),
                                            Seg::C(a, b, c, d, e, f) => Seg::C(a + dx, b + dy, c + dx, d + dy, e + dx, f + dy),
                                            // Los contornos de letra no llevan rectángulos.
                        Seg::Z | Seg::R(..) => Seg::Z,
                                        }));
                                    }
                                }
                                self.w = w;
                            }
                            return true;
                        }
                        7 => {
                            if self.st.len() >= 4 {
                                self.x = self.st[0];
                                self.y = self.st[1];
                                self.sbx = self.st[0];
                                self.w = self.st[2];
                            }
                            self.st.clear();
                        }
                        33 => {
                            if self.st.len() >= 2 {
                                self.x = self.st[0];
                                self.y = self.st[1];
                            }
                            self.st.clear();
                        }
                        _ => self.st.clear(),
                    }
                }
                _ => {
                    let s = std::mem::take(&mut self.st);
                    // Los argumentos útiles son siempre los últimos.
                    let a = |n: usize| -> [f64; 6] {
                        let mut r = [0.; 6];
                        for k in 0..n {
                            r[k] = (s.len() + k).checked_sub(n).and_then(|i| s.get(i)).copied().unwrap_or(0.);
                        }
                        r
                    };
                    match c {
                        13 if s.len() >= 2 => {
                            self.x = s[0];
                            self.sbx = s[0];
                            self.w = s[1];
                        }
                        21 => self.mv(a(2)[0], a(2)[1]),
                        22 => self.mv(a(1)[0], 0.),
                        4 => self.mv(0., a(1)[0]),
                        5 => self.ln(a(2)[0], a(2)[1]),
                        6 => self.ln(a(1)[0], 0.),
                        7 => self.ln(0., a(1)[0]),
                        8 => {
                            let v = a(6);
                            self.cv(v[0], v[1], v[2], v[3], v[4], v[5]);
                        }
                        30 => {
                            let v = a(4);
                            self.cv(0., v[0], v[1], v[2], v[3], 0.);
                        }
                        31 => {
                            let v = a(4);
                            self.cv(v[0], 0., v[1], v[2], 0., v[3]);
                        }
                        9 => {
                            if self.open {
                                self.o.push(Seg::Z);
                                self.o.push(Seg::M(self.x, self.y));
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        false
    }
    fn other(&mut self) {
        let k = self.st.pop().unwrap_or(0.) as i32;
        let n = (self.st.pop().unwrap_or(0.).max(0.) as usize).min(self.st.len());
        let a = self.st.split_off(self.st.len() - n);
        match k {
            1 => self.flex = Some(vec![]),
            2 => {}
            0 => {
                if let Some(f) = self.flex.take() {
                    if f.len() >= 7 {
                        for q in [&f[1..4], &f[4..7]] {
                            self.o.push(Seg::C(q[0].0, q[0].1, q[1].0, q[1].1, q[2].0, q[2].1));
                        }
                        (self.x, self.y) = f[6];
                    }
                }
                self.ps = vec![self.y, self.x];
            }
            3 => self.ps = vec![3.],
            _ => self.ps = a.into_iter().rev().collect(),
        }
    }
}
