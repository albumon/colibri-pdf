//! Fuentes PDF: codificación, métricas y acceso unificado a contornos.
use crate::cff::Cff;
use crate::cmap::CMap;
use crate::doc::{find, Doc};
use crate::enc;
use crate::obj::*;
use crate::raster::{Mat, Path};
use crate::truetype::TrueType;
use crate::type1::Type1;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

enum Prog {
    None,
    Cff(Rc<Cff>),
    T1(Type1),
    Tt(TrueType),
}

pub struct Type3 {
    pub procs: Vec<Option<Rc<Stream>>>,
    pub matrix: Mat,
    pub res: Option<Rc<Dict>>,
}

/// Un glifo listo para pintar, en unidades em.
pub enum Glyph {
    Path(Path),
    /// Sin contorno disponible: carácter que debe dibujar el sistema anfitrión.
    Host(char),
}

pub struct Font {
    pub id: u32,
    prog: Prog,
    fallback: bool,
    pub type3: Option<Type3>,
    composite: bool,
    cmap: CMap,
    touni: CMap,
    pub vertical: bool,
    widths: HashMap<u32, f64>,
    dw: f64,
    dw2: (f64, f64),
    w2: HashMap<u32, (f64, f64, f64)>,
    names: Vec<String>,
    cidgid: Option<Vec<u8>>,
    /// Juego de Adobe al que pertenecen los CID.
    order: String,
    tt_enc: (bool, bool),
    pub bold: bool,
    pub italic: bool,
    pub serif: bool,
    pub mono: bool,
    /// Negrita o cursiva sintética sobre la fuente de reserva.
    cache: RefCell<HashMap<u32, Rc<Glyph>>>,
    rev: RefCell<Option<HashMap<u32, u32>>>,
    /// Texto de cada código ya visto.
    letters: RefCell<HashMap<u32, Option<Rc<crate::text::Letter>>>>,
    /// Lo que cubre cada carácter y el mayor de los avances; NaN si aún no se ha mirado.
    inks: RefCell<Vec<f32>>,
    wide: Cell<f64>,
}

pub struct Char {
    pub code: u32,
    pub cid: u32,
    /// Avance en unidades em (horizontal, o vertical si la fuente lo es).
    pub w: f64,
    pub v: (f64, f64),
    pub space: bool,
}

macro_rules! foxit {
    ($n:literal) => {
        include_bytes!(concat!("../data/Foxit", $n, ".cff"))
    };
}
static STD: [&[u8]; 14] = [
    foxit!("Sans"), foxit!("SansBold"), foxit!("SansItalic"), foxit!("SansBoldItalic"),
    foxit!("Serif"), foxit!("SerifBold"), foxit!("SerifItalic"), foxit!("SerifBoldItalic"),
    foxit!("Fixed"), foxit!("FixedBold"), foxit!("FixedItalic"), foxit!("FixedBoldItalic"),
    foxit!("Symbol"), foxit!("Dingbats"),
];
thread_local! {
    static CACHE: RefCell<HashMap<usize, Rc<Cff>>> = Default::default();
}
fn std_font(i: usize) -> Option<Rc<Cff>> {
    if let Some(c) = CACHE.with(|c| c.borrow().get(&i).cloned()) {
        return Some(c);
    }
    let f = Rc::new(Cff::parse(STD[i].to_vec())?);
    CACHE.with(|c| c.borrow_mut().insert(i, f.clone()));
    Some(f)
}

