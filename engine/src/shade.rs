//! Degradados: axiales, radiales, por función y mallas (tipos 1 a 7).
use crate::color::{Cs, Func};
use crate::doc::Doc;
use crate::image::pack;
use crate::obj::*;
use crate::raster::{IRect, Mat};
use std::sync::Arc;

pub type RowFn<'a> = Box<dyn Fn(i32, i32, &mut [u32]) + 'a>;

struct Col {
    cs: Arc<Cs>,
    f: Option<Func>,
    t: (f64, f64),
    lut: Vec<u32>,
    night: bool,
}
impl Col {
    fn rgb(&self, c: &[f64]) -> u32 {
        let v = match &self.f {
            Some(f) => self.cs.rgb(&f.eval(c)),
            None => self.cs.rgb(c),
        };
        let v = if self.night { night(v) } else { v };
        pack(v[0] as u32, v[1] as u32, v[2] as u32, 255)
    }
    fn at(&self, s: f64) -> u32 {
        at(&self.lut, s)
    }
}

fn at(lut: &[u32], s: f64) -> u32 {
    lut[(s * 511. + 0.5).clamp(0., 511.) as usize]
}

/// Vértice de una malla: posición en píxeles y color (0-255), o parámetro de la función.
type V = ((f64, f64), [f32; 3]);
/// Donde se pintan los triángulos de una malla.
struct Tris<'a> {
    r: IRect,
    px: &'a mut [u32],
    lut: Option<&'a [u32]>,
}
impl Tris<'_> {
    fn draw(&mut self, a: V, b: V, c: V) {
        let region = self.r;
        let (ys, ye) = (a.0 .1.min(b.0 .1).min(c.0 .1), a.0 .1.max(b.0 .1).max(c.0 .1));
        let y0 = ((ys - 0.5).ceil() as i32).max(region.y0);
        let y1 = ((ye + 0.5).floor() as i32).min(region.y1);
        if y0 >= y1 {
            return;
        }
        let ar = (b.0 .0 - a.0 .0) * (c.0 .1 - a.0 .1) - (c.0 .0 - a.0 .0) * (b.0 .1 - a.0 .1);
        if ar.abs() < 1e-9 || !ar.is_finite() {
            return;
        }
        for y in y0..y1 {
            let fy = y as f64 + 0.5;
            // Intervalo de x cubierto por la fila, con medio píxel de solape contra costuras.
            let (mut lo, mut hi) = (f64::MAX, f64::MIN);
            let cy = fy.clamp(ys, ye);
            for (p, q) in [(a.0, b.0), (b.0, c.0), (c.0, a.0)] {
                if (p.1 <= cy && q.1 >= cy) || (q.1 <= cy && p.1 >= cy) {
                    let x = if p.1 == q.1 { p.0 } else { p.0 + (cy - p.1) / (q.1 - p.1) * (q.0 - p.0) };
                    lo = lo.min(x);
                    hi = hi.max(x);
                    if p.1 == q.1 {
                        lo = lo.min(q.0);
                        hi = hi.max(q.0);
                    }
                }
            }
            let x0 = ((lo - 0.75).ceil().max(-1e9) as i32).max(region.x0);
            let x1 = ((hi + 0.25).floor().min(1e9) as i32 + 1).min(region.x1);
            for x in x0..x1 {
                let fx = x as f64 + 0.5;
                let u = (((b.0 .0 - fx) * (c.0 .1 - fy) - (c.0 .0 - fx) * (b.0 .1 - fy)) / ar).clamp(0., 1.) as f32;
                let v = (((c.0 .0 - fx) * (a.0 .1 - fy) - (a.0 .0 - fx) * (c.0 .1 - fy)) / ar).clamp(0., 1.) as f32;
                let w = (1. - u - v).max(0.);
                // Fuera del triángulo, en el solape, los pesos acotados pueden sumar más de uno.
                let t = 1. / (u + v + w);
                let (u, v, w) = (u * t, v * t, w * t);
                let g = |i: usize| a.1[i] * u + b.1[i] * v + c.1[i] * w;
                self.px[(y - region.y0) as usize * region.w() + (x - region.x0) as usize] =
                    if let Some(l) = self.lut { at(l, g(0) as f64) } else { pack(g(0).min(255.) as u32, g(1).min(255.) as u32, g(2).min(255.) as u32, 255) };
            }
        }
    }
    /// Los triángulos entre filas seguidas de vértices de una retícula, por orden.
    fn grid(&mut self, v: &[V], n: usize) {
        for (p, q) in v.chunks_exact(n).zip(v.chunks_exact(n).skip(1)) {
            for i in 0..n - 1 {
                self.draw(p[i], p[i + 1], q[i]);
                self.draw(p[i + 1], q[i + 1], q[i]);
            }
        }
    }
}

