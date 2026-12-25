//! Intérprete de las instrucciones de TrueType.
//!
//! Solo se usa con las pocas fuentes chinas y japonesas cuyos contornos no están completos sin ellas:
//! guardan trazos sueltos y es su programa quien los coloca y estira. A las demás no les hace falta
//! ajustarse a la rejilla, y se dibujan tal cual.
use crate::obj::HashMap;
use std::borrow::Cow;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::Arc;

/// Píxeles por em con los que se ejecutan: tantos que redondear a uno entero no se nota.
pub const PPEM: i32 = 1024;
/// Órdenes por programa: ninguna letra se acerca, y un bucle sin fin se corta.
const STEPS: u32 = 1 << 20;
/// Órdenes entre todas las letras de una fuente. Pasadas, el resto se dibuja sin ellas.
const TOTAL: u32 = 1 << 28;

/// Punto en 1/64 de píxel, o en unidades de la fuente.
pub type Pt = [i32; 2];
/// El programa se sale de sus datos o no acaba.
#[derive(Debug)]
pub struct Bad;
type Res<T> = Result<T, Bad>;

/// Puntos de una letra, o los auxiliares del programa.
#[derive(Default, Clone)]
pub struct Zone {
    /// Sin escalar.
    pub unit: Vec<Pt>,
    /// Escalados, antes de moverlos.
    pub org: Vec<Pt>,
    pub cur: Vec<Pt>,
    pub on: Vec<bool>,
    /// Movidos en cada eje.
    touch: Vec<[bool; 2]>,
    /// Último punto de cada contorno.
    pub ends: Vec<usize>,
    /// Los puntos de `unit` ya van escalados.
    pub done: bool,
}
impl Zone {
    pub fn new(unit: Vec<Pt>, org: Vec<Pt>, on: Vec<bool>, ends: Vec<usize>) -> Zone {
        Zone { touch: vec![[false; 2]; org.len()], cur: org.clone(), unit, org, on, ends, done: false }
    }
}
#[derive(Clone, Copy)]
enum Round {
    Off,
    Grid,
    Half,
    Double,
    Down,
    Up,
    /// Periodo, fase y umbral.
    Super(i32, i32, i32),
}
#[derive(Clone)]
struct State {
    rp: [usize; 3],
    zp: [usize; 3],
    count: u32,
    min: i32,
    cut: i32,
    single_cut: i32,
    single: i32,
    flip: bool,
    round: Round,
    /// Vectores de proyección, de libertad y de proyección sobre el original, en 1/16384.
    pv: Pt,
    fv: Pt,
    dv: Pt,
    /// Instrucciones de las letras apagadas (1) o con los valores de partida (2).
    control: u32,
}
const FIRST: State = State {
    rp: [0; 3],
    zp: [1; 3],
    count: 1,
    min: 64,
    cut: 68,
    single_cut: 0,
    single: 0,
    flip: true,
    round: Round::Grid,
    pv: [0x4000, 0],
    fv: [0x4000, 0],
    dv: [0x4000, 0],
    control: 0,
};
/// Un programa y dónde empieza.
type Code = (Arc<Vec<u8>>, usize);

/// Funciones y órdenes que define la fuente.
#[derive(Default, Clone)]
struct Defs {
    funcs: HashMap<i32, Code>,
    ops: HashMap<u8, Code>,
}

/// Una fuente con sus programas generales ya ejecutados.
pub struct Hinter {
    defs: Defs,
    cvt: Vec<i32>,
    store: Vec<i32>,
    twilight: Zone,
    gs: State,
    /// De unidades de la fuente a 1/64 de píxel, en 1/65536.
    scale: i64,
    left: AtomicU32,
}

fn half_up(v: i64, bits: u32) -> i32 {
    // Se redondea en valor absoluto, para que cambiar de signo no cambie nada.
    let r = (v.abs() + (1 << (bits - 1))) >> bits;
    (if v < 0 { -r } else { r }) as i32
}
fn ratio(a: i32, b: i32, c: i32) -> i32 {
    if c == 0 {
        return 0;
    }
    let (n, c) = (a as i64 * b as i64, c as i64);
    let r = (n.abs() + c.abs() / 2) / c.abs();
    (if (n < 0) != (c < 0) { -r } else { r }).clamp(i32::MIN as i64, i32::MAX as i64) as i32
}
fn dot(a: Pt, v: Pt) -> i32 {
    half_up(a[0] as i64 * v[0] as i64 + a[1] as i64 * v[1] as i64, 14)
}
fn sub(a: Pt, b: Pt) -> Pt {
    [a[0].wrapping_sub(b[0]), a[1].wrapping_sub(b[1])]
}
fn unit(x: i32, y: i32) -> Pt {
    let l = (x as f64).hypot(y as f64);
    if l == 0. {
        return [0x4000, 0];
    }
    [x, y].map(|v| (v as f64 / l * 16384.).round() as i32)
}
fn round(d: i32, r: Round) -> i32 {
    let near = |v: i32| match r {
        Round::Off => v,
        Round::Grid => v.saturating_add(32) & !63,
        Round::Half => (v & !63) + 32,
        Round::Double => v.saturating_add(16) & !31,
        Round::Down => v & !63,
        Round::Up => v.saturating_add(63) & !63,
        Round::Super(p, f, t) => {
            let k = v.saturating_sub(f).saturating_add(t).div_euclid(p.max(1)) * p + f;
            if k < 0 { f } else { k }
        }
    };
    if d >= 0 { near(d) } else { -near(d.saturating_neg()) }
}

