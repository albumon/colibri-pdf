//! Documento: tabla xref, carga perezosa de objetos, reparación y árbol de páginas.
use crate::color::Cs;
use crate::crypt::Crypt;
use crate::filter;
use crate::obj::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Origen de bytes. El motor nunca necesita el archivo entero en memoria.
pub trait Source {
    fn len(&self) -> u64;
    fn read(&self, off: u64, buf: &mut [u8]);
}
impl Source for Vec<u8> {
    fn len(&self) -> u64 {
        self.len() as u64
    }
    fn read(&self, off: u64, buf: &mut [u8]) {
        let off = off as usize;
        buf.copy_from_slice(&self[off..off + buf.len()]);
    }
}

/// Tope de flujos de objetos descomprimidos en memoria.
const OBJSTM: usize = if cfg!(target_arch = "wasm32") { 256 << 20 } else { 3 << 30 };
const BLK: u64 = 1 << 16;
const MAX_BLOCKS: usize = 256;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ent {
    None,
    Free,
    Off(u64),
    Stm(u32, u32),
}

pub struct Doc {
    /// Giro extra pedido por quien lee, en grados.
    pub turn: Cell<i32>,
    src: Box<dyn Source>,
    blocks: RefCell<(HashMap<u64, Rc<Vec<u8>>>, std::collections::VecDeque<u64>)>,
    base: Cell<u64>,
    xref: RefCell<Vec<Ent>>,
    cache: RefCell<HashMap<u32, Obj>>,
    loading: RefCell<Vec<u32>>,
    objstm: RefCell<HashMap<u32, Rc<(Vec<u8>, Vec<(u32, usize)>)>>>,
    /// Bytes retenidos en `objstm`.
    held: Cell<usize>,
    pub trailer: RefCell<Rc<Dict>>,
    pub crypt: RefCell<Option<Crypt>>,
    pages: RefCell<Option<Rc<Vec<Obj>>>>,
    /// Hitos en árboles muy hondos, para no bajar siempre desde la raíz.
    marks: RefCell<Vec<Mark>>,
    /// Atributos heredados de la última página encontrada bajando.
    inh: RefCell<Option<(usize, Dict)>>,
    repaired: Cell<bool>,
    pub hidden_oc: RefCell<Vec<u32>>,
    /// Perfiles de color ya leídos, por objeto.
    pub profiles: RefCell<HashMap<u32, std::sync::Arc<Cs>>>,
}

#[derive(Debug, PartialEq)]
pub enum OpenErr {
    NotPdf,
    Password,
    Unsupported,
}

/// Nodo del árbol de páginas al que ya se ha llegado: primera página, cuántas cubre y qué hereda.
#[derive(Clone)]
struct Mark {
    first: usize,
    count: usize,
    node: Obj,
    inh: Dict,
}
const HEREDA: [&str; 4] = ["MediaBox", "CropBox", "Rotate", "Resources"];

enum Way {
    Found(Obj),
    /// Sin encontrar aún: quedan niveles por bajar.
    Far,
    Bad,
}

pub struct Page {
    pub dict: Rc<Dict>,
    pub crop: [f64; 4],
    pub rotate: i32,
    pub unit: f64,
}

impl Doc {
    pub fn open(src: Box<dyn Source>, pw: &[u8]) -> Result<Doc, OpenErr> {
        let d = Doc {
            turn: Cell::new(0),
            src,
            blocks: Default::default(),
            base: Cell::new(0),
            xref: Default::default(),
            cache: Default::default(),
            loading: Default::default(),
            objstm: Default::default(),
            held: Cell::new(0),
            trailer: Default::default(),
            crypt: Default::default(),
            pages: Default::default(),
            marks: Default::default(),
            inh: Default::default(),
            repaired: Cell::new(false),
            hidden_oc: Default::default(),
            profiles: Default::default(),
        };
        if d.src.len() < 20 {
            return Err(OpenErr::NotPdf);
        }
        let head = d.bytes(0, 1024);
        if let Some(p) = find(&head, b"%PDF-") {
            d.base.set(p as u64);
        }
        if !d.load_xref() {
            d.repair();
        }
        d.setup_crypt(pw)?;
        if d.page_count() == 0 || d.page(0).is_none() {
            if !d.repaired.get() {
                d.repair();
                d.setup_crypt(pw)?;
            }
            if d.page_count() == 0 {
                return Err(OpenErr::NotPdf);
            }
        }
        d.setup_oc();
        Ok(d)
    }
    fn setup_crypt(&self, pw: &[u8]) -> Result<(), OpenErr> {
        *self.crypt.borrow_mut() = None;
        let t = self.trailer.borrow().clone();
        let Some(e) = t.get("Encrypt") else { return Ok(()) };
        let e = self.resolve(e);
        let Some(ed) = e.dict() else { return Ok(()) };
        // Solo lo que hace falta: cualquier valor puede ser indirecto y un archivo hostil los encadena a miles.
        let flat = |d: &Dict, keys: &[&str]| Dict(keys.iter().filter_map(|k| Some(((*k).into(), self.resolve(d.get(k)?)))).collect());
        let src = ed;
        let mut ed = flat(src, &["Filter", "V", "R", "Length", "P", "O", "U", "OE", "UE", "EncryptMetadata", "StmF", "StrF"]);
        let used: Vec<String> = ["StmF", "StrF"].iter().filter_map(|k| ed.get(k)?.name().map(Into::into)).collect();
        if let Some(cf) = src.get("CF").map(|o| self.resolve(o)).as_ref().and_then(|o| o.dict()) {
            let one = |k: &String| Some((k.as_str().into(), Obj::Dict(Rc::new(flat(self.resolve(cf.get(k)?).dict()?, &["CFM"])))));
            ed.0.push(("CF".into(), Obj::Dict(Rc::new(Dict(used.iter().filter_map(one).collect())))));
        }
        let id = self.get(&t, "ID").arr().and_then(|a| a.first().map(|o| self.resolve(o)));
        let id0 = id.as_ref().and_then(|o| o.str()).unwrap_or(&[]).to_vec();
        match Crypt::new(&ed, &id0, pw) {
            Ok(Some(c)) => {
                self.cache.borrow_mut().clear();
                self.objstm.borrow_mut().clear();
                if let Some(Obj::Ref(n, _)) = t.get("Encrypt") {
                    self.cache.borrow_mut().insert(*n, e.clone());
                }
                *self.crypt.borrow_mut() = Some(c);
                Ok(())
            }
            // Sólo los adjuntos van cifrados: el documento se lee sin clave.
            Ok(None) if ed.get("V").and_then(|v| v.int()).is_some_and(|v| v >= 4) && ["StmF", "StrF"].iter().all(|k| ed.get(k).is_none_or(|o| o.is_name("Identity"))) => Ok(()),
            Ok(None) => Err(OpenErr::Password),
            Err(()) => Err(OpenErr::Unsupported),
        }
    }

