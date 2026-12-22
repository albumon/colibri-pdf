//! JPEG 2000 (parte 1): empaquetado, EBCOT, y ondículas 5/3 y 9/7.
//! Admite descartar niveles de resolución para previsualizar barato.
use crate::mq::{Cx, Mq};

pub struct Jpx {
    pub w: usize,
    pub h: usize,
    pub n: usize,
    pub data: Vec<u8>,
    /// Espacio enumerado del contenedor (16 sRGB, 17 gris, 18 sYCC, 12 CMYK).
    pub cs: u32,
    pub alpha: Option<usize>,
    /// Croma submuestreada: casi siempre YCC aunque no conste.
    pub sub: bool,
}

fn u(b: &[u8], p: usize, n: usize) -> Option<usize> {
    Some(b.get(p..p + n)?.iter().fold(0, |a, &x| a << 8 | x as usize))
}
#[derive(Clone, Default, Debug)]
struct Cod {
    levels: usize,
    cbw: u32,
    cbh: u32,
    style: usize,
    rev: bool,
    prec: Vec<(u32, u32)>,
    order: u8,
    layers: usize,
    mct: bool,
    eph: bool,
}
#[derive(Clone, Default)]
struct Qcd {
    style: usize,
    guard: i32,
    steps: Vec<(i32, i32)>,
}
#[derive(Clone)]
struct CompI {
    prec: u32,
    signed: bool,
    dx: usize,
    dy: usize,
}
struct Tag {
    lv: Vec<(usize, usize, Vec<(i32, i32)>)>,
}
impl Tag {
    fn new(w: usize, h: usize) -> Tag {
        let (mut w, mut h) = (w, h);
        let mut lv = vec![];
        loop {
            lv.push((w, h, vec![(0, 0); w * h]));
            if w * h <= 1 {
                break;
            }
            w = w.div_ceil(2);
            h = h.div_ceil(2);
        }
        Tag { lv }
    }
    /// Decodifica hasta saber si valor < `lim`; devuelve el valor si se conoce.
    fn get(&mut self, r: &mut Pb, x: usize, y: usize, lim: i32) -> Option<i32> {
        let mut low = 0;
        for l in (0..self.lv.len()).rev() {
            let (w, _, d) = &mut self.lv[l];
            let e = &mut d[(y >> l) * *w + (x >> l)];
            // e.0 = cota inferior, e.1 = conocido
            e.0 = e.0.max(low);
            while e.1 == 0 && e.0 < lim {
                if r.bit() == 1 { e.1 = 1 } else { e.0 += 1 }
            }
            if e.1 == 0 {
                return None;
            }
            low = e.0;
        }
        Some(low)
    }
}
/// Bits de cabecera de paquete, con relleno tras 0xFF.
struct Pb<'a> {
    b: &'a [u8],
    p: usize,
    n: u32,
    cur: u8,
    ff: bool,
}
impl Pb<'_> {
    fn bit(&mut self) -> u32 {
        if self.n == 0 {
            self.cur = self.b.get(self.p).copied().unwrap_or(0);
            self.p += 1;
            self.n = if self.ff { 7 } else { 8 };
            self.ff = self.cur == 0xff;
        }
        self.n -= 1;
        (self.cur >> self.n & 1) as u32
    }
    fn bits(&mut self, k: u32) -> u32 {
        (0..k).fold(0, |a, _| a << 1 | self.bit())
    }
}
struct Block {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    inc: bool,
    zbp: i32,
    lblock: u32,
    passes: usize,
    /// (rango en el flujo, pasadas)
    segs: Vec<(usize, usize, usize)>,
}
struct Prec {
    cw: usize,
    ch: usize,
    blocks: Vec<Block>,
    incl: Tag,
    zbt: Tag,
}
struct Band {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    /// 0 LL, 1 HL, 2 LH, 3 HH
    kind: usize,
    precs: Vec<Prec>,
    step: f32,
    mb: i32,
}
struct Res {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    pw: usize,
    ph: usize,
    ppx: u32,
    ppy: u32,
    bands: Vec<Band>,
}
struct TileC {
    res: Vec<Res>,
    cod: Cod,
}

