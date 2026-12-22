//! Apariencia por defecto de las anotaciones que no traen la suya (/AP).
use crate::doc::{norm, Doc};
use crate::obj::*;
use std::fmt::Write;
use std::rc::Rc;

pub struct Look {
    pub content: String,
    pub res: Option<Rc<Dict>>,
    pub alpha: f64,
    pub multiply: bool,
}

fn color(c: &[f64], stroke: bool) -> String {
    let op = match (c.len(), stroke) {
        (1, false) => "g",
        (1, true) => "G",
        (3, false) => "rg",
        (3, true) => "RG",
        (4, false) => "k",
        (4, true) => "K",
        _ => return String::new(),
    };
    let mut s = String::new();
    for v in c {
        let _ = write!(s, "{v} ");
    }
    s + op + "\n"
}
fn poly(v: &[f64]) -> String {
    let mut s = String::new();
    for (i, p) in v.chunks_exact(2).enumerate() {
        let _ = writeln!(s, "{} {} {}", p[0], p[1], if i == 0 { "m" } else { "l" });
    }
    s
}
/// Atributo de campo de formulario, heredable del campo padre.
fn field(doc: &Doc, a: &Dict, k: &str) -> Obj {
    let mut o = doc.get(a, k);
    let mut p = doc.get(a, "Parent");
    for _ in 0..16 {
        if !o.is_null() {
            break;
        }
        let Some(d) = p.dict().cloned() else { break };
        o = doc.get(&d, k);
        p = doc.get(&d, "Parent");
    }
    o
}