    // ---------- Lectura ----------
    fn block(&self, i: u64) -> Rc<Vec<u8>> {
        if let Some(b) = self.blocks.borrow().0.get(&i) {
            return b.clone();
        }
        let off = i * BLK;
        let n = BLK.min(self.src.len().saturating_sub(off)) as usize;
        let mut v = vec![0; n];
        if n > 0 {
            self.src.read(off, &mut v);
        }
        let b = Rc::new(v);
        let mut c = self.blocks.borrow_mut();
        if c.1.len() >= MAX_BLOCKS {
            let old = c.1.pop_front().unwrap();
            c.0.remove(&old);
        }
        c.1.push_back(i);
        c.0.insert(i, b.clone());
        b
    }
    pub fn size(&self) -> u64 {
        self.src.len()
    }
    pub fn bytes(&self, off: u64, len: usize) -> Vec<u8> {
        let len = (len as u64).min(self.src.len().saturating_sub(off)) as usize;
        if len as u64 > BLK * 4 {
            let mut v = vec![0; len];
            self.src.read(off, &mut v);
            return v;
        }
        let mut v = Vec::with_capacity(len);
        while v.len() < len {
            let p = off + v.len() as u64;
            let b = self.block(p / BLK);
            let s = (p % BLK) as usize;
            let e = b.len().min(s + len - v.len());
            v.extend_from_slice(&b[s..e]);
        }
        v
    }
    /// Lee "n g obj ..." en `off`, ampliando la ventana según haga falta.
    fn read_ind(&self, off: u64) -> Option<(u32, u16, Obj)> {
        let mut win = 512usize;
        loop {
            let b = self.bytes(off, win);
            let full = off + b.len() as u64 >= self.src.len();
            let mut l = Lexer::new(&b, 0);
            let r = (|| {
                let n = l.uint()? as u32;
                let g = l.uint()? as u16;
                if !l.keyword(b"obj") {
                    return None;
                }
                let o = l.obj()?;
                if let Obj::Op(..) = o {
                    return Some((n, g, Obj::Null));
                }
                if let Obj::Dict(d) = &o {
                    if l.keyword(b"stream") {
                        if l.b.len() < l.p + 2 {
                            l.hit_end = true;
                        }
                        match l.b.get(l.p) {
                            Some(b'\r') => l.p += if l.b.get(l.p + 1) == Some(&b'\n') { 2 } else { 1 },
                            Some(b'\n') => l.p += 1,
                            _ => {}
                        }
                        let data = Data::File { off: off + l.p as u64, len: u64::MAX };
                        return Some((n, g, Obj::Stream(Rc::new(Stream { dict: d.clone(), data, id: (n, g) }))));
                    }
                }
                Some((n, g, o))
            })();
            if l.hit_end && !full && win < 1 << 27 {
                win *= 8;
                continue;
            }
            return r;
        }
    }
    fn stream_len(&self, s: &Stream, off: u64) -> u64 {
        let max = self.src.len().saturating_sub(off);
        if let Some(n) = self.get(&s.dict, "Length").int() {
            let n = n.max(0) as u64;
            if n <= max {
                let t = self.bytes(off + n, 24);
                let mut l = Lexer::new(&t, 0);
                if l.keyword(b"endstream") || l.keyword(b"endobj") {
                    return n;
                }
            }
        }
        // /Length incorrecto: buscar el final real.
        let mut p = off;
        while p < off + max {
            let b = self.bytes(p, 1 << 16);
            if b.is_empty() {
                break;
            }
            let hit = find(&b, b"endstream").or_else(|| find(&b, b"endobj"));
            if let Some(i) = hit {
                let mut n = p + i as u64 - off;
                let tail = self.bytes((off + n).saturating_sub(2).max(off), 2.min(n as usize));
                if tail.ends_with(b"\r\n") {
                    n -= 2;
                } else if tail.ends_with(b"\n") || tail.ends_with(b"\r") {
                    n -= 1;
                }
                return n;
            }
            if b.len() < 1 << 16 {
                break;
            }
            p += b.len() as u64 - 16;
        }
        max
    }