/// Sombreado por función evaluado por lotes.
struct Lots<'a> {
    p: &'a crate::ps::Program,
    /// De píxel a dominio de la función, y de píxel a espacio del sombreado (para /BBox).
    q: Mat,
    inv: Mat,
    dm: [f64; 4],
    pd: &'a [f64],
    pr: &'a [f64],
    bbox: Option<[f64; 4]>,
    night: bool,
}
impl Lots<'_> {
    fn row(&self, r: &mut crate::ps::Regs, y: i32, x0: i32, o: &mut [u32]) {
        const N: usize = crate::ps::N;
        let n = self.pr.len() / 2;
        for (k, o) in o.chunks_mut(N).enumerate() {
            let mut hit = [false; N];
            let (mut xs, mut ys) = ([0.; N], [0.; N]);
            for i in 0..N {
                let (x, yy) = (x0 as f64 + (k * N + i) as f64 + 0.5, y as f64 + 0.5);
                let (a, b) = self.q.pt(x, yy);
                hit[i] = i < o.len() && a >= self.dm[0] && a <= self.dm[1] && b >= self.dm[2] && b <= self.dm[3];
                if let (true, Some(bb)) = (hit[i], self.bbox) {
                    let (u, v) = self.inv.pt(x, yy);
                    hit[i] = u >= bb[0] && u <= bb[2] && v >= bb[1] && v <= bb[3];
                }
                (xs[i], ys[i]) = (a.max(self.pd[0]).min(self.pd[1]), b.max(self.pd[2]).min(self.pd[3]));
            }
            if !hit.contains(&true) {
                o.fill(0);
                continue;
            }
            // Los puntos que no se pintan repiten uno que sí: no alargan las ramas.
            let first = hit.iter().position(|h| *h).unwrap();
            for i in 0..N {
                if !hit[i] {
                    (xs[i], ys[i]) = (xs[first], ys[first]);
                }
            }
            self.p.input(r, 0).0 = xs;
            self.p.input(r, 1).0 = ys;
            self.p.run(r);
            for (i, o) in o.iter_mut().enumerate() {
                let g = |j: usize| (self.p.output(r, j, i).max(self.pr[j * 2]).min(self.pr[j * 2 + 1]).clamp(0., 1.) * 255. + 0.5) as u8;
                let c = if n == 1 { [g(0); 3] } else { [g(0), g(1), g(2)] };
                let c = if self.night { night(c) } else { c };
                *o = if hit[i] { pack(c[0] as u32, c[1] as u32, c[2] as u32, 255) } else { 0 };
            }
        }
    }
}

/// Invierte la luminosidad HSL conservando tono y croma; suaviza los extremos.
pub fn night(c: [u8; 3]) -> [u8; 3] {
    let (mx, mn) = (c[0].max(c[1]).max(c[2]) as i32, c[0].min(c[1]).min(c[2]) as i32);
    c.map(|v| (22 + (v as i32 + 255 - mx - mn) * 208 / 255) as u8)
}

