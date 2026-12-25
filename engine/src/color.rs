//! Funciones PDF (tipos 0, 2, 3 y 4) y espacios de color.
use crate::doc::Doc;
use crate::icc::Icc;
use crate::obj::*;
use std::rc::Rc;

pub enum Func {
    Sampled { dom: Vec<f64>, range: Vec<f64>, size: Vec<usize>, enc: Vec<f64>, dec: Vec<f64>, data: Vec<f32> },
    Exp { dom: Vec<f64>, c0: Vec<f64>, c1: Vec<f64>, n: f64 },
    Stitch { dom: Vec<f64>, f: Vec<Func>, bounds: Vec<f64>, enc: Vec<f64> },
    Ps { dom: Vec<f64>, range: Vec<f64>, code: Vec<Ps>, fast: std::cell::OnceCell<Option<std::rc::Rc<crate::ps::Program>>> },
    Multi(Vec<Func>),
    Identity,
}
pub enum Ps {
    Num(f64),
    Op(u8),
    If(Vec<Ps>),
    IfElse(Vec<Ps>, Vec<Ps>),
}
pub const PSOPS: [&[u8]; 42] = [
    b"abs", b"add", b"and", b"atan", b"bitshift", b"ceiling", b"copy", b"cos", b"cvi", b"cvr", b"div", b"dup", b"eq", b"exch", b"exp", b"floor",
    b"ge", b"gt", b"idiv", b"index", b"le", b"ln", b"log", b"lt", b"mod", b"mul", b"ne", b"neg", b"not", b"or", b"pop", b"roll", b"round", b"sin",
    b"sqrt", b"sub", b"truncate", b"xor", b"true", b"false", b"if", b"ifelse",
];

fn lerp(x: f64, a: f64, b: f64, c: f64, d: f64) -> f64 {
    if b == a { c } else { c + (x - a) * (d - c) / (b - a) }
}
fn clampr(v: &mut [f64], r: &[f64]) {
    for (x, r) in v.iter_mut().zip(r.chunks_exact(2)) {
        *x = x.max(r[0]).min(r[1]);
    }
}

