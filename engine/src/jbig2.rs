//! JBIG2 (ITU-T T.88): regiones genéricas, de símbolos, texto, refinamiento y medios tonos.
use crate::ccitt;
use crate::mq::{Cx, Mq};
use std::collections::HashMap;
use std::rc::Rc;

#[derive(Clone, Default)]
pub struct Bm {
    pub w: usize,
    pub h: usize,
    pub d: Vec<u8>,
}
impl Bm {
    fn new(w: usize, h: usize) -> Option<Bm> {
        (w.checked_mul(h)? < 1 << 28).then(|| Bm { w, h, d: vec![0; w * h] })
    }
    #[inline(always)]
    fn at(&self, x: i32, y: i32) -> u32 {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 { 0 } else { self.d[y as usize * self.w + x as usize] as u32 }
    }
    fn blit(&mut self, s: &Bm, x: i32, y: i32, op: u8) {
        for sy in 0..s.h as i32 {
            let dy = y + sy;
            if dy < 0 || dy >= self.h as i32 {
                continue;
            }
            for sx in 0..s.w as i32 {
                let dx = x + sx;
                if dx < 0 || dx >= self.w as i32 {
                    continue;
                }
                let v = s.d[sy as usize * s.w + sx as usize];
                let d = &mut self.d[dy as usize * self.w + dx as usize];
                *d = match op {
                    0 => *d | v,
                    1 => *d & v,
                    2 => *d ^ v,
                    3 => 1 ^ *d ^ v,
                    _ => v,
                };
            }
        }
    }
    fn crop(&self, x: usize, w: usize) -> Bm {
        let mut o = Bm { w, h: self.h, d: Vec::with_capacity(w * self.h) };
        for y in 0..self.h {
            o.d.extend((x..x + w).map(|i| self.at(i as i32, y as i32) as u8));
        }
        o
    }
}

struct Rd<'a> {
    b: &'a [u8],
    p: usize,
    bit: usize,
}
impl<'a> Rd<'a> {
    fn new(b: &'a [u8]) -> Self {
        Rd { b, p: 0, bit: 0 }
    }
    fn u(&mut self, n: usize) -> Option<usize> {
        let v = self.b.get(self.p..self.p + n)?.iter().fold(0, |a, &x| a << 8 | x as usize);
        self.p += n;
        Some(v)
    }
    fn i8(&mut self) -> Option<i32> {
        Some(self.u(1)? as u8 as i8 as i32)
    }
    fn bits(&mut self, n: usize) -> Option<u32> {
        let mut v = 0;
        for _ in 0..n {
            v = v << 1 | (*self.b.get(self.p)? as u32 >> (7 - self.bit) & 1);
            self.bit += 1;
            if self.bit == 8 {
                self.bit = 0;
                self.p += 1;
            }
        }
        Some(v)
    }
    fn align(&mut self) {
        if self.bit > 0 {
            self.bit = 0;
            self.p += 1;
        }
    }
    fn rest(&self) -> &'a [u8] {
        &self.b[self.p.min(self.b.len())..]
    }
}

// ---------- Enteros aritméticos ----------
struct IntCx(Vec<Cx>);
impl IntCx {
    fn new() -> Self {
        IntCx(vec![0; 512])
    }
    fn get(&mut self, m: &mut Mq) -> Option<i32> {
        let mut prev = 1usize;
        let mut bit = |prev: &mut usize| {
            let b = m.bit(&mut self.0[*prev]);
            *prev = if *prev < 256 { *prev << 1 | b as usize } else { ((*prev << 1 | b as usize) & 511) | 256 };
            b
        };
        let s = bit(&mut prev);
        let (n, off) = if bit(&mut prev) == 0 {
            (2, 0)
        } else if bit(&mut prev) == 0 {
            (4, 4)
        } else if bit(&mut prev) == 0 {
            (6, 20)
        } else if bit(&mut prev) == 0 {
            (8, 84)
        } else if bit(&mut prev) == 0 {
            (12, 340)
        } else {
            (32, 4436)
        };
        let mut v = 0i64;
        for _ in 0..n {
            v = v << 1 | bit(&mut prev) as i64;
        }
        let v = (v + off) as i32;
        if s == 0 { Some(v) } else if v > 0 { Some(-v) } else { None }
    }
}
fn iaid(m: &mut Mq, cx: &mut [Cx], len: u32) -> usize {
    let mut p = 1usize;
    for _ in 0..len {
        p = p << 1 | m.bit(&mut cx[p]) as usize;
    }
    p - (1 << len)
}