pub fn look(doc: &Doc, a: &Dict) -> Option<Look> {
    let r = doc.nums(a, "Rect").filter(|r| r.len() == 4).map(|r| norm([r[0], r[1], r[2], r[3]]))?;
    let c = doc.nums(a, "C").unwrap_or_default();
    let ic = doc.nums(a, "IC").unwrap_or_default();
    let bs = doc.get(a, "BS");
    let w = bs.dict().and_then(|d| doc.get(d, "W").num()).or_else(|| doc.nums(a, "Border").and_then(|b| b.get(2).copied())).unwrap_or(1.);
    let mut l = Look { content: String::new(), res: None, alpha: doc.get(a, "CA").num().unwrap_or(1.), multiply: false };
    let sub = doc.get(a, "Subtype");
    let sub = sub.name()?;
    let s = &mut l.content;
    let _ = writeln!(s, "{w} w");
    let paint = match (w > 0. && !c.is_empty(), !ic.is_empty()) {
        (true, true) => "B\n",
        (true, false) => "S\n",
        (false, true) => "f\n",
        _ => "n\n",
    };
    s.push_str(&color(&c, true));
    match sub {
        "Highlight" | "Underline" | "StrikeOut" | "Squiggly" => {
            if c.is_empty() {
                return None;
            }
            let q = doc.nums(a, "QuadPoints").filter(|q| q.len() >= 8).unwrap_or(vec![r[0], r[3], r[2], r[3], r[0], r[1], r[2], r[1]]);
            for q in q.chunks_exact(8) {
                let h = ((q[1] - q[5]).hypot(q[0] - q[4])).max(1.);
                if sub == "Highlight" {
                    s.push_str(&color(&c, false));
                    s.push_str(&poly(&[q[0], q[1], q[2], q[3], q[6], q[7], q[4], q[5]]));
                    s.push_str("f\n");
                } else {
                    let t = if sub == "StrikeOut" { 0.45 } else { 0.08 };
                    let m = |a: f64, b: f64| a + (b - a) * t;
                    let _ = writeln!(s, "{} w", h / 16.);
                    s.push_str(&poly(&[m(q[4], q[0]), m(q[5], q[1]), m(q[6], q[2]), m(q[7], q[3])]));
                    s.push_str("S\n");
                }
            }
            l.multiply = sub == "Highlight";
        }
        "Square" | "Circle" => {
            let d = doc.nums(a, "RD").filter(|d| d.len() == 4).unwrap_or(vec![0.; 4]);
            let k = w / 2.;
            let (x0, y0, x1, y1) = (r[0] + d[0] + k, r[1] + d[1] + k, r[2] - d[2] - k, r[3] - d[3] - k);
            s.push_str(&color(&ic, false));
            if sub == "Square" {
                let _ = writeln!(s, "{x0} {y0} {} {} re", x1 - x0, y1 - y0);
            } else {
                let (cx, cy, rx, ry) = ((x0 + x1) / 2., (y0 + y1) / 2., (x1 - x0) / 2., (y1 - y0) / 2.);
                let (kx, ky) = (rx * 0.5523, ry * 0.5523);
                let _ = writeln!(
                    s,
                    "{x1} {cy} m {x1} {} {} {y1} {cx} {y1} c {} {y1} {x0} {} {x0} {cy} c {x0} {} {} {y0} {cx} {y0} c {} {y0} {x1} {} {x1} {cy} c h",
                    cy + ky, cx + kx, cx - kx, cy + ky, cy - ky, cx - kx, cx + kx, cy - ky
                );
            }
            s.push_str(paint);
        }
        "Line" | "PolyLine" | "Polygon" => {
            let v = doc.nums(a, if sub == "Line" { "L" } else { "Vertices" }).filter(|v| v.len() >= 4)?;
            s.push_str(&color(&ic, false));
            s.push_str(&poly(&v));
            s.push_str(if sub == "Polygon" { "h " } else { "" });
            s.push_str(if sub == "Polygon" { paint } else { "S\n" });
        }
        "Ink" => {
            s.push_str("1 J 1 j\n");
            for o in doc.get(a, "InkList").arr()?.iter() {
                if let Some(v) = doc.resolve(o).arr() {
                    s.push_str(&poly(&doc.num_arr(v)));
                    s.push_str("S\n");
                }
            }
        }
        "Text" => {
            // Nota adhesiva.
            let (x, y) = (r[0], r[3] - 18.);
            s.clear();
            let _ = write!(s, "q 1 0 0 1 {x} {y} cm 1 w 0.35 G ");
            s.push_str(&if c.is_empty() { "1 0.9 0.35 rg ".to_string() } else { color(&c, false) });
            s.push_str("1 5 m 1 17 l 17 17 l 17 5 l 9 5 l 6 1 l 6 5 l h B 4 13.5 m 14 13.5 l 4 11 m 14 11 l 4 8.5 m 11 8.5 l S Q\n");
        }
        "Widget" | "FreeText" => {
            let mk = doc.get(a, "MK");
            let e = Rc::new(Dict::default());
            let mk = mk.dict().unwrap_or(&e);
            let (wd, ht) = (r[2] - r[0], r[3] - r[1]);
            s.clear();
            if sub == "FreeText" && !c.is_empty() {
                let _ = writeln!(s, "{}{} {} {wd} {ht} re f", color(&c, false), r[0], r[1]);
            }
            if let Some(c) = doc.nums(mk, "BG").filter(|c| !c.is_empty()) {
                let _ = writeln!(s, "{}{} {} {wd} {ht} re f", color(&c, false), r[0], r[1]);
            }
            if let Some(c) = doc.nums(mk, "BC").filter(|c| !c.is_empty() && w > 0.) {
                let _ = writeln!(s, "{}{w} w {} {} {} {} re S", color(&c, true), r[0] + w / 2., r[1] + w / 2., wd - w, ht - w);
            }
            let root = doc.root();
            let form = doc.get(&root, "AcroForm");
            let form = form.dict().unwrap_or(&e);
            let v = match field(doc, a, "FT").name() {
                Some("Tx" | "Ch") => field(doc, a, "V"),
                Some("Btn") => doc.get(mk, "CA"),
                _ => doc.get(a, "Contents"),
            };
            let da = field(doc, a, "DA");
            let da = if da.is_null() { doc.get(form, "DA") } else { da };
            if let (Some(v), Some(da)) = (v.str(), da.str()) {
                let multi = field(doc, a, "Ff").int().unwrap_or(0) >> 12 & 1 == 1;
                let da = String::from_utf8_lossy(da).to_string();
                let t: Vec<&str> = da.split_ascii_whitespace().collect();
                let i = t.iter().position(|t| *t == "Tf").filter(|i| *i >= 2)?;
                let mut size = t[i - 1].parse::<f64>().unwrap_or(0.);
                if size <= 0. {
                    size = if multi { 11. } else { (ht * 0.66).clamp(4., 12.) };
                }
                let y = if multi { ht - size - 1. } else { (ht - size * 0.7) / 2. };
                let mut hex = String::new();
                for c in crate::api::pdfstr(v).chars() {
                    let _ = write!(hex, "{:02x}", if (c as u32) < 256 { c as u32 } else { 63 });
                }
                let pre = t[..i - 2].join(" ");
                let post = t[i + 1..].join(" ");
                let _ = writeln!(s, "q {} {} {wd} {ht} re W n BT {pre} {} {size} Tf {post} {} {} Td <{hex}> Tj ET Q", r[0], r[1], t[i - 2], r[0] + 2., r[1] + y);
                l.res = doc.get(form, "DR").dict().cloned();
            }
        }
        _ => return None,
    }
    Some(l)
}