impl Font {
    pub fn load(doc: &Doc, d: &Dict, id: u32) -> Font {
        let sub = doc.get(d, "Subtype");
        let sub = sub.name().unwrap_or("Type1").to_string();
        let composite = sub == "Type0";
        let desc_font = if composite {
            doc.get(d, "DescendantFonts").arr().and_then(|a| a.first().map(|o| doc.resolve(o))).or_else(|| Some(doc.get(d, "DescendantFonts"))).and_then(|o| o.dict().cloned())
        } else {
            None
        }
        .unwrap_or_default();
        let fd = if composite { &*desc_font } else { d };
        let desc = doc.get(fd, "FontDescriptor").dict().cloned().unwrap_or_default();
        let base = doc.get(d, "BaseFont").name().or(doc.get(&desc, "FontName").name()).unwrap_or("").to_string();
        let name = base.split_once('+').filter(|x| x.0.len() == 6).map_or(&base[..], |x| x.1).replace([' ', ','], "-");
        let lname = name.to_lowercase();
        let has = |s: &str| lname.contains(s);
        let flags = doc.get(&desc, "Flags").int().unwrap_or(0);
        let bold = has("bold") || has("black") || has("heavy") || has("demi") || flags >> 18 & 1 == 1 || doc.get(&desc, "FontWeight").num().is_some_and(|w| w >= 600. && w <= 900.);
        let italic = has("italic") || has("oblique") || flags >> 6 & 1 == 1;
        let mono = has("courier") || has("mono") || has("consol") || has("typewriter") || flags & 1 == 1;
        let sans = has("arial") || has("helvet") || has("sans") || has("verdana") || has("calibri") || has("tahoma");
        let serif = !sans && (has("times") || has("serif") || has("georgia") || has("garamond") || has("roman") || has("palat") || has("book") || has("cambria") || flags >> 1 & 1 == 1);
        let mut f = Font {
            id,
            prog: Prog::None,
            fallback: false,
            type3: None,
            composite,
            cmap: CMap::default(),
            touni: CMap::default(),
            vertical: false,
            widths: HashMap::default(),
            dw: 0.,
            dw2: (0.88, -1.),
            w2: HashMap::default(),
            names: vec![String::new(); 256],
            cidgid: None,
            order: String::new(),
            tt_enc: (false, flags & 4 != 0 && flags & 32 == 0),
            bold,
            italic,
            serif,
            mono,
            cache: Default::default(),
            rev: Default::default(),
            letters: Default::default(),
            inks: Default::default(),
            wide: Cell::new(f64::NAN),
        };
        let touni = doc.get(d, "ToUnicode");
        if let Obj::Stream(_) = touni {
            f.touni = CMap::load(doc, &touni);
        }
        // Programa incrustado
        for k in ["FontFile3", "FontFile2", "FontFile"] {
            if let Obj::Stream(s) = doc.get(&desc, k) {
                f.prog = Self::program(doc.data(&s));
                break;
            }
        }
        let mut stdi = None;
        if matches!(f.prog, Prog::None) && sub != "Type3" {
            let st = bold as usize + 2 * italic as usize;
            let i = if has("dingbat") {
                13
            } else if lname.starts_with("symbol") {
                12
            } else if mono {
                8 + st
            } else if serif {
                4 + st
            } else {
                st
            };
            stdi = Some(i);
            f.fallback = true;
            if let Some(c) = std_font(i) {
                f.prog = Prog::Cff(c);
            }
        }
        if composite {
            let e = doc.get(d, "Encoding");
            f.cmap = CMap::encoding(doc, &e);
            // ToUnicode debería ser un flujo, pero hay quien pone el nombre de la identidad: los códigos ya son
            // Unicode. Con la letra incrustada se sabe por ella.
            f.cmap.unicode |= f.fallback && touni.name().is_some_and(|n| n.starts_with("Identity"));
            f.vertical = f.cmap.vertical;
            if let Obj::Stream(s) = doc.get(fd, "CIDToGIDMap") {
                f.cidgid = Some(doc.data(&s));
            }
            f.order = doc.get(fd, "CIDSystemInfo").dict().and_then(|i| doc.get(i, "Ordering").str().map(|s| s.iter().map(|c| *c as char).collect())).unwrap_or_default();
            f.dw = doc.get(fd, "DW").num().unwrap_or(1000.) / 1000.;
            if let Some(a) = doc.get(fd, "W").arr() {
                let a: Vec<Obj> = a.iter().map(|o| doc.resolve(o)).collect();
                let mut i = 0;
                while i + 1 < a.len() {
                    let c = a[i].int().unwrap_or(0) as u32;
                    if let Some(l) = a[i + 1].arr() {
                        for (k, w) in doc.num_arr(l).into_iter().enumerate() {
                            f.widths.insert(c + k as u32, w / 1000.);
                        }
                        i += 2;
                    } else if i + 2 < a.len() {
                        let e = a[i + 1].int().unwrap_or(0) as u32;
                        let w = a[i + 2].num().unwrap_or(0.) / 1000.;
                        for k in c..=e.min(c.saturating_add(65535)) {
                            f.widths.insert(k, w);
                        }
                        i += 3;
                    } else {
                        break;
                    }
                }
            }
            if f.vertical {
                if let Some(v) = doc.nums(fd, "DW2").filter(|v| v.len() == 2) {
                    f.dw2 = (v[0] / 1000., v[1] / 1000.);
                }
                if let Some(a) = doc.get(fd, "W2").arr() {
                    let a: Vec<Obj> = a.iter().map(|o| doc.resolve(o)).collect();
                    let mut i = 0;
                    while i + 1 < a.len() {
                        let c = a[i].int().unwrap_or(0) as u32;
                        if let Some(l) = a[i + 1].arr() {
                            for (k, w) in doc.num_arr(l).chunks_exact(3).enumerate() {
                                f.w2.insert(c + k as u32, (w[0] / 1000., w[1] / 1000., w[2] / 1000.));
                            }
                            i += 2;
                        } else if i + 4 < a.len() {
                            let n = |k: usize| a[i + k].num().unwrap_or(0.) / 1000.;
                            for k in c..=(a[i + 1].int().unwrap_or(0) as u32).min(c.saturating_add(65535)) {
                                f.w2.insert(k, (n(2), n(3), n(4)));
                            }
                            i += 5;
                        } else {
                            break;
                        }
                    }
                }
            }
            return f;
        }
        // ---- Fuentes simples ----
        let t = enc::t();
        let e = doc.get(d, "Encoding");
        let bname = match &e {
            Obj::Name(n) => Some(n.to_string()),
            Obj::Dict(x) => doc.get(x, "BaseEncoding").name().map(|s| s.to_string()),
            _ => None,
        };
        let table = match bname.as_deref() {
            Some("WinAnsiEncoding") => Some(&t.win),
            Some("MacRomanEncoding") => Some(&t.mac),
            Some("StandardEncoding") => Some(&t.std),
            Some("MacExpertEncoding") => Some(&t.macexp),
            _ => None,
        };
        f.tt_enc.0 = table.is_some();
        if let Some(tb) = table.filter(|_| !matches!(stdi, Some(12 | 13))) {
            f.names = tb.iter().map(|s| s.to_string()).collect();
        } else {
            match (&f.prog, stdi) {
                (_, Some(12)) => f.names = t.symbol.iter().map(|s| s.to_string()).collect(),
                (_, Some(13)) => f.names = t.zapf.iter().map(|s| s.to_string()).collect(),
                (Prog::T1(p), _) => f.names = p.enc.clone(),
                (Prog::Cff(c), None) => {
                    let mut g2n: HashMap<u16, &String> = HashMap::default();
                    for (n, g) in &c.names {
                        g2n.insert(*g, n);
                    }
                    for i in 0..256 {
                        if c.enc[i] > 0 {
                            f.names[i] = g2n.get(&c.enc[i]).map(|s| s.to_string()).unwrap_or_default();
                        }
                    }
                }
                (Prog::Tt(_), _) if f.tt_enc.1 => {}
                _ => f.names = t.std.iter().map(|s| s.to_string()).collect(),
            }
        }
        if let Some(df) = e.dict().map(|x| doc.get(x, "Differences")).as_ref().and_then(|o| o.arr()) {
            let mut c = 0usize;
            for o in df.iter() {
                match doc.resolve(o) {
                    Obj::Name(n) => {
                        if c < 256 {
                            f.names[c] = n.to_string();
                        }
                        c += 1;
                    }
                    o => c = o.int().unwrap_or(0).max(0) as usize,
                }
            }
            f.tt_enc.0 = true;
        }
        let k = if sub == "Type3" {
            // En Type 3 los anchos están en el espacio del glifo.
            let m = doc.nums(d, "FontMatrix").filter(|m| m.len() == 6).unwrap_or(vec![0.001, 0., 0., 0.001, 0., 0.]);
            let s = if m[0] != 0. { m[0] } else { m[1] };
            if s != 0. { 1. / s.abs() } else { 1000. }
        } else {
            1000.
        };
        if let Some(w) = doc.nums(d, "Widths") {
            let fc = doc.get(d, "FirstChar").int().unwrap_or(0) as u32;
            for (i, w) in w.iter().enumerate() {
                f.widths.insert(fc.wrapping_add(i as u32), w / k);
            }
            f.dw = doc.get(&desc, "MissingWidth").num().unwrap_or(0.) / k;
        } else if sub != "Type3" {
            // Las 14 estándar pueden omitir /Widths.
            for c in 0..256 {
                if let Some(w) = f.native_width(c) {
                    f.widths.insert(c, w);
                }
            }
        }
        if sub == "Type3" {
            let cp = doc.get(d, "CharProcs").dict().cloned().unwrap_or_default();
            f.type3 = Some(Type3 {
                procs: f.names.iter().map(|n| if n.is_empty() { None } else { doc.get(&cp, n).stream().cloned() }).collect(),
                matrix: Mat::from(&doc.nums(d, "FontMatrix").unwrap_or(vec![0.001, 0., 0., 0.001, 0., 0.])),
                res: doc.get(d, "Resources").dict().cloned(),
            });
        }
        f
    }
    fn program(b: Vec<u8>) -> Prog {
        // El tipo declarado no siempre es cierto: decide la cabecera.
        match b.get(..4) {
            Some(b"OTTO") => TrueType::cff(&b).and_then(Cff::parse).map_or(Prog::None, |c| Prog::Cff(Rc::new(c))),
            Some([0, 1, 0, 0] | b"true" | b"ttcf") => match TrueType::cff(&b).and_then(Cff::parse) {
                Some(c) => Prog::Cff(Rc::new(c)),
                None => TrueType::parse(b).map_or(Prog::None, Prog::Tt),
            },
            Some([0x80, ..] | [b'%', b'!', ..]) => Type1::parse(&b).map_or(Prog::None, Prog::T1),
            _ => {
                if find(&b[..b.len().min(4096)], b"FontName").is_some() || find(&b, b"eexec").is_some() {
                    if let Some(t) = Type1::parse(&b) {
                        return Prog::T1(t);
                    }
                }
                Cff::parse(b).filter(|c| c.count() > 0).map_or(Prog::None, |c| Prog::Cff(Rc::new(c)))
            }
        }
    }
    fn native_width(&self, c: u32) -> Option<f64> {
        match &self.prog {
            Prog::Cff(p) => p.names.get(&self.names[c as usize]).map(|g| p.glyph(*g as usize).2),
            Prog::T1(p) => p.glyph(&self.names[c as usize]).map(|g| g.1 * p.matrix[0]),
            Prog::Tt(p) => p.advance(self.tt_gid(p, c)),
            Prog::None => None,
        }
    }
    /// Recorre una cadena mostrada con Tj.
    pub fn chars(&self, s: &[u8], mut f: impl FnMut(Char)) {
        if !self.composite {
            for &b in s {
                f(Char { code: b as u32, cid: b as u32, w: self.widths.get(&(b as u32)).copied().unwrap_or(self.dw), v: (0., 0.), space: b == 32 });
            }
            return;
        }
        let mut p = 0;
        while p < s.len() {
            let (code, n) = self.cmap.next(&s[p..]);
            p += n;
            let cid = self.cmap.cid(code);
            let w = self.widths.get(&cid).copied().unwrap_or(self.dw);
            let (w, v) = if self.vertical {
                match self.w2.get(&cid) {
                    Some(m) => (m.0, (m.1, m.2)),
                    None => (self.dw2.1, (w / 2., self.dw2.0)),
                }
            } else {
                (w, (0., 0.))
            };
            f(Char { code, cid, w, v, space: n == 1 && code == 32 });
        }
    }
    /// El mayor avance de sus caracteres, en unidades em.
    pub fn widest(&self) -> f64 {
        if self.wide.get().is_nan() {
            self.wide.set(self.widths.values().fold(self.dw.abs(), |a, w| a.max(w.abs())));
        }
        self.wide.get()
    }
    /// Tinta de un carácter: la superficie que cubre, en unidades em. De los que
    /// dibuja el sistema no se sabe, y se les supone la de una letra normal.
    pub fn ink(&self, c: &Char) -> f32 {
        let mut t = self.inks.borrow_mut();
        let i = c.cid.min(0xffff) as usize;
        if t.len() <= i {
            t.resize(i + 1, f32::NAN);
        }
        if t[i].is_nan() {
            t[i] = match &*self.glyph(c) {
                Glyph::Path(p) => crate::raster::area(p).abs() as f32,
                Glyph::Host(_) => 0.3,
            };
        }
        t[i]
    }
    /// Texto limpio de un código, compartido entre apariciones.
    pub fn letter(&self, c: &Char) -> Option<Rc<crate::text::Letter>> {
        if let Some(l) = self.letters.borrow().get(&c.code) {
            return l.clone();
        }
        let l = self.unicode(c).and_then(|s| crate::text::Letter::new(&s)).map(Rc::new);
        self.letters.borrow_mut().insert(c.code, l.clone());
        l
    }
    pub fn unicode(&self, c: &Char) -> Option<String> {
        if let Some(s) = self.touni.uni(c.code) {
            // Algunos generadores mapean todo a U+0000 o a caracteres privados.
            if !s.is_empty() && s != "\0" {
                return Some(s);
            }
        }
        if self.composite {
            if self.cmap.unicode {
                return char::from_u32(c.code).map(|c| c.to_string());
            }
            if !self.touni.has_uni() {
                if let Prog::Tt(t) = &self.prog {
                    let mut r = self.rev.borrow_mut();
                    let r = r.get_or_insert_with(|| {
                        let mut m = HashMap::default();
                        if let Some(cm) = t.uni_cmap() {
                            for u in 32..0xffff {
                                let g = t.lookup(cm, u);
                                if g > 0 {
                                    m.entry(g as u32).or_insert(u);
                                }
                            }
                        }
                        m
                    });
                    if let Some(u) = r.get(&(self.gid_cid(c.cid) as u32)) {
                        return char::from_u32(*u).map(|c| c.to_string());
                    }
                }
                if let Some(m) = crate::cmap::collection(&self.order) {
                    return m.get(&c.cid).and_then(|u| char::from_u32(*u)).map(|c| c.to_string());
                }
                // Sin incrustar ni ToUnicode: los índices de Arial, Times y compañía
                // siguen el orden de TrueType de Microsoft (glifo = ASCII − 29).
                if self.fallback && (3..=97).contains(&c.cid) {
                    return char::from_u32(c.cid + 29).map(|c| c.to_string());
                }
            }
            return None;
        }
        let n = &self.names[c.code as usize & 255];
        if n.is_empty() {
            // Simbólica sin nombres: suponer texto latino si es imprimible.
            return (c.code >= 32 && self.type3.is_none()).then(|| enc::t().win[c.code as usize & 255]).and_then(enc::name_uni).and_then(char::from_u32).map(|c| c.to_string());
        }
        match enc::name_uni(n).and_then(char::from_u32) {
            Some(c) => Some(c.to_string()),
            None => (c.code >= 32 && c.code < 127 && !matches!(self.prog, Prog::Cff(_)) ).then(|| (c.code as u8 as char).to_string()),
        }
    }
    fn gid_cid(&self, cid: u32) -> usize {
        match &self.cidgid {
            Some(m) => m.get(cid as usize * 2..cid as usize * 2 + 2).map_or(0, |b| (b[0] as usize) << 8 | b[1] as usize),
            None => cid as usize,
        }
    }
    fn tt_gid(&self, t: &TrueType, c: u32) -> usize {
        let name = &self.names[c as usize & 255];
        let by_name = || -> usize {
            if name.is_empty() {
                return 0;
            }
            let u = enc::name_uni(name);
            if let (Some(m), Some(u)) = (t.uni_cmap(), u) {
                let g = t.lookup(m, u);
                if g > 0 {
                    return g;
                }
            }
            if let Some(m) = t.cmap(1, 0) {
                if let Some(k) = enc::t().mac.iter().position(|n| n == name) {
                    let g = t.lookup(m, k as u32);
                    if g > 0 {
                        return g;
                    }
                }
            }
            if let Some(g) = t.names.get(name) {
                return *g as usize;
            }
            // Nombres del estilo "g12", "glyph12", "cid_12".
            let d = name.trim_start_matches(|c: char| !c.is_ascii_digit());
            if d.len() < name.len() && name.len() - d.len() <= 5 { d.parse().unwrap_or(0) } else { 0 }
        };
        let by_code = || -> usize {
            if let Some(m) = t.cmap(3, 0) {
                for b in [0, 0xf000, 0xf100, 0xf200] {
                    let g = t.lookup(m, b + c);
                    if g > 0 {
                        return g;
                    }
                }
            }
            if let Some(m) = t.cmap(1, 0) {
                let g = t.lookup(m, c);
                if g > 0 {
                    return g;
                }
            }
            if let Some(m) = t.uni_cmap() {
                let u = enc::name_uni(enc::t().win[c as usize & 255]).unwrap_or(c);
                let g = t.lookup(m, u);
                if g > 0 {
                    return g;
                }
            }
            t.any_cmap().map_or(c as usize, |m| t.lookup(m, c))
        };
        let (has, sym) = self.tt_enc;
        let (a, b): (&dyn Fn() -> usize, &dyn Fn() -> usize) = if has && !(sym && t.cmap(3, 0).is_some()) { (&by_name, &by_code) } else { (&by_code, &by_name) };
        match a() {
            0 => b(),
            g => g,
        }
    }
    pub fn glyph(&self, c: &Char) -> Rc<Glyph> {
        let key = c.cid;
        if let Some(g) = self.cache.borrow().get(&key) {
            return g.clone();
        }
        let g = Rc::new(self.make(c));
        self.cache.borrow_mut().insert(key, g.clone());
        g
    }
    fn make(&self, c: &Char) -> Glyph {
        let empty = Glyph::Path(vec![]);
        let xf = |p: Path, m: [f64; 6]| Glyph::Path(Mat(m).path(p));
        if self.fallback {
            let Prog::Cff(p) = &self.prog else { return empty };
            // Encajar en el ancho declarado si la sustituta es más ancha.
            let fit = |w: f64| if c.w > 0.05 && w > c.w * 1.005 && !self.vertical { c.w / w } else { 1. };
            let mut g = None;
            if !self.composite {
                let n = &self.names[c.code as usize & 255];
                g = p.names.get(n).copied();
            }
            let u = self.unicode(c).and_then(|s| s.chars().next());
            if g.is_none() {
                g = u.and_then(|u| enc::uni_name(u as u32)).and_then(|n| p.names.get(n)).copied();
            }
            let Some(g) = g.filter(|g| *g > 0) else {
                let Some(u) = u.filter(|u| !u.is_whitespace() && !u.is_control()) else { return empty };
                #[cfg(not(target_arch = "wasm32"))]
                if let Some((p, w)) = crate::sys::glyph(u, crate::sys::Style { serif: self.serif, bold: self.bold, italic: self.italic }) {
                    return xf(p, [fit(w), 0., 0., 1., 0., 0.]);
                }
                return Glyph::Host(u);
            };
            let (path, mut m, w) = p.glyph(g as usize);
            m[0] *= fit(w);
            m[2] *= fit(w);
            return xf(path, m);
        }
        match &self.prog {
            Prog::Tt(t) => {
                let g = if self.composite {
                    if self.cidgid.is_none() && self.cmap.unicode {
                        t.uni_cmap().map_or(c.cid as usize, |m| t.lookup(m, c.code))
                    } else {
                        self.gid_cid(c.cid)
                    }
                } else {
                    self.tt_gid(t, c.code)
                };
                Glyph::Path(t.glyph(g))
            }
            Prog::Cff(p) => {
                let g = if self.composite {
                    if self.cidgid.is_some() {
                        self.gid_cid(c.cid)
                    } else if p.is_cid {
                        p.cids.get(&c.cid).copied().unwrap_or(0) as usize
                    } else {
                        c.cid as usize
                    }
                } else {
                    let n = &self.names[c.code as usize & 255];
                    let by = p.names.get(n).copied().filter(|_| !n.is_empty());
                    // Mismo carácter con otro nombre (p. ej. "mu" / "uni00B5").
                    let by = by.or_else(|| enc::name_uni(n).and_then(enc::uni_name).and_then(|n| p.names.get(n)).copied());
                    match by {
                        Some(g) => g as usize,
                        None if p.is_cid => c.code as usize,
                        None => p.enc[c.code as usize & 255] as usize,
                    }
                };
                let (path, m, _) = p.glyph(g);
                xf(path, m)
            }
            Prog::T1(p) => {
                let n = &self.names[c.code as usize & 255];
                let r = p.glyph(n).or_else(|| p.glyph(&p.enc[c.code as usize & 255])).or_else(|| p.glyph(".notdef"));
                r.map_or(empty, |(path, _)| xf(path, p.matrix))
            }
            Prog::None => empty,
        }
    }
}