// ---------- Tablas Huffman ----------
/// Código canónico: los de una misma longitud son consecutivos, y las longitudes van en orden.
#[derive(Clone)]
struct Tab {
    /// Longitud, primer código, posición de su línea y cuántos hay.
    lens: Vec<(u32, u32, usize, usize)>,
    /// (bits, base, clase): clase 0 normal, 1 inferior, 2 OOB.
    lines: Vec<(u32, i32, u8)>,
}
fn assign(mut l: Vec<(u32, u32, i32, u8)>) -> Tab {
    l.retain(|e| (1..32).contains(&e.0));
    // Estable: a igual longitud, el orden de la tabla.
    l.sort_by_key(|e| e.0);
    let mut t = Tab { lens: vec![], lines: vec![] };
    let (mut code, mut len) = (0u32, 0);
    for same in l.chunk_by(|a, b| a.0 == b.0) {
        let n = same[0].0;
        code = code.checked_shl(n - len).unwrap_or(0);
        len = n;
        t.lens.push((n, code, t.lines.len(), same.len()));
        code = code.wrapping_add(same.len() as u32);
        t.lines.extend(same.iter().map(|e| (e.1, e.2, e.3)));
    }
    t
}
impl Tab {
    fn get(&self, r: &mut Rd) -> Option<Option<i32>> {
        let (mut code, mut n) = (0, 0);
        for &(len, first, at, count) in &self.lens {
            code = code << (len - n) | r.bits((len - n) as usize)?;
            n = len;
            let k = code.wrapping_sub(first) as usize;
            if k < count {
                let (bits, base, class) = self.lines[at + k];
                return Some(match class {
                    2 => None,
                    1 => Some(base.wrapping_sub(r.bits(bits as usize)? as i32)),
                    _ => Some(base.wrapping_add(r.bits(bits as usize)? as i32)),
                });
            }
        }
        None
    }
    fn int(&self, r: &mut Rd) -> Option<i32> {
        self.get(r)?
    }
}
fn std_tab(i: usize) -> Tab {
    // (longitud de prefijo, bits, base); marcadores: L = inferior, O = OOB
    const L: u8 = 1;
    const O: u8 = 2;
    let t: &[(u32, u32, i32, u8)] = match i {
        1 => &[(1, 4, 0, 0), (2, 8, 16, 0), (3, 16, 272, 0), (3, 32, 65808, 0)],
        2 => &[(1, 0, 0, 0), (2, 0, 1, 0), (3, 0, 2, 0), (4, 3, 3, 0), (5, 6, 11, 0), (6, 32, 75, 0), (6, 0, 0, O)],
        3 => &[(8, 8, -256, 0), (1, 0, 0, 0), (2, 0, 1, 0), (3, 0, 2, 0), (4, 3, 3, 0), (5, 6, 11, 0), (8, 32, -257, L), (7, 32, 75, 0), (6, 0, 0, O)],
        4 => &[(1, 0, 1, 0), (2, 0, 2, 0), (3, 0, 3, 0), (4, 3, 4, 0), (5, 6, 12, 0), (5, 32, 76, 0)],
        5 => &[(7, 8, -255, 0), (1, 0, 1, 0), (2, 0, 2, 0), (3, 0, 3, 0), (4, 3, 4, 0), (5, 6, 12, 0), (7, 32, -256, L), (6, 32, 76, 0)],
        6 => &[(5, 10, -2048, 0), (4, 9, -1024, 0), (4, 8, -512, 0), (4, 7, -256, 0), (5, 6, -128, 0), (5, 5, -64, 0), (4, 5, -32, 0), (2, 7, 0, 0), (3, 7, 128, 0), (3, 8, 256, 0), (4, 9, 512, 0), (4, 10, 1024, 0), (6, 32, -2049, L), (6, 32, 2048, 0)],
        7 => &[(4, 9, -1024, 0), (3, 8, -512, 0), (4, 7, -256, 0), (5, 6, -128, 0), (5, 5, -64, 0), (4, 5, -32, 0), (4, 5, 0, 0), (5, 5, 32, 0), (5, 6, 64, 0), (4, 7, 128, 0), (3, 8, 256, 0), (3, 9, 512, 0), (3, 10, 1024, 0), (5, 32, -1025, L), (5, 32, 2048, 0)],
        8 => &[(8, 3, -15, 0), (9, 1, -7, 0), (8, 1, -5, 0), (9, 0, -3, 0), (7, 0, -2, 0), (4, 0, -1, 0), (2, 1, 0, 0), (5, 0, 2, 0), (6, 0, 3, 0), (3, 4, 4, 0), (6, 1, 20, 0), (4, 4, 22, 0), (4, 5, 38, 0), (5, 6, 70, 0), (5, 7, 134, 0), (6, 7, 262, 0), (7, 8, 390, 0), (6, 10, 646, 0), (9, 32, -16, L), (9, 32, 1670, 0), (2, 0, 0, O)],
        9 => &[(8, 4, -31, 0), (9, 2, -15, 0), (8, 2, -11, 0), (9, 1, -7, 0), (7, 1, -5, 0), (4, 1, -3, 0), (3, 1, -1, 0), (3, 1, 1, 0), (5, 1, 3, 0), (6, 1, 5, 0), (3, 5, 7, 0), (6, 2, 39, 0), (4, 5, 43, 0), (4, 6, 75, 0), (5, 7, 139, 0), (5, 8, 267, 0), (6, 8, 523, 0), (7, 9, 779, 0), (6, 11, 1291, 0), (9, 32, -32, L), (9, 32, 3339, 0), (2, 0, 0, O)],
        10 => &[(7, 4, -21, 0), (8, 0, -5, 0), (7, 0, -4, 0), (5, 0, -3, 0), (2, 2, -2, 0), (5, 0, 2, 0), (6, 0, 3, 0), (7, 0, 4, 0), (8, 0, 5, 0), (2, 6, 6, 0), (5, 5, 70, 0), (6, 5, 102, 0), (6, 6, 134, 0), (6, 7, 198, 0), (6, 8, 326, 0), (6, 9, 582, 0), (6, 10, 1094, 0), (7, 11, 2118, 0), (8, 32, -22, L), (8, 32, 4166, 0), (2, 0, 0, O)],
        11 => &[(1, 0, 1, 0), (2, 1, 2, 0), (4, 0, 4, 0), (4, 1, 5, 0), (5, 1, 7, 0), (5, 2, 9, 0), (6, 2, 13, 0), (7, 2, 17, 0), (7, 3, 21, 0), (7, 4, 29, 0), (7, 5, 45, 0), (7, 6, 77, 0), (7, 32, 141, 0)],
        12 => &[(1, 0, 1, 0), (2, 0, 2, 0), (3, 1, 3, 0), (5, 0, 5, 0), (5, 1, 6, 0), (6, 1, 8, 0), (7, 0, 10, 0), (7, 1, 11, 0), (7, 2, 13, 0), (7, 3, 17, 0), (7, 4, 25, 0), (8, 5, 41, 0), (8, 32, 73, 0)],
        13 => &[(1, 0, 1, 0), (3, 0, 2, 0), (4, 0, 3, 0), (5, 0, 4, 0), (4, 1, 5, 0), (3, 3, 7, 0), (6, 1, 15, 0), (6, 2, 17, 0), (6, 3, 21, 0), (6, 4, 29, 0), (6, 5, 45, 0), (7, 6, 77, 0), (7, 32, 141, 0)],
        14 => &[(3, 0, -2, 0), (3, 0, -1, 0), (1, 0, 0, 0), (3, 0, 1, 0), (3, 0, 2, 0)],
        _ => &[(7, 4, -24, 0), (6, 2, -8, 0), (5, 1, -4, 0), (4, 0, -2, 0), (3, 0, -1, 0), (1, 0, 0, 0), (3, 0, 1, 0), (4, 0, 2, 0), (5, 1, 3, 0), (6, 2, 5, 0), (7, 4, 9, 0), (7, 32, -25, L), (7, 32, 25, 0)],
    };
    assign(t.to_vec())
}
fn user_tab(b: &[u8]) -> Option<Tab> {
    let mut r = Rd::new(b);
    let f = r.u(1)?;
    let (lo, hi) = (r.u(4)? as u32 as i32, r.u(4)? as u32 as i32);
    let (ps, rs) = ((f >> 1 & 7) + 1, (f >> 4 & 7) + 1);
    let mut v = vec![];
    let mut c = lo as i64;
    while c < hi as i64 {
        let (p, n) = (r.bits(ps)?, r.bits(rs)?);
        v.push((p, n, c as i32, 0));
        c += 1i64 << n;
    }
    v.push((r.bits(ps)?, 32, lo.wrapping_sub(1), 1));
    v.push((r.bits(ps)?, 32, hi, 0));
    if f & 1 == 1 {
        v.push((r.bits(ps)?, 0, 0, 2));
    }
    Some(assign(v))
}

