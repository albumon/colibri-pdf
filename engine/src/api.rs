//! Metadatos, índice, enlaces y texto en JSON para la interfaz.
use crate::doc::{norm, Doc};
use crate::interp::page_matrix;
use crate::obj::*;
use crate::text::Run;
use std::collections::HashSet;
use std::fmt::Write;

pub fn esc(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            c if (c as u32) < 32 => {
                let _ = write!(o, "\\u{:04x}", c as u32);
            }
            c => o.push(c),
        }
    }
    o.push('"');
    o
}
/// Cadena de texto PDF: UTF-16, UTF-8 o PDFDocEncoding.
pub fn pdfstr(b: &[u8]) -> String {
    if b.starts_with(&[0xfe, 0xff]) || b.starts_with(&[0xff, 0xfe]) {
        let be = b[0] == 0xfe;
        let v: Vec<u16> = b[2..].chunks_exact(2).map(|c| if be { u16::from_be_bytes([c[0], c[1]]) } else { u16::from_le_bytes([c[0], c[1]]) }).collect();
        return String::from_utf16_lossy(&v);
    }
    if b.starts_with(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8_lossy(&b[3..]).into();
    }
    const HI: &str = "•†‡…—–ƒ⁄‹›−‰„“”‘’‚™ﬁﬂŁŒŠŸŽıłœšž";
    b.iter()
        .map(|&c| match c {
            0x80..=0x9e => HI.chars().nth(c as usize - 0x80).unwrap_or(' '),
            0xa0 => '€',
            c => c as char,
        })
        .collect()
}

pub struct Dests {
    /// Objeto → página; se construye con el primer destino que lo necesite.
    pages: std::cell::OnceCell<HashMap<u32, usize>>,
}
impl Dests {
    #[allow(clippy::new_without_default)]
    pub fn new() -> Dests {
        Dests { pages: Default::default() }
    }
    /// Destino → (página, y desde arriba en puntos; negativo si no consta).
    pub fn find(&self, doc: &Doc, o: &Obj, depth: u32) -> Option<(usize, f64)> {
        let o = doc.resolve(o);
        if depth > 6 {
            return None;
        }
        match &o {
            Obj::Name(n) => {
                let d = doc.get(&doc.root(), "Dests");
                self.find(doc, &doc.get(d.dict()?, n), depth + 1)
            }
            Obj::Str(s) => {
                let n = doc.get(&doc.root(), "Names");
                let t = doc.get(n.dict()?, "Dests");
                let v = name_tree(doc, &t, s, 0)?;
                self.find(doc, &v, depth + 1)
            }
            Obj::Dict(d) => self.find(doc, d.get("D")?, depth + 1),
            Obj::Arr(a) => {
                let p = match a.first()? {
                    Obj::Ref(n, _) => *self.pages.get_or_init(|| doc.all_pages().iter().enumerate().filter_map(|(i, o)| if let Obj::Ref(n, _) = o { Some((*n, i)) } else { None }).collect()).get(n)?,
                    o => o.int()?.max(0) as usize,
                };
                let num = |i: usize| a.get(i).and_then(|o| doc.resolve(o).num());
                let (x, y) = match a.get(1).and_then(|o| o.name()).unwrap_or("") {
                    "XYZ" => (num(2), num(3)),
                    "FitH" | "FitBH" => (None, num(2)),
                    "FitR" => (num(2), num(5)),
                    _ => (None, None),
                };
                let pg = doc.page(p)?;
                let y = y.map_or(-1., |y| page_matrix(pg.crop, pg.rotate, pg.unit).0.pt(x.unwrap_or(pg.crop[0]), y).1.max(0.));
                Some((p, y))
            }
            _ => None,
        }
    }
    /// JSON parcial con el destino o URI de una acción o enlace.
    fn target(&self, doc: &Doc, d: &Dict) -> Option<String> {
        if let Some(o) = d.get("Dest") {
            let (p, y) = self.find(doc, o, 0)?;
            return Some(format!("\"p\":{p},\"y\":{y:.1}"));
        }
        let a = doc.get(d, "A");
        let a = a.dict()?;
        match doc.get(a, "S").name()? {
            "GoTo" => {
                let (p, y) = self.find(doc, a.get("D")?, 0)?;
                Some(format!("\"p\":{p},\"y\":{y:.1}"))
            }
            "URI" => Some(format!("\"u\":{}", esc(&pdfstr(doc.get(a, "URI").str()?)))),
            "Named" => {
                let n = doc.page_count();
                match doc.get(a, "N").name()? {
                    "FirstPage" => Some("\"p\":0,\"y\":0".into()),
                    "LastPage" => Some(format!("\"p\":{},\"y\":0", n - 1)),
                    _ => None,
                }
            }
            _ => None,
        }
    }
}
fn name_tree(doc: &Doc, t: &Obj, k: &[u8], depth: u32) -> Option<Obj> {
    let d = t.dict()?;
    if depth > 24 {
        return None;
    }
    if let Some(a) = doc.get(d, "Names").arr() {
        for c in a.chunks_exact(2) {
            if doc.resolve(&c[0]).str() == Some(k) {
                return Some(c[1].clone());
            }
        }
    }
    let kids = doc.get(d, "Kids");
    for c in kids.arr()?.iter() {
        let c = doc.resolve(c);
        let cd = c.dict()?;
        if let Some(l) = doc.get(cd, "Limits").arr().filter(|l| l.len() == 2) {
            let (a, b) = (doc.resolve(&l[0]), doc.resolve(&l[1]));
            if a.str().is_some_and(|a| k < a) || b.str().is_some_and(|b| k > b) {
                continue;
            }
        }
        if let Some(v) = name_tree(doc, &c, k, depth + 1) {
            return Some(v);
        }
    }
    None
}