pub fn decode(b: &[u8], reduce: usize) -> Option<Jpx> {
    let (mut cs, mut pal, mut cmap, mut cdef) = (0, None, vec![], vec![]);
    let mut code = b;
    if u(b, 0, 2)? != 0xff4f {
        // Cajas JP2
        let mut stack = vec![(0, b.len())];
        let mut found = None;
        while let Some((mut p, e)) = stack.pop() {
            while p + 8 <= e {
                let mut l = u(b, p, 4)?;
                let t = &b[p + 4..p + 8];
                let mut hd = 8;
                if l == 1 {
                    l = u(b, p + 8, 8)?;
                    hd = 16;
                } else if l == 0 {
                    l = e - p;
                }
                if l < hd {
                    break;
                }
                let (s, en) = (p + hd, (p + l).min(e));
                match t {
                    b"jp2h" => stack.push((s, en)),
                    b"jp2c" => found = Some((s, en)),
                    b"colr" if cs == 0 && b.get(s) == Some(&1) => cs = u(b, s + 3, 4)? as u32,
                    b"pclr" => {
                        let (ne, nc) = (u(b, s, 2)?, u(b, s + 2, 1)?);
                        let mut q = s + 3 + nc;
                        let mut v = vec![];
                        for _ in 0..ne {
                            for c in 0..nc {
                                let bits = (b.get(s + 3 + c)? & 127) as usize + 1;
                                let by = bits.div_ceil(8);
                                v.push((u(b, q, by)? * 255 / ((1 << bits) - 1)) as u8);
                                q += by;
                            }
                        }
                        pal = Some((nc, v));
                    }
                    b"cmap" => cmap = b[s..en].chunks_exact(4).map(|c| ((c[0] as usize) << 8 | c[1] as usize, c[2], c[3] as usize)).collect::<Vec<_>>(),
                    b"cdef" => {
                        cdef = b.get(s + 2..en)?.chunks_exact(6).map(|c| ((c[0] as usize) << 8 | c[1] as usize, (c[2] as usize) << 8 | c[3] as usize)).collect::<Vec<_>>()
                    }
                    _ => {}
                }
                p += l;
            }
        }
        let (s, e) = found.or_else(|| crate::doc::find(b, &[0xff, 0x4f, 0xff, 0x51]).map(|p| (p, b.len())))?;
        code = &b[s..e];
    }
    let mut j = codestream(code, if pal.is_some() { 0 } else { reduce }, pal.is_some())?;
    j.cs = cs;
    if let Some((nc, v)) = pal {
        // Paleta: expandir los índices.
        let px = j.w * j.h;
        let maps = if cmap.is_empty() { (0..nc).map(|i| (0, 1, i)).collect() } else { cmap };
        let n = maps.len();
        let mut o = vec![0; px * n];
        for i in 0..px {
            for (k, m) in maps.iter().enumerate() {
                let x = *j.data.get(i * j.n + m.0)?;
                o[i * n + k] = if m.1 == 1 { v.get(x as usize * nc + m.2).copied().unwrap_or(0) } else { x };
            }
        }
        j.n = n;
        j.data = o;
    }
    j.alpha = cdef.iter().find(|c| c.1 == 1 || c.1 == 2).map(|c| c.0).filter(|c| *c < j.n);
    Some(j)
}