// ---------- Regiones ----------
#[allow(clippy::too_many_arguments)]
fn generic(m: &mut Mq, cx: &mut [Cx], w: usize, h: usize, tpl: usize, tpgd: bool, at: &[(i32, i32)], skip: Option<&Bm>) -> Option<Bm> {
    let mut o = Bm::new(w, h)?;
    let mut ltp = 0;
    // Píxeles fijos de cada plantilla; los adaptativos ocupan sus bits.
    let px: Vec<(i32, i32)> = match tpl {
        0 => vec![at[3], (-1, -2), (0, -2), (1, -2), at[2], at[1], (-2, -1), (-1, -1), (0, -1), (1, -1), (2, -1), at[0], (-4, 0), (-3, 0), (-2, 0), (-1, 0)],
        1 => vec![(-1, -2), (0, -2), (1, -2), (2, -2), (-2, -1), (-1, -1), (0, -1), (1, -1), (2, -1), at[0], (-3, 0), (-2, 0), (-1, 0)],
        2 => vec![(-1, -2), (0, -2), (1, -2), (-2, -1), (-1, -1), (0, -1), (1, -1), at[0], (-2, 0), (-1, 0)],
        _ => vec![(-3, -1), (-2, -1), (-1, -1), (0, -1), (1, -1), at[0], (-4, 0), (-3, 0), (-2, 0), (-1, 0)],
    };
    let tpc = [0x9b25, 0x0795, 0x00e5, 0x0195][tpl];
    let fast = tpl == 0 && at[..4] == [(3, -1), (-3, -1), (2, -2), (-2, -2)] && skip.is_none();
    for y in 0..h {
        if tpgd {
            ltp ^= m.bit(&mut cx[tpc]);
            if ltp == 1 {
                if y > 0 {
                    o.d.copy_within((y - 1) * w..y * w, y * w);
                }
                continue;
            }
        }
        if fast {
            // Ventanas deslizantes sobre las dos filas anteriores.
            let yy = y as i32;
            let mut a = o.at(0, yy - 2) << 1 | o.at(1, yy - 2);
            let mut b = o.at(0, yy - 1) << 2 | o.at(1, yy - 1) << 1 | o.at(2, yy - 1);
            let mut c = 0;
            for x in 0..w {
                let xi = x as i32;
                a = (a << 1 | o.at(xi + 2, yy - 2)) & 31;
                b = (b << 1 | o.at(xi + 3, yy - 1)) & 127;
                let v = m.bit(&mut cx[(a << 11 | b << 4 | c) as usize]);
                o.d[y * w + x] = v as u8;
                c = (c << 1 | v) & 15;
            }
            continue;
        }
        for x in 0..w {
            if skip.is_some_and(|s| s.at(x as i32, y as i32) == 1) {
                continue;
            }
            let mut c = 0;
            for p in &px {
                c = c << 1 | o.at(x as i32 + p.0, y as i32 + p.1);
            }
            o.d[y * w + x] = m.bit(&mut cx[c as usize]) as u8;
        }
    }
    Some(o)
}
#[allow(clippy::too_many_arguments)]
fn refine(m: &mut Mq, cx: &mut [Cx], w: usize, h: usize, tpl: usize, r: &Bm, dx: i32, dy: i32, tpgr: bool, at: &[(i32, i32)]) -> Option<Bm> {
    let mut o = Bm::new(w, h)?;
    let mut ltp = 0;
    for y in 0..h as i32 {
        if tpgr {
            ltp ^= m.bit(&mut cx[if tpl == 0 { 0x100 } else { 0x80 }]);
        }
        for x in 0..w as i32 {
            let (rx, ry) = (x - dx, y - dy);
            if ltp == 1 {
                let v = r.at(rx, ry);
                if (-1..=1).all(|j| (-1..=1).all(|i| r.at(rx + i, ry + j) == v)) {
                    o.d[y as usize * w + x as usize] = v as u8;
                    continue;
                }
            }
            let c = if tpl == 0 {
                [
                    r.at(rx + at[1].0, ry + at[1].1), r.at(rx, ry - 1), r.at(rx + 1, ry - 1), r.at(rx - 1, ry), r.at(rx, ry), r.at(rx + 1, ry), r.at(rx - 1, ry + 1),
                    r.at(rx, ry + 1), r.at(rx + 1, ry + 1),
                ]
                .iter()
                .chain(&[o.at(x + at[0].0, y + at[0].1), o.at(x, y - 1), o.at(x + 1, y - 1), o.at(x - 1, y)])
                .fold(0, |a, b| a << 1 | b)
            } else {
                [r.at(rx, ry - 1), r.at(rx - 1, ry), r.at(rx, ry), r.at(rx + 1, ry), r.at(rx, ry + 1), r.at(rx + 1, ry + 1), o.at(x - 1, y - 1), o.at(x, y - 1), o.at(x + 1, y - 1), o.at(x - 1, y)]
                    .iter()
                    .fold(0, |a, b| a << 1 | b)
            };
            o.d[y as usize * w + x as usize] = m.bit(&mut cx[c as usize]) as u8;
        }
    }
    Some(o)
}