pub fn shader(doc: &Doc, sh: &Obj, res: Option<&Dict>, m: &Mat, region: IRect, nt: bool) -> Option<RowFn<'static>> {
    let d = sh.dict()?;
    let ty = doc.get(d, "ShadingType").int()?;
    let cs = Cs::load(doc, d.get("ColorSpace")?, res)?;
    let f = d.get("Function").and_then(|o| Func::load(doc, o));
    // Una función que no va de la posición a los componentes del color no dice qué pintar.
    if f.as_ref().and_then(|f| f.arity()).is_some_and(|a| a != (if ty == 1 { 2 } else { 1 }, cs.n())) {
        return None;
    }
    let inv = m.inv();
    let dom = doc.nums(d, "Domain");
    let bbox = doc.nums(d, "BBox").filter(|b| b.len() == 4).map(|b| crate::doc::norm([b[0], b[1], b[2], b[3]]));
    let mut col = Col { cs, f, t: (0., 1.), lut: vec![], night: nt };
    let inside = move |x: f64, y: f64| bbox.is_none_or(|b| x >= b[0] && x <= b[2] && y >= b[1] && y <= b[3]);
    let build = |col: &mut Col| {
        col.lut = (0..512).map(|i| col.rgb(&[col.t.0 + (col.t.1 - col.t.0) * i as f64 / 511.])).collect();
    };
    if ty == 1 {
        let dm = dom.filter(|d| d.len() == 4).unwrap_or(vec![0., 1., 0., 1.]);
        let fm = Mat::from(&doc.nums(d, "Matrix").unwrap_or_default()).inv()?;
        let inv = inv?;
        if let Some((p, pd, pr)) = col.f.as_ref().filter(|_| matches!(*col.cs, Cs::Rgb | Cs::Gray)).and_then(|f| f.program(col.cs.n())).filter(|p| p.1.len() == 4) {
            let l = Lots { p: &p, q: inv.then(&fm), inv, dm: [dm[0], dm[1], dm[2], dm[3]], pd, pr, bbox, night: nt };
            // Con mucho cálculo por delante, la zona entera se reparte entre hilos.
            let cost = p.len() as f64 * region.w() as f64 * region.h() as f64;
            #[cfg(not(target_arch = "wasm32"))]
            if cost > 5e7 {
                let w = region.w();
                let mut px = vec![0u32; w * region.h()];
                let next = std::sync::Mutex::new(px.chunks_mut(w).enumerate());
                let n = std::thread::available_parallelism().map_or(1, |n| n.get());
                std::thread::scope(|s| {
                    for _ in 0..n {
                        s.spawn(|| {
                            let mut r = l.p.regs();
                            loop {
                                let Some((i, row)) = next.lock().unwrap().next() else { break };
                                l.row(&mut r, region.y0 + i as i32, region.x0, row);
                            }
                        });
                    }
                });
                return Some(Box::new(move |y, x0, o| {
                    let k = (y - region.y0) as usize * w + (x0 - region.x0) as usize;
                    o.copy_from_slice(&px[k..k + o.len()]);
                }));
            }
            let _ = cost;
            let (pd, pr) = (pd.to_vec(), pr.to_vec());
            let (q, dm) = (l.q, l.dm);
            let regs = std::cell::RefCell::new(p.regs());
            return Some(Box::new(move |y, x0, o| {
                let l = Lots { p: &p, q, inv, dm, pd: &pd, pr: &pr, bbox, night: nt };
                l.row(&mut regs.borrow_mut(), y, x0, o);
            }));
        }
        return Some(Box::new(move |y, x0, o| {
            for (i, p) in o.iter_mut().enumerate() {
                let (u, v) = inv.pt(x0 as f64 + i as f64 + 0.5, y as f64 + 0.5);
                let (a, b) = fm.pt(u, v);
                *p = if inside(u, v) && a >= dm[0] && a <= dm[1] && b >= dm[2] && b <= dm[3] { col.rgb(&[a, b]) } else { 0 };
            }
        }));
    }
    if ty == 2 || ty == 3 {
        if let Some(d) = dom.filter(|d| d.len() >= 2) {
            col.t = (d[0], d[1]);
        }
        build(&mut col);
        let ext: Vec<bool> = doc.get(d, "Extend").arr().map(|a| a.iter().map(|o| matches!(doc.resolve(o), Obj::Bool(true))).collect()).unwrap_or_default();
        let (e0, e1) = (ext.first() == Some(&true), ext.get(1) == Some(&true));
        let c = doc.nums(d, "Coords")?;
        let inv = inv?;
        if ty == 2 {
            let c: [f64; 4] = c.get(..4)?.try_into().ok()?;
            let (dx, dy) = (c[2] - c[0], c[3] - c[1]);
            let l = dx * dx + dy * dy;
            return Some(Box::new(move |y, x0, o| {
                if l > 0. && bbox.is_none() {
                    let (u, v) = inv.pt(x0 as f64 + 0.5, y as f64 + 0.5);
                    let s0 = ((u - c[0]) * dx + (v - c[1]) * dy) / l;
                    let ds = (inv.0[0] * dx + inv.0[1] * dy) / l;
                    if ds.abs() < 1e-12 {
                        o.fill(if (s0 < 0. && !e0) || (s0 > 1. && !e1) { 0 } else { col.at(s0) });
                        return;
                    }
                    for (i, p) in o.iter_mut().enumerate() {
                        let s = s0 + ds * i as f64;
                        *p = if (s < 0. && !e0) || (s > 1. && !e1) { 0 } else { col.at(s) };
                    }
                    return;
                }
                for (i, p) in o.iter_mut().enumerate() {
                    let (u, v) = inv.pt(x0 as f64 + i as f64 + 0.5, y as f64 + 0.5);
                    let s = if l > 0. { ((u - c[0]) * dx + (v - c[1]) * dy) / l } else { 1. };
                    *p = if (s < 0. && !e0) || (s > 1. && !e1) || !inside(u, v) { 0 } else { col.at(s) };
                }
            }));
        }
        let c: [f64; 6] = c.get(..6)?.try_into().ok()?;
        let (dx, dy, dr) = (c[3] - c[0], c[4] - c[1], c[5] - c[2]);
        let a = dx * dx + dy * dy - dr * dr;
        return Some(Box::new(move |y, x0, o| {
            if bbox.is_none() && a.abs() >= 1e-9 {
                // Lo corriente, de ocho en ocho y sin saltos: el compilador hace varios puntos a la vez.
                // Con las mismas cuentas y en el mismo orden que abajo.
                for (g, o) in o.chunks_mut(8).enumerate() {
                    let (mut to, mut on) = ([0f64; 8], [false; 8]);
                    for i in 0..8 {
                        let (u, v) = inv.pt(x0 as f64 + (g * 8 + i) as i32 as f64 + 0.5, y as f64 + 0.5);
                        let (px, py) = (u - c[0], v - c[1]);
                        let b = px * dx + py * dy + c[2] * dr;
                        let q = px * px + py * py - c[2] * c[2];
                        let disc = b * b - a * q;
                        // Raíz de un negativo: no es un número, y ninguna comparación con él se cumple.
                        let r = disc.sqrt();
                        let (s, t) = ((b + r) / a, (b - r) / a);
                        let (s, t) = if s > t { (s, t) } else { (t, s) };
                        let ok = |s: f64| (c[2] + s * dr >= 0.) & ((s >= 0.) | (e0 & (s < 0.))) & ((s <= 1.) | (e1 & (s > 1.)));
                        to[i] = if ok(s) { s } else { t };
                        on[i] = ok(s) | ok(t);
                    }
                    for ((p, s), on) in o.iter_mut().zip(to).zip(on) {
                        *p = if on { col.at(s) } else { 0 };
                    }
                }
                return;
            }
            for (i, p) in o.iter_mut().enumerate() {
                *p = 0;
                let (u, v) = inv.pt(x0 as f64 + i as f64 + 0.5, y as f64 + 0.5);
                if !inside(u, v) {
                    continue;
                }
                let (px, py) = (u - c[0], v - c[1]);
                let b = px * dx + py * dy + c[2] * dr;
                let q = px * px + py * py - c[2] * c[2];
                let roots = if a.abs() < 1e-9 {
                    if b == 0. {
                        continue;
                    }
                    [q / (2. * b); 2]
                } else {
                    let disc = b * b - a * q;
                    if disc < 0. {
                        continue;
                    }
                    let r = disc.sqrt();
                    let (s, t) = ((b + r) / a, (b - r) / a);
                    [s.max(t), s.min(t)]
                };
                for s in roots {
                    if c[2] + s * dr >= 0. && (s >= 0. || e0) && (s <= 1. || e1) {
                        *p = col.at(s);
                        break;
                    }
                }
            }
        }));
    }
    // ---- Mallas ----
    let st = sh.stream()?;
    let b = doc.data(st);
    let gi = |k: &str| doc.get(d, k).int().unwrap_or(0) as u32;
    let (bc, bk, bf) = (gi("BitsPerCoordinate"), gi("BitsPerComponent"), gi("BitsPerFlag"));
    let dec = doc.nums(d, "Decode")?;
    if bc == 0 || bk == 0 || bc > 32 || bk > 16 || dec.len() < 6 {
        return None;
    }
    let nc = if col.f.is_some() { 1 } else { col.cs.n() };
    if dec.len() < 4 + nc * 2 {
        return None;
    }
    if col.f.is_some() {
        col.t = (dec[4], dec[5]);
        build(&mut col);
    }
    let mut pos = 0usize;
    let total = b.len() * 8;
    let bits = |pos: &mut usize, n: u32| -> f64 {
        // Hasta 32 bits que empiezan en cualquiera: caben en cinco bytes.
        let i = *pos >> 3;
        let w = match b.get(i..i + 8) {
            Some(w) => u64::from_be_bytes(w.try_into().unwrap()),
            None => (0..8).fold(0, |v, k| v << 8 | b.get(i + k).copied().unwrap_or(0) as u64),
        };
        let v = (w << (*pos & 7)).checked_shr(64 - n).unwrap_or(0);
        *pos += n as usize;
        v as f64
    };
    let cm = ((1u64 << bc) - 1) as f64;
    let km = ((1u64 << bk) - 1) as f64;
    let coord = |pos: &mut usize| {
        let x = dec[0] + bits(pos, bc) / cm * (dec[1] - dec[0]);
        let y = dec[2] + bits(pos, bc) / cm * (dec[3] - dec[2]);
        m.pt(x, y)
    };
    // Color de vértice: t normalizado, o RGB.
    let color = |pos: &mut usize| -> [f32; 3] {
        let mut few = [0f64; 4];
        let mut many = vec![];
        let c = if nc <= 4 {
            &mut few[..nc]
        } else {
            many.resize(nc, 0.);
            &mut many[..]
        };
        for (i, c) in c.iter_mut().enumerate() {
            *c = dec[4 + i * 2] + bits(pos, bk) / km * (dec[5 + i * 2] - dec[4 + i * 2]);
        }
        if col.f.is_some() {
            return [((c[0] - col.t.0) / (col.t.1 - col.t.0)) as f32, 0., 0.];
        }
        let v = col.rgb(c);
        [(v & 255) as f32, (v >> 8 & 255) as f32, (v >> 16 & 255) as f32]
    };
    if region.empty() {
        return None;
    }
    let mut px = vec![0u32; region.w() * region.h()];
    let w = region.w();
    let lut = col.f.is_some().then_some(&col.lut[..]);
    let mut all = Tris { r: region, px: &mut px, lut };
    let mut tri = |a: V, b: V, c: V| all.draw(a, b, c);
    match ty {
        4 => {
            let mut v: Vec<V> = vec![];
            while pos + (bf + 2 * bc + nc as u32 * bk) as usize <= total {
                let f = bits(&mut pos, bf) as u32 & 3;
                let p = (coord(&mut pos), color(&mut pos));
                pos = pos.div_ceil(8) * 8;
                if f == 0 || v.len() < 3 {
                    if v.len() >= 3 {
                        v.clear();
                    }
                    v.push(p);
                    if v.len() < 3 {
                        continue;
                    }
                } else {
                    v = if f == 1 { vec![v[1], v[2], p] } else { vec![v[0], v[2], p] };
                }
                tri(v[0], v[1], v[2]);
            }
        }
        5 => {
            let n = gi("VerticesPerRow") as usize;
            if n < 2 {
                return None;
            }
            // Por tandas de filas; la última de cada una es la primera de la siguiente.
            const ROWS: usize = 64;
            let mut v: Vec<V> = vec![];
            let mut more = true;
            while more {
                while more && v.len() < ROWS * n {
                    more = pos < total && pos + (2 * bc + nc as u32 * bk) as usize * n <= total + 7;
                    if more {
                        for _ in 0..n {
                            v.push((coord(&mut pos), color(&mut pos)));
                            pos = pos.div_ceil(8) * 8;
                        }
                    }
                }
                #[cfg(not(target_arch = "wasm32"))]
                let bands = if v.len() < 20_000 { 1 } else { std::thread::available_parallelism().map_or(1, |n| n.get()) };
                #[cfg(target_arch = "wasm32")]
                let bands = 1;
                // Cada hilo pinta su franja con todos los triángulos, en el mismo orden.
                let step = region.h().div_ceil(bands);
                let band = |(i, px): (usize, &mut [u32])| {
                    let y = region.y0 + (i * step) as i32;
                    let r = IRect::new(region.x0, y, region.x1, y + (px.len() / w) as i32);
                    Tris { r, px, lut }.grid(&v, n);
                };
                if bands < 2 {
                    band((0, &mut px));
                } else {
                    std::thread::scope(|s| px.chunks_mut(step * w).enumerate().for_each(|b| drop(s.spawn(|| band(b)))));
                }
                let k = v.len().saturating_sub(n);
                v.drain(..k);
            }
        }
        6 | 7 => {
            let np = if ty == 6 { 12 } else { 16 };
            let mut pp = [(0f64, 0f64); 16];
            let mut cc = [[0f32; 3]; 4];
            while pos + (bf + 8 * bc) as usize <= total {
                let f = bits(&mut pos, bf) as usize & 3;
                let (mut st, mut sc) = (0, 0);
                if f > 0 {
                    let o = pp;
                    let k = cc;
                    let i = f * 3;
                    pp[..4].copy_from_slice(&[o[i], o[i + 1], o[i + 2], o[(i + 3) % 12]]);
                    cc[0] = k[f];
                    cc[1] = k[(f + 1) % 4];
                    st = 4;
                    sc = 2;
                }
                for p in pp.iter_mut().take(np).skip(st) {
                    *p = coord(&mut pos);
                }
                for c in cc.iter_mut().skip(sc) {
                    *c = color(&mut pos);
                }
                pos = pos.div_ceil(8) * 8;
                // Rejilla 4×4 [columna u][fila v] a partir del orden perimetral.
                let q = &pp;
                let mut g = [[(0f64, 0f64); 4]; 4];
                for (i, (u, v)) in [(0, 0), (0, 1), (0, 2), (0, 3), (1, 3), (2, 3), (3, 3), (3, 2), (3, 1), (3, 0), (2, 0), (1, 0)].iter().enumerate() {
                    g[*u][*v] = q[i];
                }
                if ty == 7 {
                    g[1][1] = q[12];
                    g[1][2] = q[13];
                    g[2][2] = q[14];
                    g[2][1] = q[15];
                } else {
                    let k = |a: [(usize, usize); 8]| {
                        let c = [-4., 6., 6., -2., -2., 3., 3., -1.];
                        a.iter().zip(c).fold((0., 0.), |s, (i, c)| (s.0 + g[i.0][i.1].0 * c / 9., s.1 + g[i.0][i.1].1 * c / 9.))
                    };
                    let a = k([(0, 0), (0, 1), (1, 0), (0, 3), (3, 0), (3, 1), (1, 3), (3, 3)]);
                    let b = k([(0, 3), (0, 2), (1, 3), (0, 0), (3, 3), (3, 2), (1, 0), (3, 0)]);
                    let c = k([(3, 0), (3, 1), (2, 0), (3, 3), (0, 0), (0, 1), (2, 3), (0, 3)]);
                    let d = k([(3, 3), (3, 2), (2, 3), (3, 0), (0, 3), (0, 2), (2, 0), (0, 0)]);
                    g[1][1] = a;
                    g[1][2] = b;
                    g[2][1] = c;
                    g[2][2] = d;
                }
                let bb = g.iter().flatten().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |r, p| [r[0].min(p.0), r[1].min(p.1), r[2].max(p.0), r[3].max(p.1)]);
                if IRect::out(bb).and(&region).empty() {
                    continue;
                }
                let n = (((bb[2] - bb[0]).max(bb[3] - bb[1]) / 6.).ceil()).clamp(2., 24.) as usize;
                let bz = |t: f64| {
                    let u = 1. - t;
                    [u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t]
                };
                let pt = |i: usize, j: usize| -> V {
                    let (u, v) = (i as f64 / n as f64, j as f64 / n as f64);
                    let (a, b) = (bz(u), bz(v));
                    let mut p = (0., 0.);
                    for x in 0..4 {
                        for y in 0..4 {
                            p.0 += g[x][y].0 * a[x] * b[y];
                            p.1 += g[x][y].1 * a[x] * b[y];
                        }
                    }
                    let (u, v) = (u as f32, v as f32);
                    (p, std::array::from_fn(|k| (1. - u) * ((1. - v) * cc[0][k] + v * cc[1][k]) + u * (v * cc[2][k] + (1. - v) * cc[3][k])))
                };
                let grid: Vec<V> = (0..=n).flat_map(|i| (0..=n).map(move |j| (i, j))).map(|(i, j)| pt(i, j)).collect();
                for i in 0..n {
                    for j in 0..n {
                        let k = i * (n + 1) + j;
                        tri(grid[k], grid[k + 1], grid[k + n + 1]);
                        tri(grid[k + 1], grid[k + n + 2], grid[k + n + 1]);
                    }
                }
            }
        }
        _ => return None,
    }
    Some(Box::new(move |y, x0, o| {
        for (i, p) in o.iter_mut().enumerate() {
            let x = x0 + i as i32;
            let show = y >= region.y0 && y < region.y1 && x >= region.x0 && x < region.x1
                && (bbox.is_none() || inv.is_some_and(|m| { let p = m.pt(x as f64 + 0.5, y as f64 + 0.5); inside(p.0, p.1) }));
            *p = if show { px[(y - region.y0) as usize * region.w() + (x - region.x0) as usize] } else { 0 };
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    /// En el solape de medio píxel el color no se sale del de los vértices.
    #[test]
    fn malla_lisa() {
        let r = IRect::new(0, 0, 40, 40);
        let mut px = vec![0; 1600];
        let c = [100., 150., 200.];
        // Triángulos menores que un píxel.
        let v: Vec<V> = (0..60 * 60).map(|i| (((i % 60) as f64 * 0.7, (i / 60) as f64 * 0.7), c)).collect();
        Tris { r, px: &mut px, lut: None }.grid(&v, 60);
        for p in px {
            let d = [0, 8, 16].map(|s| (p >> s & 255) as f32);
            assert!(d.iter().zip(c).all(|(a, b)| (a - b).abs() <= 1.), "{d:?}");
        }
    }
}
