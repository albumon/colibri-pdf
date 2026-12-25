//! Decodificador JPEG (secuencial y progresivo) con reducción en el dominio DCT.
//!
//! Si la imagen se va a mostrar a 1/2, 1/4 o 1/8 se calcula la IDCT ya reducida:
//! abrir un escaneo de 30 Mpx para verlo en pantalla cuesta una fracción.

pub struct Jpeg {
    pub w: usize,
    pub h: usize,
    pub n: usize,
    /// Intercalado, `n` canales. Ya convertido desde YCC/YCCK.
    pub data: Vec<u8>,
}

struct Comp {
    id: u8,
    h: usize,
    v: usize,
    tq: usize,
    /// Bloques por línea y columna, con relleno a MCU.
    bw: usize,
    bh: usize,
    /// Bloques reales (para barridos no intercalados).
    rw: usize,
    rh: usize,
    coef: Vec<i16>,
    pred: i32,
    td: usize,
    ta: usize,
}
struct Huff {
    fast: Vec<u16>,
    maxc: [i32; 18],
    delta: [i32; 17],
    vals: Vec<u8>,
    /// Código y magnitud juntos si caben en 9 bits: valor<<8 | salto<<4 | bits.
    ac: Vec<i32>,
}
impl Huff {
    fn new(cnt: &[u8], vals: &[u8]) -> Huff {
        let mut h = Huff { fast: vec![0; 512], maxc: [-1; 18], delta: [0; 17], vals: vals.to_vec(), ac: vec![0; 512] };
        let (mut code, mut k) = (0i32, 0i32);
        for l in 1..=16 {
            h.delta[l] = k - code;
            for _ in 0..cnt[l - 1] {
                if l <= 9 && (k as usize) < vals.len() {
                    let c = (code << (9 - l)) as usize;
                    for i in 0..1 << (9 - l) {
                        if c + i < 512 {
                            h.fast[c + i] = (vals[k as usize] as u16) << 8 | l as u16;
                        }
                    }
                }
                code += 1;
                k += 1;
            }
            h.maxc[l] = if cnt[l - 1] > 0 { code - 1 } else { -1 };
            code <<= 1;
        }
        h.maxc[17] = i32::MAX;
        for i in 0..512 {
            let (l, sz) = ((h.fast[i] & 255) as i32, (h.fast[i] >> 8 & 15) as i32);
            if l > 0 && sz > 0 && l + sz <= 9 {
                let v = (i as i32 >> (9 - l - sz)) & ((1 << sz) - 1);
                let v = if v < 1 << (sz - 1) { v - (1 << sz) + 1 } else { v };
                h.ac[i] = v << 8 | (h.fast[i] >> 12 << 4) as i32 | (l + sz);
            }
        }
        h
    }
}
struct Br<'a> {
    b: &'a [u8],
    p: usize,
    acc: u64,
    n: i32,
    eof: bool,
}
impl Br<'_> {
    #[inline(always)]
    fn fill(&mut self) {
        // Ocho bytes de golpe, si ninguno es 0xff.
        if let Some(b) = self.b.get(self.p..self.p + 8) {
            let v = u64::from_be_bytes(b.try_into().unwrap());
            if (!v).wrapping_sub(0x0101_0101_0101_0101) & v & 0x8080_8080_8080_8080 == 0 && !self.eof {
                let k = (56 - self.n.max(0)) / 8;
                if k > 0 {
                    self.acc = self.acc << (8 * k) | v >> (64 - 8 * k);
                    self.n += 8 * k;
                    self.p += k as usize;
                }
                return;
            }
        }
        while self.n <= 48 {
            let mut v = 0;
            if !self.eof {
                match self.b.get(self.p) {
                    Some(0xff) => match self.b.get(self.p + 1) {
                        Some(0) => {
                            v = 0xff;
                            self.p += 2;
                        }
                        Some(0xff) => {
                            self.p += 1;
                            continue;
                        }
                        _ => self.eof = true,
                    },
                    Some(&c) => {
                        v = c;
                        self.p += 1;
                    }
                    None => self.eof = true,
                }
            }
            self.acc = self.acc << 8 | v as u64;
            self.n += 8;
        }
    }
    #[inline(always)]
    fn bits(&mut self, k: i32) -> i32 {
        if k == 0 {
            return 0;
        }
        if self.n < k {
            self.fill();
        }
        self.n -= k;
        (self.acc >> self.n) as i32 & ((1 << k) - 1)
    }
    #[inline(always)]
    fn ext(&mut self, k: i32) -> i32 {
        let v = self.bits(k);
        if k > 0 && v < 1 << (k - 1) { v - (1 << k) + 1 } else { v }
    }
    #[inline(always)]
    fn sym(&mut self, h: &Huff) -> u8 {
        if self.n < 16 {
            self.fill();
        }
        let e = h.fast[(self.acc >> (self.n - 9)) as usize & 511];
        if e != 0 {
            self.n -= (e & 255) as i32;
            return (e >> 8) as u8;
        }
        let c16 = (self.acc >> (self.n - 16)) as i32 & 0xffff;
        for l in 1..=16 {
            let c = c16 >> (16 - l);
            if c <= h.maxc[l] {
                self.n -= l as i32;
                return h.vals.get((c + h.delta[l]) as usize).copied().unwrap_or(0);
            }
        }
        self.n -= 16;
        0
    }
    fn restart(&mut self) {
        self.n = 0;
        self.acc = 0;
        self.eof = false;
        // Avanzar hasta el marcador RSTn (o quedarse en otro marcador).
        while self.p + 1 < self.b.len() {
            if self.b[self.p] == 0xff && self.b[self.p + 1] != 0 && self.b[self.p + 1] != 0xff {
                if (0xd0..=0xd7).contains(&self.b[self.p + 1]) {
                    self.p += 2;
                }
                return;
            }
            self.p += 1;
        }
    }
}
const ZZ: [u8; 80] = {
    let z = [
        0u8, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20, 13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43,
        36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59, 52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
    ];
    let mut o = [63u8; 80];
    let mut i = 0;
    while i < 64 {
        o[i] = z[i];
        i += 1;
    }
    o
};

