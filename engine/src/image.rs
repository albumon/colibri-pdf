//! Imágenes: decodificación, conversión de color y reducción a la escala visible.
use crate::color::Cs;
use crate::doc::Doc;
use crate::obj::*;
use crate::{ccitt, jbig2, jpeg, jpx};
use std::sync::Arc;

pub struct Img {
    pub w: usize,
    pub h: usize,
    /// RGBA premultiplicado.
    pub px: Vec<u32>,
    /// Es una máscara: sólo cuenta el canal alfa.
    pub stencil: bool,
}

#[inline(always)]
pub fn pack(r: u32, g: u32, b: u32, a: u32) -> u32 {
    r | g << 8 | b << 16 | a << 24
}

struct Src {
    w: usize,
    h: usize,
    n: usize,
    bpc: usize,
    data: Vec<u8>,
    /// Factor ya aplicado por el códec.
    shift: u32,
    cs: Option<Arc<Cs>>,
    alpha: Option<usize>,
}

/// Decodifica con una reducción aproximada de `scale` píxeles fuente por píxel destino.
/// `scale` es cuántas muestras caben en un píxel; con `area`, el dibujo sabe promediar lo que quede
/// por reducir y a las imágenes gigantes les conviene llegar con algo de sobra.
pub fn load(doc: &Doc, s: &Stream, res: Option<&Dict>, scale: f64, area: bool) -> Option<Img> {
    load_d(doc, s, res, scale, area, 0)
}
fn load_d(doc: &Doc, s: &Stream, res: Option<&Dict>, scale: f64, area: bool, depth: u32) -> Option<Img> {
    let d = &s.dict;
    let mut w = doc.get2(d, "Width", "W").int().unwrap_or(0).max(0) as usize;
    let mut h = doc.get2(d, "Height", "H").int().unwrap_or(0).max(0) as usize;
    let stencil = matches!(doc.get2(d, "ImageMask", "IM"), Obj::Bool(true));
    let mut bpc = doc.get2(d, "BitsPerComponent", "BPC").int().unwrap_or(if stencil { 1 } else { 8 }) as usize;
    if stencil {
        bpc = 1;
    }
    let cso = doc.get2(d, "ColorSpace", "CS");
    let mut cs = if stencil { None } else { Cs::load(doc, &cso, res) };
    if !stencil && scale >= 2. && bpc == 8 {
        // Hasta cuatro muestras por píxel, sin pasar de 16 millones.
        let fine = (scale / 4.).max((w as f64 * h as f64 / (1 << 24) as f64).sqrt()).ceil() as usize;
        let r = if area { fine.clamp(1, scale as usize) } else { scale as usize };
        if let Some(i) = giant(doc, s, w, h, cs.as_ref(), r, 128 << 20) {
            return Some(i);
        }
        // Las grandes a secas, igual, si promediar antes de pasar a color no cambia nada.
        if let Some(i) = cs.as_ref().filter(|c| c.n() == 1 || matches!(***c, Cs::Rgb)).and_then(|c| giant(doc, s, w, h, Some(c), scale as usize, 4 << 20)) {
            return Some(i);
        }
    }
    let (data, codec) = doc.data_img(s);
    // `scale` llega sin acotar para que la máscara, a veces más fina, conserve su detalle.
    let (raw, scale) = (scale, scale.max(1.));
    let factor = scale as usize;
    let mut want = 0;
    while want < 3 && 2 << want <= factor {
        want += 1;
    }
    let src = match codec {
        Some((f, p)) => match &f[..] {
            "DCTDecode" | "DCT" => {
                let j = jpeg::decode(&data, want, p.get("ColorTransform").and_then(|o| o.int()))?;
                let (fw, fh, _) = jpeg::info(&data)?;
                w = fw;
                h = fh;
                Src { w: j.w, h: j.h, n: j.n, bpc: 8, data: j.data, shift: want, cs: None, alpha: None }
            }
            "JPXDecode" => {
                let j = jpx::decode(&data, if factor >= 2 { (factor as f64).log2() as usize } else { 0 })?;
                // Deducir la reducción efectiva a partir del tamaño.
                let full = w.max(1);
                let mut sh = 0;
                while sh < 8 && full >> (sh + 1) >= j.w.max(1) && w > 0 && j.w.abs_diff(full.div_ceil(1 << (sh + 1))) <= 1 {
                    sh += 1;
                }
                if w == 0 {
                    w = j.w;
                    h = j.h;
                }
                let colors = j.n - j.alpha.is_some() as usize;
                let c = match (j.cs, colors) {
                    (12, _) | (_, 4) => Cs::Cmyk,
                    (_, 1 | 2) => Cs::Gray,
                    _ => Cs::Rgb,
                };
                let mut data = j.data;
                if (j.cs == 18 || j.sub && j.cs != 16) && colors == 3 {
                    for p in data.chunks_exact_mut(j.n) {
                        let (y, cb, cr) = (p[0] as f32, p[1] as f32 - 128., p[2] as f32 - 128.);
                        p[0] = (y + 1.402 * cr) as u8;
                        p[1] = (y - 0.344 * cb - 0.714 * cr) as u8;
                        p[2] = (y + 1.772 * cb) as u8;
                    }
                }
                let sm = doc.get(d, "SMaskInData").int().unwrap_or(0);
                if sm == 2 {
                    if let Some(i) = j.alpha {
                        // Opacidad premultiplicada: deshacerla para el camino común.
                        let t = doc.nums(d, "Matte").unwrap_or_default();
                        for p in data.chunks_exact_mut(j.n) {
                            let a = p[i] as f64 / 255.;
                            for (k, v) in p[..i].iter_mut().enumerate() {
                                let m = t.get(k).copied().unwrap_or(0.) * 255.;
                                *v = if a > 0. { (m + (*v as f64 - m) / a).clamp(0., 255.) as u8 } else { 0 };
                            }
                        }
                    }
                }
                Src { w: j.w, h: j.h, n: j.n, bpc: 8, data, shift: sh, cs: Some(Arc::new(c)), alpha: j.alpha }
            }
            "CCITTFaxDecode" | "CCF" => {
                let p = ccitt::Params::from(&p, h);
                let (o, _) = ccitt::decode(&data, &p);
                if h == 0 {
                    h = o.len() / p.cols.div_ceil(8);
                }
                Src { w: p.cols, h: o.len() / p.cols.div_ceil(8), n: 1, bpc: 1, data: o, shift: 0, cs: None, alpha: None }
            }
            "JBIG2Decode" => {
                let g = p.get("JBIG2Globals").map(|o| doc.resolve(o)).and_then(|o| o.stream().map(|s| doc.data(s))).unwrap_or_default();
                let b = jbig2::decode(&g, &data, w, h).filter(|_| w > 0 && h > 0)?;
                // Empaquetar: en PDF 1 = negro equivale a muestra 0.
                let rb = w.div_ceil(8);
                let mut o = vec![0xffu8; rb * h];
                for (o, l) in o.chunks_exact_mut(rb).zip(b.d.chunks_exact(w)) {
                    for (o, l) in o.iter_mut().zip(l.chunks(8)) {
                        *o = !l.iter().enumerate().fold(0, |a, (i, v)| a | ((*v != 0) as u8) << (7 - i));
                    }
                }
                Src { w, h, n: 1, bpc: 1, data: o, shift: 0, cs: None, alpha: None }
            }
            _ => return None,
        },
        None => {
            let n = cs.as_ref().map_or(1, |c| c.n().max(1));
            Src { w, h, n, bpc, data, shift: 0, cs: None, alpha: None }
        }
    };
    if src.w == 0 || src.h == 0 || w == 0 || h == 0 || !matches!(src.bpc, 1 | 2 | 4 | 8 | 16) || w.checked_mul(h)? > 1 << 29 {
        return None;
    }
    let colors = src.n - src.alpha.is_some() as usize;
    if !stencil && cs.as_ref().is_none_or(|c| c.n() != colors) {
        cs = src.cs.clone().filter(|c| c.n() == colors).or_else(|| Some(Arc::new(match colors { 1 | 2 => Cs::Gray, 4 => Cs::Cmyk, _ => Cs::Rgb })));
    }
    let r = (scale / (1u32 << src.shift) as f64).max(1.) as usize;
    let dec = doc.get2(d, "Decode", "D").arr().map(|a| doc.num_arr(a));
    if stencil {
        let inv = dec.as_ref().is_some_and(|d| d.first() == Some(&1.));
        return Some(stencil_img(&src, r, inv));
    }
    let cs = cs?;
    let mask = doc.get(d, "Mask");
    let key: Option<Vec<i64>> = mask.arr().map(|a| a.iter().map(|o| doc.resolve(o).int().unwrap_or(0)).collect());
    let mut img = convert(&src, r, &cs, dec, key);
    // Transparencia: SMask, máscara explícita o alfa del propio JPX.
    let sm = doc.get(d, "SMask");
    let m = sm.stream().or(mask.stream());
    if let (Some(m), true) = (m, depth == 0) {
        let mw = doc.get2(&m.dict, "Width", "W").num().unwrap_or(w as f64);
        let explicit = sm.stream().is_none();
        if let Some(a) = load_d(doc, m, res, raw * mw / w as f64, false, 1) {
            let matte = doc.nums(&m.dict, "Matte").map(|c| cs.rgb(&c));
            img = with_alpha(img, &a, explicit, matte);
        }
    }
    Some(img)
}