fn codestream(b: &[u8], reduce: usize, raw: bool) -> Option<Jpx> {
    let mut p = 2;
    let (mut x1, mut y1, mut x0, mut y0, mut tw, mut th, mut tx, mut ty) = (0, 0, 0, 0, 0, 0, 0, 0);
    let mut comps: Vec<CompI> = vec![];
    let mut cod: Vec<Cod> = vec![];
    let mut qcd: Vec<Qcd> = vec![];
    let mut tiles: std::collections::BTreeMap<usize, (Vec<Cod>, Vec<Qcd>, Vec<(usize, usize)>)> = Default::default();
    let mut cur: Option<usize> = None;
    let mut psot_end = 0;
    let mut own = [vec![], vec![]];
    while p + 2 <= b.len() {
        let m = u(b, p, 2)?;
        p += 2;
        if m == 0xffd9 {
            break;
        }
        if m == 0xff93 {
            let e = if psot_end > p { psot_end.min(b.len()) } else { b.len() };
            if let Some(t) = cur.and_then(|t| tiles.get_mut(&t)) {
                t.2.push((p, e));
            }
            p = e;
            continue;
        }
        let l = u(b, p, 2).unwrap_or(2).max(2);
        let s = b.get(p + 2..(p + l).min(b.len()))?;
        let cb = if comps.len() < 257 { 1 } else { 2 };
        let parse_spc = |c: &mut Cod, s: &[u8], prec: bool| -> Option<()> {
            c.levels = (*s.first()? as usize).min(32);
            c.cbw = *s.get(1)? as u32 + 2;
            c.cbh = *s.get(2)? as u32 + 2;
            c.style = *s.get(3)? as usize;
            c.rev = *s.get(4)? == 1;
            c.prec = (0..=c.levels).map(|i| if prec { s.get(5 + i).map_or((15, 15), |v| ((v & 15) as u32, (v >> 4) as u32)) } else { (15, 15) }).collect();
            (c.cbw <= 10 && c.cbh <= 10).then_some(())
        };
        let parse_q = |s: &[u8]| -> Option<Qcd> {
            let f = *s.first()? as usize;
            let style = f & 31;
            let steps = if style == 0 {
                s[1..].iter().map(|v| ((*v >> 3) as i32, 0)).collect()
            } else {
                s[1..].chunks_exact(2).map(|c| (c[0] as i32 >> 3, (c[0] as i32 & 7) << 8 | c[1] as i32)).collect()
            };
            Some(Qcd { style, guard: (f >> 5) as i32, steps })
        };
        match m {
            0xff51 => {
                [x1, y1, x0, y0, tw, th, tx, ty] = std::array::from_fn(|i| u(s, 2 + i * 4, 4).unwrap_or(0));
                let n = u(s, 34, 2)?;
                for c in s[36..].chunks_exact(3).take(n) {
                    comps.push(CompI { prec: (c[0] & 127) as u32 + 1, signed: c[0] > 127, dx: c[1].max(1) as usize, dy: c[2].max(1) as usize });
                }
                if x1 <= x0 || y1 <= y0 || tw == 0 || th == 0 || comps.is_empty() || (x1 - x0).checked_mul(y1 - y0)? > 1 << 28 {
                    return None;
                }
                cod = vec![Cod::default(); comps.len()];
                qcd = vec![Qcd::default(); comps.len()];
            }
            0xff52 | 0xff53 | 0xff5c | 0xff5d => {
                let (cs, qs, own_t) = match cur.and_then(|t| tiles.get_mut(&t)) {
                    Some(t) => (&mut t.0, &mut t.1, true),
                    None => (&mut cod, &mut qcd, false),
                };
                match m {
                    0xff52 => {
                        let f = *s.first()? as usize;
                        let mut c = Cod { order: *s.get(1)?, layers: u(s, 2, 2)?, mct: *s.get(4)? == 1, eph: f & 4 != 0, ..Default::default() };
                        parse_spc(&mut c, s.get(5..)?, f & 1 == 1)?;
                        for (i, x) in cs.iter_mut().enumerate() {
                            if !own[0].contains(&i) || own_t { *x = c.clone() }
                        }
                    }
                    0xff53 => {
                        let i = u(s, 0, cb)?;
                        let f = *s.get(cb)? as usize;
                        parse_spc(cs.get_mut(i)?, s.get(cb + 1..)?, f & 1 == 1)?;
                        own[0].push(i);
                    }
                    0xff5c => {
                        let q = parse_q(s)?;
                        for (i, x) in qs.iter_mut().enumerate() {
                            if !own[1].contains(&i) || own_t { *x = q.clone() }
                        }
                    }
                    _ => {
                        let i = u(s, 0, cb)?;
                        *qs.get_mut(i)? = parse_q(s.get(cb..)?)?;
                        own[1].push(i);
                    }
                }
            }
            0xff90 => {
                let t = u(s, 0, 2)?;
                let len = u(s, 2, 4)?;
                psot_end = if len == 0 { 0 } else { p - 2 + len };
                tiles.entry(t).or_insert_with(|| (cod.clone(), qcd.clone(), vec![]));
                cur = Some(t);
            }
            _ => {}
        }
        p += l;
    }
    let red = reduce.min(cod.iter().map(|c| c.levels).min().unwrap_or(0)).min(tiles.values().flat_map(|t| t.0.iter().map(|c| c.levels)).min().unwrap_or(0));
    let cr = |v: usize, d: usize| v.div_ceil(d);
    let scale = 1usize << red;
    let (ox, oy) = (cr(x0, scale), cr(y0, scale));
    let (w, h) = (cr(x1, scale) - ox, cr(y1, scale) - oy);
    let n = comps.len();
    let mut data = vec![0u8; w * h * n];
    let ntx = (x1 - tx).div_ceil(tw);
    for (t, (cods, qcds, parts)) in &tiles {
        let (tp, tq) = (t % ntx, t / ntx);
        let (ax0, ay0) = ((tx + tp * tw).max(x0), (ty + tq * th).max(y0));
        let (ax1, ay1) = ((tx + (tp + 1) * tw).min(x1), (ty + (tq + 1) * th).min(y1));
        if ax1 <= ax0 || ay1 <= ay0 {
            continue;
        }
        let body: Vec<u8> = parts.iter().flat_map(|&(s, e)| b[s..e].iter().copied()).collect();
        let mut tcs = vec![];
        for i in 0..n {
            let c = &comps[i];
            tcs.push(build([ax0.div_ceil(c.dx), ay0.div_ceil(c.dy), ax1.div_ceil(c.dx), ay1.div_ceil(c.dy)], &cods[i], &qcds[i], c)?);
        }
        packets(&body, &mut tcs, &comps, [ax0, ay0, ax1, ay1]);
        let mut planes = vec![];
        for tc in &tcs {
            planes.push(reconstruct(tc, &body, red));
        }
        if cods[0].mct && n >= 3 && planes[0].len() == planes[1].len() && planes[0].len() == planes[2].len() {
            let (a, r) = planes.split_at_mut(1);
            let (bb, c) = r.split_at_mut(1);
            for ((y, cb), cr) in a[0].iter_mut().zip(bb[0].iter_mut()).zip(c[0].iter_mut()) {
                if cods[0].rev {
                    let g = *y - ((*cb + *cr) / 4.).floor();
                    let (r, b) = (*cr + g, *cb + g);
                    (*y, *cb, *cr) = (r, g, b);
                } else {
                    let (r, g, b) = (*y + 1.402 * *cr, *y - 0.344136 * *cb - 0.714136 * *cr, *y + 1.772 * *cb);
                    (*y, *cb, *cr) = (r, g, b);
                }
            }
        }
        for (i, pl) in planes.iter().enumerate() {
            let c = &comps[i];
            let r = &tcs[i].res[tcs[i].cod.levels - red];
            let pw = r.x1 - r.x0;
            if pw == 0 || pl.is_empty() {
                continue;
            }
            let off = if c.signed { 0. } else { (1u64 << (c.prec - 1)) as f32 };
            let k = if raw { 1. } else { 255. / ((1u64 << c.prec) - 1) as f32 };
            let sh = if c.signed { (1u64 << (c.prec - 1)) as f32 } else { 0. };
            for y in cr(ay0, scale)..cr(ay1, scale) {
                let py = (y / c.dy).clamp(r.y0, r.y1 - 1) - r.y0;
                if c.dx == 1 && cr(ax0, scale) == r.x0 && cr(ax1, scale) == r.x1 {
                    let d = &mut data[((y - oy) * w + r.x0 - ox) * n..];
                    for (d, v) in d.chunks_mut(n).zip(&pl[py * pw..(py + 1) * pw]) {
                        d[i] = ((v + off + sh) * k + 0.5) as u8;
                    }
                    continue;
                }
                for x in cr(ax0, scale)..cr(ax1, scale) {
                    let px = (x / c.dx).clamp(r.x0, r.x1 - 1) - r.x0;
                    let v = (pl[py * pw + px] + off + sh) * k;
                    data[((y - oy) * w + x - ox) * n + i] = (v + 0.5).clamp(0., 255.) as u8;
                }
            }
        }
    }
    Some(Jpx { w, h, n, data, cs: 0, alpha: None, sub: comps.iter().skip(1).any(|c| c.dx > 1) })
}