/// Sólo cabecera: ancho, alto, canales.
pub fn info(b: &[u8]) -> Option<(usize, usize, usize)> {
    let mut p = 0;
    while p + 9 < b.len() {
        if b[p] != 0xff {
            p += 1;
            continue;
        }
        let m = b[p + 1];
        if m == 0xff {
            p += 1;
            continue;
        }
        if matches!(m, 0xc0..=0xcf) && !matches!(m, 0xc4 | 0xc8 | 0xcc) {
            return Some(((b[p + 7] as usize) << 8 | b[p + 8] as usize, (b[p + 5] as usize) << 8 | b[p + 6] as usize, b[p + 9] as usize));
        }
        p += 2;
        if m > 1 && !(0xd0..=0xd9).contains(&m) {
            p += (b[p] as usize) << 8 | b[p + 1] as usize;
        }
    }
    None
}

/// `shift`: 0..=3, reducción de 1/2^shift. `transform`: valor de /ColorTransform.
pub fn decode(b: &[u8], shift: u32, transform: Option<i64>) -> Option<Jpeg> {
    let mut qt = [[1u16; 64]; 4];
    let mut dc: [Option<Huff>; 4] = Default::default();
    let mut ac: [Option<Huff>; 4] = Default::default();
    let mut comps: Vec<Comp> = vec![];
    let (mut w, mut h) = (0usize, 0usize);
    let (mut hmax, mut vmax) = (1, 1);
    let mut prog = false;
    let mut ri = 0;
    let mut adobe = None;
    let mut p = 0;
    let mut scans = 0;
    let mut planes: Vec<Plane> = vec![];
    while p + 4 <= b.len() {
        if b[p] != 0xff {
            p += 1;
            continue;
        }
        let m = b[p + 1];
        if m == 0xff {
            p += 1;
            continue;
        }
        p += 2;
        if m == 0xd9 {
            if scans > 0 {
                break;
            }
            continue;
        }
        if m <= 1 || (0xd0..=0xd8).contains(&m) {
            continue;
        }
        let l = (b[p] as usize) << 8 | b[p + 1] as usize;
        let s = b.get(p + 2..(p + l).min(b.len())).unwrap_or(&[]);
        match m {
            0xdb => {
                let mut i = 0;
                while i < s.len() {
                    let (pq, t) = (s[i] >> 4, (s[i] & 3) as usize);
                    i += 1;
                    for k in 0..64 {
                        let v = if pq > 0 {
                            i += 2;
                            (*s.get(i - 2)? as u16) << 8 | *s.get(i - 1)? as u16
                        } else {
                            i += 1;
                            *s.get(i - 1)? as u16
                        };
                        qt[t][ZZ[k] as usize] = v;
                    }
                }
            }
            0xc4 => {
                let mut i = 0;
                while i + 17 <= s.len() {
                    let t = s[i];
                    let c = &s[i + 1..i + 17];
                    let n: usize = c.iter().map(|x| *x as usize).sum();
                    let h = Huff::new(c, s.get(i + 17..i + 17 + n)?);
                    if t >> 4 == 0 { dc[(t & 3) as usize] = Some(h) } else { ac[(t & 3) as usize] = Some(h) }
                    i += 17 + n;
                }
            }
            0xc0..=0xc2 => {
                if !comps.is_empty() || s.len() < 6 {
                    p += l;
                    continue;
                }
                prog = m == 0xc2;
                h = (s[1] as usize) << 8 | s[2] as usize;
                w = (s[3] as usize) << 8 | s[4] as usize;
                if h == 0 {
                    // Alto en un marcador DNL.
                    let q = crate::doc::find(&b[p..], &[0xff, 0xdc])? + p;
                    h = (*b.get(q + 4)? as usize) << 8 | *b.get(q + 5)? as usize;
                }
                if w == 0 || h == 0 || s[0] != 8 {
                    return None;
                }
                for c in s[6..].chunks_exact(3).take(s[5] as usize) {
                    let (ch, cv) = (((c[1] >> 4) as usize).clamp(1, 4), ((c[1] & 15) as usize).clamp(1, 4));
                    hmax = hmax.max(ch);
                    vmax = vmax.max(cv);
                    comps.push(Comp { id: c[0], h: ch, v: cv, tq: (c[2] & 3) as usize, bw: 0, bh: 0, rw: 0, rh: 0, coef: vec![], pred: 0, td: 0, ta: 0 });
                }
                let (mx, my) = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
                for c in &mut comps {
                    c.bw = mx * c.h;
                    c.bh = my * c.v;
                    c.rw = (w * c.h).div_ceil(8 * hmax);
                    c.rh = (h * c.v).div_ceil(8 * vmax);
                }
            }
            0xc3 | 0xc5..=0xc7 | 0xc9..=0xcb | 0xcd..=0xcf => return None,
            0xdd => ri = (*s.first()? as usize) << 8 | *s.get(1)? as usize,
            0xee => {
                if s.starts_with(b"Adobe") {
                    adobe = s.get(11).copied();
                }
            }
            0xda => {
                if comps.is_empty() {
                    return None;
                }
                let n = *s.first()? as usize;
                let mut idx = vec![];
                for i in 0..n {
                    let (id, t) = (*s.get(1 + i * 2)?, *s.get(2 + i * 2)?);
                    let k = comps.iter().position(|c| c.id == id).unwrap_or(i.min(comps.len() - 1));
                    comps[k].td = (t >> 4 & 3) as usize;
                    comps[k].ta = (t & 3) as usize;
                    idx.push(k);
                }
                let (ss, se, a) = (*s.get(1 + n * 2)? as usize, (*s.get(2 + n * 2)? as usize).min(63), *s.get(3 + n * 2)?);
                let mut r = Br { b, p: p + l, acc: 0, n: 0, eof: false };
                if scans > 0 && !planes.is_empty() {
                    // Ya está entera: otro barrido no añade nada.
                    p = r.p;
                    continue;
                }
                let mcu = (w.div_ceil(8 * hmax), h.div_ceil(8 * vmax));
                if !prog && scans == 0 && idx.iter().copied().eq(0..comps.len()) {
                    planes = comps.iter().map(|c| Plane::new(c, &qt[c.tq], hmax, vmax, shift)).collect();
                    stream(&mut r, &comps, &dc, &ac, ri, mcu, &mut planes, w * h > HEAVY);
                    scans += 1;
                    p = r.p;
                    continue;
                }
                for c in &mut comps {
                    c.coef.resize(c.bw * c.bh * 64, 0);
                }
                scan(&mut r, &mut comps, &idx, &dc, &ac, prog, ss, se, (a >> 4) as i32, (a & 15) as i32, ri, mcu);
                scans += 1;
                p = r.p;
                continue;
            }
            _ => {}
        }
        p += l.max(2);
    }
    if comps.is_empty() || scans == 0 {
        return None;
    }
    if planes.is_empty() {
        for c in &comps {
            let mut p = Plane::new(c, &qt[c.tq], hmax, vmax, shift);
            let band = p.band();
            let inv = Inverse { q: &p.q, bas: &p.bas, bs: p.bs, st: p.st };
            let rows = p.px.chunks_mut(band.max(1)).zip(c.coef.chunks_exact(c.bw.max(1) * 64));
            crate::par::each(rows, w * h > HEAVY, |_, (o, k)| inv.row(k, o));
            planes.push(p);
        }
    }
    Some(output(&comps, &planes, w, h, shift, adobe, transform))
}