struct TextP {
    huff: bool,
    refine: bool,
    w: usize,
    h: usize,
    n: usize,
    logstrips: u32,
    transposed: bool,
    corner: u8,
    dsoff: i32,
    op: u8,
    def: u8,
    rtpl: usize,
    rat: Vec<(i32, i32)>,
    /// FS, DS, DT, RDW, RDH, RDX, RDY, RSIZE
    tabs: Vec<Tab>,
}
struct TextCx {
    dt: IntCx,
    fs: IntCx,
    ds: IntCx,
    it: IntCx,
    ri: IntCx,
    rdw: IntCx,
    rdh: IntCx,
    rdx: IntCx,
    rdy: IntCx,
    id: Vec<Cx>,
}
impl TextCx {
    fn new(cl: u32) -> Self {
        let n = IntCx::new;
        TextCx { dt: n(), fs: n(), ds: n(), it: n(), ri: n(), rdw: n(), rdh: n(), rdx: n(), rdy: n(), id: vec![0; 2 << cl] }
    }
}
enum Src<'a, 'b> {
    Mq(&'b mut Mq<'a>),
    Huff(&'b mut Rd<'a>, &'b Tab),
}

fn text(p: &TextP, mut s: Src, cx: &mut TextCx, rcx: &mut [Cx], syms: &[Rc<Bm>], cl: u32) -> Option<Bm> {
    let mut o = Bm::new(p.w, p.h)?;
    o.d.fill(p.def);
    let strips = 1i32 << p.logstrips;
    macro_rules! int {
        ($c:ident, $t:expr) => {
            match &mut s {
                Src::Mq(m) => cx.$c.get(m),
                Src::Huff(r, _) => p.tabs[$t].get(r)?,
            }
        };
    }
    let mut st = -int!(dt, 2)?.wrapping_mul(strips);
    let (mut first, mut n) = (0, 0);
    while n < p.n {
        st = st.wrapping_add(int!(dt, 2)?.wrapping_mul(strips));
        let mut cur = 0i32;
        let mut start = true;
        loop {
            if start {
                first += int!(fs, 0)?;
                cur = first;
                start = false;
            } else {
                match int!(ds, 1) {
                    Some(d) => cur += d + p.dsoff,
                    None => break,
                }
            }
            if n >= p.n {
                break;
            }
            let ct = if strips == 1 {
                0
            } else {
                match &mut s {
                    Src::Mq(m) => cx.it.get(m)?,
                    Src::Huff(r, _) => r.bits(p.logstrips as usize)? as i32,
                }
            };
            let t = st + ct;
            let id = match &mut s {
                Src::Mq(m) => iaid(m, &mut cx.id, cl),
                Src::Huff(r, t) => t.int(r)? as usize,
            };
            let ri = p.refine
                && match &mut s {
                    Src::Mq(m) => cx.ri.get(m)? != 0,
                    Src::Huff(r, _) => r.bits(1)? != 0,
                };
            let mut b = syms.get(id)?.clone();
            if ri {
                let (dw, dh) = (int!(rdw, 3)?, int!(rdh, 4)?);
                let (dx, dy) = (int!(rdx, 5)?, int!(rdy, 6)?);
                let (w, h) = ((b.w as i32 + dw).max(0) as usize, (b.h as i32 + dh).max(0) as usize);
                let (ox, oy) = ((dw >> 1) + dx, (dh >> 1) + dy);
                b = Rc::new(match &mut s {
                    Src::Mq(m) => refine(m, rcx, w, h, p.rtpl, &b, ox, oy, false, &p.rat)?,
                    Src::Huff(r, _) => {
                        let sz = p.tabs[7].int(r)?.max(0) as usize;
                        r.align();
                        let mut m = Mq::new(r.rest());
                        let q = refine(&mut m, rcx, w, h, p.rtpl, &b, ox, oy, false, &p.rat)?;
                        r.p += sz;
                        q
                    }
                });
            }
            let (w, h) = (b.w as i32, b.h as i32);
            // corner: 0 BL, 1 TL, 2 BR, 3 TR
            if !p.transposed && p.corner >= 2 {
                cur += w - 1;
            } else if p.transposed && p.corner & 1 == 0 {
                cur += h - 1;
            }
            let (x, y) = if p.transposed { (t, cur) } else { (cur, t) };
            let x = if p.corner >= 2 { x - w + 1 } else { x };
            let y = if p.corner & 1 == 0 { y - h + 1 } else { y };
            o.blit(&b, x, y, p.op);
            if !p.transposed && p.corner < 2 {
                cur += w - 1;
            } else if p.transposed && p.corner & 1 == 1 {
                cur += h - 1;
            }
            n += 1;
        }
    }
    Some(o)
}

fn clen(n: usize) -> u32 {
    if n <= 1 { 0 } else { usize::BITS - (n - 1).leading_zeros() }
}
fn read_at(r: &mut Rd, n: usize) -> Option<Vec<(i32, i32)>> {
    (0..n).map(|_| Some((r.i8()?, r.i8()?))).collect()
}

struct Seg<'a> {
    num: usize,
    ty: u8,
    refs: Vec<usize>,
    data: &'a [u8],
}
#[derive(Default)]
struct Ctx {
    syms: HashMap<usize, Vec<Rc<Bm>>>,
    pats: HashMap<usize, Vec<Rc<Bm>>>,
    /// Estadísticas aritméticas que un diccionario conserva para el siguiente.
    kept: std::cell::RefCell<HashMap<usize, (Vec<Cx>, Vec<Cx>)>>,
    tabs: HashMap<usize, Tab>,
    regs: HashMap<usize, Bm>,
    page: Bm,
}