fn build(r: [usize; 4], cod: &Cod, q: &Qcd, ci: &CompI) -> Option<TileC> {
    let nl = cod.levels;
    let mut res = vec![];
    for r_ in 0..=nl {
        let d = nl - r_;
        let c = |v: usize| (v + (1 << d) - 1) >> d;
        let (x0, y0, x1, y1) = (c(r[0]), c(r[1]), c(r[2]), c(r[3]));
        let (ppx, ppy) = *cod.prec.get(r_)?;
        let pw = if x1 > x0 { ((x1 + (1 << ppx) - 1) >> ppx) - (x0 >> ppx) } else { 0 };
        let ph = if y1 > y0 { ((y1 + (1 << ppy) - 1) >> ppy) - (y0 >> ppy) } else { 0 };
        let mut bands = vec![];
        for kind in if r_ == 0 { 0..1 } else { 1..4 } {
            let nb = if r_ == 0 { nl } else { nl - r_ + 1 };
            let (xo, yo) = if nb == 0 { (0, 0) } else { ((kind & 1) << (nb - 1), (kind >> 1) << (nb - 1)) };
            let f = |v: usize, o: usize| (v.saturating_sub(o) + (1 << nb) - 1) >> nb;
            let (bx0, by0, bx1, by1) = (f(r[0], xo), f(r[1], yo), f(r[2], xo), f(r[3], yo));
            let bi = if r_ == 0 { 0 } else { 3 * (r_ - 1) + kind };
            let gain = [0, 1, 1, 2][kind];
            let (eps, mu) = if q.style == 1 {
                let (e, m) = *q.steps.first()?;
                (e - (r_ as i32 - 1).max(0), m)
            } else {
                q.steps.get(bi).copied().unwrap_or((0, 0))
            };
            let step = if q.style == 0 { 1. } else { 2f32.powi(ci.prec as i32 + gain - eps) * (1. + mu as f32 / 2048.) };
            // Precintos en coordenadas de subbanda.
            let (px, py) = if r_ == 0 { (ppx, ppy) } else { (ppx.saturating_sub(1), ppy.saturating_sub(1)) };
            let (cw, ch) = (cod.cbw.min(px), cod.cbh.min(py));
            let mut precs = vec![];
            if pw * ph > 1 << 20 {
                return None;
            }
            for j in 0..ph {
                for i in 0..pw {
                    let gx = (x0 >> ppx) + i;
                    let gy = (y0 >> ppy) + j;
                    let (qx0, qy0) = ((gx << px).max(bx0), (gy << py).max(by0));
                    let (qx1, qy1) = (((gx + 1) << px).min(bx1), ((gy + 1) << py).min(by1));
                    if qx1 <= qx0 || qy1 <= qy0 {
                        precs.push(Prec { cw: 0, ch: 0, blocks: vec![], incl: Tag::new(0, 0), zbt: Tag::new(0, 0) });
                        continue;
                    }
                    let (c0, c1) = (qx0 >> cw, (qx1 + (1 << cw) - 1) >> cw);
                    let (r0, r1) = (qy0 >> ch, (qy1 + (1 << ch) - 1) >> ch);
                    let (nw, nh) = (c1 - c0, r1 - r0);
                    let mut blocks = Vec::with_capacity(nw * nh);
                    for y in r0..r1 {
                        for x in c0..c1 {
                            blocks.push(Block {
                                x0: (x << cw).max(qx0), y0: (y << ch).max(qy0), x1: ((x + 1) << cw).min(qx1), y1: ((y + 1) << ch).min(qy1),
                                inc: false, zbp: 0, lblock: 3, passes: 0, segs: vec![],
                            });
                        }
                    }
                    precs.push(Prec { cw: nw, ch: nh, blocks, incl: Tag::new(nw, nh), zbt: Tag::new(nw, nh) });
                }
            }
            bands.push(Band { x0: bx0, y0: by0, x1: bx1, y1: by1, kind, precs, step, mb: q.guard + eps - 1 });
        }
        res.push(Res { x0, y0, x1, y1, pw, ph, ppx, ppy, bands });
    }
    Some(TileC { res, cod: cod.clone() })
}