    // ---------- xref ----------
    fn load_xref(&self) -> bool {
        let n = self.src.len();
        let tl = 2048.min(n);
        let tail = self.bytes(n - tl, tl as usize);
        let Some(p) = rfind(&tail, b"startxref") else { return false };
        let Some(mut off) = Lexer::new(&tail, p + 9).uint() else { return false };
        let mut seen = vec![];
        let mut first = true;
        let mut queue = vec![];
        loop {
            if seen.contains(&off) || seen.len() > 4096 {
                match queue.pop() {
                    Some(o) => {
                        off = o;
                        continue;
                    }
                    None => break,
                }
            }
            seen.push(off);
            let Some(t) = self.xref_section(off + self.base.get()).or_else(|| if first && self.base.get() > 0 { self.base.set(0); self.xref_section(off) } else { None }) else {
                return false;
            };
            if first {
                *self.trailer.borrow_mut() = t.clone();
                first = false;
            } else if !self.trailer.borrow().has("Root") {
                let mut m = (**self.trailer.borrow()).clone();
                for e in &t.0 {
                    if !m.has(&e.0) {
                        m.0.push(e.clone());
                    }
                }
                *self.trailer.borrow_mut() = Rc::new(m);
            }
            let prev = t.get("Prev").and_then(|o| o.int().or(if let Obj::Ref(n, _) = o { Some(*n as i64) } else { None }));
            if let Some(x) = t.get("XRefStm").and_then(|o| o.int()) {
                if let Some(p) = prev {
                    queue.push(p as u64);
                }
                off = x as u64;
                continue;
            }
            match prev.map(|p| p as u64).or_else(|| queue.pop()) {
                Some(p) => off = p,
                None => break,
            }
        }
        let t = self.trailer.borrow().clone();
        self.get(&t, "Root").dict().is_some_and(|r| r.has("Pages"))
    }
    fn set_ent(&self, n: u64, e: Ent) {
        if n > 1 << 23 {
            return;
        }
        let mut x = self.xref.borrow_mut();
        let n = n as usize;
        if x.len() <= n {
            x.resize(n + 1, Ent::None);
        }
        if x[n] == Ent::None {
            x[n] = e;
        }
    }
    fn xref_section(&self, off: u64) -> Option<Rc<Dict>> {
        if off >= self.src.len() {
            return None;
        }
        let head = self.bytes(off, 32);
        let mut l = Lexer::new(&head, 0);
        if !l.keyword(b"xref") {
            let (_, _, o) = self.read_ind(off)?;
            let s = o.stream()?.clone();
            return self.xref_stream(&s).then(|| s.dict.clone());
        }
        let mut win = 1 << 14;
        loop {
            let b = self.bytes(off, win);
            let full = off + b.len() as u64 >= self.src.len();
            let mut l = Lexer::new(&b, 0);
            l.keyword(b"xref");
            let mut ents = vec![];
            let r = loop {
                if l.keyword(b"trailer") {
                    break l.obj().and_then(|o| o.dict().cloned());
                }
                let (Some(st), Some(n)) = (l.uint(), l.uint()) else { break None };
                let mut st = st;
                for i in 0..n {
                    let save = l.p;
                    let (Some(o), Some(_g)) = (l.uint(), l.uint()) else {
                        l.p = save;
                        break;
                    };
                    l.skip_ws();
                    let k = l.b.get(l.p).copied();
                    if k != Some(b'n') && k != Some(b'f') {
                        l.p = save;
                        l.hit_end |= k.is_none();
                        break;
                    }
                    l.p += 1;
                    // Error frecuente: la tabla empieza en 1 pero contiene la entrada 0.
                    if i == 0 && st == 1 && o == 0 && _g == 65535 {
                        st = 0;
                    }
                    ents.push((st + i, if k == Some(b'n') && o > 0 { Ent::Off(o + self.base.get()) } else { Ent::Free }));
                }
                if l.p >= l.b.len() {
                    break None;
                }
            };
            if l.hit_end && !full {
                win *= 8;
                continue;
            }
            let t = r?;
            for (n, e) in ents {
                self.set_ent(n, e);
            }
            return Some(t);
        }
    }
    fn xref_stream(&self, s: &Rc<Stream>) -> bool {
        let d = &s.dict;
        let ints = |k: &str| -> Vec<u64> {
            d.get(k).and_then(|o| o.arr()).map(|a| a.iter().filter_map(|o| o.int()).map(|v| v.max(0) as u64).collect()).unwrap_or_default()
        };
        let w = ints("W");
        if w.len() < 3 || w.iter().any(|&x| x > 8) {
            return false;
        }
        let mut idx = ints("Index");
        if idx.is_empty() {
            idx = vec![0, d.get("Size").and_then(|o| o.int()).unwrap_or(0) as u64];
        }
        let b = self.data(s);
        let rl = (w[0] + w[1] + w[2]) as usize;
        if rl == 0 {
            return false;
        }
        let mut rows = b.chunks_exact(rl);
        for p in idx.chunks_exact(2) {
            for n in p[0]..p[0] + p[1] {
                let Some(r) = rows.next() else { return true };
                let f = |a: u64, l: u64| r[a as usize..(a + l) as usize].iter().fold(0u64, |v, &b| v << 8 | b as u64);
                let t = if w[0] == 0 { 1 } else { f(0, w[0]) };
                let (a, b) = (f(w[0], w[1]), f(w[0] + w[1], w[2]));
                self.set_ent(n, match t {
                    1 => Ent::Off(a + self.base.get()),
                    2 => Ent::Stm(a as u32, b as u32),
                    _ => Ent::Free,
                });
            }
        }
        true
    }
    /// Reconstruye la tabla xref recorriendo el archivo.
    fn repair(&self) {
        self.repaired.set(true);
        self.cache.borrow_mut().clear();
        self.objstm.borrow_mut().clear();
        *self.pages.borrow_mut() = None;
        self.marks.borrow_mut().clear();
        *self.inh.borrow_mut() = None;
        let mut found: Vec<(u32, u64)> = vec![];
        let mut trailers: Vec<u64> = vec![];
        let n = self.src.len();
        let chunk = 1usize << 20;
        let mut off = 0u64;
        while off < n {
            let b = self.bytes(off, chunk + 64);
            let lim = b.len().min(chunk);
            for i in 0..lim {
                if b[i] == b'o' && b[i..].starts_with(b"obj") {
                    let mut p = i;
                    let ws = |p: &mut usize| {
                        let s = *p;
                        while *p > 0 && is_ws(b[*p - 1]) {
                            *p -= 1;
                        }
                        s != *p
                    };
                    ws(&mut p);
                    let dg = |p: &mut usize| {
                        let s = *p;
                        while *p > 0 && b[*p - 1].is_ascii_digit() {
                            *p -= 1;
                        }
                        s != *p
                    };
                    if dg(&mut p) && ws(&mut p) && dg(&mut p) {
                        if let Some(num) = Lexer::new(&b, p).uint() {
                            found.push((num as u32, off + p as u64));
                        }
                    }
                } else if b[i] == b't' && b[i..].starts_with(b"trailer") {
                    trailers.push(off + i as u64 + 7);
                }
            }
            if b.len() <= chunk {
                break;
            }
            // Solape para no partir "n g obj".
            off += chunk as u64 - 32;
        }
        {
            let mut x = self.xref.borrow_mut();
            x.clear();
        }
        // El último objeto con cada número gana.
        for &(num, o) in found.iter().rev() {
            self.set_ent(num as u64, Ent::Off(o));
        }
        let mut tr = Dict::default();
        for &t in trailers.iter().rev() {
            let b = self.bytes(t, 4096);
            if let Some(Obj::Dict(d)) = Lexer::new(&b, 0).obj() {
                for e in &d.0 {
                    if !tr.has(&e.0) && !matches!(&*e.0, "Prev" | "XRefStm") {
                        tr.0.push(e.clone());
                    }
                }
            }
        }
        let mut cat = None;
        let mut stms = vec![];
        for &(num, o) in &found {
            let head = self.bytes(o, 512);
            let is = |s: &[u8]| find(&head, s).is_some();
            if is(b"/ObjStm") {
                stms.push(num);
            } else if is(b"/XRef") || is(b"/Catalog") {
                if let Some((_, _, o)) = self.read_ind(o) {
                    if let Some(d) = o.dict() {
                        if d.get("Type").is_some_and(|t| t.is_name("Catalog")) {
                            cat = Some(num);
                        } else if d.get("Type").is_some_and(|t| t.is_name("XRef")) {
                            for e in &d.0 {
                                if matches!(&*e.0, "Root" | "Info" | "ID" | "Encrypt") {
                                    tr.0.retain(|x| x.0 != e.0);
                                    tr.0.push(e.clone());
                                }
                            }
                        }
                    }
                }
            }
        }
        *self.trailer.borrow_mut() = Rc::new(tr);
        if self.trailer.borrow().has("Encrypt") {
            let _ = self.setup_crypt(b"");
        }
        for &s in stms.iter().rev() {
            if let Some(o) = self.load_objstm(s) {
                for (i, (num, _)) in o.1.iter().enumerate() {
                    self.set_ent(*num as u64, Ent::Stm(s, i as u32));
                    if cat.is_none() && self.load(*num).dict().is_some_and(|d| d.get("Type").is_some_and(|t| t.is_name("Catalog"))) {
                        cat = Some(*num);
                    }
                }
            }
        }
        self.cache.borrow_mut().clear();
        let t = self.trailer.borrow().clone();
        if !self.get(&t, "Root").dict().is_some_and(|r| r.has("Pages")) {
            let mut t = (*t).clone();
            t.0.retain(|e| &*e.0 != "Root");
            if let Some(c) = cat {
                t.0.push(("Root".into(), Obj::Ref(c, 0)));
            }
            *self.trailer.borrow_mut() = Rc::new(t);
        }
    }