fn segments(b: &[u8]) -> Vec<Seg<'_>> {
    let mut v = vec![];
    let mut r = Rd::new(b);
    let mut go = || -> Option<()> {
        while r.p < b.len() {
            let num = r.u(4)?;
            let f = r.u(1)?;
            let mut c = r.u(1)?;
            let nr = if c >> 5 == 7 {
                r.p -= 1;
                c = r.u(4)? & 0x1fffffff;
                r.p += (c + 1).div_ceil(8);
                c
            } else {
                c >> 5
            };
            let sz = if num <= 256 { 1 } else if num <= 65536 { 2 } else { 4 };
            if nr > b.len() {
                return None;
            }
            let refs = (0..nr).map(|_| r.u(sz)).collect::<Option<Vec<_>>>()?;
            r.u(if f & 64 != 0 { 4 } else { 1 })?;
            let mut len = r.u(4)?;
            if len == 0xffffffff {
                // Longitud desconocida (sólo región genérica inmediata).
                let d = r.rest();
                let mmr = d.get(17)? & 1 == 1;
                let end: &[u8] = if mmr { &[0, 0] } else { &[0xff, 0xac] };
                len = (18..d.len()).find(|&i| d[i..].starts_with(end))? + 6;
            }
            let e = (r.p + len).min(b.len());
            v.push(Seg { num, ty: (f & 63) as u8, refs, data: &b[r.p..e] });
            r.p = e;
        }
        Some(())
    };
    go();
    v
}

/// Medidas de un mapa de bits que se aceptan; más allá los datos están dañados.
fn sane(w: usize, h: usize) -> Option<()> {
    (w.checked_mul(h.max(1))? < 1 << 28).then_some(())
}
fn mmr(b: &[u8], w: usize, h: usize) -> Option<(Bm, usize)> {
    sane(w, h)?;
    let (d, n) = ccitt::decode(b, &ccitt::Params { k: -1, cols: w.max(1), rows: h, align: false, black1: true });
    let mut o = Bm::new(w, h)?;
    let rb = w.div_ceil(8);
    for y in 0..h {
        for x in 0..w {
            o.d[y * w + x] = d[y * rb + x / 8] >> (7 - x % 8) & 1;
        }
    }
    Some((o, n))
}

