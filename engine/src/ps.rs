//! Compilador de funciones PostScript (tipo 4) a código de registros por lotes.
//!
//! La pila se resuelve al compilar: `dup`, `exch`, `roll`… no cuestan nada al evaluar.
//! Cada instrucción trabaja sobre `N` puntos a la vez y el compilador la lleva a SIMD.
//! Los `if` se ejecutan solo si algún punto del lote los toma, y se mezclan con una máscara.
//! Todas las simplificaciones son exactas en coma flotante de 64 bits.
use crate::color::{Ps, PSOPS};
use std::collections::HashMap;

/// Puntos por lote.
pub const N: usize = 64;
/// Alineado a línea de caché: ninguna carga SIMD cae a caballo entre dos.
#[derive(Clone, Copy)]
#[repr(align(64))]
pub struct Lane(pub [f64; N]);
impl Lane {
    /// El mismo registro visto como N valores de 32 bits (usa la mitad del espacio).
    #[inline(always)]
    fn small(&self) -> &[f32; N] {
        // Seguro: misma dirección, alineación de sobra y cualquier patrón de bits es un f32.
        unsafe { &*(self as *const Lane as *const [f32; N]) }
    }
    #[inline(always)]
    fn small_mut(&mut self) -> &mut [f32; N] {
        unsafe { &mut *(self as *mut Lane as *mut [f32; N]) }
    }
}
impl std::ops::Deref for Lane {
    type Target = [f64; N];
    #[inline(always)]
    fn deref(&self) -> &[f64; N] {
        &self.0
    }
}
impl std::ops::DerefMut for Lane {
    #[inline(always)]
    fn deref_mut(&mut self) -> &mut [f64; N] {
        &mut self.0
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
enum Op {
    Copy, Add, Sub, Mul, Div, Idiv, Mod, ModPos, Neg, Abs, Trunc, Floor, Ceil, Round, Sqrt, Sin, Cos, Atan, Exp, Ln, Log,
    Eq, Ne, Gt, Ge, Lt, Le, And, Or, Xor, NotB, NotI, Shift,
    /// a·b + c, con sus dos redondeos.
    MulAdd,
    /// (a + b) mod k, con operandos enteros no negativos.
    AddMod,
    /// a² + b².
    Norm,
    /// Salta a `to` si ningún punto cumple la condición `a` (o si todos, en `Else`).
    If, Else,
    /// Mezclas: donde `b` es cierto (falso) toma `a`.
    Sel, SelNot,
    /// Paso de 64 a 32 bits y vuelta, para enteros que caben exactos.
    Narrow, Widen,
    /// (a·b + k2 + c) mod k, todo en 32 bits.
    PolyMod,
    /// ((a·b + k2) xor c) mod k3, en 32 bits, con k3 potencia de dos.
    PolyXor,
}
/// Operando: registro, o constante si vale `K`.
const K: u16 = u16::MAX;
#[derive(Clone, Copy, Debug)]
struct Ins {
    op: Op,
    d: u16,
    a: u16,
    b: u16,
    c: u16,
    to: u32,
    k: f64,
    /// Segunda constante: sumando de `MulAdd` o inverso del módulo.
    k2: f64,
    /// Tercera: módulo de `PolyMod`.
    k3: f64,
    /// Opera en 32 bits: el doble de puntos por instrucción SIMD.
    half: bool,
}
pub struct Program {
    code: Vec<Ins>,
    regs: usize,
    ins: usize,
    out: Vec<(u16, f64)>,
}

// ---------- Compilación ----------
type Id = u32;
#[derive(Clone, Copy, PartialEq)]
enum V {
    K(f64),
    R(Id),
}
#[derive(Clone, Copy, Default)]
struct Facts {
    int: bool,
    pos: bool,
    boolean: bool,
    top: Top,
}
/// Cota superior del valor absoluto. Por defecto, ninguna.
#[derive(Clone, Copy)]
struct Top(f64);
impl Default for Top {
    fn default() -> Top {
        Top(f64::INFINITY)
    }
}
/// Todo entero menor que esto es exacto en 32 bits.
const EXACT: f64 = 16_777_216.;
struct Node {
    op: Op,
    d: Id,
    a: V,
    b: V,
    c: V,
    to: u32,
    half: bool,
    /// Sumando y módulo de `PolyMod`.
    ks: (f64, f64),
}
const NONE: V = V::K(0.);
struct Comp {
    n: Vec<Node>,
    facts: Vec<Facts>,
    /// Expresiones ya calculadas visibles en este punto, por ámbitos.
    seen: HashMap<(Op, u64, u64), Id>,
    undo: Vec<Vec<(Op, u64, u64)>>,
    alias: HashMap<Id, Id>,
    defs: HashMap<Id, (V, V)>,
}
fn key(v: V) -> u64 {
    match v {
        V::R(i) => 0xfff8_0000_0000_0000 | 1 << 40 | i as u64,
        V::K(k) => k.to_bits(),
    }
}
fn b2f(b: bool) -> f64 {
    b as u8 as f64
}
fn scalar(op: Op, a: f64, b: f64) -> f64 {
    let (x, y) = (a as i64, b as i64);
    match op {
        Op::Copy | Op::Narrow | Op::Widen | Op::PolyMod | Op::PolyXor | Op::Sel | Op::SelNot | Op::If | Op::Else | Op::MulAdd | Op::AddMod | Op::Norm => a,
        Op::Add => a + b,
        Op::Sub => a - b,
        Op::Mul => a * b,
        Op::Div => if b != 0. { a / b } else { 0. },
        Op::Idiv => if y != 0 { x.wrapping_div(y) as f64 } else { 0. },
        Op::Mod | Op::ModPos => if y != 0 { x.wrapping_rem(y) as f64 } else { 0. },
        Op::Neg => -a,
        Op::Abs => a.abs(),
        Op::Trunc => a.trunc(),
        Op::Floor => a.floor(),
        Op::Ceil => a.ceil(),
        Op::Round => (a + 0.5).floor(),
        Op::Sqrt => a.max(0.).sqrt(),
        Op::Sin => sin_deg(a, false),
        Op::Cos => sin_deg(a, true),
        Op::Atan => a.atan2(b).to_degrees().rem_euclid(360.),
        Op::Exp => a.powf(b),
        Op::Ln => a.max(1e-300).ln(),
        Op::Log => a.max(1e-300).log10(),
        Op::Eq => b2f(a == b),
        Op::Ne => b2f(a != b),
        Op::Gt => b2f(a > b),
        Op::Ge => b2f(a >= b),
        Op::Lt => b2f(a < b),
        Op::Le => b2f(a <= b),
        Op::And => (x & y) as f64,
        Op::Or => (x | y) as f64,
        Op::Xor => (x ^ y) as f64,
        Op::NotB => b2f(a == 0.),
        Op::NotI => (!x) as f64,
        Op::Shift => if y >= 0 { ((x as i32) << y.min(31)) as f64 } else { ((x as i32) >> (-y).min(31)) as f64 },
    }
}
/// Seno (o coseno) en grados. La reducción a [-45, 45] es exacta, sin pasar por radianes.
#[inline(always)]
fn sin_deg(x: f64, cos: bool) -> f64 {
    // Redondeo a entero sumando 1,5·2^52: vectoriza en cualquier máquina.
    const M: f64 = 6_755_399_441_055_744.;
    let q = (x * (1. / 90.) + M) - M;
    let r = (x - q * 90.) * (std::f64::consts::PI / 180.);
    let q = if cos { q + 1. } else { q };
    // Cuadrante 0..3 sin enteros de 64 bits.
    let h = (q * 0.5 + M) - M;
    let odd = (q - 2. * h).abs(); // 1 si q es impar
    let e = q - odd; // par
    let e4 = e * 0.25;
    let f = e4 - ((e4 + M) - M);
    let sg = if f == 0. { 1. } else { -1. };
    let z = r * r;
    let s = r + r * z * (-1. / 6. + z * (1. / 120. + z * (-1. / 5040. + z * (1. / 362_880. + z * (-1. / 39_916_800. + z * (1. / 6_227_020_800. - z / 1_307_674_368_000.))))));
    let c = 1. + z * (-0.5 + z * (1. / 24. + z * (-1. / 720. + z * (1. / 40_320. + z * (-1. / 3_628_800. + z * (1. / 479_001_600. - z / 87_178_291_200.))))));
    sg * if odd != 0. { c } else { s }
}

impl Comp {
    fn fact(&self, v: V) -> Facts {
        match v {
            V::K(k) => Facts { int: k.fract() == 0. && k.abs() < 9e15, pos: k >= 0. && k.is_sign_positive(), boolean: false, top: Top(k.abs()) },
            V::R(i) => self.facts[i as usize],
        }
    }
    fn fresh(&mut self, f: Facts) -> Id {
        self.facts.push(f);
        self.facts.len() as Id - 1
    }
    fn emit(&mut self, op: Op, a: V, b: V) -> V {
        if let (V::K(x), V::K(y)) = (a, b) {
            return V::K(scalar(op, x, y));
        }
        // Restas de constantes, dobles y restas negadas: una sola forma, con el mismo valor exacto.
        let (op, a, b) = match (op, a, b) {
            (Op::Sub, x, V::K(k)) => (Op::Add, x, V::K(-k)),
            (Op::Add, x, y) if x == y => (Op::Mul, x, V::K(2.)),
            (Op::Neg, V::R(i), _) if self.defs.contains_key(&i) => {
                let (x, y) = self.defs[&i];
                (Op::Sub, y, x)
            }
            _ => (op, a, b),
        };
        let (fa, fb) = (self.fact(a), self.fact(b));
        // Identidades exactas (también con ceros negativos: -0 + 0 no cambia el dibujo).
        match (op, a, b) {
            (Op::Mul, x, V::K(1.)) | (Op::Mul, V::K(1.), x) | (Op::Div, x, V::K(1.)) => return x,
            (Op::Add, x, V::K(0.)) | (Op::Add, V::K(0.), x) | (Op::Sub, x, V::K(0.)) => return x,
            (Op::Trunc | Op::Floor | Op::Ceil | Op::Round, x, _) if fa.int => return x,
            (Op::Abs, x, _) if fa.pos => return x,
            (Op::And, x, V::K(1.)) | (Op::And, V::K(1.), x) if self.fact(x).boolean => return x,
            (Op::Or, x, V::K(0.)) | (Op::Or, V::K(0.), x) if self.fact(x).boolean => return x,
            _ => {}
        }
        // Quedarse con los k bits bajos de un entero no negativo es su resto entre 2^k.
        if op == Op::And {
            for (x, m) in [(a, b), (b, a)] {
                let f = self.fact(x);
                if let V::K(m) = m {
                    if f.int && f.pos && f.top.0 < 9e15 && (1. ..=4e15).contains(&m) && m.fract() == 0. && (m as u64 + 1).is_power_of_two() {
                        return self.emit(Op::Mod, x, V::K(m + 1.));
                    }
                }
            }
        }
        // Formas canónicas para reconocer cálculos repetidos.
        let (op, a, b) = match op {
            Op::Gt => (Op::Lt, b, a),
            Op::Ge => (Op::Le, b, a),
            _ => (op, a, b),
        };
        let (a, b) = if matches!(op, Op::Add | Op::Mul | Op::Eq | Op::Ne | Op::And | Op::Or | Op::Xor) && key(a) > key(b) { (b, a) } else { (a, b) };
        let k = (op, key(a), key(b));
        if let Some(i) = self.seen.get(&k) {
            return V::R(*i);
        }
        let (int2, pos2) = (fa.int && fb.int, fa.pos && fb.pos);
        let (ta, tb) = (fa.top.0, fb.top.0);
        let mut f = match op {
            Op::Add => Facts { int: int2, pos: pos2, ..Facts::default() },
            Op::Mul => Facts { int: int2, pos: pos2 || a == b, ..Facts::default() },
            Op::Sub => Facts { int: int2, ..Facts::default() },
            Op::Neg | Op::Copy => Facts { int: fa.int, ..Facts::default() },
            Op::Abs => Facts { int: fa.int, pos: true, ..Facts::default() },
            Op::Div => Facts { pos: pos2, ..Facts::default() },
            Op::Trunc | Op::Floor | Op::Ceil | Op::Round => Facts { int: true, pos: fa.pos, ..Facts::default() },
            Op::Mod | Op::ModPos | Op::Idiv => Facts { int: true, pos: pos2, ..Facts::default() },
            Op::Sqrt => Facts { pos: true, ..Facts::default() },
            Op::Eq | Op::Ne | Op::Gt | Op::Ge | Op::Lt | Op::Le | Op::NotB => Facts { int: true, pos: true, boolean: true, ..Facts::default() },
            Op::And | Op::Or | Op::Xor => Facts { int: true, pos: pos2, boolean: fa.boolean && fb.boolean, ..Facts::default() },
            Op::NotI | Op::Shift => Facts { int: true, ..Facts::default() },
            _ => Facts::default(),
        };
        f.top = Top(match op {
            Op::Add => ta + tb,
            Op::Sub => if pos2 { ta.max(tb) } else { ta + tb },
            Op::Mul => ta * tb,
            Op::Neg | Op::Copy | Op::Abs | Op::Trunc => ta,
            Op::Floor | Op::Ceil | Op::Round => ta + 1.,
            // El resto de enteros es menor que el divisor.
            Op::Mod | Op::ModPos => ta.min((tb - 1.).max(0.)),
            _ if f.boolean => 1.,
            Op::And if pos2 => ta.min(tb),
            // Sin bits por encima del más alto de los dos.
            Op::Or | Op::Xor if pos2 && ta.max(tb) < 4e15 => ((ta.max(tb) as u64 + 1).next_power_of_two() - 1) as f64,
            _ => f64::INFINITY,
        });
        // NaN (cero por infinito) no es cota de nada.
        if f.top.0.is_nan() {
            f.top = Top::default();
        }
        let op = if op == Op::Mod && int2 && pos2 && matches!(b, V::K(k) if k >= 1.) { Op::ModPos } else { op };
        let d = self.fresh(f);
        self.n.push(Node { op, d, a, b, c: NONE, to: 0, half: false, ks: (0., 0.) });
        self.seen.insert(k, d);
        if op == Op::Sub {
            self.defs.insert(d, (a, b));
        }
        if let Some(u) = self.undo.last_mut() {
            u.push(k);
        }
        V::R(d)
    }
    /// Rama condicional: ejecuta `body` sobre una copia de la pila y mezcla lo que cambie.
    fn branch(&mut self, c: V, neg: bool, body: &[Ps], old: &[V], st: &mut Vec<V>, depth: u32) -> Option<()> {
        let at = self.n.len();
        self.n.push(Node { op: if neg { Op::Else } else { Op::If }, d: u32::MAX, a: c, b: NONE, c: NONE, to: 0, half: false, ks: (0., 0.) });
        self.undo.push(vec![]);
        let mut s = old.to_vec();
        self.block(body, &mut s, depth + 1)?;
        if s.len() != st.len() {
            return None;
        }
        let mut sel = vec![];
        for (i, (new, cur)) in s.iter().zip(st.iter()).enumerate() {
            if new != cur {
                sel.push((i, *new));
            }
        }
        // Las copias van antes del salto; las mezclas, al final de la rama.
        let mut pre = vec![];
        let mut done: Vec<(V, V, V)> = vec![];
        for (i, new) in sel {
            if let Some(x) = done.iter().find(|x| x.0 == st[i] && x.1 == new) {
                st[i] = x.2;
                continue;
            }
            let (fo, fnw) = (self.fact(st[i]), self.fact(new));
            let d = self.fresh(Facts { int: fo.int && fnw.int, pos: fo.pos && fnw.pos, boolean: fo.boolean && fnw.boolean, top: Top(fo.top.0.max(fnw.top.0)) });
            pre.push(Node { op: Op::Copy, d, a: st[i], b: NONE, c: NONE, to: 0, half: false, ks: (0., 0.) });
            self.n.push(Node { op: if neg { Op::SelNot } else { Op::Sel }, d, a: new, b: c, c: NONE, to: 0, half: false, ks: (0., 0.) });
            done.push((st[i], new, V::R(d)));
            st[i] = V::R(d);
        }
        let k = pre.len();
        self.n.splice(at..at, pre);
        let end = self.n.len() as u32;
        // Los saltos interiores se han desplazado con las copias.
        for x in &mut self.n[at + k + 1..] {
            if matches!(x.op, Op::If | Op::Else) {
                x.to += k as u32;
            }
        }
        self.n[at + k].to = end;
        for k in self.undo.pop().unwrap() {
            self.seen.remove(&k);
        }
        Some(())
    }
    fn block(&mut self, code: &[Ps], s: &mut Vec<V>, depth: u32) -> Option<()> {
        if depth > 32 {
            return None;
        }
        for c in code {
            match c {
                Ps::Num(v) => s.push(V::K(*v)),
                Ps::If(b) => match s.pop()? {
                    V::K(k) => {
                        if k != 0. {
                            self.block(b, s, depth + 1)?
                        }
                    }
                    c => {
                        let old = s.clone();
                        self.branch(c, false, b, &old, s, depth)?
                    }
                },
                Ps::IfElse(a, b) => match s.pop()? {
                    V::K(k) => self.block(if k != 0. { a } else { b }, s, depth + 1)?,
                    c => {
                        let old = s.clone();
                        // Las dos ramas dejan la misma altura; la base son ceros si crecen.
                        let h = height(a, old.len())?;
                        if height(b, old.len())? != h {
                            return None;
                        }
                        s.resize(h, V::K(0.));
                        self.branch(c, false, a, &old, s, depth)?;
                        self.branch(c, true, b, &old, s, depth)?;
                    }
                },
                Ps::Op(k) => {
                    let name = PSOPS[*k as usize];
                    let one = |c: &mut Comp, s: &mut Vec<V>, op: Op| -> Option<()> {
                        let a = s.pop()?;
                        let v = c.emit(op, a, NONE);
                        s.push(v);
                        Some(())
                    };
                    let two = |c: &mut Comp, s: &mut Vec<V>, op: Op| -> Option<()> {
                        let b = s.pop()?;
                        let a = s.pop()?;
                        let v = c.emit(op, a, b);
                        s.push(v);
                        Some(())
                    };
                    let konst = |s: &mut Vec<V>| if let V::K(k) = s.pop()? { Some(k as i64) } else { None };
                    match name {
                        b"abs" => one(self, s, Op::Abs)?,
                        b"neg" => one(self, s, Op::Neg)?,
                        b"ceiling" => one(self, s, Op::Ceil)?,
                        b"floor" => one(self, s, Op::Floor)?,
                        b"round" => one(self, s, Op::Round)?,
                        b"truncate" | b"cvi" => one(self, s, Op::Trunc)?,
                        b"cvr" => {}
                        b"sqrt" => one(self, s, Op::Sqrt)?,
                        b"sin" => one(self, s, Op::Sin)?,
                        b"cos" => one(self, s, Op::Cos)?,
                        b"ln" => one(self, s, Op::Ln)?,
                        b"log" => one(self, s, Op::Log)?,
                        b"not" => {
                            let v = *s.last()?;
                            let b = matches!(v, V::R(_)) && self.fact(v).boolean || matches!(v, V::K(k) if k == 0. || k == 1.);
                            one(self, s, if b { Op::NotB } else { Op::NotI })?
                        }
                        b"add" => two(self, s, Op::Add)?,
                        b"sub" => two(self, s, Op::Sub)?,
                        b"mul" => two(self, s, Op::Mul)?,
                        b"div" => two(self, s, Op::Div)?,
                        b"idiv" => two(self, s, Op::Idiv)?,
                        b"mod" => two(self, s, Op::Mod)?,
                        b"atan" => two(self, s, Op::Atan)?,
                        b"exp" => two(self, s, Op::Exp)?,
                        b"eq" => two(self, s, Op::Eq)?,
                        b"ne" => two(self, s, Op::Ne)?,
                        b"gt" => two(self, s, Op::Gt)?,
                        b"ge" => two(self, s, Op::Ge)?,
                        b"lt" => two(self, s, Op::Lt)?,
                        b"le" => two(self, s, Op::Le)?,
                        b"and" => two(self, s, Op::And)?,
                        b"or" => two(self, s, Op::Or)?,
                        b"xor" => two(self, s, Op::Xor)?,
                        b"bitshift" => two(self, s, Op::Shift)?,
                        b"true" => s.push(V::K(1.)),
                        b"false" => s.push(V::K(0.)),
                        b"pop" => {
                            s.pop()?;
                        }
                        b"dup" => s.push(*s.last()?),
                        b"exch" => {
                            let n = s.len();
                            if n < 2 {
                                return None;
                            }
                            s.swap(n - 1, n - 2);
                        }
                        b"copy" => {
                            let n = konst(s)?.max(0) as usize;
                            if n > s.len() || s.len() > 1000 {
                                return None;
                            }
                            s.extend_from_within(s.len() - n..);
                        }
                        b"index" => {
                            let i = konst(s)?.max(0) as usize;
                            let v = *s.get(s.len().checked_sub(i + 1)?)?;
                            s.push(v);
                        }
                        b"roll" => {
                            let j = konst(s)?;
                            let n = konst(s)?.max(0) as usize;
                            let l = s.len();
                            if n > l {
                                return None;
                            }
                            if n > 0 {
                                s[l - n..].rotate_right(j.rem_euclid(n as i64) as usize);
                            }
                        }
                        _ => return None,
                    }
                }
            }
        }
        Some(())
    }
}
/// Altura de la pila tras ejecutar `code` partiendo de `h`, si no depende de los datos.
fn height(code: &[Ps], h: usize) -> Option<usize> {
    let mut h = h as i64;
    let mut last: Option<i64> = None;
    for c in code {
        let mut num = None;
        match c {
            Ps::Num(v) => {
                num = Some(*v as i64);
                h += 1;
            }
            Ps::If(b) => {
                h -= 1;
                if height(b, h.try_into().ok()?)? as i64 != h {
                    return None;
                }
            }
            Ps::IfElse(a, b) => {
                h -= 1;
                let x = height(a, h.try_into().ok()?)?;
                if height(b, h as usize)? != x {
                    return None;
                }
                h = x as i64;
            }
            Ps::Op(k) => {
                h += match PSOPS[*k as usize] {
                    b"add" | b"sub" | b"mul" | b"div" | b"idiv" | b"mod" | b"atan" | b"exp" | b"eq" | b"ne" | b"gt" | b"ge" | b"lt" | b"le" | b"and" | b"or" | b"xor"
                    | b"bitshift" | b"pop" => -1,
                    b"dup" | b"true" | b"false" => 1,
                    b"copy" => last? - 1,
                    b"roll" => -2,
                    _ => 0,
                }
            }
        }
        last = num;
        if h < 0 {
            return None;
        }
    }
    Some(h as usize)
}

impl Program {
    /// `m` entradas y `n` salidas (las últimas de la pila). None si la función no es estática.
    /// `dom`: mínimo y máximo de cada entrada.
    pub fn new(code: &[Ps], m: usize, n: usize, dom: &[f64]) -> Option<Program> {
        let mut c = Comp { n: vec![], facts: vec![Facts::default(); m], seen: HashMap::new(), undo: vec![], alias: HashMap::new(), defs: HashMap::new() };
        for (f, d) in c.facts.iter_mut().zip(dom.chunks_exact(2)) {
            f.pos = d[0] >= 0.;
            f.top = Top(d[0].abs().max(d[1].abs()));
        }
        let mut s: Vec<V> = (0..m).map(|i| V::R(i as Id)).collect();
        c.block(code, &mut s, 0)?;
        if s.len() < n || n == 0 {
            return None;
        }
        let out = s[s.len() - n..].to_vec();
        c.finish(m, &out)
    }
}
impl Comp {
    fn finish(mut self, m: usize, out: &[V]) -> Option<Program> {
        let nv = self.facts.len();
        // Código muerto, de atrás adelante. Un valor con mezclas vive si se usa.
        let mut live = vec![false; nv];
        let mark = |l: &mut Vec<bool>, v: V| if let V::R(i) = v { l[i as usize] = true };
        out.iter().for_each(|v| mark(&mut live, *v));
        let mut keep = vec![false; self.n.len()];
        // Cuántas quedan de cada punto al final: una rama sin nada dentro sobra.
        let mut rest = vec![0u32; self.n.len() + 1];
        for (i, x) in self.n.iter().enumerate().rev() {
            keep[i] = if matches!(x.op, Op::If | Op::Else) { rest[i + 1] > rest[x.to as usize] } else { live[x.d as usize] };
            rest[i] = rest[i + 1] + keep[i] as u32;
            if keep[i] {
                mark(&mut live, x.a);
                mark(&mut live, x.b);
            }
        }
        let mut pos = vec![0u32; self.n.len() + 1];
        for i in 0..self.n.len() {
            pos[i + 1] = pos[i] + keep[i] as u32;
        }
        let mut n: Vec<Node> = vec![];
        for (i, mut x) in std::mem::take(&mut self.n).into_iter().enumerate() {
            if keep[i] {
                x.to = pos[x.to as usize];
                n.push(x);
            }
        }
        // Fusiones de dos instrucciones seguidas cuando el resultado intermedio se usa una vez.
        let mut uses = vec![0u32; nv];
        let cnt = |u: &mut Vec<u32>, v: V| if let V::R(i) = v { u[i as usize] += 1 };
        n.iter().for_each(|x| [x.a, x.b].into_iter().for_each(|v| cnt(&mut uses, v)));
        out.iter().for_each(|v| cnt(&mut uses, *v));
        let mut target = vec![false; n.len() + 1];
        n.iter().filter(|x| matches!(x.op, Op::If | Op::Else)).for_each(|x| target[x.to as usize] = true);
        // Se puede hacer en 32 bits si todo son enteros por debajo de 2^24, resultado incluido.
        let small = |v: V| {
            let f = self.fact(v);
            f.int && f.top.0 < EXACT
        };
        for x in &mut n {
            x.half = match x.op {
                Op::Abs | Op::Neg => small(x.a),
                Op::Add | Op::Sub | Op::Mul => small(x.a) && small(x.b) && small(V::R(x.d)),
                Op::And | Op::Or | Op::Xor => small(x.a) && small(x.b) && small(V::R(x.d)),
                // Margen para que la corrección del cociente también quepa. Con potencias de dos el
                // cociente es exacto y no hace falta.
                Op::ModPos => small(x.a) && matches!(x.b, V::K(k) if k >= 2. && k < EXACT && (k + self.fact(x.a).top.0 < EXACT || (k as u32).is_power_of_two())),
                _ => false,
            };
        }
        let mut gone = vec![false; n.len()];
        let mut def: Vec<u32> = vec![u32::MAX; nv];
        for i in 0..n.len() {
            let (op, a, b, d) = (n[i].op, n[i].a, n[i].b, n[i].d);
            let single = |v: V| if let V::R(r) = v { (uses[r as usize] == 1 && def[r as usize] != u32::MAX).then(|| def[r as usize] as usize) } else { None };
            // El operando tiene que venir del mismo tramo recto.
            let near = |j: usize| i - j < 12 && !target[j + 1..=i].iter().any(|t| *t) && !n[j..i].iter().any(|x| matches!(x.op, Op::If | Op::Else | Op::Sel | Op::SelNot));
            match op {
                Op::Add => {
                    let (ja, jb) = (single(a).filter(|j| n[*j].op == Op::Mul && !gone[*j] && near(*j)), single(b).filter(|j| n[*j].op == Op::Mul && !gone[*j] && near(*j)));
                    if let (Some(p), Some(q)) = (ja, jb) {
                        if n[p].a == n[p].b && n[q].a == n[q].b && !n[i].half {
                            let (x, y) = (n[p].a, n[q].a);
                            (gone[p], gone[q]) = (true, true);
                            (n[i].op, n[i].a, n[i].b) = (Op::Norm, x, y);
                            def[d as usize] = i as u32;
                            continue;
                        }
                    }
                    if let Some((j, o)) = ja.map(|j| (j, b)).or(jb.map(|j| (j, a))) {
                        let (x, y) = (n[j].a, n[j].b);
                        gone[j] = true;
                        n[i].half &= n[j].half;
                        (n[i].op, n[i].a, n[i].b, n[i].c) = (Op::MulAdd, x, y, o);
                    }
                }
                Op::ModPos => {
                    if let Some(j) = single(a).filter(|j| n[*j].op == Op::Add && !gone[*j] && near(*j)) {
                        let (x, y) = (n[j].a, n[j].b);
                        if matches!((x, y), (V::R(_), V::R(_))) {
                            gone[j] = true;
                            n[i].half &= n[j].half;
                            let k = n[i].b;
                            (n[i].op, n[i].a, n[i].b, n[i].c) = (Op::AddMod, x, y, k);
                        }
                    }
                }
                _ => {}
            }
            if !matches!(op, Op::If | Op::Else | Op::Sel | Op::SelNot | Op::Copy) {
                def[d as usize] = i as u32;
            }
        }
        let mut pos = vec![0u32; n.len() + 1];
        for i in 0..n.len() {
            pos[i + 1] = pos[i] + !gone[i] as u32;
        }
        let mut code: Vec<Node> = vec![];
        for (i, mut x) in n.into_iter().enumerate() {
            if !gone[i] {
                x.to = pos[x.to as usize];
                code.push(x);
            }
        }
        let mut out = out.to_vec();
        let code = self.halve(code, &mut out);
        let out = &out[..];
        let nv = self.facts.len();
        // Último uso de cada valor (con mezclas, la última vale como uso).
        let mut end = vec![0u32; nv];
        for (i, x) in code.iter().enumerate() {
            for v in [x.a, x.b, x.c] {
                if let V::R(r) = v {
                    end[r as usize] = i as u32 + 1;
                }
            }
            if matches!(x.op, Op::Sel | Op::SelNot) {
                end[x.d as usize] = i as u32 + 1;
            }
        }
        for v in out {
            if let V::R(r) = v {
                end[*r as usize] = u32::MAX;
            }
        }
        // La copia previa a una rama comparte registro con el valor viejo si este no se usa después
        // de la primera mezcla de esa rama.
        let mut first_sel = vec![u32::MAX; nv];
        for (i, x) in code.iter().enumerate() {
            if matches!(x.op, Op::Sel | Op::SelNot) {
                first_sel[x.d as usize] = i as u32;
            }
        }
        let mut taken = vec![false; nv];
        for x in &code {
            if let (Op::Copy, V::R(o)) = (x.op, x.a) {
                let f = first_sel[x.d as usize];
                if o as usize >= m && !taken[o as usize] && f != u32::MAX && end[o as usize] <= first_run(&code, f) {
                    taken[o as usize] = true;
                    // Siempre a la raíz: miles de ramas seguidas no forman una cadena.
                    let r = self.alias.get(&o).copied().unwrap_or(o);
                    self.alias.insert(x.d, r);
                }
            }
        }
        let root = |al: &HashMap<Id, Id>, mut i: Id| {
            while let Some(j) = al.get(&i) {
                i = *j;
            }
            i
        };
        let mut fin = end.clone();
        for i in (0..nv as u32).rev() {
            let r = root(&self.alias, i);
            fin[r as usize] = fin[r as usize].max(end[i as usize]);
        }
        // Registros por barrido lineal.
        let mut reg = vec![K; nv];
        let mut free: Vec<u16> = vec![];
        let mut top = m as u16;
        let mut dies: Vec<Vec<Id>> = vec![vec![]; code.len() + 1];
        for i in 0..m {
            reg[i] = i as u16;
            if (fin[i] as usize) <= code.len() {
                dies[fin[i] as usize].push(i as Id);
            }
        }
        let mut o = Vec::with_capacity(code.len());
        for (i, x) in code.iter().enumerate() {
            for v in std::mem::take(&mut dies[i]) {
                free.push(reg[v as usize]);
            }
            let r = |v: V| if let V::R(r) = v { reg[root(&self.alias, r) as usize] } else { K };
            let (a, b, c) = (r(x.a), r(x.b), r(x.c));
            let kv = |v: V| if let V::K(k) = v { k } else { 0. };
            let mut d = 0;
            if !matches!(x.op, Op::If | Op::Else) {
                let v = root(&self.alias, x.d) as usize;
                if reg[v] == K {
                    // El destino no pisa a los operandos: se liberan en la instrucción siguiente.
                    reg[v] = free.pop().unwrap_or_else(|| {
                        top += 1;
                        top - 1
                    });
                    if top > 4000 {
                        return None;
                    }
                    let e = fin[v].max(i as u32 + 1);
                    if (e as usize) <= code.len() {
                        dies[e as usize].push(v as Id);
                    }
                }
                d = reg[v];
                if x.op == Op::Copy && a == d {
                    // Copia innecesaria: se queda como marca para no mover los saltos.
                    o.push(Ins { op: Op::Copy, d, a, b: K, c: K, to: 0, k: 0., k2: 0., k3: 0., half: false });
                    continue;
                }
            }
            let (mut k, mut k2) = (if a == K { kv(x.a) } else { kv(x.b) }, kv(x.c));
            if matches!(x.op, Op::ModPos | Op::Mod) && b == K {
                k = kv(x.b);
                k2 = 1. / k;
            }
            if x.op == Op::AddMod {
                k = kv(x.c);
                k2 = 1. / k;
            }
            if x.op == Op::MulAdd && a == K && b == K {
                return None;
            }
            if matches!(x.op, Op::PolyMod | Op::PolyXor) {
                k2 = x.ks.0;
            }
            o.push(Ins { op: x.op, d, a, b, c, to: x.to, k, k2, k3: x.ks.1, half: x.half });
        }
        let out = out.iter().map(|v| match v {
            V::K(k) => (K, *k),
            V::R(r) => (reg[root(&self.alias, *r) as usize], 0.),
        }).collect();
        // Quitar las copias sobre sí mismas y recolocar los saltos.
        let mut pos = vec![0u32; o.len() + 1];
        for (i, x) in o.iter().enumerate() {
            pos[i + 1] = pos[i] + !(x.op == Op::Copy && x.a == x.d) as u32;
        }
        let code = o.into_iter().filter(|x| !(x.op == Op::Copy && x.a == x.d)).map(|mut x| {
            x.to = pos[x.to as usize];
            x
        }).collect();
        Some(Program { code, regs: top as usize, ins: m, out })
    }
}
impl Comp {
    /// Coloca las conversiones entre 64 y 32 bits, si compensan, y junta producto, sumas y módulo.
    fn halve(&mut self, code: Vec<Node>, out: &mut [V]) -> Vec<Node> {
        let mut is_half = vec![false; self.facts.len()];
        code.iter().filter(|x| x.half).for_each(|x| is_half[x.d as usize] = true);
        let mut target = vec![false; code.len() + 1];
        code.iter().filter(|x| matches!(x.op, Op::If | Op::Else)).for_each(|x| target[x.to as usize] = true);
        let total = code.iter().filter(|x| x.half).count();
        let mut made = 0;
        let mut o: Vec<Node> = Vec::with_capacity(code.len() + 16);
        let mut pos = vec![0u32; code.len() + 1];
        // Conversión ya hecha de cada valor, válida en el tramo recto actual.
        let mut conv: HashMap<Id, Id> = HashMap::new();
        let plain: Vec<(Op, Id, V, V, V, u32)> = code.iter().map(|x| (x.op, x.d, x.a, x.b, x.c, x.to)).collect();
        for (i, mut x) in code.into_iter().enumerate() {
            if target[i] || matches!(x.op, Op::If | Op::Else) {
                conv.clear();
            }
            pos[i] = o.len() as u32;
            for v in [&mut x.a, &mut x.b, &mut x.c] {
                if let V::R(r) = *v {
                    if is_half[r as usize] != x.half {
                        let d = *conv.entry(r).or_insert_with(|| {
                            self.facts.push(self.facts[r as usize]);
                            let d = self.facts.len() as Id - 1;
                            o.push(Node { op: if x.half { Op::Narrow } else { Op::Widen }, d, a: V::R(r), b: NONE, c: NONE, to: 0, half: false, ks: (0., 0.) });
                            made += 1;
                            d
                        });
                        *v = V::R(d);
                    }
                }
            }
            // Una mezcla cambia el registro: su conversión anterior ya no vale.
            if matches!(x.op, Op::Sel | Op::SelNot | Op::Copy) {
                conv.remove(&x.d);
            }
            o.push(x);
        }
        pos[plain.len()] = o.len() as u32;
        // Las salidas se leen en 64 bits.
        let wide: Vec<V> = out
            .iter()
            .map(|v| match *v {
                V::R(r) if is_half[r as usize] => {
                    self.facts.push(self.facts[r as usize]);
                    let d = self.facts.len() as Id - 1;
                    o.push(Node { op: Op::Widen, d, a: V::R(r), b: NONE, c: NONE, to: 0, half: false, ks: (0., 0.) });
                    made += 1;
                    V::R(d)
                }
                v => v,
            })
            .collect();
        if total == 0 || total < made * 3 {
            return plain.into_iter().map(|(op, d, a, b, c, to)| Node { op, d, a, b, c, to, half: false, ks: (0., 0.) }).collect();
        }
        out.copy_from_slice(&wide);
        o.iter_mut().filter(|x| matches!(x.op, Op::If | Op::Else)).for_each(|x| x.to = pos[x.to as usize]);
        self.poly(o)
    }
    /// a·b + k seguido de (· + c) mod p, de un solo uso: una instrucción.
    fn poly(&self, mut o: Vec<Node>) -> Vec<Node> {
        if o.iter().any(|x| matches!(x.op, Op::If | Op::Else)) {
            return o;
        }
        let mut uses = vec![0u32; self.facts.len()];
        o.iter().flat_map(|x| [x.a, x.b, x.c]).for_each(|v| if let V::R(r) = v { uses[r as usize] += 1 });
        let mut keep = vec![true; o.len()];
        for i in 1..o.len() {
            let (p, x) = (&o[i - 1], &o[i]);
            if x.op != Op::AddMod || !x.half || p.op != Op::MulAdd || !p.half || uses[p.d as usize] != 1 {
                continue;
            }
            let c = if x.a == V::R(p.d) { x.b } else if x.b == V::R(p.d) { x.a } else { continue };
            let (V::K(k), V::K(m)) = (p.c, x.c) else { continue };
            let (a, b) = if matches!(p.a, V::K(_)) { (p.b, p.a) } else { (p.a, p.b) };
            keep[i - 1] = false;
            let x = &mut o[i];
            (x.op, x.a, x.b, x.c, x.ks) = (Op::PolyMod, a, b, c, (k, m));
        }
        // Lo mismo con xor en lugar de la suma.
        for i in 2..o.len() {
            let (p, q, x) = (&o[i - 2], &o[i - 1], &o[i]);
            if !keep[i - 2] || !keep[i - 1] || ![p, q, x].iter().all(|x| x.half) || (p.op, q.op, x.op) != (Op::MulAdd, Op::Xor, Op::ModPos) || x.a != V::R(q.d) || uses[p.d as usize] != 1 || uses[q.d as usize] != 1 {
                continue;
            }
            let c = if q.a == V::R(p.d) { q.b } else if q.b == V::R(p.d) { q.a } else { continue };
            let (V::K(k), V::K(m)) = (p.c, x.b) else { continue };
            if !matches!(c, V::R(_)) || c == V::R(p.d) || !(self.fact(c).top.0 < LOW23 as f64) || !(m < LOW23 as f64) || !(m as u32).is_power_of_two() {
                continue;
            }
            let (a, b) = if matches!(p.a, V::K(_)) { (p.b, p.a) } else { (p.a, p.b) };
            (keep[i - 2], keep[i - 1]) = (false, false);
            let x = &mut o[i];
            (x.op, x.a, x.b, x.c, x.ks) = (Op::PolyXor, a, b, c, (k, m));
        }
        let mut k = keep.into_iter();
        o.retain(|_| k.next().unwrap());
        o
    }
}
/// Primera mezcla del grupo contiguo al que pertenece la mezcla `i`.
fn first_run(code: &[Node], i: u32) -> u32 {
    let mut i = i as usize;
    while i > 0 && matches!(code[i - 1].op, Op::Sel | Op::SelNot) {
        i -= 1;
    }
    i as u32
}

// ---------- Evaluación ----------
pub struct Regs(Vec<Lane>);
impl Program {
    pub fn regs(&self) -> Regs {
        Regs(vec![Lane([0.; N]); self.regs.max(self.ins) + 1])
    }
    pub fn len(&self) -> usize {
        self.code.len()
    }
    pub fn is_empty(&self) -> bool {
        self.code.is_empty()
    }
    pub fn input<'a>(&self, r: &'a mut Regs, i: usize) -> &'a mut Lane {
        &mut r.0[i]
    }
    pub fn output(&self, r: &Regs, i: usize, lane: usize) -> f64 {
        let (g, k) = self.out[i];
        if g == K { k } else { r.0[g as usize][lane] }
    }
    pub fn run(&self, r: &mut Regs) {
        #[cfg(target_arch = "x86_64")]
        if std::arch::is_x86_feature_detected!("avx2") {
            // Seguro: se acaba de comprobar que la CPU tiene AVX2.
            return unsafe { self.run_avx2(r) };
        }
        self.run_in(r)
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx2")]
    unsafe fn run_avx2(&self, r: &mut Regs) {
        self.run_in(r)
    }
    #[inline(always)]
    fn run_in(&self, r: &mut Regs) {
        let r = &mut r.0[..];
        let mut pc = 0;
        while pc < self.code.len() {
            let x = &self.code[pc];
            pc += 1;
            if x.half {
                half(r, x);
                continue;
            }
            macro_rules! un {
                ($f:expr) => {{
                    let (a, d) = two(r, x.a, x.d);
                    for i in 0..N {
                        d[i] = $f(a[i]);
                    }
                }};
            }
            macro_rules! bin {
                ($f:expr) => {{
                    if x.b == K {
                        let k = x.k;
                        let (a, d) = two(r, x.a, x.d);
                        for i in 0..N {
                            d[i] = $f(a[i], k);
                        }
                    } else if x.a == K {
                        let k = x.k;
                        let (b, d) = two(r, x.b, x.d);
                        for i in 0..N {
                            d[i] = $f(k, b[i]);
                        }
                    } else {
                        let (a, b, d) = three(r, x.a, x.b, x.d);
                        for i in 0..N {
                            d[i] = $f(a[i], b[i]);
                        }
                    }
                }};
            }
            match x.op {
                Op::Add => bin!(|a: f64, b: f64| a + b),
                Op::Sub => bin!(|a: f64, b: f64| a - b),
                Op::Mul => bin!(|a: f64, b: f64| a * b),
                Op::Norm => bin!(|a: f64, b: f64| a * a + b * b),
                Op::Lt => bin!(|a: f64, b: f64| if a < b { 1. } else { 0. }),
                Op::Le => bin!(|a: f64, b: f64| if a <= b { 1. } else { 0. }),
                Op::Eq => bin!(|a: f64, b: f64| if a == b { 1. } else { 0. }),
                Op::Ne => bin!(|a: f64, b: f64| if a != b { 1. } else { 0. }),
                Op::Div => bin!(|a: f64, b: f64| if b != 0. { a / b } else { 0. }),
                Op::MulAdd => {
                    if x.c == K {
                        let c = x.k2;
                        bin!(|a: f64, b: f64| a * b + c);
                    } else {
                        assert!(x.c != x.d && (x.c as usize) < r.len());
                        // Seguro: registro válido y distinto del destino.
                        let c = unsafe { &*r.as_ptr().add(x.c as usize) };
                        muladd(r, x, c);
                    }
                }
                Op::AddMod => {
                    let (k, q) = (x.k, x.k2);
                    let (a, b, d) = three(r, x.a, x.b, x.d);
                    for i in 0..N {
                        d[i] = mod_pos(a[i] + b[i], k, q);
                    }
                }
                // Con signo: el resto lleva el del dividendo.
                Op::Mod => bin!(|a: f64, b: f64| {
                    let (a, b) = (a.trunc(), b.trunc().abs());
                    let r = a.abs() - (a.abs() / b).trunc() * b;
                    if b == 0. { 0. } else { r.copysign(a) }
                }),
                Op::ModPos => {
                    let (k, q) = (x.k, x.k2);
                    let (a, d) = two(r, x.a, x.d);
                    for i in 0..N {
                        d[i] = mod_pos(a[i], k, q);
                    }
                }
                Op::Narrow => {
                    let (a, d) = two(r, x.a, x.d);
                    let d = d.small_mut();
                    for i in 0..N {
                        d[i] = a[i] as f32;
                    }
                }
                Op::Widen => {
                    let (a, d) = two(r, x.a, x.d);
                    let a = a.small();
                    for i in 0..N {
                        d[i] = a[i] as f64;
                    }
                }
                Op::Copy => {
                    r[x.d as usize] = if x.a == K { Lane([x.k; N]) } else { r[x.a as usize] };
                }
                Op::Neg => un!(|a: f64| -a),
                Op::Abs => un!(|a: f64| a.abs()),
                Op::Trunc => un!(|a: f64| a.trunc()),
                Op::Floor => un!(|a: f64| a.floor()),
                Op::Ceil => un!(|a: f64| a.ceil()),
                Op::Round => un!(|a: f64| (a + 0.5).floor()),
                Op::Sqrt => un!(|a: f64| a.max(0.).sqrt()),
                Op::Sin => un!(|a: f64| sin_deg(a, false)),
                Op::Cos => un!(|a: f64| sin_deg(a, true)),
                Op::NotB => un!(|a: f64| if a == 0. { 1. } else { 0. }),
                Op::If | Op::Else => {
                    let a = &r[x.a as usize];
                    let n = a.iter().map(|v| if *v != 0. { 1u32 } else { 0 }).sum::<u32>();
                    if (x.op == Op::If && n == 0) || (x.op == Op::Else && n == N as u32) {
                        pc = x.to as usize;
                    }
                }
                Op::Sel | Op::SelNot => {
                    let not = x.op == Op::SelNot;
                    if x.a == K {
                        let (c, d) = two(r, x.b, x.d);
                        for i in 0..N {
                            d[i] = if (c[i] != 0.) != not { x.k } else { d[i] };
                        }
                    } else {
                        let (a, c, d) = three(r, x.a, x.b, x.d);
                        if not {
                            for i in 0..N {
                                d[i] = if c[i] != 0. { d[i] } else { a[i] };
                            }
                        } else {
                            for i in 0..N {
                                d[i] = if c[i] != 0. { a[i] } else { d[i] };
                            }
                        }
                    }
                }
                op => bin!(|a: f64, b: f64| scalar(op, a, b)),
            }
        }
    }
}
#[inline(always)]
fn muladd(r: &mut [Lane], x: &Ins, c: &Lane) {
    let k = x.k;
    if x.b == K {
        let (a, d) = two(r, x.a, x.d);
        for i in 0..N {
            d[i] = a[i] * k + c[i];
        }
    } else if x.a == K {
        let (b, d) = two(r, x.b, x.d);
        for i in 0..N {
            d[i] = b[i] * k + c[i];
        }
    } else {
        let (a, b, d) = three(r, x.a, x.b, x.d);
        for i in 0..N {
            d[i] = a[i] * b[i] + c[i];
        }
    }
}
/// Instrucciones en 32 bits. Todos los valores son enteros exactos por debajo de 2^24.
#[inline(always)]
fn half(r: &mut [Lane], x: &Ins) {
    macro_rules! bin {
        ($f:expr) => {{
            if x.b == K || x.a == K {
                let k = x.k as f32;
                let (a, d) = two(r, if x.b == K { x.a } else { x.b }, x.d);
                let (a, d) = (a.small(), d.small_mut());
                if x.b == K {
                    for i in 0..N {
                        d[i] = $f(a[i], k);
                    }
                } else {
                    for i in 0..N {
                        d[i] = $f(k, a[i]);
                    }
                }
            } else {
                let (a, b, d) = three(r, x.a, x.b, x.d);
                let (a, b, d) = (a.small(), b.small(), d.small_mut());
                for i in 0..N {
                    d[i] = $f(a[i], b[i]);
                }
            }
        }};
    }
    match x.op {
        Op::Add => bin!(|a: f32, b: f32| a + b),
        Op::Sub => bin!(|a: f32, b: f32| a - b),
        Op::Mul => bin!(|a: f32, b: f32| a * b),
        // Caben de sobra en 32 bits, también los negativos.
        Op::And => bin!(|a: f32, b: f32| (a as i32 & b as i32) as f32),
        Op::Or => bin!(|a: f32, b: f32| (a as i32 | b as i32) as f32),
        Op::Xor => bin!(|a: f32, b: f32| (a as i32 ^ b as i32) as f32),
        Op::Abs | Op::Neg => {
            let (a, d) = two(r, x.a, x.d);
            let (a, d) = (a.small(), d.small_mut());
            for i in 0..N {
                d[i] = if x.op == Op::Abs { a[i].abs() } else { -a[i] };
            }
        }
        Op::ModPos => {
            let (k, q) = (x.k as f32, 1. / x.k as f32);
            let (a, d) = two(r, x.a, x.d);
            let (a, d) = (a.small(), d.small_mut());
            for i in 0..N {
                d[i] = mod_small(a[i], k, q);
            }
        }
        Op::AddMod => {
            let (k, q) = (x.k as f32, 1. / x.k as f32);
            let (a, b, d) = three(r, x.a, x.b, x.d);
            let (a, b, d) = (a.small(), b.small(), d.small_mut());
            for i in 0..N {
                d[i] = mod_small(a[i] + b[i], k, q);
            }
        }
        Op::MulAdd if x.c == K => {
            let c = x.k2 as f32;
            bin!(|a: f32, b: f32| a * b + c)
        }
        Op::MulAdd | Op::PolyMod => {
            assert!(x.c != x.d && (x.c as usize) < r.len());
            // Seguro: registro válido y distinto del destino.
            let c = unsafe { &*r.as_ptr().add(x.c as usize) }.small();
            let (e, m) = if x.op == Op::PolyMod { (x.k2 as f32, x.k3 as f32) } else { (0., 0.) };
            let q = 1. / m;
            let poly = x.op == Op::PolyMod;
            if x.b == K || x.a == K {
                let k = x.k as f32;
                let (a, d) = two(r, if x.b == K { x.a } else { x.b }, x.d);
                let (a, d) = (a.small(), d.small_mut());
                if poly {
                    for i in 0..N {
                        d[i] = mod_small(a[i] * k + e + c[i], m, q);
                    }
                } else {
                    for i in 0..N {
                        d[i] = a[i] * k + c[i];
                    }
                }
            } else {
                let (a, b, d) = three(r, x.a, x.b, x.d);
                let (a, b, d) = (a.small(), b.small(), d.small_mut());
                if poly {
                    for i in 0..N {
                        d[i] = mod_small(a[i] * b[i] + e + c[i], m, q);
                    }
                } else {
                    for i in 0..N {
                        d[i] = a[i] * b[i] + c[i];
                    }
                }
            }
        }
        Op::PolyXor => {
            assert!(x.c != x.d && (x.c as usize) < r.len());
            // Seguro: registro válido y distinto del destino.
            let c = unsafe { &*r.as_ptr().add(x.c as usize) }.small();
            let (e, m) = (x.k2 as f32, x.k3 as f32);
            let (q, low) = (1. / m, m as u32 - 1);
            if x.b == K || x.a == K {
                let k = x.k as f32;
                let (a, d) = two(r, if x.b == K { x.a } else { x.b }, x.d);
                let (a, d) = (a.small(), d.small_mut());
                for i in 0..N {
                    d[i] = xor_low(a[i] * k + e, c[i], m, q, low);
                }
            } else {
                let (a, b, d) = three(r, x.a, x.b, x.d);
                let (a, b, d) = (a.small(), b.small(), d.small_mut());
                for i in 0..N {
                    d[i] = xor_low(a[i] * b[i] + e, c[i], m, q, low);
                }
            }
        }
        _ => unreachable!("operación sin versión de 32 bits"),
    }
}
/// 2^23: sumado a un entero menor, sus bits quedan tal cual en la mantisa.
const LOW23: f32 = 8_388_608.;
/// (a xor c) mod m, con m = low + 1 potencia de dos, c < 2^23 y a < 2^24.
#[inline(always)]
fn xor_low(a: f32, c: f32, m: f32, inv: f32, low: u32) -> f32 {
    // Con potencias de dos el cociente y el resto son exactos.
    let a = a - (a * inv).trunc() * m;
    let b = ((a + LOW23).to_bits() ^ (c + LOW23).to_bits()) & low;
    f32::from_bits(b | LOW23.to_bits()) - LOW23
}
/// Como `mod_pos`, con a + k < 2^24: el cociente falla en una unidad como mucho.
#[inline(always)]
fn mod_small(a: f32, k: f32, inv: f32) -> f32 {
    let q = (a * inv).trunc();
    let r = a - q * k;
    let r = if r < 0. { r + k } else { r };
    if r >= k { r - k } else { r }
}
/// Resto de enteros no negativos con el inverso ya calculado y corrección de una unidad.
#[inline(always)]
fn mod_pos(a: f64, k: f64, inv: f64) -> f64 {
    let q = (a * inv).trunc();
    let r = a - q * k;
    let r = if r < 0. { r + k } else { r };
    if r >= k { r - k } else { r }
}
/// Registros de operando y destino. El destino puede coincidir con el operando.
#[inline(always)]
fn two(r: &mut [Lane], a: u16, d: u16) -> (&Lane, &mut Lane) {
    let (a, d) = (a as usize, d as usize);
    assert!(a != d);
    if a < d {
        let (x, y) = r.split_at_mut(d);
        (&x[a], &mut y[0])
    } else {
        let (x, y) = r.split_at_mut(a);
        (&y[0], &mut x[d])
    }
}
#[inline(always)]
fn three(r: &mut [Lane], a: u16, b: u16, d: u16) -> (&Lane, &Lane, &mut Lane) {
    let (a, b, d) = (a as usize, b as usize, d as usize);
    assert!(a != d && b != d && a < r.len() && b < r.len() && d < r.len());
    // Seguro: índices comprobados y el destino es distinto de los dos operandos.
    unsafe {
        let p = r.as_mut_ptr();
        (&*p.add(a), &*p.add(b), &mut *p.add(d))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Func;
    /// Compara el código compilado con el intérprete, punto a punto.
    fn same(src: &str, m: usize, n: usize) {
        same_in(src, m, n, &[]);
    }
    /// Con dominio declarado; devuelve cuántas instrucciones van en 32 bits.
    fn same_in(src: &str, m: usize, n: usize, dom: &[f64]) -> usize {
        let code = Func::parse_ps(src.as_bytes()).expect("sintaxis");
        let p = Program::new(&code, m, n, dom).unwrap_or_else(|| panic!("no compila: {src}"));
        let mut r = p.regs();
        let mut seed = 12345u64;
        for _ in 0..4 {
            let mut inp = vec![vec![0.; m]; N];
            for (l, v) in inp.iter_mut().enumerate() {
                for (i, x) in v.iter_mut().enumerate() {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    let u = (seed >> 33) % 2001;
                    *x = match dom.get(i * 2..i * 2 + 2) {
                        Some(d) => d[0] + (d[1] - d[0]) * u as f64 / 2000.,
                        None => u as f64 / 500. - 2.,
                    };
                    p.input(&mut r, i)[l] = *x;
                }
            }
            p.run(&mut r);
            for (l, v) in inp.iter().enumerate() {
                let mut s = v.clone();
                crate::color::run_ps(&code, &mut s);
                let s = &s[s.len() - n..];
                for (i, e) in s.iter().enumerate() {
                    let g = p.output(&r, i, l);
                    assert!((g - e).abs() <= 1e-9 * e.abs().max(1.), "{src} en {v:?}: salida {i}, {g} y no {e}");
                }
            }
        }
        p.code.iter().filter(|x| x.half).count()
    }
    #[test]
    fn enteros_en_32_bits() {
        let mut s = 7u64;
        let mut rnd = |n: u64| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        // Cadenas modulares al azar, con módulos hasta el límite de lo exacto y pasado el límite.
        for top in [10, 300, 4000, 4095, 5000, 60000] {
            for _ in 0..30 {
                let m = 2 + rnd(top);
                let mut p = String::from("{ cvi exch cvi exch ");
                for _ in 0..40 {
                    match rnd(4) {
                        0 => p.push_str(&format!("dup {} mul {} add 3 -1 roll add {m} mod ", rnd(m), rnd(m))),
                        1 => p.push_str(&format!("dup dup mul {} add 3 -1 roll add {m} mod ", rnd(m))),
                        2 => p.push_str(&format!("exch {} add {m} mod ", rnd(m))),
                        _ => p.push_str("2 copy sub abs 3 1 roll pop exch "),
                    }
                }
                p.push('}');
                let n = same_in(&p, 2, 2, &[0., 1000., 0., 1000.]);
                assert!(n > 0 || m > 4000, "sin instrucciones de 32 bits: {p}");
            }
        }
        // Un dominio que no cabe no se estrecha.
        assert_eq!(same_in("{ cvi exch cvi 3 mul exch 5 mul add 7 mul 9 add 11 mul 2 div }", 2, 1, &[0., 1e8, 0., 1e8]), 0);
        // Operaciones de bits, solas y mezcladas con restos entre potencias de dos y otros módulos.
        for _ in 0..200 {
            let mut p = String::from("{ cvi exch cvi exch ");
            for _ in 0..30 {
                let (k, c, m) = (rnd(4096), rnd(4096), 1u64 << (1 + rnd(12)));
                let mix = ["add", "xor", "or", "and"][rnd(4) as usize];
                let cut = if rnd(2) == 0 { format!("{m} mod") } else { format!("{} and", m - 1) };
                match rnd(4) {
                    0 => p.push_str(&format!("dup dup mul {k} add 3 -1 roll {mix} {cut} ")),
                    1 => p.push_str(&format!("dup {c} mul {k} add 3 -1 roll {mix} {cut} ")),
                    2 => p.push_str(&format!("exch {c} {mix} {} mod ", 2 + k)),
                    _ => p.push_str("2 copy sub abs 3 1 roll pop exch "),
                }
            }
            p.push('}');
            assert!(same_in(&p, 2, 2, &[0., 1000., 0., 1000.]) > 0, "sin instrucciones de 32 bits: {p}");
            same_in(&p, 2, 2, &[-3e6, 3e6, -3e6, 3e6]);
        }
        for m in ["4095 and", "4094 and", "1 and", "0 and", "-1 and", "xor", "or", "and", "1000 xor"] {
            same_in(&format!("{{ cvi exch cvi 3 mul 2 copy {m} }}"), 2, 1, &[-1000., 1000., -1000., 1000.]);
            same_in(&format!("{{ cvi exch cvi 3 mul 2 copy {m} }}"), 2, 1, &[0., 5e6, 0., 5e6]);
        }
        // Negativos: el resto conserva el signo y no entra por el camino de los positivos.
        same_in("{ cvi 7 mul 3 sub 13 mod exch cvi 5 mul 1 add 17 mod }", 2, 2, &[-1000., 1000., -1000., 1000.]);
    }
    #[test]
    fn igual_que_el_interprete() {
        same("{ add }", 2, 1);
        same("{ 2 copy mul 3 1 roll sub dup mul }", 2, 2);
        same("{ 2 copy gt { exch } if }", 2, 2);
        same("{ 2 copy gt { exch } { 1 add } ifelse sub }", 2, 1);
        same("{ dup 0 lt { neg dup 1 gt { 2 mul } { 3 sub } ifelse } if exch dup 0.5 gt { pop 7 } if }", 2, 2);
        same("{ 100 mul cvi exch 100 mul cvi 2 copy mod 3 1 roll idiv }", 2, 2);
        same("{ 100 mul abs cvi exch 100 mul abs cvi dup mul 17 add add 13 mod }", 2, 1);
        same("{ dup dup dup dup 0 gt { pop 5 } if 4 1 roll 1 gt { exch } if }", 2, 4);
        same("{ 1000 mul sin exch 90 mul cos }", 2, 2);
        same("{ dup 0 gt { pop true } { 1 lt } ifelse { 3 } { 4 } ifelse }", 2, 2);
        same("{ dup 1 gt { dup mul exch dup 0 lt { neg } if exch } if 2 copy eq not { exch sub 1 } if }", 2, 2);
        same("{ 0 0 0 2 copy dup mul exch dup mul add 4 lt { 2 copy mul 2 mul 3 1 roll dup mul exch dup mul exch sub 4 index add exch 3 index add 3 2 roll 1 add 3 1 roll } if 2 copy dup mul exch dup mul add 4 lt { 2 copy mul dup add 3 1 roll dup mul exch dup mul sub neg 4 index add exch 3 index add 3 2 roll -1 sub 3 1 roll } if }", 2, 5);
        same("{ 3 mod exch 2 bitshift 5 and }", 2, 2);
    }
    #[test]
    fn programas_al_azar() {
        let mut s = 99u64;
        let mut rnd = |n: u64| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        const T: [&str; 22] = [
            "dup", "exch", "add", "sub", "mul", "2 copy", "3 1 roll", "3 -1 roll", "1 index", "neg", "abs", "0.5 add", "2 mul", "floor", "pop dup", "2 copy lt { exch } if",
            "dup 0 gt { 1 sub } { 1 add } ifelse", "2 copy gt { add dup } if", "dup 1 lt { pop 2 } if", "3 copy pop lt { 3 1 roll } if", "sin", "2 index",
        ];
        for _ in 0..400 {
            let mut p = String::from("{ dup 2 index 3 copy ");
            for _ in 0..3 + rnd(24) {
                p.push_str(T[rnd(22) as usize]);
                p.push(' ');
            }
            p.push('}');
            let code = Func::parse_ps(p.as_bytes()).unwrap();
            // Solo valen los que no vacían la pila.
            if let Some(h) = height(&code, 2).filter(|h| *h >= 2) {
                if Program::new(&code, 2, h.min(4), &[]).is_some() {
                    same(&p, 2, h.min(4));
                }
            }
        }
    }
}
#[cfg(test)]
mod medida {
    use super::*;
    #[test]
    #[ignore]
    fn ritmo() {
        let f = std::env::var("PS").unwrap();
        let t = std::time::Instant::now();
        let code = crate::color::Func::parse_ps(&std::fs::read(f).unwrap()).unwrap();
        let t1 = t.elapsed();
        let p = Program::new(&code, 2, 3, &if std::env::var("POS").is_ok() { [0., 1000., 0., 1000.] } else { [-1e9, 1e9, -1e9, 1e9] }).unwrap();
        println!("leer {t1:?}, compilar {:?}, {} instrucciones, {} registros", t.elapsed() - t1, p.len(), p.regs);
        let mut h: HashMap<String, usize> = HashMap::new();
        p.code.iter().for_each(|x| *h.entry(format!("{:?}{}{}{}", x.op, if x.a == K { "k" } else { "" }, if x.b == K { "k" } else { "" }, if x.c == K { "k" } else { "" })).or_default() += 1);
        let mut h: Vec<_> = h.into_iter().collect();
        h.sort_by_key(|x| std::cmp::Reverse(x.1));
        println!("{h:?}");
        for x in &p.code[p.len() / 2..p.len() / 2 + 34] {
            println!("{x:?}");
        }
        let mut r = p.regs();
        for x in [-0.1, -2.] {
            p.input(&mut r, 0).fill(x);
            p.input(&mut r, 1).fill(0.1);
            let t = std::time::Instant::now();
            for _ in 0..20 {
                p.run(&mut r);
            }
            println!("lote {:?}", t.elapsed() / 20);
        }
    }
}