#[allow(clippy::too_many_arguments)]
fn scan(
    r: &mut Br, comps: &mut [Comp], idx: &[usize], dc: &[Option<Huff>; 4], ac: &[Option<Huff>; 4], prog: bool, ss: usize, se: usize, ah: i32, al: i32,
    ri: usize, mcu: (usize, usize),
) {
    let empty = Huff::new(&[0; 16], &[]);
    let single = idx.len() == 1;
    let (mw, mh) = if single { (comps[idx[0]].rw, comps[idx[0]].rh) } else { mcu };
    let mut eob = 0i32;
    let mut cnt = 0;
    for c in comps.iter_mut() {
        c.pred = 0;
    }
    for my in 0..mh {
        for mx in 0..mw {
            if ri > 0 && cnt == ri {
                r.restart();
                cnt = 0;
                eob = 0;
                for c in comps.iter_mut() {
                    c.pred = 0;
                }
            }
            cnt += 1;
            if r.eof && r.n <= 0 && ri == 0 {
                return;
            }
            for &i in idx {
                let c = &mut comps[i];
                let (nh, nv) = if single { (1, 1) } else { (c.h, c.v) };
                let hd = dc[c.td].as_ref().unwrap_or(&empty);
                let ha = ac[c.ta].as_ref().unwrap_or(&empty);
                for v in 0..nv {
                    for h in 0..nh {
                        let o = ((my * nv + v) * c.bw + mx * nh + h) * 64;
                        let bl: &mut [i16; 64] = (&mut c.coef[o..o + 64]).try_into().unwrap();
                        if !prog {
                            block(r, hd, ha, &mut c.pred, bl);
                        } else if ss == 0 {
                            if ah == 0 {
                                let t = r.sym(hd) as i32;
                                c.pred += r.ext(t.min(15));
                                bl[0] = (c.pred << al) as i16;
                            } else if r.bits(1) == 1 {
                                bl[0] |= 1 << al;
                            }
                        } else if ah == 0 {
                            if eob > 0 {
                                eob -= 1;
                                continue;
                            }
                            let mut k = ss;
                            while k <= se {
                                let s = r.sym(ha) as usize;
                                let (rr, sz) = (s >> 4, (s & 15) as i32);
                                if sz == 0 {
                                    if rr < 15 {
                                        eob = (1 << rr) - 1 + r.bits(rr as i32);
                                        break;
                                    }
                                    k += 16;
                                    continue;
                                }
                                k += rr;
                                bl[ZZ[k] as usize] = (r.ext(sz) << al) as i16;
                                k += 1;
                            }
                        } else {
                            refine(r, bl, ha, ss, se, al, &mut eob);
                        }
                    }
                }
            }
        }
    }
}
/// Un bloque de un barrido secuencial.
#[inline(always)]
fn block(r: &mut Br, hd: &Huff, ha: &Huff, pred: &mut i32, bl: &mut [i16; 64]) {
    let t = r.sym(hd) as i32;
    *pred += r.ext(t.min(15));
    bl[0] = *pred as i16;
    let mut k = 1;
    while k < 64 {
        if r.n < 16 {
            r.fill();
        }
        let f = ha.ac[(r.acc >> (r.n - 9)) as usize & 511];
        if f != 0 {
            r.n -= f & 15;
            k += (f >> 4 & 15) as usize;
            bl[ZZ[k] as usize] = (f >> 8) as i16;
            k += 1;
            continue;
        }
        let s = r.sym(ha) as usize;
        let (rr, sz) = (s >> 4, (s & 15) as i32);
        if sz == 0 {
            if rr < 15 {
                break;
            }
            k += 16;
            continue;
        }
        k += rr;
        bl[ZZ[k] as usize] = r.ext(sz) as i16;
        k += 1;
    }
}
fn refine(r: &mut Br, bl: &mut [i16; 64], ha: &Huff, ss: usize, se: usize, al: i32, eob: &mut i32) {
    let p1 = 1i16 << al;
    let mut k = ss;
    let fix = |r: &mut Br, c: &mut i16| {
        if r.bits(1) == 1 && *c & p1 == 0 {
            *c += if *c > 0 { p1 } else { -p1 };
        }
    };
    if *eob == 0 {
        while k <= se {
            let s = r.sym(ha) as usize;
            let (mut rr, sz) = (s >> 4, s & 15);
            let mut v = 0;
            if sz == 0 {
                if rr < 15 {
                    *eob = (1 << rr) + r.bits(rr as i32);
                    break;
                }
            } else {
                v = if r.bits(1) == 1 { p1 } else { -p1 };
            }
            while k <= se {
                let c = &mut bl[ZZ[k] as usize];
                k += 1;
                if *c != 0 {
                    fix(r, c);
                } else {
                    if rr == 0 {
                        *c = v;
                        break;
                    }
                    rr -= 1;
                }
            }
        }
    }
    if *eob > 0 {
        while k <= se {
            let c = &mut bl[ZZ[k] as usize];
            k += 1;
            if *c != 0 {
                fix(r, c);
            }
        }
        *eob -= 1;
    }
}

