//! CMaps incrustados, predefinidos y ToUnicode.
use crate::doc::Doc;
use crate::obj::*;
use std::cell::RefCell;
use std::rc::Rc;

#[derive(Default, Clone)]
pub struct CMap {
    /// (bytes, desde, hasta)
    space: Vec<(u8, u32, u32)>,
    ranges: Vec<(u32, u32, u32)>,
    one: HashMap<u32, u32>,
    bf: HashMap<u32, String>,
    bfr: Vec<(u32, u32, Vec<u16>)>,
    pub vertical: bool,
    identity: bool,
    /// Los códigos ya son Unicode (CMaps "Uni…").
    pub unicode: bool,
    /// Es uno de los que define la norma: da los CID de los juegos de Adobe.
    pub known: bool,
}

fn code(s: &[u8]) -> u32 {
    s.iter().fold(0, |a, &b| a << 8 | b as u32)
}
fn u16s(s: &[u8]) -> Vec<u16> {
    if s.len() == 1 {
        return vec![s[0] as u16];
    }
    s.chunks_exact(2).map(|c| (c[0] as u16) << 8 | c[1] as u16).collect()
}

type Ranges = Vec<(u32, u32, u32)>;
/// Un CMap de los que define la norma, por su nombre.
fn predefined(n: &str) -> Option<Rc<CMap>> {
    static ALL: &[u8] = include_bytes!("../data/cmaps.bin");
    thread_local!(static CACHE: RefCell<HashMap<usize, Rc<CMap>>> = Default::default());
    let int = |p: usize, k: usize| ALL[p..p + k].iter().fold(0, |a, v| a << 8 | *v as usize);
    // Por CMap: nombre, del que parte, espacios de códigos y dónde están sus tramos.
    let (mut p, mut at, mut list) = (1, 0, vec![]);
    for _ in 0..ALL[0] {
        let l = ALL[p] as usize;
        let (name, q) = (&ALL[p + 1..p + 1 + l], p + 1 + l);
        let space: Vec<_> = (0..ALL[q + 1] as usize).map(|i| q + 2 + i * 9).map(|q| (ALL[q], int(q + 1, 4) as u32, int(q + 5, 4) as u32)).collect();
        p = q + 6 + space.len() * 9;
        let len = int(p - 4, 4);
        list.push((name, ALL[q] as usize, space, at, len));
        at += len;
    }
    let i = list.iter().position(|e| e.0 == n.as_bytes())?;
    if let Some(m) = CACHE.with(|c| c.borrow().get(&i).cloned()) {
        return Some(m);
    }
    // Los tramos propios mandan sobre los del CMap del que parte.
    let (mut ranges, mut k): (Ranges, usize) = (vec![], i);
    while let Some((_, base, _, at, len)) = list.get(k) {
        let own = spans(&crate::filter::inflate(&ALL[p + at..p + at + len]));
        ranges = if ranges.is_empty() { own } else { over(&own, &ranges) };
        k = *base;
    }
    let m = Rc::new(CMap { ranges, space: std::mem::take(&mut list[i].2), vertical: n.ends_with('V'), unicode: n.starts_with("Uni"), known: true, ..Default::default() });
    CACHE.with(|c| c.borrow_mut().insert(i, m.clone()));
    Some(m)
}
fn spans(b: &[u8]) -> Ranges {
    let (mut p, mut code, mut cid, mut o) = (0, 0i64, 0i64, vec![]);
    let mut int = || {
        let (mut v, mut s) = (0i64, 0);
        while let Some(c) = b.get(p) {
            p += 1;
            v |= (*c as i64 & 127) << s;
            s += 7;
            if *c < 128 {
                return Some(if v & 1 == 0 { v / 2 } else { -(v + 1) / 2 });
            }
        }
        None
    };
    while let (Some(a), Some(n), Some(c)) = (int(), int(), int()) {
        o.push(((code + a) as u32, (code + a + n) as u32, (cid + c) as u32));
        (code, cid) = (code + a + n, cid + c + n);
    }
    o
}
/// `low` con `top` por encima; los dos van en orden y sin solaparse.
fn over(low: &Ranges, top: &Ranges) -> Ranges {
    let mut o = top.clone();
    for &(mut a, b, c) in low {
        let from = a;
        for t in &top[top.partition_point(|t| t.1 < a)..] {
            if t.0 > b {
                break;
            }
            if t.0 > a {
                o.push((a, t.0 - 1, c + a - from));
            }
            a = t.1.saturating_add(1);
        }
        if a <= b {
            o.push((a, b, c + a - from));
        }
    }
    o.sort_unstable();
    o
}
/// Carácter de cada CID en un juego de Adobe ("Japan1", "GB1", "CNS1" o "Korea1").
pub fn collection(order: &str) -> Option<Rc<HashMap<u32, u32>>> {
    thread_local!(static CACHE: RefCell<HashMap<&'static str, Rc<HashMap<u32, u32>>>> = Default::default());
    // Con las letras latinas de media anchura, que no salen en el CMap.
    let (key, name, half) = match order {
        "Japan1" => ("Japan1", "UniJIS-UTF16-H", 231),
        "GB1" => ("GB1", "UniGB-UTF16-H", 814),
        "CNS1" => ("CNS1", "UniCNS-UTF16-H", 13648),
        "Korea1" => ("Korea1", "UniKS-UTF16-H", 8094),
        _ => return None,
    };
    if let Some(m) = CACHE.with(|c| c.borrow().get(key).cloned()) {
        return Some(m);
    }
    let mut m = HashMap::default();
    // Los radicales repiten ideogramas: esos, al final.
    let radical = |u: &u32| (0x2e80..0x2fe0).contains(u) || (0xf900..0xfb00).contains(u);
    let all = || predefined(name).into_iter().flat_map(|c| c.ranges.clone()).flat_map(|(a, b, c)| (a..=b).map(move |u| (u, c + u - a)));
    for (u, c) in all().filter(|x| !radical(&x.0)).chain(all().filter(|x| radical(&x.0))).chain((0x20..0x7f).map(|u| (u, half + u - 0x20))) {
        m.entry(c).or_insert(u);
    }
    let m = Rc::new(m);
    CACHE.with(|c| c.borrow_mut().insert(key, m.clone()));
    Some(m)
}

impl CMap {
    pub fn load(doc: &Doc, o: &Obj) -> CMap {
        Self::load_d(doc, o, 0)
    }
    fn load_d(doc: &Doc, o: &Obj, depth: u32) -> CMap {
        match o {
            Obj::Name(n) => Self::named(n),
            Obj::Stream(s) => {
                let b = doc.data(s);
                let base = doc.get(&s.dict, "UseCMap");
                let mut m = if base.is_null() || depth > 5 { CMap::default() } else { Self::load_d(doc, &base, depth + 1) };
                m.parse(&b);
                if let Some(w) = doc.get(&s.dict, "WMode").int() {
                    m.vertical = w == 1;
                }
                m
            }
            _ => CMap::default(),
        }
    }
    fn named(n: &str) -> CMap {
        if let Some(m) = predefined(n) {
            return (*m).clone();
        }
        CMap {
            vertical: n.ends_with("-V") || n == "V",
            unicode: n.starts_with("Uni"),
            identity: true,
            space: vec![(2, 0, 0xffff)],
            ..Default::default()
        }
    }
    fn parse(&mut self, b: &[u8]) {
        let mut l = Lexer::new(b, 0);
        l.content = true;
        let mut st: Vec<Obj> = vec![];
        while let Some(o) = l.obj() {
            let Some(op) = o.op() else {
                st.push(o);
                continue;
            };
            let s = |i: usize| st.get(i).and_then(|o| o.str());
            match op {
                b"endcodes" => {
                    for c in st.chunks_exact(2) {
                        if let (Some(a), Some(b)) = (c[0].str(), c[1].str()) {
                            self.space.push((a.len() as u8, code(a), code(b)));
                        }
                    }
                    self.identity = false;
                }
                b"usecmap" => {
                    if let Some(n) = st.last().and_then(|o| o.name()) {
                        let v = self.vertical;
                        *self = Self::named(n);
                        self.vertical |= v;
                    }
                }
                b"endcidra" | b"endnotde" => {
                    for c in st.chunks_exact(3) {
                        if let (Some(a), Some(b), Some(v)) = (c[0].str(), c[1].str(), c[2].int()) {
                            self.ranges.push((code(a), code(b), v as u32));
                        }
                    }
                }
                b"endcidch" => {
                    for c in st.chunks_exact(2) {
                        if let (Some(a), Some(v)) = (c[0].str(), c[1].int()) {
                            self.one.insert(code(a), v as u32);
                        }
                    }
                }
                b"endbfcha" => {
                    for i in (0..st.len()).step_by(2) {
                        if let (Some(a), Some(v)) = (s(i), s(i + 1)) {
                            self.bf.insert(code(a), String::from_utf16_lossy(&u16s(v)));
                        }
                    }
                }
                b"endbfran" => {
                    for c in st.chunks_exact(3) {
                        let (Some(a), Some(b)) = (c[0].str(), c[1].str()) else { continue };
                        let (a, b) = (code(a), code(b));
                        match &c[2] {
                            Obj::Str(v) => self.bfr.push((a, b, u16s(v))),
                            Obj::Arr(v) => {
                                for (i, x) in v.iter().enumerate() {
                                    if let Some(x) = x.str() {
                                        self.bf.insert(a + i as u32, String::from_utf16_lossy(&u16s(x)));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                }
                b"def" => {
                    if let [.., Obj::Name(n), Obj::Int(v)] = &st[..] {
                        if &**n == "WMode" {
                            self.vertical = *v == 1;
                        }
                    }
                }
                _ => {}
            }
            st.clear();
        }
        self.ranges.sort_unstable();
    }
    /// Siguiente código de la cadena: (código, bytes consumidos).
    pub fn next(&self, s: &[u8]) -> (u32, usize) {
        if self.space.is_empty() {
            let n = s.len().min(2);
            return (code(&s[..n]), n);
        }
        let mut min = 4;
        for n in 1..=s.len().min(4) {
            let c = code(&s[..n]);
            for &(l, a, b) in &self.space {
                min = min.min(l as usize);
                if l as usize == n && (0..n).all(|i| {
                    let sh = 8 * i;
                    (a >> sh & 255..=b >> sh & 255).contains(&(c >> sh & 255))
                }) {
                    // Un par UTF-16 es un solo carácter.
                    let pair = self.unicode && n == 4;
                    return (if pair { 0x10000 + ((c >> 16 & 0x3ff) << 10 | c & 0x3ff) } else { c }, n);
                }
            }
        }
        let n = min.min(s.len()).max(1);
        (code(&s[..n]), n)
    }
    pub fn cid(&self, c: u32) -> u32 {
        if let Some(v) = self.one.get(&c) {
            return *v;
        }
        let i = self.ranges.partition_point(|r| r.0 <= c);
        for r in self.ranges[..i].iter().rev().take(4) {
            if c <= r.1 {
                return r.2 + c - r.0;
            }
        }
        if self.known {
            // Fuera del juego de Adobe: que no se confunda con otro CID.
            return c | 1 << 24;
        }
        if self.identity || (self.ranges.is_empty() && self.one.is_empty()) { c } else { 0 }
    }
    pub fn uni(&self, c: u32) -> Option<String> {
        if let Some(s) = self.bf.get(&c) {
            return Some(s.clone());
        }
        for (a, b, v) in &self.bfr {
            if c >= *a && c <= *b {
                let mut v = v.clone();
                let last = v.last_mut()?;
                *last = last.wrapping_add((c - a) as u16);
                return Some(String::from_utf16_lossy(&v));
            }
        }
        None
    }
    /// Para codificar: algunos generadores escriben los CID con las órdenes de Unicode (`bfchar`, `bfrange`).
    pub fn encoding(doc: &Doc, o: &Obj) -> CMap {
        let mut m = Self::load(doc, o);
        if !m.known && !m.identity && m.ranges.is_empty() && m.one.is_empty() {
            m.one = m.bf.iter().filter_map(|(c, s)| Some((*c, s.encode_utf16().next()? as u32))).collect();
            m.ranges = m.bfr.iter().filter_map(|(a, b, v)| Some((*a, *b, *v.last()? as u32))).collect();
            m.ranges.sort_unstable();
        }
        m
    }
    pub fn has_uni(&self) -> bool {
        !self.bf.is_empty() || !self.bfr.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Códigos y CID tomados de los CMaps de Adobe.
    #[test]
    fn predefinidos() {
        let run = |n: &str, s: &[u8]| {
            let m = CMap::named(n);
            let (c, k) = m.next(s);
            (m.cid(c), k)
        };
        for (n, s, want) in [
            ("UniJIS-UTF16-H", &[0x30, 0x42][..], (843, 2)),
            ("UniJIS-UTF16-H", &[0, b'A'], (34, 2)),
            ("UniJIS-UTF16-H", &[0xd8, 0x40, 0xdc, 0x0b], (13839, 4)),
            ("UniJIS-UCS2-HW-H", &[0, b'A'], (264, 2)),
            ("90ms-RKSJ-H", b"A", (264, 1)),
            ("90msp-RKSJ-H", b"A", (34, 1)),
            ("90ms-RKSJ-H", &[0x82, 0xa0], (843, 2)),
            ("90ms-RKSJ-V", &[0x81, 0x41], (7887, 2)),
            ("90ms-RKSJ-V", &[0x82, 0xa0], (843, 2)),
            ("H", &[0x24, 0x22], (843, 2)),
            ("GBK-EUC-H", &[0xd2, 0xbb], (4162, 2)),
            ("ETen-B5-H", &[0xa4, 0x40], (595, 2)),
            ("KSCms-UHC-H", &[0xb0, 0xa1], (1086, 2)),
            ("Identity-H", &[1, 2], (258, 2)),
        ] {
            assert_eq!(run(n, s), want, "{n} {s:x?}");
        }
        assert!(CMap::named("90ms-RKSJ-V").vertical && CMap::named("V").vertical);
        for (o, c, u) in [("Japan1", 1200, '一'), ("Japan1", 264, 'A'), ("Korea1", 1086, '가'), ("GB1", 4162, '一'), ("CNS1", 595, '一')] {
            assert_eq!(collection(o).unwrap().get(&c), Some(&(u as u32)));
        }
    }
}