    // ---------- Objetos ----------
    fn load_objstm(&self, n: u32) -> Option<Rc<(Vec<u8>, Vec<(u32, usize)>)>> {
        if let Some(o) = self.objstm.borrow().get(&n) {
            return Some(o.clone());
        }
        let o = self.load(n);
        let s = o.stream()?;
        let b = self.data(s);
        let cnt = self.get(&s.dict, "N").int()?.clamp(0, 1 << 20);
        let first = self.get(&s.dict, "First").int()?.max(0) as usize;
        let mut l = Lexer::new(&b, 0);
        let mut v = vec![];
        for _ in 0..cnt {
            let (Some(a), Some(o)) = (l.uint(), l.uint()) else { break };
            v.push((a as u32, first + o as usize));
        }
        let r = Rc::new((b, v));
        let mut m = self.objstm.borrow_mut();
        let held = self.held.get() + r.0.len() + r.1.len() * 16;
        self.held.set(held);
        if held > OBJSTM {
            m.clear();
            self.held.set(0);
        }
        m.insert(n, r.clone());
        Some(r)
    }
    pub fn load(&self, n: u32) -> Obj {
        if let Some(o) = self.cache.borrow().get(&n) {
            return o.clone();
        }
        {
            // Ni un objeto dentro de sí mismo ni cadenas sin fin de unos que piden otros.
            let l = self.loading.borrow();
            if l.len() >= 100 || l.contains(&n) {
                return Obj::Null;
            }
        }
        self.loading.borrow_mut().push(n);
        let e = self.xref.borrow().get(n as usize).copied().unwrap_or(Ent::None);
        let mut bad = false;
        let o = match e {
            Ent::Off(off) => match self.read_ind(off) {
                Some((m, g, o)) if m == n => match (&*self.crypt.borrow(), o) {
                    (Some(c), Obj::Stream(s)) => {
                        Obj::Stream(Rc::new(Stream { dict: c.walk_dict((n, g), &s.dict).into(), data: s.data.clone(), id: s.id }))
                    }
                    (Some(c), o) => c.walk((n, g), o),
                    (None, o) => o,
                },
                _ => {
                    bad = true;
                    Obj::Null
                }
            },
            Ent::Stm(s, i) if s != n => self
                .load_objstm(s)
                .and_then(|o| {
                    let e = o.1.get(i as usize).filter(|e| e.0 == n).or_else(|| o.1.iter().find(|e| e.0 == n))?;
                    Lexer::new(&o.0, e.1).obj()
                })
                .filter(|o| o.op().is_none())
                .unwrap_or(Obj::Null),
            _ => Obj::Null,
        };
        self.loading.borrow_mut().retain(|&x| x != n);
        if bad && !self.repaired.get() {
            let keep = self.trailer.borrow().clone();
            self.repair();
            if keep.has("Root") {
                *self.trailer.borrow_mut() = keep;
            }
            return self.load(n);
        }
        let mut c = self.cache.borrow_mut();
        if c.len() > 60_000 {
            c.clear();
        }
        c.insert(n, o.clone());
        o
    }
    pub fn resolve(&self, o: &Obj) -> Obj {
        let mut o = o.clone();
        for _ in 0..16 {
            match o {
                Obj::Ref(n, _) => o = self.load(n),
                _ => return o,
            }
        }
        Obj::Null
    }
    pub fn get(&self, d: &Dict, k: &str) -> Obj {
        d.get(k).map_or(Obj::Null, |o| self.resolve(o))
    }
    /// Primera clave presente (los nombres abreviados de imágenes en línea).
    pub fn get2(&self, d: &Dict, k: &str, k2: &str) -> Obj {
        match self.get(d, k) {
            Obj::Null => self.get(d, k2),
            o => o,
        }
    }
    pub fn nums(&self, d: &Dict, k: &str) -> Option<Vec<f64>> {
        self.get(d, k).arr().map(|a| self.num_arr(a))
    }
    pub fn num_arr(&self, a: &[Obj]) -> Vec<f64> {
        a.iter().map(|o| self.resolve(o).num().unwrap_or(0.)).collect()
    }
    /// Posición y longitud de un flujo que se puede leer directamente del archivo.
    pub fn span(&self, s: &Stream) -> Option<(u64, u64)> {
        match &s.data {
            Data::File { off, .. } if self.crypt.borrow().is_none() => Some((*off, self.stream_len(s, *off))),
            _ => None,
        }
    }
    /// Lectura directa, sin pasar por la caché de bloques.
    pub fn read_at(&self, off: u64, b: &mut [u8]) {
        self.src.read(off, b)
    }
    pub fn raw(&self, s: &Stream) -> Vec<u8> {
        match &s.data {
            Data::Mem(m) => m.to_vec(),
            Data::File { off, .. } => {
                let n = self.stream_len(s, *off);
                let b = self.bytes(*off, n as usize);
                match &*self.crypt.borrow() {
                    Some(c) if !s.dict.get("Type").is_some_and(|t| t.is_name("XRef")) => {
                        let ident = self.filters(s).iter().any(|f| f.0 == "Crypt");
                        if ident || (!c.meta && s.dict.get("Type").is_some_and(|t| t.is_name("Metadata"))) { b } else { c.stream(s.id, &b) }
                    }
                    _ => b,
                }
            }
        }
    }
    pub fn filters(&self, s: &Stream) -> Vec<(String, Rc<Dict>)> {
        let f = self.get2(&s.dict, "Filter", "F");
        let p = self.get2(&s.dict, "DecodeParms", "DP");
        let names: Vec<String> = match &f {
            Obj::Name(n) => vec![n.to_string()],
            Obj::Arr(a) => a.iter().filter_map(|o| self.resolve(o).name().map(|s| s.to_string())).collect(),
            _ => vec![],
        };
        names
            .into_iter()
            .enumerate()
            .map(|(i, n)| {
                let d = match &p {
                    Obj::Arr(a) => a.get(i).map(|o| self.resolve(o)).unwrap_or(Obj::Null),
                    o if i == 0 => o.clone(),
                    _ => Obj::Null,
                };
                let d = d.dict().cloned().unwrap_or_default();
                let needs = d.0.iter().any(|e| matches!(e.1, Obj::Ref(..)) && &*e.0 != "JBIG2Globals");
                let d = if needs {
                    Rc::new(Dict(d.0.iter().map(|(k, v)| (k.clone(), if &**k == "JBIG2Globals" { v.clone() } else { self.resolve(v) })).collect()))
                } else {
                    d
                };
                (n, d)
            })
            .collect()
    }
    /// Datos decodificados hasta toparse con un filtro de imagen, que se devuelve.
    pub fn data_img(&self, s: &Stream) -> (Vec<u8>, Option<(String, Rc<Dict>)>) {
        let mut b = self.raw(s);
        for (n, p) in self.filters(s) {
            match filter::apply(&n, &p, &b) {
                Some(o) => b = o,
                None => return (b, Some((n, p))),
            }
        }
        (b, None)
    }
    /// Como `data`, pero por trozos y sin tenerlo todo en memoria cuando se puede. `out` devuelve
    /// false para parar.
    pub fn data_chunks(&self, s: &Stream, out: &mut dyn FnMut(Vec<u8>) -> bool) {
        let plain = match &self.filters(s)[..] {
            [(k, p)] => matches!(&k[..], "FlateDecode" | "Fl") && p.get("Predictor").and_then(|o| o.int()).unwrap_or(1) < 2,
            _ => false,
        };
        let Some((off, len)) = self.span(s).filter(|_| plain) else {
            out(self.data(s));
            return;
        };
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(n) = filter::gang::team(len) {
            return filter::gang::inflate(len, n, &mut |p, b| self.read_at(off + p, b), out);
        }
        let mut pos = 0;
        filter::inflate_chunks(
            &mut |b| {
                let k = (len - pos).min(1 << 20) as usize;
                let a = b.len();
                b.resize(a + k, 0);
                self.read_at(off + pos, &mut b[a..]);
                pos += k as u64;
                pos < len
            },
            &mut |b| out(b.to_vec()),
        );
    }
    pub fn data(&self, s: &Stream) -> Vec<u8> {
        self.data_img(s).0
    }