/// Datos inmediatos al abrir: no recorre el documento.
pub fn info(doc: &Doc) -> String {
    let t = doc.trailer.borrow().clone();
    let i = doc.get(&t, "Info");
    let mut o = String::from("{");
    if let Some(d) = i.dict() {
        for (k, j) in [("Title", "title"), ("Author", "author"), ("Subject", "subject"), ("Creator", "creator"), ("Producer", "producer"), ("CreationDate", "created")] {
            if let Some(s) = doc.get(d, k).str().map(pdfstr).filter(|s| !s.trim().is_empty()) {
                let _ = write!(o, "\"{j}\":{},", esc(s.trim()));
            }
        }
    }
    let b = doc.bytes(0, 1024);
    let v: String = crate::doc::find(&b, b"%PDF-").map(|p| b[p + 5..].iter().take(3).map(|c| *c as char).collect()).unwrap_or_default();
    let (w, h) = size(doc, 0);
    let _ = write!(o, "\"version\":{},\"encrypted\":{},\"bytes\":{},\"pages\":{},\"w\":{w:.2},\"h\":{h:.2}}}", esc(&v), doc.crypt.borrow().is_some(), doc.size(), doc.page_count());
    o
}
pub fn size(doc: &Doc, i: usize) -> (f64, f64) {
    doc.page(i).map_or((612., 792.), |p| {
        let (_, w, h) = page_matrix(p.crop, p.rotate, 1.);
        (w * p.unit, h * p.unit)
    })
}
pub fn sizes(doc: &Doc) -> Vec<f32> {
    let n = doc.all_pages().len();
    (0..n).flat_map(|i| { let s = size(doc, i); [s.0 as f32, s.1 as f32] }).collect()
}
pub fn outline(doc: &Doc, ds: &Dests) -> String {
    fn walk(doc: &Doc, ds: &Dests, first: &Obj, o: &mut String, seen: &mut HashSet<u32>, depth: u32) {
        let mut cur = first.clone();
        let mut sep = false;
        while let Obj::Ref(n, _) = cur {
            if !seen.insert(n) || seen.len() > 50_000 {
                break;
            }
            let it = doc.load(n);
            let Some(d) = it.dict() else { break };
            if sep {
                o.push(',');
            }
            sep = true;
            let t = doc.get(d, "Title").str().map(pdfstr).unwrap_or_default();
            let _ = write!(o, "{{\"t\":{}", esc(t.trim()));
            if let Some(t) = ds.target(doc, d) {
                let _ = write!(o, ",{t}");
            }
            if doc.get(d, "Count").int().unwrap_or(0) > 0 {
                o.push_str(",\"open\":1");
            }
            if let (Some(f), true) = (d.get("First"), depth < 32) {
                o.push_str(",\"k\":[");
                walk(doc, ds, f, o, seen, depth + 1);
                o.push(']');
            }
            o.push('}');
            cur = d.get("Next").cloned().unwrap_or(Obj::Null);
        }
    }
    let mut o = String::from("[");
    let r = doc.get(&doc.root(), "Outlines");
    if let Some(f) = r.dict().and_then(|d| d.get("First")) {
        walk(doc, ds, f, &mut o, &mut HashSet::new(), 0);
    }
    o.push(']');
    o
}
pub fn links(doc: &Doc, ds: &Dests, page: usize) -> String {
    let mut o = String::from("[");
    if let Some(p) = doc.page(page) {
        let (m, _, _) = page_matrix(p.crop, p.rotate, p.unit);
        let a = doc.get(&p.dict, "Annots");
        for x in a.arr().map(|a| &a[..]).unwrap_or(&[]) {
            let x = doc.resolve(x);
            let Some(d) = x.dict() else { continue };
            if !doc.get(d, "Subtype").is_name("Link") {
                continue;
            }
            let (Some(r), Some(t)) = (doc.nums(d, "Rect").filter(|r| r.len() == 4), ds.target(doc, d)) else { continue };
            let r = m.bbox(norm([r[0], r[1], r[2], r[3]]));
            if o.len() > 1 {
                o.push(',');
            }
            let _ = write!(o, "{{\"r\":[{:.1},{:.1},{:.1},{:.1}],{t}}}", r[0], r[1], r[2], r[3]);
        }
    }
    o.push(']');
    o
}
/// Decimal corto (décimas o centésimas) sin pasar por el formateador general.
fn dec(o: &mut String, v: f32, cien: bool) {
    let k = if cien { 100i64 } else { 10 };
    let n = (v as f64 * k as f64).round() as i64;
    if n < 0 {
        o.push('-');
    }
    let n = n.abs();
    let mut b = [0u8; 20];
    let (mut i, mut e) = (20, n / k);
    loop {
        i -= 1;
        b[i] = b'0' + (e % 10) as u8;
        e /= 10;
        if e == 0 {
            break;
        }
    }
    b[i..].iter().for_each(|c| o.push(*c as char));
    let f = (n % k) as u8;
    if f > 0 {
        o.push('.');
        if cien {
            o.push((b'0' + f / 10) as char);
        }
        o.push((b'0' + f % 10) as char);
    }
}
/// Solo lo que necesita la búsqueda: texto y si el tramo sigue en la misma línea.
pub fn flat(v: &[Run]) -> String {
    let mut o = String::from("[");
    for (i, r) in v.iter().enumerate() {
        let _ = write!(o, "{}{},{}", if i > 0 { "," } else { "" }, esc(&r.t), r.same as u8);
    }
    o.push(']');
    o
}
pub fn runs(v: &[Run]) -> String {
    let mut o = String::from("[");
    for (i, r) in v.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        let _ = write!(o, "{{\"t\":{},\"f\":{},\"c\":{}", esc(&r.t), r.flags, r.same as u8);
        if r.uy == 0. && r.ux == 1. {
            o.push_str(",\"ux\":1,\"uy\":0");
        } else {
            let _ = write!(o, ",\"ux\":{:.4},\"uy\":{:.4}", r.ux, r.uy);
        }
        for (k, v) in [(",\"x\":", r.x), (",\"y\":", r.y), (",\"s\":", r.size), (",\"w\":", r.w)] {
            o.push_str(k);
            dec(&mut o, v, true);
        }
        o.push_str(",\"p\":[");
        for (j, p) in r.pos.iter().enumerate() {
            if j > 0 {
                o.push(',');
            }
            dec(&mut o, *p, false);
        }
        o.push_str("]}");
    }
    o.push(']');
    o
}