/// Ocho carriles en coma flotante; el compilador los lleva a SIMD en nativo y en WebAssembly.
#[derive(Clone, Copy)]
struct V8([f32; 8]);
macro_rules! op {
    ($t:ident, $f:ident, $o:tt) => {
        impl std::ops::$t for V8 {
            type Output = V8;
            #[inline(always)]
            fn $f(self, b: V8) -> V8 {
                V8(std::array::from_fn(|i| self.0[i] $o b.0[i]))
            }
        }
    };
}
op!(Add, add, +);
op!(Sub, sub, -);
impl std::ops::Mul<f32> for V8 {
    type Output = V8;
    #[inline(always)]
    fn mul(self, b: f32) -> V8 {
        V8(self.0.map(|a| a * b))
    }
}
#[inline(always)]
fn turn(v: [V8; 8]) -> [V8; 8] {
    std::array::from_fn(|y| V8(std::array::from_fn(|x| v[x].0[y])))
}
/// IDCT separable (AAN en coma flotante) sobre filas y columnas.
#[inline(always)]
fn idct1(v: [V8; 8]) -> [V8; 8] {
    let (t10, t11) = (v[0] + v[4], v[0] - v[4]);
    let t13 = v[2] + v[6];
    let t12 = (v[2] - v[6]) * 1.414_213_5f32 - t13;
    let (e0, e3, e1, e2) = (t10 + t13, t10 - t13, t11 + t12, t11 - t12);
    let (z13, z10, z11, z12) = (v[5] + v[3], v[5] - v[3], v[1] + v[7], v[1] - v[7]);
    let o7 = z11 + z13;
    let o11 = (z11 - z13) * 1.414_213_5f32;
    let z5 = (z10 + z12) * 1.847_759f32;
    let o10 = z5 - z12 * 1.082_392_2f32;
    let o12 = z5 - z10 * 2.613_126f32;
    let o6 = o12 - o7;
    let o5 = o11 - o6;
    let o4 = o10 - o5;
    [e0 + o7, e1 + o6, e2 + o5, e3 + o4, e3 - o4, e2 - o5, e1 - o6, e0 - o7]
}
fn idct(c: &[i16], q: &[f32; 64], out: &mut [u8], st: usize) {
    let mut t = [0f32; 64];
    if c[1..64].iter().all(|x| *x == 0) {
        let v = (c[0] as f32 * q[0] + 128.5).clamp(0., 255.) as u8;
        for y in 0..8 {
            out[y * st..y * st + 8].fill(v);
        }
        return;
    }
    for i in 0..64 {
        t[i] = c[i] as f32 * q[i];
    }
    let v: [V8; 8] = std::array::from_fn(|y| V8(t[y * 8..y * 8 + 8].try_into().unwrap()));
    let r = turn(idct1(turn(idct1(v))));
    for (y, r) in r.iter().enumerate() {
        let o: &mut [u8; 8] = (&mut out[y * st..y * st + 8]).try_into().unwrap();
        let k: [i32; 8] = std::array::from_fn(|x| unsafe { (r.0[x] + 128.5).clamp(0., 255.).to_int_unchecked() });
        for x in 0..8 {
            o[x] = k[x] as u8;
        }
    }
}