fn packets(b: &[u8], tcs: &mut [TileC], comps: &[CompI], t: [usize; 4]) {
    let order = tcs[0].cod.order;
    let layers = tcs[0].cod.layers;
    let maxr = tcs.iter().map(|c| c.cod.levels).max().unwrap_or(0);
    let nc = tcs.len();
    let mut p = 0;
    let mut seq: Vec<(usize, usize, usize, usize)> = vec![]; // capa, res, comp, precinto
    if order <= 1 {
        for a in 0..if order == 0 { layers } else { maxr + 1 } {
            for bb in 0..if order == 0 { maxr + 1 } else { layers } {
                let (l, r) = if order == 0 { (a, bb) } else { (bb, a) };
                for c in 0..nc {
                    if let Some(rs) = tcs[c].res.get(r) {
                        for k in 0..rs.pw * rs.ph {
                            seq.push((l, r, c, k));
                        }
                    }
                }
            }
        }
    } else {
        // Órdenes por posición: ordenar los precintos por su origen en la rejilla.
        let mut v = vec![];
        for (c, tc) in tcs.iter().enumerate() {
            for (r, rs) in tc.res.iter().enumerate() {
                let d = tc.cod.levels - r;
                for k in 0..rs.pw * rs.ph {
                    let (i, j) = (k % rs.pw, k / rs.pw);
                    let gx = (((rs.x0 >> rs.ppx) + i) << rs.ppx << d) * comps[c].dx;
                    let gy = (((rs.y0 >> rs.ppy) + j) << rs.ppy << d) * comps[c].dy;
                    let (x, y) = (gx.max(t[0]), gy.max(t[1]));
                    let key = match order {
                        2 => (r, y, x, c),
                        3 => (y, x, c, r),
                        _ => (c, y, x, r),
                    };
                    v.push((key, k, r, c));
                }
            }
        }
        v.sort_unstable();
        for (_, k, r, c) in v {
            for l in 0..layers {
                seq.push((l, r, c, k));
            }
        }
    }
    for (l, r, c, k) in seq {
        if p >= b.len() {
            return;
        }
        let cod = tcs[c].cod.clone();
        if b[p..].starts_with(&[0xff, 0x91]) {
            p += 6;
        }
        let mut hb = Pb { b, p, n: 0, cur: 0, ff: false };
        let mut todo = vec![];
        if hb.bit() == 1 {
            for (bi, band) in tcs[c].res[r].bands.iter_mut().enumerate() {
                let pr = &mut band.precs[k];
                for i in 0..pr.cw * pr.ch {
                    let (x, y) = (i % pr.cw, i / pr.cw);
                    let bl = &mut pr.blocks[i];
                    let inc = if bl.inc { hb.bit() == 1 } else { pr.incl.get(&mut hb, x, y, l as i32 + 1).is_some_and(|v| v <= l as i32) };
                    if !inc {
                        continue;
                    }
                    if !bl.inc {
                        bl.inc = true;
                        let mut lim = 1;
                        bl.zbp = loop {
                            if let Some(v) = pr.zbt.get(&mut hb, x, y, lim) {
                                break v;
                            }
                            lim += 1;
                            if lim > 80 {
                                return;
                            }
                        };
                    }
                    let np = if hb.bit() == 0 {
                        1
                    } else if hb.bit() == 0 {
                        2
                    } else {
                        match hb.bits(2) {
                            3 => match hb.bits(5) {
                                31 => 37 + hb.bits(7),
                                v => 6 + v,
                            },
                            v => 3 + v,
                        }
                    } as usize;
                    while hb.bit() == 1 {
                        bl.lblock += 1;
                        if bl.lblock > 40 {
                            return;
                        }
                    }
                    // Tramos: uno por pasada con terminación, o según el modo bypass.
                    let mut left = np;
                    while left > 0 {
                        let t = if cod.style & 4 != 0 {
                            1
                        } else if cod.style & 1 != 0 {
                            let q = bl.passes;
                            if q < 10 { (10 - q).min(left) } else if (q - 10) % 3 == 0 { 2.min(left) } else { 1 }
                        } else {
                            left
                        };
                        let n = hb.bits(bl.lblock + (usize::BITS - 1 - t.leading_zeros())) as usize;
                        todo.push((bi, i, n, t));
                        bl.passes += t;
                        left -= t;
                    }
                }
            }
        }
        p = hb.p;
        if hb.ff && hb.n == 0 {
            p += 1;
        }
        if cod.eph && b.get(p..).is_some_and(|x| x.starts_with(&[0xff, 0x92])) {
            p += 2;
        }
        for (bi, i, n, np) in todo {
            let e = (p + n).min(b.len());
            if p <= e {
                tcs[c].res[r].bands[bi].precs[k].blocks[i].segs.push((p, e, np));
            }
            p += n;
        }
    }
}