/// Imagen de `least` bytes o más sin comprimir: se reduce por áreas según se descomprime, sin
/// llegar a tenerla entera en memoria.
fn giant(doc: &Doc, s: &Stream, w: usize, h: usize, cs: Option<&Arc<Cs>>, r: usize, least: usize) -> Option<Img> {
    let cs = cs?;
    let n = cs.n();
    let rb = w.checked_mul(n)?;
    if n == 0 || n > 4 || rb.checked_mul(h)? < least || ["Mask", "SMask"].iter().any(|k| !doc.get(&s.dict, k).is_null()) {
        return None;
    }
    // Un `Decode` que no cambia nada no estorba.
    let dec = doc.get2(&s.dict, "Decode", "D");
    if !dec.is_null() && !dec.arr().is_some_and(|a| doc.num_arr(a) == cs.decode(8)) {
        return None;
    }
    let f = doc.filters(s);
    let int = |p: &Dict, k: &str, d: i64| p.get(k).and_then(|o| o.int()).unwrap_or(d);
    let (flate, png) = match &f[..] {
        [] => (false, false),
        [(k, p)] if matches!(&k[..], "FlateDecode" | "Fl") => match int(p, "Predictor", 1) {
            ..=1 => (true, false),
            // Filas PNG del ancho de la imagen: se deshacen una a una.
            10.. if int(p, "Colors", 1) == n as i64 && int(p, "BitsPerComponent", 8) == 8 && int(p, "Columns", 1) == w as i64 => (true, true),
            _ => return None,
        },
        _ => return None,
    };
    let (off, len) = doc.span(s)?;
    // Deflate no pasa de 1032 a 1: si no puede haber tantos datos, las medidas mienten.
    if (len as usize).saturating_mul(if flate { 1040 } else { 1 }) < rb * h {
        return None;
    }
    let (ow, oh) = (w.div_ceil(r), h.div_ceil(r));
    // Con paleta o tinta, la muestra no es proporcional al color: se promedian los colores.
    let lut = (n == 1 && !matches!(**cs, Cs::Gray)).then(|| (0..256).map(|v| cs.rgb(&[ramp(cs, v)])).map(|c| c[0] as u64 | (c[1] as u64) << 21 | (c[2] as u64) << 42).collect::<Vec<_>>());
    let (on, cs) = if lut.is_some() { (3, &Arc::new(Cs::Rgb)) } else { (n, cs) };
    let mut red = Reduce { w, n, on, lut, r, rb, h, row: vec![], y: 0, sum: vec![0; rb], acc: vec![0; ow * on], out: Vec::with_capacity(ow * oh * on) };
    let mut rows = Rows { rb, n, png: png.then(|| (vec![], vec![])) };
    let mut pos = 0;
    let mut next = |b: &mut Vec<u8>| {
        let k = (len - pos).min(1 << 20) as usize;
        let a = b.len();
        b.resize(a + k, 0);
        doc.read_at(off + pos, &mut b[a..]);
        pos += k as u64;
        pos < len
    };
    let mut go = |out: &mut dyn FnMut(&[u8]) -> bool| {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(n) = crate::filter::gang::team(len).filter(|_| flate) {
            return crate::filter::gang::inflate(len, n, &mut |p, b| doc.read_at(off + p, b), &mut |b| out(&b));
        }
        if flate {
            crate::filter::inflate_chunks(&mut next, out);
        } else {
            let mut b = vec![];
            loop {
                b.clear();
                let more = next(&mut b);
                if !out(&b) || !more {
                    break;
                }
            }
        }
    };
    #[cfg(not(target_arch = "wasm32"))]
    {
        // Un hilo descomprime, otro deshace los filtros PNG, si los hay, y otro promedia.
        let (tx, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(8);
        red = std::thread::scope(|sc| {
            let t = sc.spawn(move || {
                let mut red = red;
                for b in rx {
                    if !red.push(&b) {
                        break;
                    }
                }
                red
            });
            if png {
                let (raw, rx) = std::sync::mpsc::sync_channel::<Vec<u8>>(8);
                sc.spawn(move || {
                    let mut buf = Vec::with_capacity(1 << 20);
                    for b in rx {
                        let ok = rows.push(&b, &mut |l| {
                            buf.extend_from_slice(l);
                            buf.len() < 1 << 20 || tx.send(std::mem::replace(&mut buf, Vec::with_capacity(1 << 20))).is_ok()
                        });
                        if !ok {
                            return;
                        }
                    }
                    let _ = tx.send(buf);
                });
                go(&mut |b| raw.send(b.to_vec()).is_ok());
            } else {
                go(&mut |b| tx.send(b.to_vec()).is_ok());
                drop(tx);
            }
            t.join().unwrap()
        });
    }
    #[cfg(target_arch = "wasm32")]
    go(&mut |b| rows.push(b, &mut |l| red.push(l)));
    red.end();
    red.out.resize(ow * oh * on, 0);
    let src = Src { w: ow, h: oh, n: on, bpc: 8, data: red.out, shift: 0, cs: None, alpha: None };
    Some(convert(&src, 1, cs, None, None))
}
/// Deshace los filtros PNG, si los hay, fila a fila.
struct Rows {
    rb: usize,
    n: usize,
    /// Fila en curso y fila anterior, cada una con el byte de su filtro delante.
    png: Option<(Vec<u8>, Vec<u8>)>,
}
impl Rows {
    /// `out` recibe filas enteras (o los trozos tal cual, sin filtros) y dice si quiere más.
    fn push(&mut self, mut b: &[u8], out: &mut dyn FnMut(&[u8]) -> bool) -> bool {
        let Some((cur, up)) = &mut self.png else { return out(b) };
        while !b.is_empty() {
            let k = (self.rb + 1 - cur.len()).min(b.len());
            cur.extend_from_slice(&b[..k]);
            b = &b[k..];
            if cur.len() > self.rb {
                crate::filter::unpng(cur[0], &mut cur[1..], up.get(1..).unwrap_or(&[]), self.rb, self.n);
                if !out(&cur[1..]) {
                    return false;
                }
                std::mem::swap(cur, up);
                cur.clear();
            }
        }
        true
    }
}
/// Componente que corresponde a la muestra de 8 bits `v`.
fn ramp(cs: &Cs, v: usize) -> f64 {
    let d = cs.decode(8);
    d[0] + v as f64 / 255. * (d[1] - d[0])
}
/// Acumula filas de bytes y emite medias de celdas de r × r.
struct Reduce {
    w: usize,
    n: usize,
    /// Componentes que salen: los de entrada, o RGB si hay tabla.
    on: usize,
    /// Color de cada muestra, con 21 bits por canal.
    lut: Option<Vec<u64>>,
    r: usize,
    rb: usize,
    h: usize,
    row: Vec<u8>,
    y: usize,
    /// Sumas de cada byte de las últimas filas; 257 filas de 8 bits caben justas en 16.
    sum: Vec<u16>,
    acc: Vec<u32>,
    out: Vec<u8>,
}
impl Reduce {
    fn push(&mut self, mut b: &[u8]) -> bool {
        while !b.is_empty() && self.y < self.h {
            if self.row.is_empty() && b.len() >= self.rb {
                let (a, c) = b.split_at(self.rb);
                self.line(a);
                b = c;
                continue;
            }
            let k = (self.rb - self.row.len()).min(b.len());
            self.row.extend_from_slice(&b[..k]);
            b = &b[k..];
            if self.row.len() == self.rb {
                let row = std::mem::take(&mut self.row);
                self.line(&row);
                self.row = row;
                self.row.clear();
            }
        }
        self.y < self.h
    }
    fn line(&mut self, l: &[u8]) {
        let (n, r) = (self.n, self.r);
        match n {
            1 if self.lut.is_some() => {
                let lut: &[u64; 256] = self.lut.as_deref().unwrap().try_into().unwrap();
                for (a, c) in self.acc.chunks_exact_mut(3).zip(l.chunks(r)) {
                    // Hasta 8192 sumandos de 8 bits caben en 21.
                    for c in c.chunks(8192) {
                        let t: u64 = c.iter().map(|v| lut[*v as usize]).sum();
                        a.iter_mut().enumerate().for_each(|(i, a)| *a += (t >> (21 * i)) as u32 & 0x1fffff);
                    }
                }
            }
            _ => {
                // Primero se suman filas enteras, que se vectoriza bien, y al final las columnas.
                for (a, v) in self.sum.iter_mut().zip(l) {
                    *a += *v as u16;
                }
                if (self.y % r + 1).is_multiple_of(257) || (self.y + 1).is_multiple_of(r) {
                    self.fold();
                }
            }
        }
        self.y += 1;
        if self.y % r == 0 {
            self.flush(r);
        }
    }
    /// Pasa a las celdas lo sumado por filas.
    fn fold(&mut self) {
        let n = self.n;
        for (a, c) in self.acc.chunks_exact_mut(n).zip(self.sum.chunks(n * self.r)) {
            for c in c.chunks_exact(n) {
                a.iter_mut().zip(c).for_each(|(a, v)| *a += *v as u32);
            }
        }
        self.sum.fill(0);
    }
    fn flush(&mut self, rows: usize) {
        for (x, a) in self.acc.chunks_exact_mut(self.on).enumerate() {
            let k = (((x + 1) * self.r).min(self.w) - x * self.r) as u32 * rows as u32;
            for v in a {
                self.out.push(((*v + k / 2) / k) as u8);
                *v = 0;
            }
        }
    }
    fn end(&mut self) {
        if self.y % self.r > 0 {
            if self.lut.is_none() {
                self.fold();
            }
            self.flush(self.y % self.r);
        }
    }
}

fn stencil_img(s: &Src, r: usize, inv: bool) -> Img {
    let (ow, oh) = (s.w.div_ceil(r), s.h.div_ceil(r));
    let rb = (s.w * s.n * s.bpc).div_ceil(8);
    let mut px = vec![0u32; ow * oh];
    let mut acc = vec![0u32; ow];
    for y in 0..oh {
        acc.fill(0);
        let y1 = ((y + 1) * r).min(s.h);
        for sy in y * r..y1 {
            let row = s.data.get(sy * rb..).unwrap_or(&[]);
            if s.bpc == 1 && s.n == 1 && row.len() >= rb {
                for (x, a) in acc.iter_mut().enumerate() {
                    let e = ((x + 1) * r).min(s.w);
                    let mut k = 0;
                    if r == 1 {
                        k = (row[x >> 3] >> (7 - (x & 7)) & 1) as u32;
                    } else {
                        let (x, j) = (x * r, (e - 1) >> 3);
                        let (i, h, t) = (x >> 3, 0xffu8 >> (x & 7), 0xffu8 << (7 - ((e - 1) & 7)));
                        for (q, v) in row[i..=j].iter().enumerate() {
                            let v = if q == 0 { v & h } else { *v };
                            k += (if i + q == j { v & t } else { v }).count_ones();
                        }
                    }
                    *a += if inv { k } else { (e - x * r) as u32 - k };
                }
                continue;
            }
            for x in 0..s.w {
                let v = if s.bpc == 1 { row.get(x >> 3).map_or(1, |b| b >> (7 - (x & 7)) & 1) } else { (row.get(x * s.n).copied().unwrap_or(255) > 127) as u8 };
                acc[x / r] += ((v == 0) != inv) as u32;
            }
        }
        for x in 0..ow {
            let cnt = ((((x + 1) * r).min(s.w) - x * r) * (y1 - y * r)) as u32;
            let a = (acc[x] * 255 + cnt / 2) / cnt;
            px[y * ow + x] = pack(a, a, a, a);
        }
    }
    Img { w: ow, h: oh, px, stencil: true }
}

/// Puntos a partir de los que se reparte la conversión entre hilos.
const HEAVY: usize = 1 << 19;
/// Filas por tanda: unas pocas por hilo, para que cada una aproveche lo que va aprendiendo.
fn tall(rows: usize) -> usize {
    rows.div_ceil(24).max(8)
}
fn convert(s: &Src, r: usize, cs: &Arc<Cs>, dec: Option<Vec<f64>>, key: Option<Vec<i64>>) -> Img {
    let (ow, oh) = (s.w.div_ceil(r), s.h.div_ceil(r));
    let rb = (s.w * s.n * s.bpc).div_ceil(8);
    let n = s.n;
    let nc = n - s.alpha.is_some() as usize;
    let max = if s.bpc == 16 { 255. } else { ((1u32 << s.bpc) - 1) as f64 };
    let mut defd = cs.decode(s.bpc.min(8) as u32);
    while defd.len() < nc * 2 {
        defd.extend([0., 1.]);
    }
    let dec = dec.filter(|d| d.len() >= nc * 2);
    let identity = dec.as_ref().is_none_or(|d| d[..nc * 2] == defd[..nc * 2]);
    let dec = dec.unwrap_or(defd);
    let inverted = !identity && nc != 0 && dec[..nc * 2].chunks_exact(2).all(|c| c == [1., 0.]);
    let simple = cs.n() == nc && matches!(**cs, Cs::Gray | Cs::Rgb) && (identity || inverted);
    // Con pocos puntos no compensa preparar la tabla.
    let inks = if nc == 4 && (identity || inverted) && s.w * s.h > 1 << 16 { cs.inks() } else { None };
    let mul = if s.bpc < 8 { 255 / ((1u32 << s.bpc) - 1) as u8 } else { 1 };
    let full = |v: u8| if inverted { 255 - v * mul } else { v * mul };
    let map = |v: u8, i: usize| dec[i * 2] + v as f64 / max * (dec[i * 2 + 1] - dec[i * 2]);
    // Un componente: tabla de 256 colores.
    let lut: Option<Vec<[u8; 3]>> = (nc == 1).then(|| (0..256).map(|v| cs.rgb(&[map(v as u8, 0)])).collect());
    if let (Some(l), 1, true) = (&lut, n, key.is_none()) {
        return Img { w: ow, h: oh, px: convert1(s, r, rb, l), stencil: false };
    }
    // Caché directa de colores ya convertidos (clave + 1 en la mitad alta).
    let memo = vec![0u64; if lut.is_some() || simple || inks.is_some() || nc > 4 { 0 } else { 1 << 14 }];
    let mut px = vec![0u32; ow * oh];
    let key = key.filter(|k| k.len() >= nc * 2);
    let rgb8 = simple && n == 3 && nc == 3 && identity && key.is_none() && s.bpc == 8;
    // Sin transparencia ni reducción, cada color va derecho a su sitio.
    let direct = r == 1 && s.alpha.is_none() && key.is_none() && (rgb8 || inks.is_some());
    let tall = tall(oh);
    // Color a color y sin tabla, compensa repartirse antes.
    let heavy = if memo.is_empty() { HEAVY } else { 1 << 14 };
    crate::par::each(px.chunks_mut(ow * tall), s.w * s.h > heavy, |i, px| {
    let (mut memo, mut line, mut acc) = (memo.clone(), vec![0u8; s.w * n], vec![[0u32; 4]; ow]);
    let mut by = (0, 0);
    for (y, px) in (i * tall..).zip(px.chunks_exact_mut(ow)) {
        acc.fill([0; 4]);
        let y1 = ((y + 1) * r).min(s.h);
        for sy in y * r..y1 {
            let row = s.data.get(sy * rb..).unwrap_or(&[]);
            let whole = s.bpc == 8 && row.len() >= line.len();
            match s.bpc {
                8 if whole => {}
                8 => {
                    line[..row.len()].copy_from_slice(row);
                    line[row.len()..].fill(0);
                }
                16 => line.iter_mut().enumerate().for_each(|(i, v)| *v = row.get(i * 2).copied().unwrap_or(0)),
                b => {
                    let m = (1u8 << b) - 1;
                    line.iter_mut().enumerate().for_each(|(i, v)| *v = row.get(i * b / 8).copied().unwrap_or(0) >> (8 - b - i * b % 8) & m);
                }
            }
            let line = if whole { &row[..line.len()] } else { &line[..] };
            if let (true, Some(t)) = (direct, inks) {
                for (o, p) in px.iter_mut().zip(line.chunks_exact(4)) {
                    let c = t.rgb([full(p[0]), full(p[1]), full(p[2]), full(p[3])]);
                    *o = pack(c[0] as u32, c[1] as u32, c[2] as u32, 255);
                }
                continue;
            }
            if direct {
                for (o, p) in px.iter_mut().zip(line.chunks_exact(3)) {
                    *o = pack(p[0] as u32, p[1] as u32, p[2] as u32, 255);
                }
                continue;
            }
            if rgb8 {
                for (t, c) in acc.iter_mut().zip(line.chunks(3 * r)) {
                    let s = c.chunks_exact(3).fold([0u32; 3], |s, p| [s[0] + p[0] as u32, s[1] + p[1] as u32, s[2] + p[2] as u32]);
                    t[0] += s[0];
                    t[1] += s[1];
                    t[2] += s[2];
                    t[3] += 255 * (c.len() / 3) as u32;
                }
                continue;
            }
            for (x, p) in line.chunks_exact(n).enumerate() {
                let c = if let Some(l) = &lut {
                    l[p[0] as usize]
                } else if simple {
                    [full(p[0]), full(p[1]), full(p[2])]
                } else if let Some(t) = inks {
                    t.rgb([full(p[0]), full(p[1]), full(p[2]), full(p[3])])
                } else {
                    let k = p[..nc].iter().fold(0u32, |a, v| a << 8 | *v as u32);
                    if nc <= 4 {
                        let c: [f64; 4] = std::array::from_fn(|i| if i < nc { map(p[i], i) } else { 0. });
                        recall(&mut memo, k, || cs.rgb(&c[..nc]))
                    } else {
                        cs.rgb(&(0..nc).map(|i| map(p[i], i)).collect::<Vec<_>>())
                    }
                };
                let mut a = s.alpha.map_or(255, |i| p.get(i).copied().unwrap_or(255)) as u32;
                if let Some(k) = &key {
                    if (0..nc).all(|i| (k[i * 2]..=k[i * 2 + 1]).contains(&(p[i] as i64))) {
                        a = 0;
                    }
                }
                let t = &mut acc[x / r];
                if a == 255 {
                    t[0] += c[0] as u32;
                    t[1] += c[1] as u32;
                    t[2] += c[2] as u32;
                } else {
                    (0..3).for_each(|i| t[i] += c[i] as u32 * a / 255);
                }
                t[3] += a;
            }
        }
        if direct {
            continue;
        }
        for (x, (o, t)) in px.iter_mut().zip(&acc).enumerate() {
            let cnt = ((((x + 1) * r).min(s.w) - x * r) * (y1 - y * r)) as u32;
            if cnt != by.0 {
                by = (cnt, (1u64 << 48).div_ceil(cnt as u64));
            }
            // Dividir es caro: con sumas de hasta 255 por punto, multiplicar por el inverso da lo mismo.
            let f = |v: u32| if cnt < 1 << 19 { ((v + cnt / 2) as u64 * by.1 >> 48) as u32 } else { (v + cnt / 2) / cnt };
            *o = pack(f(t[0]), f(t[1]), f(t[2]), f(t[3]));
        }
    }
    });
    Img { w: ow, h: oh, px, stencil: false }
}

#[inline]
fn recall(m: &mut [u64], k: u32, f: impl FnOnce() -> [u8; 3]) -> [u8; 3] {
    let e = &mut m[(k.wrapping_mul(0x9e37_79b1) >> 18) as usize];
    let tag = (k as u64 + 1) << 24;
    if *e >> 24 << 24 != tag {
        let c = f();
        *e = tag | (c[0] as u64) << 16 | (c[1] as u64) << 8 | c[2] as u64;
    }
    [(*e >> 16) as u8, (*e >> 8) as u8, *e as u8]
}
/// Un componente sin transparencia: grises, bitonales y paletas.
fn convert1(s: &Src, r: usize, rb: usize, lut: &[[u8; 3]]) -> Vec<u32> {
    let (ow, oh) = (s.w.div_ceil(r), s.h.div_ceil(r));
    let mut px = vec![0u32; ow * oh];
    let full: Vec<u32> = lut.iter().map(|c| pack(c[0] as u32, c[1] as u32, c[2] as u32, 255)).collect();
    let gray = lut.iter().all(|c| c[0] == c[1] && c[1] == c[2]);
    let id = gray && lut.iter().enumerate().all(|(i, c)| c[0] as usize == i);
    let b = s.bpc;
    let step = b / 8;
    let zero = vec![0u8; rb];
    let tall = tall(oh);
    crate::par::each(px.chunks_mut(ow * tall), s.w * s.h * b > HEAVY * 8, |i, px| {
    let mut line = vec![0u8; s.w];
    let mut cnt = vec![0u32; ow];
    let mut acc = vec![[0u32; 3]; if gray || b == 1 { 0 } else { ow }];
    for (y, out) in (i * tall..).zip(px.chunks_exact_mut(ow)) {
        let y1 = ((y + 1) * r).min(s.h);
        cnt.fill(0);
        acc.fill([0; 3]);
        for sy in y * r..y1 {
            // Las filas que falten en un flujo cortado valen cero.
            let mut tmp;
            let row = match s.data.get(sy * rb..(sy + 1) * rb) {
                Some(d) => d,
                None => match s.data.get(sy * rb..) {
                    Some(d) => {
                        tmp = d.to_vec();
                        tmp.resize(rb, 0);
                        &tmp
                    }
                    None => &zero,
                },
            };
            if b == 1 && r > 1 {
                // Bitonal reducida: contar unos por celda.
                let mut x = 0;
                for c in cnt.iter_mut() {
                    let e = (x + r).min(s.w);
                    let (i, j) = (x >> 3, (e - 1) >> 3);
                    let (h, t) = (0xffu8 >> (x & 7), 0xffu8 << (7 - ((e - 1) & 7)));
                    *c += if i == j {
                        (row[i] & h & t).count_ones()
                    } else {
                        (row[i] & h).count_ones() + row[i + 1..j].iter().map(|v| v.count_ones()).sum::<u32>() + (row[j] & t).count_ones()
                    };
                    x = e;
                }
                continue;
            }
            let l: &[u8] = if step == 1 {
                &row[..s.w]
            } else {
                if step == 2 {
                    line.iter_mut().zip(row.chunks_exact(2)).for_each(|(o, v)| *o = v[0]);
                } else {
                    let (m, per) = ((1u8 << b) - 1, 8 / b);
                    for (o, v) in line.chunks_mut(per).zip(row) {
                        o.iter_mut().enumerate().for_each(|(i, o)| *o = v >> (8 - b - i * b) & m);
                    }
                }
                &line
            };
            if r == 1 {
                out.iter_mut().zip(l).for_each(|(o, v)| *o = full[*v as usize]);
            } else if id {
                cnt.iter_mut().zip(l.chunks(r)).for_each(|(c, l)| *c += l.iter().map(|v| *v as u32).sum::<u32>());
            } else if gray {
                cnt.iter_mut().zip(l.chunks(r)).for_each(|(c, l)| *c += l.iter().map(|v| full[*v as usize] & 255).sum::<u32>());
            } else {
                for (a, l) in acc.iter_mut().zip(l.chunks(r)) {
                    for v in l {
                        let p = full[*v as usize];
                        a[0] += p & 255;
                        a[1] += p >> 8 & 255;
                        a[2] += p >> 16 & 255;
                    }
                }
            }
        }
        if r == 1 {
            continue;
        }
        let whole = (r * (y1 - y * r)) as u32;
        let last = ((s.w - (ow - 1) * r) * (y1 - y * r)) as u32;
        let (c0, c1) = (lut[0].map(|v| v as u32), lut[1].map(|v| v as u32));
        for (x, o) in out.iter_mut().enumerate() {
            let n = if x + 1 == ow { last } else { whole };
            let q = |v: u32| (v + n / 2) / n;
            *o = if b == 1 {
                let k = cnt[x];
                if k == 0 || k == n {
                    full[(k > 0) as usize]
                } else {
                    let f = |i: usize| q(c0[i] * (n - k) + c1[i] * k);
                    pack(f(0), f(1), f(2), 255)
                }
            } else if gray {
                let v = q(cnt[x]);
                pack(v, v, v, 255)
            } else {
                pack(q(acc[x][0]), q(acc[x][1]), q(acc[x][2]), 255)
            };
        }
    }
    });
    px
}

/// Combina color y máscara llevándolos a la mayor de las dos resoluciones.
fn with_alpha(c: Img, a: &Img, explicit: bool, matte: Option<[u8; 3]>) -> Img {
    let (w, h) = (c.w.max(a.w), c.h.max(a.h));
    let mut px = vec![0; w * h];
    let same = (c.w, c.h) == (w, h);
    if same && (a.w, a.h) == (w, h) && matte.is_none() && !a.stencil {
        px.iter_mut().zip(&c.px).zip(&a.px).for_each(|((o, c), a)| *o = mul(*c, a & 255));
        return Img { w, h, px, stencil: false };
    }
    let level = |m: u32| if a.stencil { if explicit { m >> 24 } else { 255 - (m >> 24) } } else { m & 255 };
    // Qué columna de la máscara toca a cada píxel, y entre qué dos del color cae.
    let ax: Vec<u32> = (0..w).map(|x| (x * a.w / w) as u32).collect();
    let cx: Vec<(u32, u32, u32)> = if same { vec![] } else { (0..w).map(|x| tap_f((x as f32 + 0.5) * c.w as f32 / w as f32, c.w)).collect() };
    let tall = tall(h);
    crate::par::each(px.chunks_mut((w * tall).max(1)), w * h > HEAVY, |i, px| {
        for (y, px) in (i * tall..).zip(px.chunks_exact_mut(w)) {
            let m = &a.px[y * a.h / h * a.w..][..a.w];
            let paint = |o: &mut u32, p: u32, m: u32| *o = match matte {
                Some(t) => unmatte(p, t, m),
                None => mul(p, m),
            };
            // El alfa de una plantilla ya significa "pintar"; como SMask vale su luminancia.
            let row = px.iter_mut().zip(ax.iter().map(|i| level(m[*i as usize])));
            if same {
                row.zip(&c.px[y * w..]).filter(|((_, m), _)| *m > 0).for_each(|((o, m), p)| paint(o, *p, m));
            } else {
                let (j0, j1, t) = tap_f((y as f32 + 0.5) * c.h as f32 / h as f32, c.h);
                let (r0, r1) = (&c.px[j0 as usize * c.w..][..c.w], &c.px[j1 as usize * c.w..][..c.w]);
                for ((o, m), (a, b, u)) in row.zip(&cx) {
                    if m > 0 {
                        let (a, b) = (*a as usize, *b as usize);
                        paint(o, mix(mix(r0[a], r0[b], *u), mix(r1[a], r1[b], *u), t), m);
                    }
                }
            }
        }
    });
    Img { w, h, px, stencil: false }
}

/// Color premezclado con un fondo `t` → premultiplicado normal.
fn unmatte(p: u32, t: [u8; 3], a: u32) -> u32 {
    let f = |s: u32, t: u8| ((p >> s & 255) as i32 - (t as u32 * (255 - a) / 255) as i32).clamp(0, a as i32) as u32;
    pack(f(0, t[0]), f(8, t[1]), f(16, t[2]), a)
}
/// Multiplica los cuatro canales por a/255.
#[inline(always)]
pub fn mul(p: u32, a: u32) -> u32 {
    let rb = (p & 0xff00ff) * a + 0x800080;
    let ag = (p >> 8 & 0xff00ff) * a + 0x800080;
    ((rb + (rb >> 8 & 0xff00ff)) >> 8 & 0xff00ff) | ((ag + (ag >> 8 & 0xff00ff)) & 0xff00ff00)
}
/// Qué muestras cubre cada píxel, con pesos que suman 256. `range(i)` da el tramo del píxel `i`.
pub struct Area {
    /// Por píxel: primera muestra y dónde acaban sus pesos.
    at: Vec<(u32, u32)>,
    w: Vec<u16>,
}
impl Area {
    pub fn new(px: usize, n: usize, range: impl Fn(usize) -> (f64, f64)) -> Area {
        let mut a = Area { at: Vec::with_capacity(px), w: vec![] };
        for i in 0..px {
            let (u, v) = range(i);
            let (u, v) = (u.min(v), u.max(v));
            // Fuera de la imagen se repite el borde.
            let u = u.clamp(0., n as f64 - 1e-3);
            let v = v.clamp(u + 1e-3, n as f64);
            let (i0, i1) = (u as usize, (v.ceil() as usize).min(n));
            // Se redondea la suma acumulada: así el total siempre es 256.
            let f = |x: f64| ((x.min(v) - u) / (v - u) * 256. + 0.5) as u16;
            let mut last = 0;
            for k in i0..i1 {
                let t = f(k as f64 + 1.);
                a.w.push(t - last);
                last = t;
            }
            a.at.push((i0 as u32, a.w.len() as u32));
        }
        a
    }
    /// Primera muestra y pesos del píxel `i`.
    pub fn get(&self, i: usize) -> (usize, &[u16]) {
        let from = if i > 0 { self.at[i - 1].1 } else { 0 };
        (self.at[i].0 as usize, &self.w[from as usize..self.at[i].1 as usize])
    }
    /// Muestras que usa entre todos los píxeles.
    pub fn span(&self) -> (usize, usize) {
        (0..self.at.len()).fold((usize::MAX, 0), |(a, b), i| {
            let (k, w) = self.get(i);
            (a.min(k), b.max(k + w.len()))
        })
    }
}
/// Suma `src` por su peso en `acc`, con los cuatro canales separados en 16 bits.
pub fn add_row(acc: &mut [u64], src: &[u32], w: u16) {
    for (a, p) in acc.iter_mut().zip(src) {
        let p = *p as u64;
        *a += ((p & 0xff00ff) | (p & 0xff00ff00) << 24) * w as u64;
    }
}
/// Media de columnas ya sumadas por filas con `add_row`.
#[inline(always)]
pub fn sum_cols(acc: &[u64], w: &[u16]) -> u32 {
    let (mut lo, mut hi) = (0x8000_0000_8000u64, 0x8000_0000_8000u64);
    for (a, w) in acc.iter().zip(w) {
        lo += (a & 0xffff_0000_ffff) * *w as u64;
        hi += (a >> 16 & 0xffff_0000_ffff) * *w as u64;
    }
    // Pares: muestras 0 y 1 en `lo`, 2 y 3 en `hi`.
    let g = |v: u64, k: u32| (v >> (16 + k)) as u32 & 255;
    g(lo, 0) | g(lo, 32) << 8 | g(hi, 0) << 16 | g(hi, 32) << 24
}
/// Las filas `cols` y columnas `rows` de la imagen, cambiadas de papel: la fila `j` del resultado es
/// la columna `rows.start + j`.
pub fn transposed(img: &Img, cols: std::ops::Range<usize>, rows: std::ops::Range<usize>, heavy: bool) -> Vec<u32> {
    // Por bloques, para no saltar de línea de memoria en cada punto.
    const SIDE: usize = 16;
    let w = cols.len();
    let mut px = vec![0u32; w * rows.len()];
    crate::par::each(px.chunks_mut((w * SIDE).max(1)), heavy, |i, o| {
        let from = rows.start + i * SIDE;
        for k in (0..w).step_by(SIDE) {
            for x in k..(k + SIDE).min(w) {
                let l = &img.px[(cols.start + x) * img.w + from..][..o.len() / w];
                l.iter().enumerate().for_each(|(j, p)| o[j * w + x] = *p);
            }
        }
    });
    px
}
/// Muestras vecinas y peso (0..256) para una coordenada continua.
#[inline]
pub fn tap(u: f64, n: usize) -> (u32, u32, u32) {
    let f = ((u - 0.5) * 256.).floor().clamp(-1e9, 1e9) as i32;
    let (i, m) = (f >> 8, n as i32 - 1);
    (i.clamp(0, m) as u32, (i + 1).clamp(0, m) as u32, (f & 255) as u32)
}
pub fn mix_rows(a: &[u32], b: &[u32], t: u32, o: &mut [u32]) {
    if t == 0 {
        o.copy_from_slice(a);
        return;
    }
    for ((o, a), b) in o.iter_mut().zip(a).zip(b) {
        *o = mix(*a, *b, t);
    }
}
#[inline(always)]
pub fn mix(a: u32, b: u32, t: u32) -> u32 {
    let s = 256 - t;
    let rb = ((a & 0xff00ff) * s + (b & 0xff00ff) * t) >> 8 & 0xff00ff;
    let ag = ((a >> 8 & 0xff00ff) * s + (b >> 8 & 0xff00ff) * t) & 0xff00ff00;
    rb | ag
}
/// Las dos muestras vecinas en un eje y el peso de la segunda, como en `bilinear`.
#[inline(always)]
fn tap_f(x: f32, n: usize) -> (u32, u32, u32) {
    let f = ((x - 0.5) * 256.) as i32;
    let (i, m) = (f >> 8, n as i32 - 1);
    (i.clamp(0, m) as u32, (i + 1).clamp(0, m) as u32, (f & 255) as u32)
}
#[inline(always)]
pub fn bilinear(i: &Img, x: f32, y: f32) -> u32 {
    let (fx, fy) = (((x - 0.5) * 256.) as i32, ((y - 0.5) * 256.) as i32);
    let (x0, y0) = (fx >> 8, fy >> 8);
    let (tx, ty) = ((fx & 255) as u32, (fy & 255) as u32);
    let (mw, mh) = (i.w as i32 - 1, i.h as i32 - 1);
    let (xa, xb) = (x0.clamp(0, mw) as usize, (x0 + 1).clamp(0, mw) as usize);
    let (ya, yb) = (y0.clamp(0, mh) as usize * i.w, (y0 + 1).clamp(0, mh) as usize * i.w);
    mix(mix(i.px[ya + xa], i.px[ya + xb], tx), mix(i.px[yb + xa], i.px[yb + xb], tx), ty)
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Reducir por trozos una imagen con filtros PNG da lo mismo que deshacerlos antes de golpe.
    #[test]
    fn filas_png_por_trozos() {
        let mut s = 9u64;
        let mut rnd = |n: u64| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        for n in [1, 3, 4] {
            let (w, h, r) = (101, 53, 7);
            let rb = w * n;
            let raw: Vec<u8> = (0..h).flat_map(|y| std::iter::once((y % 6) as u8).chain((0..rb).map(|_| rnd(256) as u8)).collect::<Vec<_>>()).collect();
            let p = Dict(vec![("Predictor".into(), Obj::Int(15)), ("Colors".into(), Obj::Int(n as i64)), ("Columns".into(), Obj::Int(w as i64))].into_iter().collect());
            let new = || Reduce { w, n, on: n, lut: None, r, rb, h, row: vec![], y: 0, sum: vec![0; rb], acc: vec![0; w.div_ceil(r) * n], out: vec![] };
            let mut want = new();
            want.push(&crate::filter::predictor(raw.clone(), &p));
            want.end();
            for cut in [1, 5, rb, rb + 1, 5000, 1 << 20] {
                let (mut got, mut rows) = (new(), Rows { rb, n, png: Some((vec![], vec![])) });
                raw.chunks(cut).for_each(|c| {
                    rows.push(c, &mut |l| got.push(l));
                });
                got.end();
                assert!(got.out == want.out, "{n} canales, trozos de {cut}");
            }
        }
    }
    /// Una imagen enorme con paleta promedia los colores, no los números de la paleta.
    #[test]
    fn reducir_con_paleta() {
        let w = 20_000;
        let lut = (0..256).map(|v| [255u64, 128 << 21, 255 << 42].get(v).copied().unwrap_or(0)).collect();
        let mut red = Reduce { w, n: 1, on: 3, lut: Some(lut), r: 10_000, rb: w, h: 2, row: vec![], y: 0, sum: vec![0; w], acc: vec![0; 6], out: vec![] };
        // Celda izquierda, rojo y azul a medias; la derecha, verde. En trozos que no coinciden con las filas.
        let row: Vec<u8> = (0..w).map(|x| if x < 10_000 { (x % 2 * 2) as u8 } else { 1 }).collect();
        row.repeat(2).chunks(7001).for_each(|b| drop(red.push(b)));
        red.end();
        assert_eq!(red.out, [128, 0, 128, 0, 128, 0]);
    }
}