    // ---------- Páginas ----------
    pub fn root(&self) -> Rc<Dict> {
        let t = self.trailer.borrow().clone();
        self.get(&t, "Root").dict().cloned().unwrap_or_default()
    }
    pub fn page_count(&self) -> usize {
        if let Some(p) = &*self.pages.borrow() {
            return p.len();
        }
        let r = self.get(&self.root(), "Pages");
        let c = r.dict().and_then(|d| self.get(d, "Count").int()).unwrap_or(0);
        // Un /Count verosímil evita recorrer el árbol al abrir. Se comprueba bajando a la última
        // página, sin pasar de unos miles de niveles.
        if c > 0 && (c as u64) < self.src.len() / 20 && !matches!(self.descend(c as usize - 1, 4096), Way::Bad) {
            return c as usize;
        }
        self.all_pages().len()
    }
    /// Baja por el árbol usando /Count, sin visitar el resto de páginas ni límite de niveles.
    fn descend(&self, i: usize, max: usize) -> Way {
        let mut at = Mark { first: 0, count: usize::MAX, node: Obj::Null, inh: Dict::default() };
        if let Some(m) = self.marks.borrow().iter().rev().find(|m| i >= m.first && i - m.first < m.count) {
            at = m.clone();
        }
        if at.node.is_null() {
            match self.root().get("Pages") {
                Some(o) => at.node = o.clone(),
                None => return Way::Bad,
            }
        }
        // Un árbol sano no tiene más nodos que objetos el archivo: así acaban los ciclos.
        let lim = self.xref.borrow().len() + 16;
        for step in 0.. {
            if step > lim {
                return Way::Bad;
            }
            if step >= max {
                return Way::Far;
            }
            let o = self.peek(&at.node);
            let Some(d) = o.dict() else { return Way::Bad };
            for k in HEREDA {
                if let Some(v) = d.get(k).filter(|v| !v.is_null()) {
                    at.inh.0.retain(|e| &*e.0 != k);
                    at.inh.0.push((k.into(), v.clone()));
                }
            }
            let kids = self.get(d, "Kids");
            let Some(k) = kids.arr() else {
                if i != at.first {
                    return Way::Bad;
                }
                *self.inh.borrow_mut() = Some((i, at.inh));
                return Way::Found(at.node);
            };
            if step > 0 && step % 1024 == 0 {
                let mut m = self.marks.borrow_mut();
                if m.last().is_none_or(|m| m.first < at.first) && m.len() < 4096 {
                    m.push(at.clone());
                }
            }
            let total = self.get(d, "Count").int();
            // Tantos hijos como páginas: son todos hojas y no hace falta mirarlos uno a uno.
            if k.len() > 8 && total == Some(k.len() as i64) {
                let Some(kid) = k.get(i - at.first).cloned() else { return Way::Bad };
                if !self.peek(&kid).dict().is_some_and(|d| !d.has("Kids")) {
                    return Way::Bad;
                }
                (at.first, at.count, at.node) = (i, 1, kid);
                continue;
            }
            let mut next = None;
            for kid in k.iter() {
                let ko = self.peek(kid);
                let Some(kd) = ko.dict() else { return Way::Bad };
                let c = if kd.has("Kids") {
                    match self.get(kd, "Count").int() {
                        Some(c) => c.max(0) as usize,
                        None => return Way::Bad,
                    }
                } else {
                    1
                };
                if i - at.first < c {
                    next = Some((kid.clone(), c));
                    break;
                }
                at.first += c;
            }
            let Some((n, c)) = next else { return Way::Bad };
            (at.node, at.count) = (n, c);
        }
        Way::Bad
    }
    /// Como `resolve`, pero sin guardar el objeto: recorrer un árbol enorme no llena la caché.
    fn peek(&self, o: &Obj) -> Obj {
        if let Obj::Ref(n, _) = o {
            if let Some(Ent::Stm(s, i)) = self.xref.borrow().get(*n as usize).copied() {
                if !self.cache.borrow().contains_key(n) {
                    if let Some(b) = self.load_objstm(s) {
                        if let Some(e) = b.1.get(i as usize).filter(|e| e.0 == *n) {
                            if let Some(o @ Obj::Dict(_)) = Lexer::new(&b.0, e.1).obj() {
                                return o;
                            }
                        }
                    }
                }
            }
        }
        self.resolve(o)
    }
    pub fn all_pages(&self) -> Rc<Vec<Obj>> {
        if let Some(p) = &*self.pages.borrow() {
            return p.clone();
        }
        let mut v = vec![];
        let mut seen = std::collections::HashSet::new();
        // Pila propia: hay árboles con un millón de niveles.
        let mut todo: Vec<Obj> = self.root().get("Pages").cloned().into_iter().collect();
        while let Some(o) = todo.pop() {
            if let Obj::Ref(n, _) = &o {
                if !seen.insert(*n) {
                    continue;
                }
            } else if todo.len() > 1 << 22 {
                break;
            }
            let r = self.peek(&o);
            let Some(x) = r.dict() else { continue };
            match self.get(x, "Kids").arr() {
                Some(k) if !x.get("Type").is_some_and(|t| t.is_name("Page")) => todo.extend(k.iter().rev().cloned()),
                _ => v.push(o),
            }
        }
        if v.is_empty() && self.repaired.get() {
            // Sin árbol utilizable: reunir los objetos /Type /Page sueltos.
            for n in 0..self.xref.borrow().len() as u32 {
                if self.load(n).dict().is_some_and(|d| d.get("Type").is_some_and(|t| t.is_name("Page"))) {
                    v.push(Obj::Ref(n, 0));
                }
            }
        }
        let v = Rc::new(v);
        *self.pages.borrow_mut() = Some(v.clone());
        v
    }
    fn page_obj(&self, i: usize) -> Option<Obj> {
        if let Some(p) = &*self.pages.borrow() {
            *self.inh.borrow_mut() = None;
            return p.get(i).cloned();
        }
        match self.descend(i, usize::MAX) {
            Way::Found(o) => Some(o),
            _ => self.all_pages().get(i).cloned(),
        }
    }
    /// Atributo heredable.
    pub fn inherit(&self, d: &Rc<Dict>, k: &str) -> Obj {
        let mut d = d.clone();
        for _ in 0..64 {
            let v = self.get(&d, k);
            if !v.is_null() {
                return v;
            }
            let Some(p) = self.get(&d, "Parent").dict().cloned() else { break };
            d = p;
        }
        Obj::Null
    }
    pub fn page(&self, i: usize) -> Option<Page> {
        let mut dict = self.resolve(&self.page_obj(i)?).dict()?.clone();
        // Lo heredado ya se conoce si se ha bajado hasta la página: no hay que volver a subir.
        if let Some((_, h)) = self.inh.borrow().as_ref().filter(|h| h.0 == i) {
            if h.0.iter().any(|e| !dict.has(&e.0)) {
                let mut d = (*dict).clone();
                h.0.iter().filter(|e| !dict.has(&e.0)).for_each(|e| d.0.push(e.clone()));
                dict = Rc::new(d);
            }
        }
        let rect = |k: &str| {
            let v = self.inherit(&dict, k).arr().map(|a| self.num_arr(a))?;
            (v.len() >= 4).then(|| norm([v[0], v[1], v[2], v[3]])).filter(|r| (0.1..1e5).contains(&(r[2] - r[0])) && (0.1..1e5).contains(&(r[3] - r[1])))
        };
        let media = rect("MediaBox").unwrap_or([0., 0., 612., 792.]);
        let mut crop = media;
        if let Some(c) = rect("CropBox") {
            let x = [c[0].max(media[0]), c[1].max(media[1]), c[2].min(media[2]), c[3].min(media[3])];
            if x[2] > x[0] && x[3] > x[1] {
                crop = x;
            }
        }
        let rotate = (self.inherit(&dict, "Rotate").int().unwrap_or(0) as i32 / 90 * 90 + self.turn.get()).rem_euclid(360);
        let unit = self.get(&dict, "UserUnit").num().filter(|u| *u > 0.).unwrap_or(1.);
        Some(Page { dict, crop, rotate, unit })
    }