impl Hinter {
    pub fn new(fpgm: Vec<u8>, prep: Vec<u8>, cvt: &[i32], store: usize, twilight: usize, upem: f64) -> Option<Hinter> {
        let none = vec![[0; 2]; twilight];
        let mut h = Hinter {
            defs: Defs::default(),
            cvt: vec![],
            store: vec![0; store],
            twilight: Zone::new(none.clone(), none, vec![true; twilight], vec![]),
            gs: FIRST,
            scale: (PPEM as f64 * 64. * 65536. / upem) as i64,
            left: TOTAL.into(),
        };
        h.cvt = cvt.iter().map(|v| h.scaled(*v)).collect();
        for p in [fpgm, prep] {
            let mut r = h.start(FIRST, Zone::default());
            r.exec(&Arc::new(p), 0, 0).ok()?;
            let Run { defs, gs, zones: [twilight, _], cvt, store, .. } = r;
            // Puntos, vectores y zonas vuelven a su valor en cada letra; lo demás se hereda.
            let gs = State { rp: [0; 3], zp: [1; 3], count: 1, pv: FIRST.pv, fv: FIRST.fv, dv: FIRST.dv, ..gs };
            h = Hinter { defs: defs.into_owned(), cvt, store, twilight, gs, scale: h.scale, left: h.left };
        }
        if h.gs.control & 2 != 0 {
            h.gs = State { control: h.gs.control, ..FIRST };
        }
        Some(h)
    }
    fn start(&self, gs: State, z: Zone) -> Run<'_> {
        Run { defs: Cow::Borrowed(&self.defs), scale: self.scale, gs, stack: vec![], zones: [self.twilight.clone(), z], cvt: self.cvt.clone(), store: self.store.clone(), left: STEPS }
    }
    pub fn scaled(&self, v: i32) -> i32 {
        half_up(v as i64 * self.scale, 16)
    }
    /// Ejecuta el programa de una letra sobre sus puntos.
    pub fn run(&self, code: &[u8], z: Zone) -> Option<Zone> {
        if self.gs.control & 1 != 0 || code.is_empty() {
            return Some(z);
        }
        // Preparar un programa cuesta según lo que copia.
        let copy = (code.len() + self.cvt.len() + self.store.len() + self.twilight.cur.len() * 8) as u32 / 8;
        let left = self.left.load(Relaxed).checked_sub(copy)?;
        let mut r = self.start(self.gs.clone(), z);
        r.left = STEPS.min(left);
        let ok = r.exec(&Arc::new(code.to_vec()), 0, 0);
        self.left.store(left - (STEPS.min(left) - r.left), Relaxed);
        ok.ok()?;
        let [_, z] = r.zones;
        Some(z)
    }
}
struct Run<'a> {
    defs: Cow<'a, Defs>,
    scale: i64,
    gs: State,
    stack: Vec<i32>,
    zones: [Zone; 2],
    cvt: Vec<i32>,
    store: Vec<i32>,
    left: u32,
}
/// Longitud de la orden que empieza en `p`, con los datos que lleva detrás.
fn len(c: &[u8], p: usize) -> usize {
    match c[p] {
        0x40 => 2 + c.get(p + 1).map_or(0, |n| *n as usize),
        0x41 => 2 + c.get(p + 1).map_or(0, |n| *n as usize * 2),
        o @ 0xb0..=0xb7 => 2 + (o - 0xb0) as usize,
        o @ 0xb8..=0xbf => 3 + (o - 0xb8) as usize * 2,
        _ => 1,
    }
}
impl Run<'_> {
    fn scaled(&self, v: i32) -> i32 {
        half_up(v as i64 * self.scale, 16)
    }
    fn pop(&mut self) -> Res<i32> {
        self.stack.pop().ok_or(Bad)
    }
    fn index(&mut self) -> Res<usize> {
        Ok(self.pop()? as u32 as usize)
    }
    fn push(&mut self, v: i32) -> Res<()> {
        if self.stack.len() > 1 << 16 {
            return Err(Bad);
        }
        self.stack.push(v);
        Ok(())
    }
    /// Zona a la que apunta el puntero `k`.
    fn z(&mut self, k: usize) -> &mut Zone {
        &mut self.zones[self.gs.zp[k]]
    }
    fn cur(&mut self, k: usize, p: usize) -> Res<Pt> {
        self.z(k).cur.get(p).copied().ok_or(Bad)
    }
    fn org(&mut self, k: usize, p: usize) -> Res<Pt> {
        self.z(k).org.get(p).copied().ok_or(Bad)
    }
    /// Distancia original entre dos puntos, medida sobre el diseño si los dos son de la letra.
    fn apart(&mut self, (a, p): (usize, usize), (b, q): (usize, usize)) -> Res<i32> {
        if self.gs.zp[a] == 0 || self.gs.zp[b] == 0 {
            let d = sub(self.org(a, p)?, self.org(b, q)?);
            return Ok(dot(d, self.gs.dv));
        }
        let z = &self.zones[1];
        let d = sub(*z.unit.get(p).ok_or(Bad)?, *z.unit.get(q).ok_or(Bad)?);
        Ok(dot(if z.done { d } else { d.map(|v| self.scaled(v)) }, self.gs.dv))
    }
    fn at(&mut self, k: usize, p: usize) -> Res<i32> {
        Ok(dot(self.cur(k, p)?, self.gs.pv))
    }
    fn along(&self) -> i32 {
        let k = half_up(self.gs.pv[0] as i64 * self.gs.fv[0] as i64 + self.gs.pv[1] as i64 * self.gs.fv[1] as i64, 14);
        if k.abs() < 0x400 { 0x4000 } else { k }
    }
    /// Desplaza un punto `d`, medido en la proyección, por el vector de libertad.
    fn shift(&mut self, k: usize, p: usize, d: i32) -> Res<()> {
        let (fv, n) = (self.gs.fv, self.along());
        let z = self.z(k);
        let c = z.cur.get_mut(p).ok_or(Bad)?;
        for i in 0..2 {
            if fv[i] != 0 {
                c[i] = c[i].wrapping_add(ratio(d, fv[i], n));
                z.touch[p][i] = true;
            }
        }
        Ok(())
    }
    /// Descuenta el trabajo de las órdenes que recorren muchos puntos.
    fn work(&mut self, n: usize) -> Res<()> {
        self.left = self.left.checked_sub(n as u32).ok_or(Bad)?;
        Ok(())
    }
    fn many(&mut self, mut f: impl FnMut(&mut Self, usize) -> Res<()>) -> Res<()> {
        for _ in 0..std::mem::replace(&mut self.gs.count, 1) {
            self.work(1)?;
            let p = self.index()?;
            f(self, p)?;
        }
        Ok(())
    }
    fn read_cvt(&self, i: usize) -> Res<i32> {
        self.cvt.get(i).copied().ok_or(Bad)
    }
    fn at_least(&self, d: i32, org: i32) -> i32 {
        if org >= 0 { d.max(self.gs.min) } else { d.min(-self.gs.min) }
    }
    fn one_width(&self, d: i32) -> i32 {
        if (d.abs() - self.gs.single).abs() < self.gs.single_cut { if d >= 0 { self.gs.single } else { -self.gs.single } } else { d }
    }
    /// Desplazamiento del punto de referencia de SHP, SHC y SHZ, y cuál es.
    fn moved(&mut self, first: bool) -> Res<(Pt, usize, usize)> {
        let (k, p) = if first { (0, self.gs.rp[1]) } else { (1, self.gs.rp[2]) };
        let d = dot(sub(self.cur(k, p)?, self.org(k, p)?), self.gs.pv);
        let (fv, n) = (self.gs.fv, self.along());
        Ok(([ratio(d, fv[0], n), ratio(d, fv[1], n)], self.gs.zp[k], p))
    }
    fn nudge(&mut self, p: usize, d: Pt, touch: bool) -> Res<()> {
        let fv = self.gs.fv;
        let z = self.z(2);
        let c = z.cur.get_mut(p).ok_or(Bad)?;
        for i in 0..2 {
            if fv[i] != 0 {
                c[i] = c[i].wrapping_add(d[i]);
                z.touch[p][i] |= touch;
            }
        }
        Ok(())
    }
    /// Vector por dos puntos, girado un cuarto de vuelta si se pide.
    fn line(&mut self, turn: bool, a: Pt, b: Pt) -> Pt {
        let d = sub(a, b);
        if d == [0, 0] {
            return [0x4000, 0];
        }
        if turn { unit(d[1].saturating_neg(), d[0]) } else { unit(d[0], d[1]) }
    }
    /// Reparte los puntos sin tocar de cada contorno entre los tocados.
    fn spread(&mut self, x: usize) {
        let z = &mut self.zones[1];
        let mut s = 0;
        for &e in &z.ends {
            if e >= z.cur.len() || e < s {
                break;
            }
            let hit: Vec<usize> = (s..=e).filter(|&p| z.touch[p][x]).collect();
            for (i, &a) in hit.iter().enumerate() {
                let b = hit[(i + 1) % hit.len()];
                let (a, b) = if z.unit[a][x] <= z.unit[b][x] { (a, b) } else { (b, a) };
                let from = hit[i];
                let (oa, ob, ca, cb, ua, ub) = (z.org[a][x], z.org[b][x], z.cur[a][x], z.cur[b][x], z.unit[a][x], z.unit[b][x]);
                let mut p = from;
                loop {
                    p = if p == e { s } else { p + 1 };
                    if z.touch[p][x] {
                        break;
                    }
                    let o = z.org[p][x];
                    z.cur[p][x] = if o <= oa || hit.len() == 1 {
                        o + ca - oa
                    } else if o >= ob {
                        o + cb - ob
                    } else if ca == cb || ua == ub {
                        ca
                    } else {
                        ca + ratio(z.unit[p][x] - ua, cb - ca, ub - ua)
                    };
                }
            }
            s = e + 1;
        }
    }
    /// Salta hasta el ELSE o el EIF que corresponde. Da la posición siguiente.
    fn skip(c: &[u8], mut p: usize, or_else: bool) -> Res<usize> {
        let mut deep = 0;
        while p < c.len() {
            let (o, n) = (c[p], p + len(c, p));
            match o {
                0x58 => deep += 1,
                0x1b if deep == 0 && or_else => return Ok(n),
                0x59 if deep == 0 => return Ok(n),
                0x59 => deep -= 1,
                _ => {}
            }
            p = n;
        }
        Err(Bad)
    }
    fn call(&mut self, f: Option<Code>, times: i32, depth: u32) -> Res<()> {
        let (c, p) = f.ok_or(Bad)?;
        for _ in 0..times {
            self.exec(&c, p, depth + 1)?;
        }
        Ok(())
    }
    fn exec(&mut self, code: &Arc<Vec<u8>>, mut p: usize, depth: u32) -> Res<()> {
        let c = &code[..];
        if depth > 64 {
            return Err(Bad);
        }
        while p < c.len() {
            self.left = self.left.checked_sub(1).ok_or(Bad)?;
            let (o, here) = (c[p], p);
            p += len(c, p);
            if p > c.len() {
                return Err(Bad);
            }
            let bit = o & 1 != 0;
            match o {
                0x00..=0x05 => {
                    let v = if bit { [0x4000, 0] } else { [0, 0x4000] };
                    if o < 4 {
                        (self.gs.pv, self.gs.dv) = (v, v);
                    }
                    if !(2..4).contains(&o) {
                        self.gs.fv = v;
                    }
                }
                0x06..=0x09 => {
                    let (a, b) = (self.index()?, self.index()?);
                    let (b, a) = (self.cur(1, b)?, self.cur(2, a)?);
                    let v = self.line(bit, b, a);
                    if o < 8 {
                        (self.gs.pv, self.gs.dv) = (v, v);
                    } else {
                        self.gs.fv = v;
                    }
                }
                0x0a | 0x0b => {
                    let (y, x) = (self.pop()? as i16 as i32, self.pop()? as i16 as i32);
                    let v = unit(x, y);
                    if o == 0x0a {
                        (self.gs.pv, self.gs.dv) = (v, v);
                    } else {
                        self.gs.fv = v;
                    }
                }
                0x0c | 0x0d => {
                    let v = if o == 0x0c { self.gs.pv } else { self.gs.fv };
                    self.push(v[0])?;
                    self.push(v[1])?;
                }
                0x0e => self.gs.fv = self.gs.pv,
                0x0f => {
                    let (b1, b0, a1, a0, p) = (self.index()?, self.index()?, self.index()?, self.index()?, self.index()?);
                    let (a0, a1, b0, b1) = (self.cur(1, a0)?, self.cur(1, a1)?, self.cur(0, b0)?, self.cur(0, b1)?);
                    let f = |v: Pt| [v[0] as f64, v[1] as f64];
                    let (d, e, g) = (f(sub(a1, a0)), f(sub(b1, b0)), f(sub(b0, a0)));
                    let k = d[0] * e[1] - d[1] * e[0];
                    let q = if k.abs() > 1e-9 {
                        let t = (g[0] * e[1] - g[1] * e[0]) / k;
                        [a0[0] as f64 + t * d[0], a0[1] as f64 + t * d[1]]
                    } else {
                        [0, 1].map(|i| (a0[i] as f64 + a1[i] as f64 + b0[i] as f64 + b1[i] as f64) / 4.)
                    };
                    let z = self.z(2);
                    *z.cur.get_mut(p).ok_or(Bad)? = q.map(|v| v.round() as i32);
                    z.touch[p] = [true; 2];
                }
                0x10..=0x12 => self.gs.rp[o as usize - 0x10] = self.index()?,
                0x13..=0x16 => {
                    let z = self.index()?;
                    if z > 1 {
                        return Err(Bad);
                    }
                    if o == 0x16 { self.gs.zp = [z; 3] } else { self.gs.zp[o as usize - 0x13] = z }
                }
                0x17 => self.gs.count = self.pop()?.clamp(0, 0xffff) as u32,
                0x18 => self.gs.round = Round::Grid,
                0x19 => self.gs.round = Round::Half,
                0x1a => self.gs.min = self.pop()?,
                // Se llega al ELSE tras hacer la primera rama.
                0x1b => p = Self::skip(c, p, false)?,
                0x1c | 0x78 | 0x79 => {
                    let go = o == 0x1c || (self.pop()? != 0) == (o == 0x78);
                    let d = self.pop()?;
                    if go {
                        p = usize::try_from(here as i64 + d as i64).map_err(|_| Bad)?;
                        if d == 0 || p > c.len() {
                            return Err(Bad);
                        }
                    }
                }
                0x1d => self.gs.cut = self.pop()?,
                0x1e => self.gs.single_cut = self.pop()?,
                0x1f => {
                    let v = self.pop()?;
                    self.gs.single = self.scaled(v as i16 as i32);
                }
                0x20 => {
                    let v = *self.stack.last().ok_or(Bad)?;
                    self.push(v)?;
                }
                0x21 | 0x4f | 0x7e | 0x7f | 0x85 | 0x8d => {
                    self.pop()?;
                }
                0x22 => self.stack.clear(),
                0x23 => {
                    let (a, b) = (self.pop()?, self.pop()?);
                    self.push(a)?;
                    self.push(b)?;
                }
                0x24 => self.push(self.stack.len() as i32)?,
                0x25 | 0x26 => {
                    let i = self.index()?;
                    let i = self.stack.len().checked_sub(i).filter(|_| i > 0).ok_or(Bad)?;
                    self.work((self.stack.len() - i) / 64)?;
                    let v = if o == 0x25 { self.stack[i] } else { self.stack.remove(i) };
                    self.push(v)?;
                }
                0x27 => {
                    let (a, b) = (self.index()?, self.index()?);
                    let d = (self.at(0, a)? - self.at(1, b)?) / 2;
                    self.shift(1, b, d)?;
                    self.shift(0, a, -d)?;
                }
                0x29 => {
                    let p = self.index()?;
                    let fv = self.gs.fv;
                    let t = self.z(0).touch.get_mut(p).ok_or(Bad)?;
                    (0..2).filter(|i| fv[*i] != 0).for_each(|i| t[i] = false);
                }
                0x2a | 0x2b => {
                    let f = self.pop()?;
                    let n = if o == 0x2a { self.pop()? } else { 1 };
                    let f = self.defs.funcs.get(&f).cloned();
                    self.call(f, n, depth)?;
                }
                0x2c | 0x89 => {
                    let f = self.pop()?;
                    if o == 0x2c {
                        self.defs.to_mut().funcs.insert(f, (code.clone(), p));
                    } else {
                        self.defs.to_mut().ops.insert(f as u8, (code.clone(), p));
                    }
                    while *c.get(p).ok_or(Bad)? != 0x2d {
                        p += len(c, p);
                    }
                    p += 1;
                }
                0x2d => return Ok(()),
                0x2e | 0x2f => {
                    let p = self.index()?;
                    let d = self.at(0, p)?;
                    let d = if bit { round(d, self.gs.round) - d } else { 0 };
                    self.shift(0, p, d)?;
                    (self.gs.rp[0], self.gs.rp[1]) = (p, p);
                }
                0x30 | 0x31 => {
                    self.work(self.zones[1].cur.len())?;
                    self.spread(!bit as usize);
                }
                0x32 | 0x33 => {
                    let (d, ..) = self.moved(bit)?;
                    self.many(|s, p| s.nudge(p, d, true))?;
                }
                0x34 | 0x35 => {
                    let k = self.index()?;
                    let (d, zone, q) = self.moved(bit)?;
                    let same = zone == self.gs.zp[2];
                    let z = self.z(2);
                    let e = z.ends.get(k).copied().ok_or(Bad)?;
                    let s = if k > 0 { z.ends[k - 1] + 1 } else { 0 };
                    self.work(e.saturating_sub(s))?;
                    for p in (s..=e).filter(|p| !same || *p != q) {
                        self.nudge(p, d, true)?;
                    }
                }
                0x36 | 0x37 => {
                    self.pop()?;
                    let (d, zone, q) = self.moved(bit)?;
                    let same = zone == self.gs.zp[2];
                    let z = self.z(2);
                    let n = z.ends.last().map_or(z.cur.len(), |e| e + 1);
                    self.work(n)?;
                    for p in (0..n).filter(|p| !same || *p != q) {
                        self.nudge(p, d, false)?;
                    }
                }
                0x38 => {
                    let v = self.pop()?;
                    let d = self.gs.fv.map(|f| half_up(v as i64 * f as i64, 14));
                    self.many(|s, p| s.nudge(p, d, true))?;
                }
                0x39 => {
                    let (a, b) = (self.gs.rp[1], self.gs.rp[2]);
                    let was = self.apart((1, b), (0, a))?;
                    let base = self.at(0, a)?;
                    let now = self.at(1, b)? - base;
                    self.many(|s, p| {
                        let d = s.apart((2, p), (0, a))?;
                        let to = if was != 0 { ratio(d, now, was) } else { d };
                        let at = s.at(2, p)? - base;
                        s.shift(2, p, to - at)
                    })?;
                }
                0x3a | 0x3b => {
                    let (d, p) = (self.pop()?, self.index()?);
                    let q = self.gs.rp[0];
                    if self.gs.zp[1] == 0 {
                        let o = self.org(0, q)?;
                        *self.z(1).cur.get_mut(p).ok_or(Bad)? = o;
                        self.shift(1, p, d)?;
                        self.z(1).org[p] = self.cur(1, p)?;
                    }
                    let now = self.at(1, p)? - self.at(0, q)?;
                    self.shift(1, p, d - now)?;
                    (self.gs.rp[1], self.gs.rp[2]) = (q, p);
                    if bit {
                        self.gs.rp[0] = p;
                    }
                }
                0x3c => {
                    let q = self.gs.rp[0];
                    self.many(|s, p| {
                        let d = s.at(0, q)? - s.at(1, p)?;
                        s.shift(1, p, d)
                    })?;
                }
                0x3d => self.gs.round = Round::Double,
                0x3e | 0x3f => {
                    let (n, p) = (self.index()?, self.index()?);
                    let mut d = self.read_cvt(n)?;
                    if self.gs.zp[0] == 0 {
                        let v = self.gs.fv.map(|f| half_up(d as i64 * f as i64, 14));
                        let z = self.z(0);
                        *z.org.get_mut(p).ok_or(Bad)? = v;
                        z.cur[p] = v;
                    }
                    let at = self.at(0, p)?;
                    if bit {
                        if (d - at).abs() > self.gs.cut {
                            d = at;
                        }
                        d = round(d, self.gs.round);
                    }
                    self.shift(0, p, d - at)?;
                    (self.gs.rp[0], self.gs.rp[1]) = (p, p);
                }
                0x40 | 0xb0..=0xb7 => {
                    for v in &c[here + 1 + (o == 0x40) as usize..p] {
                        self.push(*v as i32)?;
                    }
                }
                0x41 | 0xb8..=0xbf => {
                    for v in c[here + 1 + (o == 0x41) as usize..p].chunks_exact(2) {
                        self.push(i16::from_be_bytes([v[0], v[1]]) as i32)?;
                    }
                }
                0x42 => {
                    let (v, i) = (self.pop()?, self.index()?);
                    *self.store.get_mut(i).ok_or(Bad)? = v;
                }
                0x43 => {
                    let i = self.index()?;
                    self.push(self.store.get(i).copied().ok_or(Bad)?)?;
                }
                0x44 | 0x70 => {
                    let (v, i) = (self.pop()?, self.index()?);
                    let v = if o == 0x44 { v } else { self.scaled(v) };
                    *self.cvt.get_mut(i).ok_or(Bad)? = v;
                }
                0x45 => {
                    let i = self.index()?;
                    self.push(self.read_cvt(i)?)?;
                }
                0x46 | 0x47 => {
                    let p = self.index()?;
                    let v = if bit { dot(self.org(2, p)?, self.gs.dv) } else { self.at(2, p)? };
                    self.push(v)?;
                }
                0x48 => {
                    let (v, p) = (self.pop()?, self.index()?);
                    let at = self.at(2, p)?;
                    self.shift(2, p, v - at)?;
                    if self.gs.zp[2] == 0 {
                        self.z(2).org[p] = self.cur(2, p)?;
                    }
                }
                0x49 | 0x4a => {
                    let (a, b) = (self.index()?, self.index()?);
                    let v = if bit { self.at(0, b)? - self.at(1, a)? } else { self.apart((0, b), (1, a))? };
                    self.push(v)?;
                }
                0x4b | 0x4c => self.push(PPEM)?,
                0x4d => self.gs.flip = true,
                0x4e => self.gs.flip = false,
                0x50..=0x55 | 0x5a | 0x5b | 0x60..=0x63 | 0x8b | 0x8c => {
                    let (b, a) = (self.pop()?, self.pop()?);
                    let v = match o {
                        0x50 => (a < b) as i32,
                        0x51 => (a <= b) as i32,
                        0x52 => (a > b) as i32,
                        0x53 => (a >= b) as i32,
                        0x54 => (a == b) as i32,
                        0x55 => (a != b) as i32,
                        0x5a => (a != 0 && b != 0) as i32,
                        0x5b => (a != 0 || b != 0) as i32,
                        0x60 => a.wrapping_add(b),
                        0x61 => a.wrapping_sub(b),
                        0x62 if b == 0 => return Err(Bad),
                        0x62 => (a as i64 * 64 / b as i64) as i32,
                        0x63 => half_up(a as i64 * b as i64, 6),
                        0x8b => a.max(b),
                        _ => a.min(b),
                    };
                    self.push(v)?;
                }
                0x56 | 0x57 | 0x5c | 0x64..=0x6f => {
                    let v = self.pop()?;
                    let v = match o {
                        0x56 => (round(v, self.gs.round) & 127 == 64) as i32,
                        0x57 => (round(v, self.gs.round) & 127 == 0) as i32,
                        0x5c => (v == 0) as i32,
                        0x64 => v.saturating_abs(),
                        0x65 => v.saturating_neg(),
                        0x66 => v & !63,
                        0x67 => v.saturating_add(63) & !63,
                        0x68..=0x6b => round(v, self.gs.round),
                        _ => v,
                    };
                    self.push(v)?;
                }
                0x58 => {
                    if self.pop()? == 0 {
                        p = Self::skip(c, p, true)?;
                    }
                }
                // Sin efecto, o sin definir.
                0x59 | 0x28 | 0x7b | 0x83 | 0x84 | 0x8f..=0xaf if !self.defs.ops.contains_key(&o) => {}
                // Los retoques son para tamaños pequeños: aquí nunca tocan.
                0x5d | 0x71..=0x75 => {
                    let n = self.index()?.checked_mul(2).ok_or(Bad)?;
                    let k = self.stack.len().checked_sub(n).ok_or(Bad)?;
                    self.stack.truncate(k);
                }
                0x5e | 0x5f => {
                    self.pop()?;
                }
                0x76 | 0x77 => {
                    let v = self.pop()?;
                    let one = if o == 0x76 { 64. } else { 64. * std::f64::consts::FRAC_1_SQRT_2 };
                    let t = one * [0.5, 1., 2., 1.][(v >> 6 & 3) as usize];
                    let f = t * (v >> 4 & 3) as f64 / 4.;
                    let h = if v & 15 == 0 { t - 1. } else { ((v & 15) - 4) as f64 * t / 8. };
                    self.gs.round = Round::Super(t as i32, f as i32, h as i32);
                }
                0x7a => self.gs.round = Round::Off,
                0x7c => self.gs.round = Round::Up,
                0x7d => self.gs.round = Round::Down,
                0x80 => self.many(|s, p| {
                    let v = s.zones[1].on.get_mut(p).ok_or(Bad)?;
                    *v = !*v;
                    Ok(())
                })?,
                0x81 | 0x82 => {
                    let (b, a) = (self.index()?, self.index()?);
                    self.zones[1].on.get_mut(a..=b).ok_or(Bad)?.fill(bit);
                }
                0x86 | 0x87 => {
                    let (a, b) = (self.index()?, self.index()?);
                    let (u, v) = (self.org(1, b)?, self.org(2, a)?);
                    self.gs.dv = self.line(bit, u, v);
                    let (u, v) = (self.cur(1, b)?, self.cur(2, a)?);
                    self.gs.pv = self.line(bit, u, v);
                }
                0x88 => {
                    // Versión 35 del intérprete, con suavizado.
                    let v = self.pop()?;
                    self.push(if v & 1 != 0 { 35 } else { 0 } | if v & 32 != 0 { 1 << 12 } else { 0 })?;
                }
                0x8a => {
                    let i = self.stack.len().checked_sub(3).ok_or(Bad)?;
                    let v = self.stack.remove(i);
                    self.push(v)?;
                }
                0x8e => {
                    let (k, v) = (self.pop()?, self.pop()?);
                    if (1..=2).contains(&k) {
                        self.gs.control = self.gs.control & !(k as u32) | if v != 0 { k as u32 } else { 0 };
                    }
                }
                0xc0..=0xdf => {
                    let p = self.index()?;
                    let q = self.gs.rp[0];
                    let org = self.apart((1, p), (0, q))?;
                    let org = self.one_width(org);
                    let mut d = if o & 4 != 0 { round(org, self.gs.round) } else { org };
                    if o & 8 != 0 {
                        d = self.at_least(d, org);
                    }
                    let now = self.at(1, p)? - self.at(0, q)?;
                    self.shift(1, p, d - now)?;
                    (self.gs.rp[1], self.gs.rp[2]) = (q, p);
                    if o & 16 != 0 {
                        self.gs.rp[0] = p;
                    }
                }
                0xe0..=0xff => {
                    let (n, p) = (self.pop()?, self.index()?);
                    let q = self.gs.rp[0];
                    let cvt = if n == -1 { 0 } else { self.read_cvt(n as u32 as usize)? };
                    let mut cvt = self.one_width(cvt);
                    if self.gs.zp[1] == 0 {
                        let b = self.org(0, q)?;
                        let fv = self.gs.fv;
                        let v = [0, 1].map(|i| b[i].wrapping_add(half_up(cvt as i64 * fv[i] as i64, 14)));
                        let z = self.z(1);
                        *z.org.get_mut(p).ok_or(Bad)? = v;
                        z.cur[p] = v;
                    }
                    let org = dot(sub(self.org(1, p)?, self.org(0, q)?), self.gs.dv);
                    let now = self.at(1, p)? - self.at(0, q)?;
                    if self.gs.flip && (org ^ cvt) < 0 {
                        cvt = -cvt;
                    }
                    let mut d = cvt;
                    if o & 4 != 0 {
                        if self.gs.zp[0] == self.gs.zp[1] && (cvt - org).abs() > self.gs.cut {
                            d = org;
                        }
                        d = round(d, self.gs.round);
                    }
                    if o & 8 != 0 {
                        d = self.at_least(d, org);
                    }
                    self.shift(1, p, d - now)?;
                    (self.gs.rp[1], self.gs.rp[2]) = (q, p);
                    if o & 16 != 0 {
                        self.gs.rp[0] = p;
                    }
                }
                _ => {
                    let f = self.defs.ops.get(&o).cloned();
                    self.call(f, 1, depth)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn square() -> Zone {
        let p = vec![[0, 0], [100, 0], [100, 100], [0, 100]];
        Zone::new(p.clone(), p.iter().map(|v| v.map(|v| v * 64)).collect(), vec![true; 4], vec![3])
    }
    fn hinter(fpgm: &[u8], prep: &[u8]) -> Hinter {
        Hinter::new(fpgm.to_vec(), prep.to_vec(), &[0, 300], 4, 4, PPEM as f64).unwrap()
    }
    /// Una función sube a la altura de la tabla el lado de arriba, y los puntos sueltos la siguen.
    #[test]
    fn estira_un_cuadrado() {
        // FDEF 7: MIAP[0] con el punto y la altura de la pila.
        let h = hinter(&[0xb0, 7, 0x2c, 0x3e, 0x2d], &[]);
        // SVTCA[y]; MDAP 0; CALL 7 con (2, 1); IUP[y].
        let z = h.run(&[0x00, 0xb0, 0, 0x2e, 0xb2, 2, 1, 7, 0x2b, 0x30], square()).unwrap();
        assert_eq!(z.cur, [[0, 0], [100 * 64, 0], [100 * 64, 300 * 64], [0, 300 * 64]]);
    }
    #[test]
    fn saltos_y_cuentas() {
        let h = hinter(&[], &[]);
        // Si 2 < 3, desplaza el punto 1 media unidad; si no, el 0 (que no se toca).
        let z = h.run(&[0x01, 0xb1, 2, 3, 0x50, 0x58, 0xb1, 1, 32, 0x38, 0x1b, 0xb1, 0, 32, 0x38, 0x59], square()).unwrap();
        assert_eq!((z.cur[0], z.cur[1]), ([0, 0], [100 * 64 + 32, 0]));
    }
    /// Ni los bucles sin fin ni los programas al azar cuelgan ni rompen nada.
    #[test]
    fn programas_hostiles() {
        let h = hinter(&[0xb0, 1, 0x2c, 0xb0, 1, 0x2b, 0x2d], &[]);
        assert!(h.run(&[0xb8, 0xff, 0xfd, 0x1c], square()).is_none());
        assert!(h.run(&[0xb0, 1, 0x2b], square()).is_none());
        let mut s = 1u32;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        };
        for i in 0..200_000 {
            // Primero, números para la pila: pequeños casi todos, alguno enorme.
            let mut c = vec![0x40, 24];
            c.extend((0..24).map(|_| (next() % 6) as u8));
            c.extend((i % 3 == 0).then_some([0xb8, next() as u8, next() as u8, 0x20, 0x63, 0x20, 0x63]).into_iter().flatten());
            c.extend((0..40).map(|_| (next() >> 9) as u8));
            h.run(&c, square());
        }
    }
}