fn symdict(s: &Seg, c: &Ctx) -> Option<Vec<Rc<Bm>>> {
    let mut r = Rd::new(s.data);
    let f = r.u(2)?;
    let (huff, refagg) = (f & 1 == 1, f & 2 != 0);
    let (tpl, rtpl) = (f >> 10 & 3, f >> 12 & 1);
    let at = if !huff { read_at(&mut r, if tpl == 0 { 4 } else { 1 })? } else { vec![] };
    let rat = if refagg && rtpl == 0 { read_at(&mut r, 2)? } else { vec![(-1, -1); 2] };
    let (_, nnew) = (r.u(4)?, r.u(4)?);
    if nnew > 1 << 20 {
        return None;
    }
    let mut syms: Vec<Rc<Bm>> = s.refs.iter().filter_map(|i| c.syms.get(i)).flatten().cloned().collect();
    let nin = syms.len();
    let mut ut = s.refs.iter().filter_map(|i| c.tabs.get(i));
    let mut pick = |sel: usize, opts: &[usize]| -> Option<Tab> { if sel < opts.len() { Some(std_tab(opts[sel])) } else { ut.next().cloned() } };
    let tdh = pick(f >> 2 & 3, &[4, 5])?;
    let tdw = pick(f >> 4 & 3, &[2, 3])?;
    let tbm = pick(f >> 6 & 1, &[1])?;
    let tag = pick(f >> 7 & 1, &[1])?;
    let (mut gcx, mut rcx) = (vec![0; 1 << 16], vec![0; 1 << 13]);
    if f >> 8 & 1 == 1 {
        if let Some(k) = s.refs.iter().rev().find_map(|i| c.kept.borrow().get(i).cloned()) {
            (gcx, rcx) = k;
        }
    }
    let cl = if huff { clen(nin + nnew).max(1) } else { clen(nin + nnew) };
    let mut tcx = TextCx::new(cl);
    let (mut dh, mut dw, mut ex, mut ai) = (IntCx::new(), IntCx::new(), IntCx::new(), IntCx::new());
    let mut m = Mq::new(if huff { &[] } else { r.rest() });
    let mut h = 0i32;
    let mut widths = vec![];
    while syms.len() + widths.len() < nin + nnew {
        h += if huff { tdh.int(&mut r)? } else { dh.get(&mut m)? };
        let (mut w, mut tw) = (0i32, 0i32);
        if !(0..=65535).contains(&h) {
            return None;
        }
        loop {
            let d = if huff { tdw.get(&mut r)? } else { dw.get(&mut m) };
            let Some(d) = d else { break };
            if syms.len() + widths.len() >= nin + nnew {
                break;
            }
            w += d;
            tw += w;
            if !(0..=65535).contains(&w) {
                return None;
            }
            if huff && !refagg {
                widths.push(w as usize);
                continue;
            }
            let b = if !refagg {
                generic(&mut m, &mut gcx, w as usize, h as usize, tpl, false, &at, None)?
            } else {
                let n = if huff { tag.int(&mut r)? } else { ai.get(&mut m)? };
                if n == 1 {
                    if huff {
                        let id = r.bits(cl as usize)? as usize;
                        let t15 = std_tab(15);
                        let (dx, dy) = (t15.int(&mut r)?, t15.int(&mut r)?);
                        let sz = std_tab(1).int(&mut r)? as usize;
                        r.align();
                        let mut m2 = Mq::new(r.rest());
                        let q = refine(&mut m2, &mut rcx, w as usize, h as usize, rtpl, &*syms.get(id)?.clone(), dx, dy, false, &rat)?;
                        r.p += sz;
                        q
                    } else {
                        let id = iaid(&mut m, &mut tcx.id, cl);
                        let (dx, dy) = (tcx.rdx.get(&mut m)?, tcx.rdy.get(&mut m)?);
                        refine(&mut m, &mut rcx, w as usize, h as usize, rtpl, &*syms.get(id)?.clone(), dx, dy, false, &rat)?
                    }
                } else {
                    let p = TextP {
                        huff, refine: true, w: w as usize, h: h as usize, n: n.max(0) as usize, logstrips: 0, transposed: false, corner: 1, dsoff: 0, op: 0, def: 0, rtpl,
                        rat: rat.clone(), tabs: [6, 8, 11, 15, 15, 15, 15, 1].map(std_tab).to_vec(),
                    };
                    if huff {
                        let ids = assign((0..nin + nnew).map(|i| (cl, 0, i as i32, 0)).collect());
                        text(&p, Src::Huff(&mut r, &ids), &mut tcx, &mut rcx, &syms, cl)?
                    } else {
                        text(&p, Src::Mq(&mut m), &mut tcx, &mut rcx, &syms, cl)?
                    }
                }
            };
            syms.push(Rc::new(b));
        }
        if huff && !refagg && !widths.is_empty() {
            // Mapa de bits colectivo por clase de altura.
            let sz = tbm.int(&mut r)? as usize;
            r.align();
            let (tw, hh) = (tw as usize, h as usize);
            let col = if sz == 0 {
                let mut o = Bm::new(tw, hh)?;
                for y in 0..hh {
                    for x in 0..tw {
                        o.d[y * tw + x] = r.bits(1)? as u8;
                    }
                    r.align();
                }
                o
            } else {
                let o = mmr(r.b.get(r.p..r.p + sz)?, tw, hh)?.0;
                r.p += sz;
                o
            };
            let mut x = 0;
            for w in widths.drain(..) {
                syms.push(Rc::new(col.crop(x, w)));
                x += w;
            }
        }
    }
    // Indicadores de exportación.
    let mut out = vec![];
    let (mut i, mut on, mut idle) = (0, false, 0);
    let t1 = std_tab(1);
    while i < syms.len() {
        let n = if huff { t1.int(&mut r)? } else { ex.get(&mut m)? }.max(0) as usize;
        if on {
            out.extend(syms.iter().skip(i).take(n).cloned());
        }
        i += n;
        on = !on;
        // Dos tramos vacíos seguidos no avanzan nunca: datos dañados.
        idle = if n == 0 { idle + 1 } else { 0 };
        if idle > 4 {
            break;
        }
    }
    if f >> 9 & 1 == 1 {
        c.kept.borrow_mut().insert(s.num, (gcx, rcx));
    }
    Some(out)
}