/// Muestras de un componente, ya reducidas.
struct Plane {
    px: Vec<u8>,
    st: usize,
    /// Lo que falta por ampliar para llegar al tamaño pedido.
    fx: usize,
    fy: usize,
    /// Lado de cada bloque.
    bs: usize,
    /// Bloques por fila.
    bw: usize,
    /// Cuantificación con los factores de la IDCT completa, o tal cual si se reduce.
    q: [f32; 64],
    bas: [[f32; 4]; 4],
}
impl Plane {
    fn new(c: &Comp, q: &[u16; 64], hmax: usize, vmax: usize, shift: u32) -> Plane {
        // Los planos submuestreados pueden recuperar resolución en la propia reducción.
        let mut cs = shift;
        let (mut fx, mut fy) = (hmax / c.h, vmax / c.v);
        while cs > 0 && fx % 2 == 0 && fy % 2 == 0 {
            cs -= 1;
            fx /= 2;
            fy /= 2;
        }
        let bs = 8usize >> cs;
        let st = c.bw * bs;
        let mut p = Plane { px: vec![0u8; st * c.bh * bs], st, fx, fy, bs, bw: c.bw, q: q.map(|v| v as f32), bas: [[0.; 4]; 4] };
        if cs == 0 {
            let a: [f64; 8] = std::array::from_fn(|k| if k == 0 { 1. } else { (k as f64 * std::f64::consts::PI / 16.).cos() * std::f64::consts::SQRT_2 });
            for i in 0..64 {
                p.q[i] = (q[i] as f64 * a[i / 8] * a[i % 8] / 8.) as f32;
            }
        } else {
            for (x, r) in p.bas.iter_mut().enumerate().take(bs) {
                for (u, v) in r.iter_mut().enumerate().take(bs) {
                    let k = if u == 0 { 1. } else { std::f64::consts::SQRT_2 };
                    *v = (k * ((2 * x + 1) as f64 * u as f64 * std::f64::consts::PI / (2 * bs) as f64).cos()) as f32;
                }
            }
        }
        p
    }
    /// Bytes de una fila de bloques.
    fn band(&self) -> usize {
        self.st * self.bs
    }
}
/// Lo que hace falta para pasar una fila de bloques a muestras, sin tener cogido el plano.
#[derive(Clone, Copy)]
struct Inverse<'a> {
    q: &'a [f32; 64],
    bas: &'a [[f32; 4]; 4],
    bs: usize,
    st: usize,
}
impl Inverse<'_> {
    fn row(&self, coef: &[i16], out: &mut [u8]) {
        let (q, bs, st) = (self.q, self.bs, self.st);
        if bs == 8 {
            for (bx, k) in coef.chunks_exact(64).enumerate() {
                idct(k, q, &mut out[bx * 8..], st);
            }
            return;
        }
        // IDCT de n×n con los coeficientes de baja frecuencia.
        for (bx, k) in coef.chunks_exact(64).enumerate() {
            let k: &[i16; 64] = k.try_into().unwrap();
            if (0..bs).all(|v| k[v * 8..v * 8 + bs].iter().enumerate().all(|(u, c)| *c == 0 || u + v == 0)) {
                let d = (k[0] as f32 * q[0] / 8. + 128.5).clamp(0., 255.) as u8;
                for y in 0..bs {
                    out[y * st + bx * bs..][..bs].fill(d);
                }
                continue;
            }
            let mut t = [[0f32; 4]; 4];
            for v in 0..bs {
                for x in 0..bs {
                    t[v][x] = (0..bs).map(|u| k[v * 8 + u] as f32 * q[v * 8 + u] * self.bas[x][u]).sum();
                }
            }
            for y in 0..bs {
                for x in 0..bs {
                    let s: f32 = (0..bs).map(|v| t[v][x] * self.bas[y][v]).sum();
                    out[y * st + bx * bs + x] = (s / 8. + 128.5).clamp(0., 255.) as u8;
                }
            }
        }
    }
}
/// Puntos a partir de los que se reparte el trabajo entre hilos.
const HEAVY: usize = 1 << 19;
/// Barrido secuencial con todos los componentes: cada tanda de filas pasa a muestras en cuanto se
/// lee, sin guardar los coeficientes de toda la imagen.
fn stream(r: &mut Br, comps: &[Comp], dc: &[Option<Huff>; 4], ac: &[Option<Huff>; 4], ri: usize, mcu: (usize, usize), planes: &mut [Plane], heavy: bool) {
    let empty = Huff::new(&[0; 16], &[]);
    let single = comps.len() == 1;
    let (mw, mh) = if single { (comps[0].rw, comps[0].rh) } else { mcu };
    // Bloques de cada componente por unidad.
    let per: Vec<(usize, usize)> = comps.iter().map(|c| if single { (1, 1) } else { (c.h, c.v) }).collect();
    let tabs: Vec<(&Huff, &Huff)> = comps.iter().map(|c| (dc[c.td].as_ref().unwrap_or(&empty), ac[c.ta].as_ref().unwrap_or(&empty))).collect();
    // Dónde empieza en la tanda cada componente, y cuánto ocupa su fila de unidades.
    let sizes: Vec<usize> = planes.iter().zip(&per).map(|(p, n)| p.bw * n.1 * 64).collect();
    let total: usize = sizes.iter().sum();
    let lines = planes.iter().zip(&per).map(|(p, n)| (p.px.len() / p.band().max(1)).div_ceil(n.1)).max().unwrap_or(0);
    let tall = if heavy { 4 } else { 1 };
    let mut invs = vec![];
    let mut outs = vec![];
    for (p, n) in planes.iter_mut().zip(&per) {
        let band = p.band();
        invs.push(Inverse { q: &p.q, bas: &p.bas, bs: p.bs, st: p.st });
        outs.push(p.px.chunks_mut((band * n.1 * tall).max(1)));
    }
    let mut pred = vec![0i32; comps.len()];
    let (mut cnt, mut done) = (0, false);
    // Lee una tanda de filas de unidades.
    let read = |from: usize, buf: &mut Vec<i16>| {
        buf.clear();
        buf.resize(total * tall, 0);
        for (my, buf) in (from..mh.min(from + tall)).zip(buf.chunks_exact_mut(total)) {
            for mx in 0..mw {
                if ri > 0 && cnt == ri {
                    r.restart();
                    cnt = 0;
                    pred.fill(0);
                }
                cnt += 1;
                done |= r.eof && r.n <= 0 && ri == 0;
                if done {
                    return;
                }
                let mut at = 0;
                for (i, &(nh, nv)) in per.iter().enumerate() {
                    let row = sizes[i] / nv;
                    for v in 0..nv {
                        for h in 0..nh {
                            let o = at + v * row + (mx * nh + h) * 64;
                            block(r, tabs[i].0, tabs[i].1, &mut pred[i], (&mut buf[o..o + 64]).try_into().unwrap());
                        }
                    }
                    at += sizes[i];
                }
            }
            let _ = my;
        }
    };
    let write = |buf: &mut Vec<i16>, outs: Vec<&mut [u8]>| {
        let mut at = 0;
        for ((inv, out), (size, n)) in invs.iter().zip(outs).zip(sizes.iter().zip(&per)) {
            for (l, out) in out.chunks_mut((inv.st * inv.bs).max(1)).enumerate() {
                let o = l / n.1 * total + at + l % n.1 * (size / n.1);
                inv.row(&buf[o..o + size / n.1], out);
            }
            at += size;
        }
    };
    let jobs = (0..lines).step_by(tall).map(|y| (y, outs.iter_mut().filter_map(|o| o.next()).collect()));
    crate::par::relay(jobs, heavy, read, write);
}