impl Func {
    /// Cuántos valores toma y cuántos da; la identidad vale con cualquiera.
    pub fn arity(&self) -> Option<(usize, usize)> {
        Some(match self {
            Func::Sampled { size, range, .. } => (size.len(), range.len() / 2),
            Func::Ps { dom, range, .. } => (dom.len() / 2, range.len() / 2),
            Func::Exp { c0, c1, .. } => (1, c0.len().max(c1.len())),
            Func::Stitch { f, .. } => (1, f.first()?.arity()?.1),
            Func::Multi(f) => {
                let a = f.iter().map(|f| f.arity()).collect::<Option<Vec<_>>>()?;
                let n = a.first()?.0;
                if a.iter().any(|a| a.0 != n) { (0, 0) } else { (n, a.iter().map(|a| a.1).sum()) }
            }
            Func::Identity => return None,
        })
    }
    pub fn load(doc: &Doc, o: &Obj) -> Option<Func> {
        Self::load_d(doc, o, 0)
    }
    fn load_d(doc: &Doc, o: &Obj, depth: u32) -> Option<Func> {
        let o = doc.resolve(o);
        if depth > 8 {
            return None;
        }
        if let Some(a) = o.arr() {
            return Some(Func::Multi(a.iter().map(|x| Self::load_d(doc, x, depth + 1)).collect::<Option<_>>()?));
        }
        if o.is_name("Identity") {
            return Some(Func::Identity);
        }
        let d = o.dict()?;
        let dom = doc.nums(d, "Domain").unwrap_or(vec![0., 1.]);
        let range = doc.nums(d, "Range").unwrap_or_default();
        Some(match doc.get(d, "FunctionType").int()? {
            0 => {
                let s = o.stream()?;
                let size: Vec<usize> = doc.nums(d, "Size")?.iter().map(|x| (*x as usize).max(1)).collect();
                let bps = doc.get(d, "BitsPerSample").int()? as usize;
                let n = range.len() / 2;
                let total = size.iter().try_fold(n, |a, b| a.checked_mul(*b)).filter(|t| *t <= 1 << 24)?;
                if bps == 0 || bps > 32 || n == 0 {
                    return None;
                }
                let b = doc.data(s);
                let max = ((1u64 << bps) - 1) as f32;
                let data = (0..total)
                    .map(|i| {
                        let mut v = 0u64;
                        let p = i * bps;
                        for k in p / 8..(p + bps).div_ceil(8) {
                            v = v << 8 | b.get(k).copied().unwrap_or(0) as u64;
                        }
                        let end = (p + bps).div_ceil(8) * 8;
                        (v >> (end - p - bps) & ((1 << bps) - 1)) as f32 / max
                    })
                    .collect();
                let enc = doc.nums(d, "Encode").unwrap_or_else(|| size.iter().flat_map(|s| [0., (*s - 1) as f64]).collect());
                let dec = doc.nums(d, "Decode").unwrap_or(range.clone());
                if enc.len() < size.len() * 2 || dec.len() < n * 2 || dom.len() < size.len() * 2 {
                    return None;
                }
                Func::Sampled { dom, range, size, enc, dec, data }
            }
            2 => Func::Exp {
                dom,
                c0: doc.nums(d, "C0").unwrap_or(vec![0.]),
                c1: doc.nums(d, "C1").unwrap_or(vec![1.]),
                n: doc.get(d, "N").num().unwrap_or(1.),
            },
            3 => {
                let fs = doc.get(d, "Functions");
                let f: Vec<Func> = fs.arr()?.iter().map(|x| Self::load_d(doc, x, depth + 1)).collect::<Option<_>>()?;
                let bounds = doc.nums(d, "Bounds").unwrap_or_default();
                let mut enc = doc.nums(d, "Encode").unwrap_or_default();
                while enc.len() < f.len() * 2 {
                    enc.extend([0., 1.]);
                }
                if f.is_empty() || bounds.len() + 1 < f.len() {
                    return None;
                }
                Func::Stitch { dom, f, bounds, enc }
            }
            4 => {
                let b = doc.data(o.stream()?);
                Func::Ps { dom, range, code: Self::parse_ps(&b)?, fast: Default::default() }
            }
            _ => return None,
        })
    }
    pub fn parse_ps(b: &[u8]) -> Option<Vec<Ps>> {
        let mut l = Lexer::new(b, 0);
        l.content = true;
        while let Some(o) = l.obj() {
            if o.op() == Some(b"{") {
                break;
            }
        }
        Self::ps(&mut l, 0)
    }
    /// Versión compilada, si es una función PostScript con tantas salidas como `n`.
    pub fn program(&self, n: usize) -> Option<(std::rc::Rc<crate::ps::Program>, &[f64], &[f64])> {
        let Func::Ps { dom, range, code, fast } = self else { return None };
        if range.len() != n * 2 {
            return None;
        }
        let p = fast.get_or_init(|| crate::ps::Program::new(code, dom.len() / 2, n, dom).map(std::rc::Rc::new));
        Some((p.clone()?, dom, range))
    }
    fn ps(l: &mut Lexer, depth: u32) -> Option<Vec<Ps>> {
        let mut v = vec![];
        let mut blocks: Vec<Vec<Ps>> = vec![];
        if depth > 32 {
            return None;
        }
        while let Some(o) = l.obj() {
            match &o {
                Obj::Int(_) | Obj::Real(_) => v.push(Ps::Num(o.num()?)),
                Obj::Bool(b) => v.push(Ps::Num(*b as u8 as f64)),
                Obj::Op(..) => match o.op()? {
                    b"{" => blocks.push(Self::ps(l, depth + 1)?),
                    b"}" => return Some(v),
                    b"if" => v.push(Ps::If(blocks.pop()?)),
                    b"ifelse" => {
                        let b = blocks.pop()?;
                        v.push(Ps::IfElse(blocks.pop()?, b));
                    }
                    k => v.push(Ps::Op(PSOPS.iter().position(|p| *p == k)? as u8)),
                },
                _ => return None,
            }
        }
        Some(v)
    }
    pub fn eval(&self, x: &[f64]) -> Vec<f64> {
        let mut x = x.to_vec();
        match self {
            Func::Identity => x,
            Func::Multi(f) => f.iter().flat_map(|f| f.eval(&x)).collect(),
            Func::Exp { dom, c0, c1, n } => {
                clampr(&mut x, dom);
                let t = x.first().copied().unwrap_or(0.);
                let p = if *n == 1. { t } else { t.powf(*n) };
                c0.iter().zip(c1).map(|(a, b)| a + p * (b - a)).collect()
            }
            Func::Stitch { dom, f, bounds, enc } => {
                clampr(&mut x, dom);
                let t = x.first().copied().unwrap_or(0.);
                let k = f.len();
                let i = bounds[..k - 1].iter().take_while(|b| t >= **b).count();
                let a = if i == 0 { dom[0] } else { bounds[i - 1] };
                let b = if i == k - 1 { dom[1] } else { bounds[i] };
                f[i].eval(&[lerp(t, a, b, enc[i * 2], enc[i * 2 + 1])])
            }
            Func::Sampled { dom, range, size, enc, dec, data } => {
                clampr(&mut x, dom);
                let m = size.len();
                let n = range.len() / 2;
                x.resize(m, 0.);
                let mut idx = vec![(0usize, 0f64); m];
                for i in 0..m {
                    let e = lerp(x[i], dom[i * 2], dom[i * 2 + 1], enc[i * 2], enc[i * 2 + 1]).clamp(0., (size[i] - 1) as f64);
                    let f = (e as usize).min(size[i].saturating_sub(2));
                    idx[i] = (f, e - f as f64);
                }
                let mut out = vec![0.; n];
                // Sólo se recorren las esquinas de los ejes con parte fraccionaria.
                let live: usize = (0..m.min(24)).filter(|i| idx[*i].1 > 0.).fold(0, |a, i| a | 1 << i);
                let mut c = 0usize;
                for _ in 0..1usize << live.count_ones().min(16) {
                    let (mut w, mut p, mut st) = (1., 0, 1);
                    for i in 0..m {
                        let hi = c >> i & 1;
                        w *= if hi == 1 { idx[i].1 } else { 1. - idx[i].1 };
                        p += (idx[i].0 + hi).min(size[i] - 1) * st;
                        st *= size[i];
                    }
                    if w > 0. {
                        for j in 0..n {
                            out[j] += w * data[p * n + j] as f64;
                        }
                    }
                    c = (c | !live).wrapping_add(1) & live;
                }
                for j in 0..n {
                    out[j] = dec[j * 2] + out[j] * (dec[j * 2 + 1] - dec[j * 2]);
                }
                clampr(&mut out, range);
                out
            }
            Func::Ps { dom, range, code, .. } => {
                clampr(&mut x, dom);
                run_ps(code, &mut x);
                let n = range.len() / 2;
                if n > 0 {
                    while x.len() < n {
                        x.push(0.);
                    }
                    x.drain(..x.len() - n);
                    clampr(&mut x, range);
                }
                x
            }
        }
    }
}

