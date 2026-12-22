//! CMaps incrustados, predefinidos y ToUnicode.
use crate::doc::Doc;
use crate::obj::*;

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
    /// Los códigos ya son UTF-16 (CMaps "Uni…").
    pub unicode: bool,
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
                    return (c, n);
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
    pub fn has_uni(&self) -> bool {
        !self.bf.is_empty() || !self.bfr.is_empty()
    }
}
