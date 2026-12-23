//! Agrupa los caracteres de una página en tramos legibles.
use crate::doc::Doc;
use crate::interp::{self, Caches};

/// Texto de un código de una fuente, ya limpio. Se calcula una vez y se comparte.
pub struct Letter {
    pub s: String,
    /// Unidades UTF-16.
    pub n: usize,
    pub blank: bool,
}
impl Letter {
    /// None si no queda nada visible ni espacio.
    pub fn new(s: &str) -> Option<Letter> {
        let mut o = String::with_capacity(s.len());
        for c in s.chars() {
            match c {
                'ﬁ' => o.push_str("fi"),
                'ﬂ' => o.push_str("fl"),
                'ﬀ' => o.push_str("ff"),
                'ﬃ' => o.push_str("ffi"),
                'ﬄ' => o.push_str("ffl"),
                '\u{ad}' => o.push('-'),
                '\u{a0}' | '\t' | '\r' | '\n' => o.push(' '),
                c if c.is_control() => {}
                c => o.push(c),
            }
        }
        (!o.is_empty()).then(|| Letter { n: o.encode_utf16().count(), blank: o.trim().is_empty(), s: o })
    }
}
/// Hipotenusa; casi siempre un cateto es cero y no hace falta la raíz.
pub fn hyp(x: f32, y: f32) -> f32 {
    if y == 0. { x.abs() } else { x.hypot(y) }
}

pub struct Run {
    pub t: String,
    /// Línea base inicial, en puntos con origen arriba a la izquierda.
    pub x: f32,
    pub y: f32,
    pub ux: f32,
    pub uy: f32,
    pub size: f32,
    pub w: f32,
    pub flags: u8,
    /// Posición a lo largo del tramo de cada unidad UTF-16, más el final.
    pub pos: Vec<f32>,
    /// Continúa en la misma línea que el tramo anterior.
    pub same: bool,
}

pub fn page(doc: &Doc, c: &Caches, i: usize) -> Vec<Run> {
    let ch = interp::text(doc, c, i).unwrap_or_default();
    let mut v: Vec<Run> = vec![];
    for c in ch {
        let (s, n) = (&c.s.s[..], c.s.n);
        let blank = c.s.blank;
        let l = hyp(c.dx, c.dy);
        let mut fresh = true;
        if let Some(r) = v.last_mut() {
            let (ux, uy) = if l > 1e-4 { (c.dx / l, c.dy / l) } else { (r.ux, r.uy) };
            let (rx, ry) = (c.x - r.x, c.y - r.y);
            let along = rx * r.ux + ry * r.uy - r.w;
            let perp = (rx * r.uy - ry * r.ux).abs();
            let k = c.size / r.size;
            if ux * r.ux + uy * r.uy > 0.98 && perp < 0.35 * r.size.max(c.size) && (0.45..2.2).contains(&k) {
                let last_blank = r.t.ends_with(' ');
                // Negrita simulada: el mismo carácter casi en el mismo sitio.
                if along < -0.6 * l && along > -1.2 * l - 0.1 && r.t.ends_with(s) && !blank && l > 0. {
                    continue;
                }
                if along > -0.6 * r.size && along < 1.5 * r.size && !(c.flags ^ r.flags) & 16 != 0 {
                    if blank && last_blank {
                        continue;
                    }
                    if along > 0.16 * r.size && !blank && !last_blank {
                        r.t.push(' ');
                        r.pos.push(r.w + along);
                    }
                    let st = r.w + along;
                    for j in 1..=n {
                        r.pos.push(st + l * j as f32 / n as f32);
                    }
                    r.t.push_str(s);
                    r.w = st + l;
                    r.size = r.size.max(c.size);
                    fresh = false;
                } else {
                    fresh = true;
                }
            }
        }
        if fresh {
            if blank {
                continue;
            }
            let (ux, uy) = if l > 1e-4 { (c.dx / l, c.dy / l) } else { (1., 0.) };
            let same = v.last().is_some_and(|r| {
                let (rx, ry) = (c.x - r.x, c.y - r.y);
                (rx * r.uy - ry * r.ux).abs() < 0.3 * r.size && rx * r.ux + ry * r.uy > r.w * 0.9 && ux * r.ux + uy * r.uy > 0.98
            });
            let pos = (0..=n).map(|j| l * j as f32 / n as f32).collect();
            v.push(Run { t: s.to_string(), x: c.x, y: c.y, ux, uy, size: c.size, w: l, flags: c.flags, pos, same });
        }
    }
    v
}
pub fn plain(v: &[Run]) -> String {
    let mut o = String::new();
    for (i, r) in v.iter().enumerate() {
        if i > 0 {
            o.push(if r.same { ' ' } else { '\n' });
        }
        o.push_str(r.t.trim_end());
    }
    o
}