fn textreg(s: &Seg, c: &Ctx, w: usize, h: usize, r: &mut Rd) -> Option<Bm> {
    let f = r.u(2)?;
    let (huff, refi) = (f & 1 == 1, f & 2 != 0);
    let hf = if huff { r.u(2)? } else { 0 };
    let rtpl = f >> 15 & 1;
    let rat = if refi && rtpl == 0 { read_at(r, 2)? } else { vec![(-1, -1); 2] };
    let n = r.u(4)?;
    let syms: Vec<Rc<Bm>> = s.refs.iter().filter_map(|i| c.syms.get(i)).flatten().cloned().collect();
    let cl = clen(syms.len());
    let mut ds = (f >> 10 & 31) as i32;
    if ds > 15 {
        ds -= 32;
    }
    let mut tabs = vec![];
    if huff {
        let mut ut = s.refs.iter().filter_map(|i| c.tabs.get(i));
        for (sh, mask, opts) in [
            (0, 3, &[6usize, 7][..]), (2, 3, &[8, 9, 10]), (4, 3, &[11, 12, 13]), (6, 3, &[14, 15]), (8, 3, &[14, 15]), (10, 3, &[14, 15]), (12, 3, &[14, 15]), (14, 1, &[1]),
        ] {
            let k = hf >> sh & mask;
            tabs.push(if k < opts.len() { std_tab(opts[k]) } else { ut.next()?.clone() });
        }
    }
    let p = TextP {
        huff, refine: refi, w, h, n, logstrips: (f >> 2 & 3) as u32, transposed: f >> 6 & 1 == 1, corner: (f >> 4 & 3) as u8, dsoff: ds, op: (f >> 7 & 3) as u8,
        def: (f >> 9 & 1) as u8, rtpl, rat, tabs,
    };
    let mut cx = TextCx::new(cl);
    let mut rcx = vec![0; 1 << 13];
    if !p.huff {
        let mut m = Mq::new(r.rest());
        return text(&p, Src::Mq(&mut m), &mut cx, &mut rcx, &syms, cl);
    }
    // Longitudes de código de los identificadores de símbolo.
    let rl: Vec<_> = (0..35).map(|i| Some((r.bits(4)?, 0, i, 0))).collect::<Option<_>>()?;
    let rt = assign(rl);
    let mut lens: Vec<u32> = vec![];
    while lens.len() < syms.len() {
        match rt.int(r)? {
            v @ 0..=31 => lens.push(v as u32),
            32 => { let k = r.bits(2)? + 3; let l = *lens.last()?; lens.extend(vec![l; k as usize]) }
            33 => { let k = r.bits(3)? + 3; lens.extend(vec![0; k as usize]) }
            _ => { let k = r.bits(7)? + 11; lens.extend(vec![0; k as usize]) }
        }
    }
    r.align();
    let ids = assign(lens.iter().enumerate().map(|(i, l)| (*l, 0, i as i32, 0)).collect());
    text(&p, Src::Huff(r, &ids), &mut cx, &mut rcx, &syms, cl)
}

fn generic_seg(r: &mut Rd, w: usize, h: usize) -> Option<Bm> {
    let f = r.u(1)?;
    if f & 1 == 1 {
        return Some(mmr(r.rest(), w, h)?.0);
    }
    let tpl = f >> 1 & 3;
    let at = read_at(r, if tpl == 0 { if f & 16 != 0 { 12 } else { 4 } } else { 1 })?;
    generic(&mut Mq::new(r.rest()), &mut vec![0; 1 << 16], w, h, tpl, f & 8 != 0, &at, None)
}
fn patdict(b: &[u8]) -> Option<Vec<Rc<Bm>>> {
    let mut r = Rd::new(b);
    let f = r.u(1)?;
    let (pw, ph, max) = (r.u(1)?, r.u(1)?, r.u(4)?);
    // Con patrones de ancho cero, el ancho total no limita cuántos dice que hay.
    if pw == 0 || ph == 0 {
        return None;
    }
    let w = (max + 1).checked_mul(pw)?;
    let tpl = f >> 1 & 3;
    let bm = if f & 1 == 1 {
        mmr(r.rest(), w, ph)?.0
    } else {
        let at = [(-(pw as i32), 0), (-3, -1), (2, -2), (-2, -2)];
        generic(&mut Mq::new(r.rest()), &mut vec![0; 1 << 16], w, ph, tpl, false, &at, None)?
    };
    Some((0..=max).map(|i| Rc::new(bm.crop(i * pw, pw))).collect())
}
fn halftone(s: &Seg, c: &Ctx, w: usize, h: usize, r: &mut Rd) -> Option<Bm> {
    let f = r.u(1)?;
    let (gw, gh) = (r.u(4)?, r.u(4)?);
    let (gx, gy) = (r.u(4)? as u32 as i32, r.u(4)? as u32 as i32);
    let (rx, ry) = (r.u(2)? as i32, r.u(2)? as i32);
    let pats = s.refs.iter().find_map(|i| c.pats.get(i))?;
    let (pw, ph) = (pats[0].w as i32, pats[0].h as i32);
    let tpl = f >> 1 & 3;
    let mut o = Bm::new(w, h)?;
    o.d.fill((f >> 7 & 1) as u8);
    let pos = |mg: i32, ng: i32| {
        ((gx.wrapping_add(mg.wrapping_mul(ry)).wrapping_add(ng.wrapping_mul(rx))) >> 8, (gy.wrapping_add(mg.wrapping_mul(rx)).wrapping_sub(ng.wrapping_mul(ry))) >> 8)
    };
    let skip = if f & 8 != 0 {
        let mut k = Bm::new(gw, gh)?;
        for m in 0..gh {
            for n in 0..gw {
                let (x, y) = pos(m as i32, n as i32);
                k.d[m * gw + n] = (x + pw <= 0 || x >= w as i32 || y + ph <= 0 || y >= h as i32) as u8;
            }
        }
        Some(k)
    } else {
        None
    };
    let bpp = clen(pats.len());
    let d = r.rest();
    let mut m = Mq::new(d);
    let mut cx = vec![0; 1 << 16];
    let at = [(if tpl <= 1 { 3 } else { 2 }, -1), (-3, -1), (2, -2), (-2, -2)];
    let mut gray = vec![0u32; gw.checked_mul(gh).filter(|n| *n < 1 << 26)?];
    let mut prev: Option<Bm> = None;
    let mut off = 0;
    for _ in 0..bpp {
        let mut pl = if f & 1 == 1 {
            let (b, n) = mmr(d.get(off..)?, gw, gh)?;
            off += n;
            b
        } else {
            generic(&mut m, &mut cx, gw, gh, tpl, false, &at, skip.as_ref())?
        };
        if let Some(p) = &prev {
            pl.d.iter_mut().zip(&p.d).for_each(|(a, b)| *a ^= b);
        }
        gray.iter_mut().zip(&pl.d).for_each(|(g, b)| *g = *g << 1 | *b as u32);
        prev = Some(pl);
    }
    for mg in 0..gh {
        for ng in 0..gw {
            let (x, y) = pos(mg as i32, ng as i32);
            if let Some(p) = pats.get(gray[mg * gw + ng] as usize) {
                o.blit(p, x, y, (f >> 4 & 7) as u8);
            }
        }
    }
    Some(o)
}