pub fn run_ps(code: &[Ps], s: &mut Vec<f64>) {
    for c in code {
        match c {
            Ps::Num(v) => s.push(*v),
            Ps::If(a) => {
                if s.pop().unwrap_or(0.) != 0. {
                    run_ps(a, s);
                }
            }
            Ps::IfElse(a, b) => {
                let t = s.pop().unwrap_or(0.) != 0.;
                run_ps(if t { a } else { b }, s);
            }
            Ps::Op(k) => {
                let mut p = || s.pop().unwrap_or(0.);
                let f = |b: bool| b as u8 as f64;
                let r = match k {
                    0 /* abs */ => p().abs(),
                    1 /* add */ => p() + p(),
                    35 /* sub */ => { let b = p(); p() - b }
                    25 /* mul */ => p() * p(),
                    10 /* div */ => { let b = p(); let a = p(); if b != 0. { a / b } else { 0. } }
                    18 /* idiv */ => { let b = p() as i64; let a = p() as i64; if b != 0 { (a / b) as f64 } else { 0. } }
                    24 /* mod */ => { let b = p() as i64; let a = p() as i64; if b != 0 { (a % b) as f64 } else { 0. } }
                    27 /* neg */ => -p(),
                    5 /* ceiling */ => p().ceil(),
                    15 /* floor */ => p().floor(),
                    32 /* round */ => (p() + 0.5).floor(),
                    36 /* truncate */ | 8 /* cvi */ => p().trunc(),
                    9 /* cvr */ => p(),
                    34 /* sqrt */ => p().max(0.).sqrt(),
                    33 /* sin */ => p().to_radians().sin(),
                    7 /* cos */ => p().to_radians().cos(),
                    3 /* atan */ => { let b = p(); let a = p(); a.atan2(b).to_degrees().rem_euclid(360.) }
                    14 /* exp */ => { let b = p(); p().powf(b) }
                    21 /* ln */ => p().max(1e-300).ln(),
                    22 /* log */ => p().max(1e-300).log10(),
                    12 /* eq */ => f(p() == p()),
                    26 /* ne */ => f(p() != p()),
                    17 /* gt */ => { let b = p(); f(p() > b) }
                    16 /* ge */ => { let b = p(); f(p() >= b) }
                    23 /* lt */ => { let b = p(); f(p() < b) }
                    20 /* le */ => { let b = p(); f(p() <= b) }
                    2 /* and */ => (p() as i64 & p() as i64) as f64,
                    29 /* or */ => (p() as i64 | p() as i64) as f64,
                    37 /* xor */ => (p() as i64 ^ p() as i64) as f64,
                    28 /* not */ => f(p() == 0.),
                    4 /* bitshift */ => { let b = p() as i64; let a = p() as i64; if b >= 0 { (a << b.min(31)) as f64 } else { (a >> (-b).min(31)) as f64 } }
                    38 /* true */ => 1.,
                    39 /* false */ => 0.,
                    30 /* pop */ => { p(); continue }
                    11 /* dup */ => { let a = p(); s.push(a); a }
                    13 /* exch */ => { let b = p(); let a = p(); s.push(b); a }
                    6 /* copy */ => {
                        let n = p().max(0.) as usize;
                        if n <= s.len() && s.len() < 1000 { s.extend_from_within(s.len() - n..) }
                        continue;
                    }
                    19 /* index */ => { let i = p().max(0.) as usize; if i < s.len() { s[s.len() - 1 - i] } else { 0. } }
                    31 /* roll */ => {
                        let j = p() as i64;
                        let n = p().max(0.) as usize;
                        let l = s.len();
                        if n > 0 && n <= l { s[l - n..].rotate_right(j.rem_euclid(n as i64) as usize) }
                        continue;
                    }
                    _ => 0.,
                };
                s.push(r);
            }
        }
    }
}