// ---------- EBCOT, nivel 1 ----------
struct Raw<'a> {
    b: &'a [u8],
    p: usize,
    n: u32,
    ff: bool,
}
impl Raw<'_> {
    fn bit(&mut self) -> u32 {
        if self.n == 0 {
            self.ff = self.p > 0 && self.b.get(self.p - 1) == Some(&0xff);
            self.p += 1;
            self.n = if self.ff { 7 } else { 8 };
        }
        self.n -= 1;
        (self.b.get(self.p - 1).copied().unwrap_or(0xff) >> self.n & 1) as u32
    }
}
enum Bits<'a> {
    Mq(Mq<'a>),
    Raw(Raw<'a>),
}
const SIG: u8 = 1;
const NEG: u8 = 2;
const VIS: u8 = 4;
const REF: u8 = 8;

struct T1 {
    w: usize,
    h: usize,
    st: usize,
    f: Vec<u8>,
    v: Vec<u32>,
    cx: [Cx; 19],
    kind: usize,
    causal: bool,
}
impl T1 {
    fn reset(&mut self) {
        self.cx = [0; 19];
        self.cx[0] = 4 << 1;
        self.cx[17] = 3 << 1;
        self.cx[18] = 46 << 1;
    }
    /// Vecinos: (horizontales, verticales, diagonales)
    #[inline(always)]
    fn nb(&self, p: usize, last: bool) -> (u8, u8, u8) {
        let (f, s) = (&self.f, self.st);
        let g = |i: usize| f[i] & SIG;
        let dn = if last { 0 } else { g(p + s) };
        let dd = if last { 0 } else { g(p + s - 1) + g(p + s + 1) };
        (g(p - 1) + g(p + 1), g(p - s) + dn, g(p - s - 1) + g(p - s + 1) + dd)
    }
    #[inline(always)]
    fn zc(&self, p: usize, last: bool) -> usize {
        let (mut h, mut v, d) = self.nb(p, last);
        if self.kind == 3 {
            let hv = h + v;
            return match d {
                0 => hv.min(2) as usize,
                1 => 3 + hv.min(2) as usize,
                2 => 6 + hv.min(1) as usize,
                _ => 8,
            };
        }
        if self.kind == 1 {
            std::mem::swap(&mut h, &mut v);
        }
        match (h, v, d) {
            (2, ..) => 8,
            (1, 1.., _) => 7,
            (1, 0, 1..) => 6,
            (1, 0, 0) => 5,
            (_, 2, _) => 4,
            (_, 1, _) => 3,
            (_, _, d) => d.min(2) as usize,
        }
    }
    fn sign(&mut self, b: &mut Bits, p: usize, last: bool) {
        let c = |f: u8| if f & SIG == 0 { 0i32 } else if f & NEG != 0 { -1 } else { 1 };
        let s = match b {
            Bits::Raw(r) => r.bit(),
            Bits::Mq(m) => {
                let h = (c(self.f[p - 1]) + c(self.f[p + 1])).clamp(-1, 1);
                let v = (c(self.f[p - self.st]) + if last { 0 } else { c(self.f[p + self.st]) }).clamp(-1, 1);
                let (cx, x) = match (h, v) {
                    (1, 1) => (13, 0),
                    (1, 0) => (12, 0),
                    (1, _) => (11, 0),
                    (0, 1) => (10, 0),
                    (0, 0) => (9, 0),
                    (0, _) => (10, 1),
                    (_, 1) => (11, 1),
                    (_, 0) => (12, 1),
                    _ => (13, 1),
                };
                m.bit(&mut self.cx[cx]) ^ x
            }
        };
        self.f[p] |= SIG | if s == 1 { NEG } else { 0 };
    }
    fn pass(&mut self, b: &mut Bits, kind: usize, bp: u32) {
        let one = 1u32 << bp;
        for y0 in (0..self.h).step_by(4) {
            let y1 = (y0 + 4).min(self.h);
            for x in 0..self.w {
                let mut y = y0;
                if kind == 2 && y1 - y0 == 4 {
                    // Columna completa sin contexto: codificación por carreras.
                    let clean = (y0..y1).all(|y| {
                        let p = (y + 1) * self.st + x + 1;
                        self.f[p] & (SIG | VIS) == 0 && self.zc(p, self.causal && y == y1 - 1) == 0
                    });
                    if clean {
                        let Bits::Mq(m) = b else { return };
                        if m.bit(&mut self.cx[17]) == 0 {
                            continue;
                        }
                        let k = m.bit(&mut self.cx[18]) << 1 | m.bit(&mut self.cx[18]);
                        y += k as usize;
                        let p = (y + 1) * self.st + x + 1;
                        self.sign(b, p, self.causal && y == y1 - 1);
                        self.v[y * self.w + x] |= one;
                        y += 1;
                    }
                }
                while y < y1 {
                    let p = (y + 1) * self.st + x + 1;
                    let last = self.causal && y == y0 + 3;
                    let f = self.f[p];
                    match kind {
                        0 => {
                            if f & SIG == 0 {
                                let c = self.zc(p, last);
                                if c > 0 {
                                    let d = match b {
                                        Bits::Mq(m) => m.bit(&mut self.cx[c]),
                                        Bits::Raw(r) => r.bit(),
                                    };
                                    if d == 1 {
                                        self.sign(b, p, last);
                                        self.v[y * self.w + x] |= one;
                                    }
                                    self.f[p] |= VIS;
                                }
                            }
                        }
                        1 => {
                            if f & (SIG | VIS) == SIG {
                                let c = if f & REF != 0 {
                                    16
                                } else {
                                    let n = self.nb(p, last);
                                    if n.0 + n.1 + n.2 > 0 { 15 } else { 14 }
                                };
                                let d = match b {
                                    Bits::Mq(m) => m.bit(&mut self.cx[c]),
                                    Bits::Raw(r) => r.bit(),
                                };
                                self.v[y * self.w + x] |= d << bp;
                                self.f[p] |= REF;
                            }
                        }
                        _ => {
                            if f & (SIG | VIS) == 0 {
                                let c = self.zc(p, last);
                                let Bits::Mq(m) = b else { return };
                                if m.bit(&mut self.cx[c]) == 1 {
                                    self.sign(b, p, last);
                                    self.v[y * self.w + x] |= one;
                                }
                            }
                        }
                    }
                    y += 1;
                }
            }
        }
        if kind == 2 {
            self.f.iter_mut().for_each(|f| *f &= !VIS);
        }
    }
}

fn block(bl: &Block, b: &[u8], band: &Band, cod: &Cod, out: &mut [f32], ow: usize) {
    let (w, h) = (bl.x1 - bl.x0, bl.y1 - bl.y0);
    let planes = band.mb - bl.zbp;
    if bl.segs.is_empty() || planes <= 0 || planes > 31 {
        return;
    }
    let mut t = T1 { w, h, st: w + 2, f: vec![0; (w + 2) * (h + 2)], v: vec![0; w * h], cx: [0; 19], kind: band.kind, causal: cod.style & 8 != 0 };
    t.reset();
    let mut bp = planes - 1;
    let mut pass = 0usize;
    let mut i = 0;
    let bound = |q: usize| cod.style & 4 != 0 || (cod.style & 1 != 0 && q >= 10 && (q - 10) % 3 != 1);
    'o: while i < bl.segs.len() {
        // Reunir los fragmentos de una misma palabra de código.
        let mut d = vec![];
        let mut n = 0;
        while i < bl.segs.len() {
            let s = bl.segs[i];
            d.extend_from_slice(&b[s.0..s.1]);
            n += s.2;
            i += 1;
            if bound(pass + n) {
                break;
            }
        }
        let raw = cod.style & 1 != 0 && pass >= 10 && (pass - 10) % 3 != 2;
        let mut bits = if raw { Bits::Raw(Raw { b: &d, p: 0, n: 0, ff: false }) } else { Bits::Mq(Mq::new(&d)) };
        for _ in 0..n {
            if bp < 0 {
                break 'o;
            }
            let k = (pass + 2) % 3;
            t.pass(&mut bits, k, bp as u32);
            if k == 2 {
                if cod.style & 32 != 0 {
                    if let Bits::Mq(m) = &mut bits {
                        (0..4).for_each(|_| {
                            m.bit(&mut t.cx[18]);
                        });
                    }
                }
                bp -= 1;
            }
            if cod.style & 2 != 0 {
                t.reset();
            }
            pass += 1;
        }
    }
    // Punto medio del intervalo de incertidumbre.
    let low = bp + 1;
    let half = if low > 0 { (1u32 << low) as f32 / 2. } else if cod.rev { 0. } else { 0.5 };
    for y in 0..h {
        let o = &mut out[(bl.y0 - band.y0 + y) * ow + bl.x0 - band.x0..][..w];
        for x in 0..w {
            let v = t.v[y * w + x];
            if v != 0 {
                let m = (v as f32 + half) * band.step;
                o[x] = if t.f[(y + 1) * t.st + x + 1] & NEG != 0 { -m } else { m };
            }
        }
    }
}