/// Página completa: un byte por píxel, 1 = negro.
pub fn decode(globals: &[u8], b: &[u8], w: usize, h: usize) -> Option<Bm> {
    let mut c = Ctx { page: Bm::new(w, h)?, ..Default::default() };
    for s in segments(globals).iter().chain(segments(b).iter()) {
        let _ = segment(s, &mut c, w, h);
    }
    Some(c.page)
}
fn segment(s: &Seg, c: &mut Ctx, pw: usize, ph: usize) -> Option<()> {
    let mut r = Rd::new(s.data);
    match s.ty {
        0 => {
            let v = symdict(s, c)?;
            c.syms.insert(s.num, v);
        }
        16 => {
            let v = patdict(s.data)?;
            c.pats.insert(s.num, v);
        }
        53 => {
            let t = user_tab(s.data)?;
            c.tabs.insert(s.num, t);
        }
        48 => {
            let (_, _) = (r.u(4)?, r.u(4)?);
            r.u(8)?;
            if r.u(1)? >> 2 & 1 == 1 {
                c.page = Bm::new(pw, ph)?;
                c.page.d.fill(1);
            }
        }
        4 | 6 | 7 | 20 | 22 | 23 | 36 | 38 | 39 | 40 | 42 | 43 => {
            let (w, h, x, y) = (r.u(4)?, r.u(4)?, r.u(4)? as u32 as i32, r.u(4)? as u32 as i32);
            let op = (r.u(1)? & 7) as u8;
            let h = if h == 0xffffffff { ph } else { h };
            let b = match s.ty {
                4..=7 => textreg(s, c, w, h, &mut r)?,
                20..=23 => halftone(s, c, w, h, &mut r)?,
                36..=39 => generic_seg(&mut r, w, h)?,
                _ => {
                    let f = r.u(1)?;
                    let tpl = f & 1;
                    let at = if tpl == 0 { read_at(&mut r, 2)? } else { vec![(-1, -1); 2] };
                    let (rb, dx, dy) = match s.refs.iter().find_map(|i| c.regs.remove(i)) {
                        Some(b) => (b, 0, 0),
                        None => (c.page.clone(), -x, -y),
                    };
                    refine(&mut Mq::new(r.rest()), &mut vec![0; 1 << 13], w, h, tpl, &rb, dx, dy, f & 2 != 0, &at)?
                }
            };
            if matches!(s.ty, 4 | 20 | 36 | 40) {
                c.regs.insert(s.num, b);
            } else {
                c.page.blit(&b, x, y, op);
            }
        }
        _ => {}
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Códigos de una tabla con miles de líneas, y con longitudes saltadas o a cero.
    #[test]
    fn tabla_larga() {
        let t = assign((0..5000).map(|i| (if i % 7 == 3 { 0 } else if i < 6 { 4 } else { 14 }, 0, i, 0)).collect());
        // Los cinco primeros, de 4 bits; los demás empiezan en 5 << 10.
        let mut want: Vec<(u32, u32, i32)> = (0..6).filter(|i| *i != 3).enumerate().map(|(k, i)| (4, k as u32, i)).collect();
        want.extend((6..5000).filter(|i| i % 7 != 3).enumerate().map(|(k, i)| (14, (5 << 10) + k as u32, i)));
        let (mut bytes, mut acc, mut n) = (vec![], 0u64, 0);
        for w in &want {
            acc = acc << w.0 | w.1 as u64;
            n += w.0;
            while n >= 8 {
                n -= 8;
                bytes.push((acc >> n) as u8);
            }
        }
        bytes.extend([(acc << (8 - n)) as u8, 0, 0]);
        let mut r = Rd::new(&bytes);
        for w in &want {
            assert_eq!(t.int(&mut r), Some(w.2));
        }
    }
}