pub enum Cs {
    Gray,
    Rgb,
    Cmyk,
    /// CalRGB/CalGray que se apartan de sRGB: gamma y matriz a RGB lineal.
    Cal { n: usize, g: [f64; 3], m: [f64; 9] },
    Lab { wp: [f64; 3], range: [f64; 4] },
    Icc(Icc),
    Indexed { hi: usize, table: Vec<[u8; 3]> },
    Tint { n: usize, alt: Rc<Cs>, f: Func, none: bool },
    Pattern(Option<Rc<Cs>>),
}

fn b8(v: f64) -> u8 {
    (v.clamp(0., 1.) * 255. + 0.5) as u8
}
/// CMYK → sRGB: aproximación polinómica de SWOP (coeficientes de pdf.js, Apache-2.0).
#[inline]
pub fn cmyk(c: f32, m: f32, y: f32, k: f32) -> [u8; 3] {
    let r = 255.
        + c * (-4.387332384609988 * c + 54.48615194189176 * m + 18.82290502165302 * y + 212.25662451639585 * k - 285.2331026137004)
        + m * (1.7149763477362134 * m - 5.6096736904047315 * y - 17.873870861415444 * k - 5.497006427196366)
        + y * (-2.5217340131683033 * y - 21.248923337353073 * k + 17.5119270841813)
        + k * (-21.86122147463605 * k - 189.48180835922747);
    let g = 255.
        + c * (8.841041422036149 * c + 60.118027045597366 * m + 6.871425592049007 * y + 31.159100130055922 * k - 79.2970844816548)
        + m * (-15.310361306967817 * m + 17.575251261109482 * y + 131.35250912493976 * k - 190.9453302588951)
        + y * (4.444339102852739 * y + 9.8632861493405 * k - 24.86741582555878)
        + k * (-20.737325471181034 * k - 187.80453709719578);
    let b = 255.
        + c * (0.8842522430003296 * c + 8.078677503112928 * m + 30.89978309703729 * y - 0.23883238689178934 * k - 14.183576799673286)
        + m * (10.49593273432072 * m + 63.02378494754052 * y + 50.606957656360734 * k - 112.23884253719248)
        + y * (0.03296041114873217 * y + 115.60384449646641 * k - 193.58209356861505)
        + k * (-22.33816807309886 * k - 180.12613974708367);
    [(r + 0.5).clamp(0., 255.) as u8, (g + 0.5).clamp(0., 255.) as u8, (b + 0.5).clamp(0., 255.) as u8]
}