fn lift(a: &mut [f32], n: usize, m: usize, par: usize, f: impl Fn(&mut f32, f32, f32)) {
    if m == 1 {
        let a = &mut a[..n];
        if par == 0 {
            let y = a[1];
            f(&mut a[0], y, y);
        }
        let mut i = if par == 0 { 2 } else { 1 };
        while i + 1 < n {
            let w: &mut [f32; 3] = (&mut a[i - 1..i + 2]).try_into().unwrap();
            let (x, y) = (w[0], w[2]);
            f(&mut w[1], x, y);
            i += 2;
        }
        if i < n {
            let x = a[n - 2];
            f(&mut a[i], x, x);
        }
        return;
    }
    for i in (par..n).step_by(2) {
        // Fila i entre sus vecinas, reflejando en los bordes.
        let (up, rest) = a.split_at_mut(i * m);
        let (cur, down) = rest.split_at_mut(m);
        let l = if i == 0 { &down[..m] } else { &up[(i - 1) * m..] };
        let r = if i + 1 >= n { &up[(n - 2) * m..][..m] } else { &down[..m] };
        for ((v, x), y) in cur.iter_mut().zip(l).zip(r) {
            f(v, *x, *y);
        }
    }
}
fn synth(a: &mut [f32], n: usize, m: usize, odd: usize, rev: bool) {
    if n == 1 {
        if odd == 1 {
            a.iter_mut().for_each(|v| *v /= 2.);
        }
        return;
    }
    // `odd`: paridad de la primera muestra; las pares absolutas empiezan en ese índice.
    let (ev, od) = (odd, 1 - odd);
    if rev {
        lift(a, n, m, ev, |v, x, y| *v -= ((x + y + 2.) / 4.).floor());
        lift(a, n, m, od, |v, x, y| *v += ((x + y) / 2.).floor());
        return;
    }
    const K: f32 = 1.230_174_1;
    for i in 0..n {
        let k = if i % 2 == ev { K } else { 1. / K };
        a[i * m..(i + 1) * m].iter_mut().for_each(|v| *v *= k);
    }
    lift(a, n, m, ev, |v, x, y| *v -= 0.443_506_85 * (x + y));
    lift(a, n, m, od, |v, x, y| *v -= 0.882_911_1 * (x + y));
    lift(a, n, m, ev, |v, x, y| *v += 0.052_980_12 * (x + y));
    lift(a, n, m, od, |v, x, y| *v += 1.586_134_3 * (x + y));
}