    /// Bytes comprimidos del contenido de una página: una idea barata de su dificultad.
    pub fn content_size(&self, i: usize) -> u64 {
        let Some(p) = self.page(i) else { return 0 };
        let one = |o: &Obj| match self.resolve(o) {
            Obj::Stream(s) => self.get(&s.dict, "Length").int().unwrap_or(0).max(0) as u64,
            _ => 0,
        };
        match self.get(&p.dict, "Contents") {
            Obj::Arr(a) => a.iter().take(4096).map(one).sum(),
            Obj::Stream(s) => self.get(&s.dict, "Length").int().unwrap_or(0).max(0) as u64,
            _ => 0,
        }
    }

    // ---------- Capas opcionales ----------
    fn setup_oc(&self) {
        let r = self.root();
        let oc = self.get(&r, "OCProperties");
        let Some(o) = oc.dict() else { return };
        let d = self.get(o, "D");
        let Some(d) = d.dict() else { return };
        let refs = |a: Obj| -> Vec<u32> {
            a.arr().map(|a| a.iter().filter_map(|x| if let Obj::Ref(n, _) = x { Some(*n) } else { None }).collect()).unwrap_or_default()
        };
        let mut off = refs(self.get(d, "OFF"));
        if self.get(d, "BaseState").is_name("OFF") {
            let on = refs(self.get(d, "ON"));
            off = refs(self.get(o, "OCGs")).into_iter().filter(|n| !on.contains(n)).collect();
        }
        // Capas que sólo se muestran al imprimir.
        for n in refs(self.get(o, "OCGs")) {
            let g = self.load(n);
            let u = g.dict().map(|g| self.get(g, "Usage"));
            let v = u.as_ref().and_then(|u| u.dict()).map(|u| self.get(u, "View"));
            if v.as_ref().and_then(|v| v.dict()).is_some_and(|v| self.get(v, "ViewState").is_name("OFF")) {
                off.push(n);
            }
        }
        *self.hidden_oc.borrow_mut() = off;
    }
    /// `left` acota el trabajo: una expresión puede repetirse a sí misma muchas veces.
    fn oc_expr(&self, a: &[Obj], off: &[u32], n: u32, left: &Cell<u32>) -> bool {
        let ev = |o: &Obj| match o {
            Obj::Ref(k, _) if off.contains(k) => false,
            _ if left.get() == 0 => true,
            o => {
                left.set(left.get() - 1);
                match self.resolve(o) {
                    Obj::Arr(a) if n < 16 => self.oc_expr(&a, off, n + 1, left),
                    _ => true,
                }
            }
        };
        let Some((op, rest)) = a.split_first() else { return true };
        match self.resolve(op).name() {
            Some("Not") => !rest.first().is_some_and(ev),
            Some("Or") => rest.iter().any(ev),
            _ => rest.iter().all(ev),
        }
    }
    pub fn oc_visible(&self, o: &Obj) -> bool {
        // Aunque no haya capas apagadas hay que mirar: `AllOff` y `Not` piden justo lo contrario.
        let off = self.hidden_oc.borrow();
        if let Obj::Ref(n, _) = o {
            if off.contains(n) {
                return false;
            }
        }
        let r = self.resolve(o);
        let Some(d) = r.dict() else { return true };
        if !self.get(d, "Type").is_name("OCMD") {
            return true;
        }
        if let Obj::Arr(a) = self.get(d, "VE") {
            return self.oc_expr(&a, &off, 0, &Cell::new(10_000));
        }
        let list: Vec<bool> = match d.get("OCGs") {
            Some(Obj::Ref(n, _)) => match self.load(*n) {
                Obj::Arr(a) => a.iter().map(|x| !matches!(x, Obj::Ref(n, _) if off.contains(n))).collect(),
                _ => vec![!off.contains(n)],
            },
            Some(Obj::Arr(a)) => a.iter().map(|x| !matches!(x, Obj::Ref(n, _) if off.contains(n))).collect(),
            _ => return true,
        };
        if list.is_empty() {
            return true;
        }
        match self.get(d, "P").name().unwrap_or("AnyOn") {
            "AllOn" => list.iter().all(|x| *x),
            "AnyOff" => list.iter().any(|x| !*x),
            "AllOff" => list.iter().all(|x| !*x),
            _ => list.iter().any(|x| *x),
        }
    }
}

pub fn norm(r: [f64; 4]) -> [f64; 4] {
    [r[0].min(r[2]), r[1].min(r[3]), r[0].max(r[2]), r[1].max(r[3])]
}
pub fn find(h: &[u8], n: &[u8]) -> Option<usize> {
    if h.len() < n.len() {
        return None;
    }
    let c = n[0];
    (0..=h.len() - n.len()).find(|&i| h[i] == c && &h[i..i + n.len()] == n)
}
fn rfind(h: &[u8], n: &[u8]) -> Option<usize> {
    (0..=h.len().checked_sub(n.len())?).rev().find(|&i| &h[i..i + n.len()] == n)
}