impl Cs {
    pub fn load(doc: &Doc, o: &Obj, res: Option<&Dict>) -> Option<Rc<Cs>> {
        Self::load_d(doc, o, res, 0)
    }
    fn load_d(doc: &Doc, o: &Obj, res: Option<&Dict>, depth: u32) -> Option<Rc<Cs>> {
        if depth > 8 {
            return None;
        }
        let o = doc.resolve(o);
        if let Some(n) = o.name() {
            return Some(Rc::new(match n {
                "DeviceGray" | "G" | "CalGray" => Cs::Gray,
                "DeviceRGB" | "RGB" | "CalRGB" => Cs::Rgb,
                "DeviceCMYK" | "CMYK" => Cs::Cmyk,
                "Pattern" => Cs::Pattern(None),
                n => {
                    let cs = doc.get(res?, "ColorSpace");
                    let v = doc.get(cs.dict()?, n);
                    if v.is_null() || v.is_name(n) {
                        return None;
                    }
                    return Self::load_d(doc, &v, res, depth + 1);
                }
            }));
        }
        let a = o.arr()?;
        let at = |i: usize| a.get(i).map(|o| doc.resolve(o)).unwrap_or(Obj::Null);
        let sub = |i: usize| Self::load_d(doc, &at(i), res, depth + 1);
        Some(Rc::new(match at(0).name()? {
            "ICCBased" => {
                let s = at(1);
                let d = s.dict()?;
                let n = doc.get(d, "N").int().unwrap_or(0);
                // El alternativo sólo aporta si aclara un espacio Lab.
                if let Some(c) = Self::load_d(doc, &doc.get(d, "Alternate"), res, depth + 1) {
                    if matches!(*c, Cs::Lab { .. }) && n == 3 {
                        return Some(c);
                    }
                }
                let id = s.stream().map_or(0, |s| s.id.0);
                if let Some(c) = doc.profiles.borrow().get(&id) {
                    return Some(c.clone());
                }
                // Sin perfil legible vale el espacio de dispositivo con los mismos componentes.
                let c = Rc::new(match s.stream().and_then(|s| Icc::load(&doc.data(s), n.max(0) as usize)).filter(|i| !i.plain()) {
                    Some(i) => Cs::Icc(i),
                    None => match n {
                        1 => Cs::Gray,
                        4 => Cs::Cmyk,
                        _ => Cs::Rgb,
                    },
                });
                if id > 0 {
                    doc.profiles.borrow_mut().insert(id, c.clone());
                }
                return Some(c);
            }
            "Lab" => {
                let p = at(1);
                let d = p.dict()?;
                let w = doc.nums(d, "WhitePoint").filter(|w| w.len() == 3).unwrap_or(vec![0.9505, 1., 1.089]);
                let r = doc.nums(d, "Range").filter(|w| w.len() == 4).unwrap_or(vec![-100., 100., -100., 100.]);
                Cs::Lab { wp: [w[0], w[1], w[2]], range: [r[0], r[1], r[2], r[3]] }
            }
            "Indexed" | "I" => {
                let base = sub(1)?;
                let hi = at(2).int()?.clamp(0, 255) as usize;
                let t = match at(3) {
                    Obj::Str(s) => s.to_vec(),
                    Obj::Stream(s) => doc.data(&s),
                    _ => vec![],
                };
                let n = base.n().max(1);
                let dec = base.decode(8);
                let table = (0..=hi)
                    .map(|i| {
                        let c: Vec<f64> = (0..n)
                            .map(|j| {
                                let v = t.get(i * n + j).copied().unwrap_or(0) as f64 / 255.;
                                dec[j * 2] + v * (dec[j * 2 + 1] - dec[j * 2])
                            })
                            .collect();
                        base.rgb(&c)
                    })
                    .collect();
                Cs::Indexed { hi, table }
            }
            k @ ("Separation" | "DeviceN") => {
                let names = at(1);
                let n = names.arr().map_or(1, |a| a.len());
                let none = k == "Separation" && names.is_name("None") || names.arr().is_some_and(|a| a.iter().all(|x| doc.resolve(x).is_name("None")));
                Cs::Tint { n, alt: sub(2)?, f: Func::load(doc, &at(3))?, none }
            }
            "Pattern" => Cs::Pattern(sub(1)),
            k @ ("CalGray" | "CalRGB") => {
                let p = at(1);
                let e = Default::default();
                Self::cal(doc, p.dict().map_or(&e, |d| d), k == "CalRGB")
            }
            _ => return Self::load_d(doc, &at(0), res, depth + 1),
        }))
    }
    fn cal(doc: &Doc, d: &Dict, rgb: bool) -> Cs {
        let w = doc.nums(d, "WhitePoint").filter(|w| w.len() == 3 && w.iter().all(|v| *v > 0.)).unwrap_or(vec![0.9505, 1., 1.089]);
        if !rgb {
            let g = doc.get(d, "Gamma").num().unwrap_or(1.);
            return if (g - 2.2).abs() < 0.3 { Cs::Gray } else { Cs::Cal { n: 1, g: [g; 3], m: [0.; 9] } };
        }
        let g = doc.nums(d, "Gamma").filter(|g| g.len() == 3).unwrap_or(vec![1.; 3]);
        let a = doc.nums(d, "Matrix").filter(|g| g.len() == 9).unwrap_or(vec![1., 0., 0., 0., 1., 0., 0., 0., 1.]);
        // XYZ (llevado a D65 por escala) → sRGB lineal.
        const X: [[f64; 3]; 3] = [[3.2406, -1.5372, -0.4986], [-0.9689, 1.8758, 0.0415], [0.0557, -0.204, 1.057]];
        let k = [0.9505 / w[0], 1. / w[1], 1.089 / w[2]];
        let m: [f64; 9] = std::array::from_fn(|i| (0..3).map(|j| X[i / 3][j] * k[j] * a[i % 3 * 3 + j]).sum());
        let near = m.iter().enumerate().all(|(i, v)| (v - (i % 4 == 0) as u8 as f64).abs() < 0.12) && g.iter().all(|g| (g - 2.2).abs() < 0.3);
        if near { Cs::Rgb } else { Cs::Cal { n: 3, g: [g[0], g[1], g[2]], m } }
    }
    pub fn n(&self) -> usize {
        match self {
            Cs::Cal { n, .. } => *n,
            Cs::Icc(i) => i.n,
            Cs::Gray | Cs::Indexed { .. } => 1,
            Cs::Rgb | Cs::Lab { .. } => 3,
            Cs::Cmyk => 4,
            Cs::Tint { n, .. } => *n,
            Cs::Pattern(b) => b.as_ref().map_or(0, |b| b.n()),
        }
    }
    pub fn initial(&self) -> Vec<f64> {
        match self {
            Cs::Cmyk => vec![0., 0., 0., 1.],
            Cs::Tint { n, .. } => vec![1.; *n],
            c => vec![0.; c.n()],
        }
    }
    pub fn decode(&self, bpc: u32) -> Vec<f64> {
        match self {
            Cs::Indexed { .. } => vec![0., ((1u32 << bpc) - 1) as f64],
            Cs::Lab { range: r, .. } => vec![0., 100., r[0], r[1], r[2], r[3]],
            c => [0., 1.].repeat(c.n()),
        }
    }
    pub fn rgb(&self, c: &[f64]) -> [u8; 3] {
        let g = |i: usize| c.get(i).copied().unwrap_or(0.);
        match self {
            Cs::Gray => [b8(g(0)); 3],
            Cs::Rgb => [b8(g(0)), b8(g(1)), b8(g(2))],
            Cs::Icc(i) => i.rgb(c),
            Cs::Cmyk => {
                let f = |i| g(i).clamp(0., 1.) as f32;
                cmyk(f(0), f(1), f(2), f(3))
            }
            Cs::Cal { n, g: gm, m } => {
                let k = |v: f64| if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1. / 2.4) - 0.055 };
                let l: [f64; 3] = std::array::from_fn(|i| g(i).clamp(0., 1.).powf(gm[i]));
                if *n == 1 {
                    return [b8(k(l[0])); 3];
                }
                std::array::from_fn(|i| b8(k(m[i * 3] * l[0] + m[i * 3 + 1] * l[1] + m[i * 3 + 2] * l[2])))
            }
            Cs::Lab { wp, range } => {
                let (l, a, b) = (g(0).clamp(0., 100.), g(1).clamp(range[0], range[1]), g(2).clamp(range[2], range[3]));
                let m = (l + 16.) / 116.;
                let f = |x: f64| if x >= 6. / 29. { x * x * x } else { 108. / 841. * (x - 4. / 29.) };
                // Adaptación simple del punto blanco a D65.
                let (x, y, z) = (f(m + a / 500.) * 0.9505, f(m), f(m - b / 200.) * 1.089);
                let _ = wp;
                let k = |v: f64| if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.powf(1. / 2.4) - 0.055 };
                [
                    b8(k(3.2406 * x - 1.5372 * y - 0.4986 * z)),
                    b8(k(-0.9689 * x + 1.8758 * y + 0.0415 * z)),
                    b8(k(0.0557 * x - 0.204 * y + 1.057 * z)),
                ]
            }
            Cs::Indexed { hi, table } => table[(g(0).max(0.) as usize).min(*hi)],
            Cs::Tint { alt, f, .. } => alt.rgb(&f.eval(c)),
            Cs::Pattern(_) => [0; 3],
        }
    }
}