fn reconstruct(tc: &TileC, b: &[u8], red: usize) -> Vec<f32> {
    let bands = |r: &Res| -> Vec<Vec<f32>> {
        r.bands
            .iter()
            .map(|bd| {
                let w = bd.x1.saturating_sub(bd.x0);
                let mut o = vec![0f32; w * bd.y1.saturating_sub(bd.y0)];
                for bl in bd.precs.iter().flat_map(|p| &p.blocks) {
                    block(bl, b, bd, &tc.cod, &mut o, w);
                }
                o
            })
            .collect()
    };
    let mut ll = bands(&tc.res[0]).remove(0);
    for r in &tc.res[1..=tc.cod.levels - red] {
        let (w, h) = (r.x1 - r.x0, r.y1 - r.y0);
        let bs = bands(r);
        if w == 0 || h == 0 {
            ll = vec![];
            continue;
        }
        let mut o = vec![0f32; w * h];
        let (ox, oy) = (r.x0 & 1, r.y0 & 1);
        let lw = r.x1.div_ceil(2) - r.x0.div_ceil(2);
        let hw = w - lw;
        // Entrelazar las cuatro subbandas.
        for y in 0..h {
            let hi = (y + oy) & 1;
            let sy = (y + oy) / 2 - if hi == 0 { oy } else { 0 };
            let (l, g, row) = (if hi == 0 { &ll } else { &bs[1] }, if hi == 0 { &bs[0] } else { &bs[2] }, &mut o[y * w..(y + 1) * w]);
            for x in 0..lw {
                row[x * 2 + ox] = l.get(sy * lw + x).copied().unwrap_or(0.);
            }
            for x in 0..hw {
                row[x * 2 + 1 - ox] = g.get(sy * hw + x).copied().unwrap_or(0.);
            }
            synth(row, w, 1, ox, tc.cod.rev);
        }
        synth(&mut o, h, w, oy, tc.cod.rev);
        ll = o;
    }
    ll
}