#[allow(clippy::too_many_arguments)]
fn output(comps: &[Comp], planes: &[Plane], w: usize, h: usize, shift: u32, adobe: Option<u8>, tr: Option<i64>) -> Jpeg {
    let (ow, oh) = (w.div_ceil(1 << shift), h.div_ceil(1 << shift));
    let n = comps.len();
    let mut data = vec![0u8; ow * oh * n];
    let ids: Vec<u8> = comps.iter().map(|c| c.id).collect();
    let ycc = match (n, adobe, tr) {
        (3, Some(t), _) => t != 0,
        (3, None, Some(t)) => t != 0,
        (3, None, None) => ids != *b"RGB",
        (4, Some(t), _) => t == 2,
        (4, None, Some(t)) => t != 0,
        _ => false,
    };
    let line = |y: usize, o: &mut [u8], rows: &mut [Vec<u8>], sum: &mut Vec<u16>| {
        for (k, Plane { px: pl, st, fx, fy, .. }) in planes.iter().enumerate() {
            let ph = pl.len() / st;
            let r = &mut rows[k];
            if *fx == 1 && *fy == 1 {
                r[..ow].copy_from_slice(&pl[y * st..y * st + ow]);
            } else if *fx == 2 && *fy <= 2 {
                // Sobremuestreo triangular, como libjpeg.
                let sy = y / fy;
                let near = &pl[sy * st..(sy + 1) * st];
                let cw = ow.div_ceil(2);
                let oy = if *fy == 1 { sy } else if y % 2 == 0 { sy.saturating_sub(1) } else { (sy + 1).min(oh.div_ceil(2) - 1).min(ph - 1) };
                let far = &pl[oy * st..(oy + 1) * st];
                // Fila intermedia con un vecino repetido a cada lado.
                sum.resize(cw + 2, 0u16);
                for ((s, a), b) in sum[1..=cw].iter_mut().zip(near).zip(far) {
                    *s = 3 * *a as u16 + *b as u16;
                }
                sum[0] = sum[1];
                sum[cw + 1] = sum[cw];
                for (r, s) in r.chunks_exact_mut(2).zip(sum.windows(3)) {
                    r[0] = ((3 * s[1] + s[0] + 8) >> 4) as u8;
                    r[1] = ((3 * s[1] + s[2] + 7) >> 4) as u8;
                }
            } else {
                let src = &pl[(y / fy).min(ph - 1) * st..];
                for x in 0..ow {
                    r[x] = src[x / fx];
                }
            }
        }
        if n == 1 {
            o.copy_from_slice(&rows[0][..ow]);
        } else if ycc {
            if n == 3 {
                let (a, b) = rows.split_at(1);
                for (((p, y), cb), cr) in o.chunks_exact_mut(3).zip(&a[0]).zip(&b[0]).zip(&b[1]) {
                    let (yy, cb, cr) = (*y as i32 * 65536 + 32768, *cb as i32 - 128, *cr as i32 - 128);
                    let c = |v: i32| (v >> 16).clamp(0, 255) as u8;
                    p[0] = c(yy + 91881 * cr);
                    p[1] = c(yy - 22554 * cb - 46802 * cr);
                    p[2] = c(yy + 116130 * cb);
                }
                return;
            }
            for x in 0..ow {
                let (yy, cb, cr) = (rows[0][x] as i32 * 65536 + 32768, rows[1][x] as i32 - 128, rows[2][x] as i32 - 128);
                let c = |v: i32| (v >> 16).clamp(0, 255) as u8;
                let p = &mut o[x * n..x * n + n];
                p[0] = c(yy + 91881 * cr);
                p[1] = c(yy - 22554 * cb - 46802 * cr);
                p[2] = c(yy + 116130 * cb);
                if n == 4 {
                    // YCCK: la conversión da RGB; CMY es su complemento.
                    p[..3].iter_mut().for_each(|v| *v = 255 - *v);
                    p[3] = rows[3][x];
                }
            }
        } else {
            for (k, r) in rows.iter().enumerate() {
                o.chunks_exact_mut(n).zip(r).for_each(|(o, v)| o[k] = *v);
            }
        }
    };
    const TALL: usize = 32;
    crate::par::each(data.chunks_mut((ow * n * TALL).max(1)), ow * oh > HEAVY, |i, o| {
        let mut rows = vec![vec![0u8; ow + 16]; n];
        let mut sum = vec![];
        for (y, o) in o.chunks_exact_mut(ow * n).enumerate() {
            line(i * TALL + y, o, &mut rows, &mut sum);
        }
    });
    Jpeg { w: ow, h: oh, n, data }
}
