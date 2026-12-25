//! Contenido de una página pesada en cadena: un hilo lo descomprime, otro lo parte por donde no
//! corta nada, unos cuantos separan cada pieza en órdenes y operandos, y varios lectores (uno por
//! franja) las consumen por orden según llegan. Nada se lee dos veces y solo se retienen los trozos
//! que a algún lector le quedan por ver.
//!
//! De paso se anota qué ocupa cada relleno y dónde empieza cada renglón suelto: a quien no le toquen
//! se los salta enteros.
use crate::doc::Doc;
use crate::obj::{is_reg, Lexer, Obj};
use crate::raster::{Path, Seg};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

/// Trozos que el productor puede adelantarse a los lectores.
const AHEAD: usize = 32;
/// Órdenes y operandos por trozo.
const TOKENS: usize = 1 << 16;
/// Texto que se acumula antes de separar.
const TEXT: usize = 1 << 19;

// Cada elemento ocupa 8 bytes. Un número con decimales va tal cual; lo demás usa los patrones de
// "no es un número", que el lector de números nunca produce.
const OP: u64 = 0xfffc;
const INT: u64 = 0xfffd;
const MOVE: u32 = b'm' as u32;
const LINE: u32 = b'l' as u32;
const CURVE: u32 = b'c' as u32;
const CURVE_V: u32 = b'v' as u32;
const CURVE_Y: u32 = b'y' as u32;
const CLOSE: u32 = b'h' as u32;
const RECT: u32 = b'r' as u32 | (b'e' as u32) << 8;
/// Cadena, nombre, lista…: posición en `rest`, donde se guarda su texto.
const REST: u64 = 0xfffe;
/// Cadena ya descifrada: posición en `rest` de su longitud (cuatro bytes) y su contenido.
const STR: u64 = 0xffff;
const LOW: u64 = (1 << 48) - 1;

/// Algo que se puede saltar entero si cae fuera de la vista.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mark {
    /// Un trazado que solo se rellena, con su caja en espacio de usuario.
    Fill([f64; 4]),
    /// Un subtrazado cerrado de un trazado con muchos: su caja y su longitud, en espacio de usuario.
    Sub([f64; 4], f64),
    /// Colocar el renglón con esta matriz (o, si es relativo, con este desplazamiento) y mostrar un
    /// solo texto antes de cerrar el objeto de texto. Al final, los bytes del texto y lo que suman
    /// sus ajustes, en milésimas.
    Show([f64; 6], bool, [f64; 2]),
    /// Tandas de lo anterior, para no mirarlo de uno en uno. De rellenos, con los colores de en medio:
    /// solo su caja.
    Fills([f64; 4]),
    /// De subtrazados seguidos: su caja y su longitud.
    Subs([f64; 4], f64),
    /// De renglones, cada uno en su objeto de texto y todos con el tipo de letra que ya está puesto.
    Shows(Lines),
}
/// Lo que abarca una tanda de renglones, en espacio de usuario y sin contar el tipo de letra.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lines {
    /// Caja de los puntos donde empiezan.
    pub b: [f64; 4],
    /// El cuerpo más grande.
    pub em: f64,
    /// Lo más que pueden medir a lo largo, por anchura de letra, por ajustes y por espaciado.
    pub run: [f64; 3],
    /// Alguno va inclinado.
    pub turned: bool,
    /// Los cuerpos van en estas medidas; si no, falta multiplicar por el que esté puesto.
    pub sized: bool,
}
struct Entry {
    from: usize,
    to: usize,
    /// Marca que toca tras saltarse esta.
    next: usize,
    m: Mark,
}
#[derive(Default)]
struct Chunk {
    t: Vec<u64>,
    rest: Vec<u8>,
    /// Por orden; una tanda va delante de lo que lleva dentro.
    marks: Vec<Entry>,
}
fn join(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}
const NOWHERE: [f64; 4] = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
/// Marcas por tanda: menos de las primeras no compensan.
const GROUP: (usize, usize) = (4, 64);
/// Cuánto cambia el color de relleno una serie de órdenes: nada, los valores o todo.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Tint {
    Same,
    Values,
    All,
}
/// Tanda en curso. `all` abarca todo lo añadido; `good`, hasta el último sitio donde se puede cortar.
struct Group<T> {
    from: usize,
    end: usize,
    all: (usize, T),
    good: (usize, usize, T),
}
impl<T: Copy> Group<T> {
    fn new(from: usize, end: usize, t: T) -> Self {
        Group { from, end, all: (1, t), good: (0, from, t) }
    }
    fn add(&mut self, end: usize, t: T) {
        (self.end, self.all) = (end, (self.all.0 + 1, t));
    }
}
struct Sub {
    at: usize,
    b: [f64; 4],
    len: f64,
    start: (f64, f64),
    p: (f64, f64),
    closed: bool,
}
impl Sub {
    /// Añade un tramo con estos puntos. Una curva cuenta entre su cuerda y su polígono de control.
    fn add(&mut self, q: &[f64]) {
        let far = |a: (f64, f64), b: (f64, f64)| ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        let (from, mut t) = (self.p, 0.);
        for q in q.chunks_exact(2) {
            let (b, q) = (&mut self.b, (q[0], q[1]));
            *b = [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)];
            t += far(self.p, q);
            self.p = q;
        }
        self.len += if q.len() > 2 { (far(from, self.p) + t) / 2. } else { t };
    }
}
/// Con menos subtrazados no compensa anunciarlos.
const MANY: usize = 8;
/// Convierte texto en elementos y busca marcas en ellos.
struct Split {
    out: Chunk,
    /// Nombres recientes: dónde empieza cada uno en `rest`.
    names: [(usize, usize); 8],
    k: usize,
    /// Primer operando de la orden en curso.
    arg: usize,
    /// No hay ningún trazado a medias.
    clean: bool,
    /// Trazado en curso: dónde empieza y qué caja lleva.
    fill: Option<(usize, [f64; 4])>,
    /// Subtrazado en curso, si se entiende entero.
    sub: Option<Sub>,
    /// Los ya cerrados del trazado en curso: solo se anuncian si son muchos.
    subs: Vec<(usize, usize, [f64; 4], f64)>,
    many: bool,
    /// Renglón en curso: dónde empieza, cómo se coloca y si ya se ha mostrado el texto.
    show: Option<(usize, [f64; 6], bool, Option<[f64; 2]>)>,
    /// Largo del último texto o lista de textos.
    size: [f64; 2],
    /// Dentro de un objeto de texto.
    text: bool,
    /// Tandas en curso y las ya cerradas.
    fills: Option<(Group<[f64; 4]>, Tint)>,
    lines: Option<(Group<Lines>, u64)>,
    run: Option<Group<([f64; 4], f64)>>,
    groups: Vec<Entry>,
    /// Desde dónde solo hay órdenes de color, y qué cambian la primera y todas.
    tint: (usize, Tint),
    /// Objeto de texto en curso: dónde empieza, su letra y cuerpo, y dónde acaba lo que se entiende.
    block: Option<(usize, Option<(u64, f64)>, usize)>,
}
impl Split {
    fn new(first: bool) -> Split {
        Split { out: Chunk::default(), names: [(0, 0); 8], k: 0, arg: 0, clean: first, fill: None, sub: None, subs: vec![], many: false, show: None, size: [0.; 2], text: false, fills: None, lines: None, run: None, groups: vec![], tint: (0, Tint::Same), block: None }
    }
    fn mark(&mut self, from: usize, to: usize, m: Mark) {
        self.out.marks.push(Entry { from, to, next: 0, m });
    }
    fn group<T>(&mut self, g: Option<Group<T>>, m: impl Fn(T) -> Mark) {
        if let Some(g) = g.filter(|g| g.good.0 >= GROUP.0) {
            self.groups.push(Entry { from: g.from, to: g.good.1, next: 0, m: m(g.good.2) });
        }
    }
    /// Añade a su tanda un relleno, que empieza donde sus colores.
    fn add_fill(&mut self, end: usize, b: [f64; 4]) {
        let (from, tint) = self.tint;
        if let Some((g, seen)) = self.fills.as_mut().filter(|g| g.0.end == from && g.0.good.0 < GROUP.1) {
            // Se puede cortar aquí si lo que viene deja el color igual que si se hubiera leído todo.
            if tint == Tint::All || *seen == Tint::Same || (tint, *seen) == (Tint::Values, Tint::Values) {
                g.good = (g.all.0, from, g.all.1);
            }
            g.add(end, join(g.all.1, b));
            if tint > *seen {
                *seen = tint;
            }
            return;
        }
        let g = self.fills.replace((Group::new(from, end, b), tint));
        self.group(g.map(|g| g.0), Mark::Fills);
    }
    fn add_sub(&mut self, at: usize, end: usize, b: [f64; 4], len: f64) {
        self.mark(at, end, Mark::Sub(b, len));
        if let Some(g) = self.run.as_mut().filter(|g| g.end == at && g.all.0 < GROUP.1) {
            g.add(end, (join(g.all.1.0, b), g.all.1.1 + len));
            g.good = (g.all.0, end, g.all.1);
            return;
        }
        let g = self.run.replace(Group::new(at, end, (b, len)));
        self.group(g, |g| Mark::Subs(g.0, g.1));
    }
    /// Añade a su tanda un objeto de texto con un solo renglón.
    fn add_line(&mut self, from: usize, end: usize, font: Option<(u64, f64)>, m: [f64; 6], n: [f64; 2]) {
        let (name, size) = font.map_or((0, 1.), |f| (f.0, f.1.abs()));
        let far = |x: f64, y: f64| (x * x + y * y).sqrt() * size;
        let (u, v) = (far(m[0], m[1]), far(m[2], m[3]));
        let l = Lines { b: [m[4], m[5], m[4], m[5]], em: u.max(v), run: [n[0] * u, n[1] / 1000. * u, n[0] * u / size.max(1e-300)], turned: m[1] != 0., sized: font.is_some() };
        if let Some((g, _)) = self.lines.as_mut().filter(|g| g.0.end == from && g.1 == name) {
            // Con la letra puesta por el anterior y vuelta a poner por el que venga después.
            if g.all.0 == 0 {
                g.from = from;
            }
            g.good = (g.all.0, from, g.all.1);
            if g.good.0 < GROUP.1 {
                let (o, r) = (g.all.1, l.run);
                g.add(end, Lines { b: join(o.b, l.b), em: o.em.max(l.em), run: [o.run[0].max(r[0]), o.run[1].max(r[1]), o.run[2].max(r[2])], turned: o.turned || l.turned, ..o });
                return;
            }
            let g = self.lines.replace((Group::new(from, end, l), name));
            return self.group(g.map(|g| g.0), Mark::Shows);
        }
        let mut new = Group::new(from, end, l);
        if font.is_some() {
            // El primero se lee siempre: es quien pone la letra.
            let none = Lines { b: NOWHERE, em: 0., run: [0.; 3], turned: false, ..l };
            (new.all, new.good) = ((0, none), (0, from, none));
        }
        let g = self.lines.replace((new, name));
        self.group(g.map(|g| g.0), Mark::Shows);
    }
    /// Cierra el trozo y empieza otro; lo que estuviera a medias queda sin marca.
    fn take(&mut self) -> Chunk {
        let next = Split::new(self.clean && self.fill.is_none());
        let mut old = std::mem::replace(self, next);
        let g = (old.fills.take().map(|g| g.0), old.run.take(), old.lines.take().map(|g| g.0));
        old.group(g.0, Mark::Fills);
        old.group(g.1, |g| Mark::Subs(g.0, g.1));
        old.group(g.2, Mark::Shows);
        // Se juntan con las sueltas por orden; en caso de empate, delante.
        let mut out = old.out;
        if !old.groups.is_empty() {
            old.groups.sort_by_key(|g| g.from);
            let one = std::mem::take(&mut out.marks);
            let mut g = old.groups.into_iter().peekable();
            out.marks.reserve(one.len() + g.len());
            for m in one {
                while let Some(g) = g.next_if(|g| g.from <= m.from) {
                    out.marks.push(g);
                }
                out.marks.push(m);
            }
            out.marks.extend(g);
        }
        for i in 0..out.marks.len() {
            let (to, mut j) = (out.marks[i].to, i + 1);
            while out.marks.get(j).is_some_and(|m| m.from < to) {
                j += 1;
            }
            out.marks[i].next = j;
        }
        out
    }
    /// Añade `o`, que en el texto es `raw`. Devuelve false con una imagen en línea.
    fn push(&mut self, o: &Obj, raw: &[u8]) -> bool {
        let v = match o {
            Obj::Real(r) if !r.is_nan() => r.to_bits(),
            Obj::Int(i) if i.unsigned_abs() < 1 << 47 => INT << 48 | *i as u64 & LOW,
            Obj::Op(b, n) if *n <= 6 => {
                let op = &b[..*n as usize];
                if op == b"BI" {
                    return false;
                }
                self.note(op);
                // Relleno con ceros: ninguna orden los lleva dentro.
                self.out.t.push(b[..6].iter().rev().fold(OP, |v, b| v << 8 | *b as u64));
                self.arg = self.out.t.len();
                return true;
            }
            Obj::Str(b) if b.len() < 1 << 31 => {
                self.size = [b.len() as f64, 0.];
                let at = self.out.rest.len() as u64;
                self.out.rest.extend((b.len() as u32).to_le_bytes());
                self.out.rest.extend_from_slice(b);
                STR << 48 | at
            }
            _ => {
                if let Obj::Op(..) = o {
                    self.note(b"");
                    self.arg = self.out.t.len() + 1;
                }
                if let Obj::Arr(a) = o {
                    self.size = a.iter().fold([0.; 2], |t, o| match o {
                        Obj::Str(b) => [t[0] + b.len() as f64, t[1]],
                        o => [t[0], t[1] + o.num().unwrap_or(0.).abs()],
                    });
                }
                let rest = &mut self.out.rest;
                let name = matches!(o, Obj::Name(_));
                let hit = self.names.iter().find(|n| name && n.1 == raw.len() && &rest[n.0..n.0 + n.1] == raw);
                let at = hit.map_or(rest.len(), |n| n.0);
                if hit.is_none() {
                    rest.extend_from_slice(raw);
                    rest.push(b'\n');
                    if name {
                        self.names[self.k % 8] = (at, raw.len());
                        self.k += 1;
                    }
                }
                REST << 48 | at as u64
            }
        };
        self.out.t.push(v);
        true
    }
    /// Los `N` operandos de la orden, si son justo esos y todos números.
    fn nums<const N: usize>(&self) -> Option<[f64; N]> {
        let a: &[u64; N] = self.out.t[self.arg..].try_into().ok()?;
        let mut o = [0.; N];
        for (o, v) in o.iter_mut().zip(a) {
            *o = self.num(*v)?;
        }
        Some(o)
    }
    #[inline]
    fn num(&self, v: u64) -> Option<f64> {
        let v = match v >> 48 {
            INT => (((v << 16) as i64) >> 16) as f64,
            OP | REST | STR => return None,
            _ => f64::from_bits(v),
        };
        v.is_finite().then_some(v)
    }
    /// Acaba el subtrazado en curso, que llega hasta el elemento `end`.
    fn cut(&mut self, end: usize) {
        let Some(s) = self.sub.take().filter(|s| s.closed) else { return };
        if self.many {
            return self.add_sub(s.at, end, s.b, s.len);
        }
        self.subs.push((s.at, end, s.b, s.len));
        if self.subs.len() > MANY {
            (self.many, self.fill) = (true, None);
            for s in std::mem::take(&mut self.subs) {
                self.add_sub(s.0, s.1, s.2, s.3);
            }
        }
    }
    /// Sigue los subtrazados. `p`: los puntos de la orden, si es de trazado y se entiende.
    #[inline(always)]
    fn follow(&mut self, op: &[u8], p: Option<&[f64]>) {
        let new = |at, p: (f64, f64)| Sub { at, b: [p.0, p.1, p.0, p.1], len: 0., start: p, p, closed: false };
        match (op, p) {
            (b"m", Some(p)) => {
                self.cut(self.arg);
                self.sub = Some(new(self.arg, (p[0], p[1])));
            }
            (b"re", Some(p)) => {
                self.cut(self.arg);
                let mut s = new(self.arg, (p[0], p[1]));
                s.add(&p[2..]);
                (s.closed, s.len) = (true, 2. * ((p[2] - p[0]).abs() + (p[3] - p[1]).abs()));
                self.sub = Some(s);
            }
            (b"l" | b"c" | b"v" | b"y", Some(p)) => match self.sub.as_mut().filter(|s| !s.closed) {
                Some(s) => {
                    if op == b"v" {
                        s.add(&[s.p.0, s.p.1, p[0], p[1], p[2], p[3]]);
                    } else if op == b"y" {
                        s.add(&[p[0], p[1], p[2], p[3], p[2], p[3]]);
                    } else {
                        s.add(p);
                    }
                }
                None => self.sub = None,
            },
            (b"h", Some(_)) => {
                if let Some(s) = &mut self.sub {
                    s.add(&[s.start.0, s.start.1]);
                    s.closed = true;
                }
            }
            _ => {
                if matches!(op, b"S" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"n") {
                    self.cut(self.arg);
                }
                self.sub = None;
                self.subs.clear();
                self.many = false;
            }
        }
    }
    /// Una orden de trazado, con sus puntos si se entienden.
    #[inline(always)]
    fn draw(&mut self, op: &[u8], pts: Option<([f64; 6], usize)>) {
        self.follow(op, pts.as_ref().map(|p| &p.0[..2 * p.1]));
        if self.clean && matches!(op, b"m" | b"re") {
            self.fill = Some((self.arg, NOWHERE));
        }
        self.clean = false;
        match (&mut self.fill, pts) {
            (Some((_, b)), Some((p, n))) => {
                for p in p.chunks_exact(2).take(n) {
                    *b = [b[0].min(p[0]), b[1].min(p[1]), b[2].max(p[0]), b[3].max(p[1])];
                }
            }
            _ => self.fill = None,
        }
    }
    /// Lee de `b`, desde `p`, los números y órdenes de trazado corrientes, que son casi todo en un plano
    /// enorme. Se para en lo primero que no lo sea y devuelve dónde.
    fn fast(&mut self, b: &[u8], mut p: usize) -> usize {
        let mut a = [0f64; 6];
        let mut n = 0;
        for i in self.arg..self.out.t.len() {
            match self.num(self.out.t[i]) {
                Some(v) if n < 6 => a[n] = v,
                _ => return p,
            }
            n += 1;
        }
        // Con holgura para mirar unos cuantos signos sin preguntar.
        while p + 64 < b.len() && self.out.t.len() < TOKENS * 4 {
            let c = b[p];
            if matches!(c, b' ' | b'\n' | b'\r' | b'\t') {
                p += 1;
                continue;
            }
            if c <= b'9' {
                let Some((to, v, t)) = number(b, p) else { return p };
                if n == 6 {
                    return p;
                }
                self.out.t.push(t);
                a[n] = v;
                (p, n) = (to, n + 1);
                continue;
            }
            let len = if c == b'r' { 2 } else { 1 };
            if is_reg(b[p + len]) {
                return p;
            }
            match (c, n) {
                (b'm', 2) => self.draw(b"m", Some((a, 1))),
                (b'l', 2) => self.draw(b"l", Some((a, 1))),
                (b'c', 6) => self.draw(b"c", Some((a, 3))),
                (b'v', 4) => self.draw(b"v", Some((a, 2))),
                (b'y', 4) => self.draw(b"y", Some((a, 2))),
                (b'h', 0) => self.draw(b"h", Some((a, 0))),
                (b'r', 4) if b[p + 1] == b'e' => {
                    (a[2], a[3]) = (a[0] + a[2], a[1] + a[3]);
                    self.draw(b"re", Some((a, 2)))
                }
                _ => return p,
            }
            self.show = None;
            self.out.t.push(OP << 48 | c as u64 | if len > 1 { (b'e' as u64) << 8 } else { 0 });
            self.arg = self.out.t.len();
            (p, n) = (p + len, 0);
        }
        p
    }
    #[inline]
    fn note(&mut self, op: &[u8]) {
        let end = self.out.t.len();
        let none = end == self.arg;
        // Trazados.
        let pts: Option<([f64; 6], usize)> = match op {
            b"m" | b"l" => self.nums::<2>().map(|p| ([p[0], p[1], 0., 0., 0., 0.], 1)),
            b"v" | b"y" => self.nums::<4>().map(|p| ([p[0], p[1], p[2], p[3], 0., 0.], 2)),
            b"re" => self.nums::<4>().map(|p| ([p[0], p[1], p[0] + p[2], p[1] + p[3], 0., 0.], 2)),
            b"c" => self.nums::<6>().map(|p| (p, 3)),
            b"h" => none.then_some(([0.; 6], 0)),
            _ => None,
        };
        if !matches!(op, b"m" | b"l" | b"v" | b"y" | b"re" | b"c" | b"h") {
            self.follow(op, None);
        }
        match op {
            b"m" | b"l" | b"v" | b"y" | b"re" | b"c" | b"h" => self.draw(op, pts),
            b"f" | b"F" | b"f*" => {
                if let (Some((at, b)), true) = (self.fill.take(), none) {
                    self.mark(at, end + 1, Mark::Fill(b));
                    self.add_fill(end + 1, b);
                }
                self.clean = true;
            }
            b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" | b"n" => (self.fill, self.clean) = (None, true),
            // Recorte pendiente: lo aplica la siguiente orden de pintar.
            b"W" | b"W*" => (self.fill, self.clean) = (None, false),
            _ => self.fill = None,
        }
        // Colores entre rellenos.
        match op {
            b"m" | b"l" | b"v" | b"y" | b"re" | b"c" | b"h" => {}
            b"rg" | b"g" | b"k" | b"cs" | b"sc" | b"scn" => {
                let t = if op[0] == b's' { Tint::Values } else { Tint::All };
                if self.tint.1 == Tint::Same {
                    self.tint.1 = t;
                } else if t > self.tint.1 {
                    // Mezcla rara: que no se una a nada.
                    self.tint = (end + 1, Tint::Same);
                }
            }
            _ => self.tint = (end + 1, Tint::Same),
        }
        // Renglones.
        match op {
            b"BT" => self.block = none.then_some((end, None, end + 1)),
            b"Tf" => {
                self.block = match (self.block, &self.out.t[self.arg..]) {
                    (Some((at, None, to)), &[f, _]) if to == self.arg && f >> 48 == REST => {
                        let size = self.num(self.out.t[self.arg + 1]);
                        size.map(|s| (at, Some((f, s)), end + 1))
                    }
                    _ => None,
                }
            }
            _ => {}
        }
        self.text = self.text && op != b"ET" || op == b"BT";
        self.show = match op {
            b"Tm" if self.text => self.nums::<6>().map(|m| (self.arg, m, false, None)),
            b"Td" if self.text => self.nums::<2>().map(|d| (self.arg, [1., 0., 0., 1., d[0], d[1]], true, None)),
            b"Tj" | b"TJ" if end == self.arg + 1 => self.show.filter(|s| s.3.is_none()).map(|s| (s.0, s.1, s.2, Some(self.size))),
            b"ET" => {
                if let (Some((at, m, rel, Some(n))), true) = (self.show, none) {
                    self.mark(at, end, Mark::Show(m, rel, n));
                    if let Some((from, font, _)) = self.block.filter(|b| b.2 == at) {
                        self.add_line(from, end + 1, font, m, n);
                    }
                }
                None
            }
            _ => None,
        };
    }
}
/// El número que empieza en `p`: dónde acaba, cuánto vale y el elemento que lo guarda. Solo los que
/// `Lexer` lee por la vía rápida, y con sus mismas cuentas. Tiene que haber 40 bytes por delante.
#[inline(always)]
fn number(b: &[u8], p: usize) -> Option<(usize, f64, u64)> {
    const TEN: [f64; 16] = [1., 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15];
    // Las cifras seguidas que hay en `i`, de ocho en ocho: su valor y cuántas son.
    let digits = |i: usize| {
        let t = u64::from_le_bytes(b[i..i + 8].try_into().unwrap()) ^ 0x3030303030303030;
        let k = ((t.wrapping_add(0x7676767676767676) | t) & 0x8080808080808080).trailing_zeros() as usize / 8;
        if k == 8 {
            let (mut v, mut k) = (0u64, 0);
            while k < 16 && b[i + k].is_ascii_digit() {
                v = v * 10 + (b[i + k] - b'0') as u64;
                k += 1;
            }
            return (v, k);
        }
        // Las de más peso, en los bytes bajos: se suman por parejas.
        let v = t << (56 - 8 * k) << 8;
        let v = (v.wrapping_mul(10).wrapping_add(v >> 8)) & 0x00ff00ff00ff00ff;
        let v = (v.wrapping_mul(100).wrapping_add(v >> 16)) & 0x0000ffff0000ffff;
        (v.wrapping_mul(10000).wrapping_add(v >> 32) & 0xffffffff, k)
    };
    let neg = b[p] == b'-';
    let i = p + (neg || b[p] == b'+') as usize;
    let (v, n) = digits(i);
    let i = i + n;
    if n > 15 {
        return None;
    }
    if b[i] == b'.' {
        let (f, m) = digits(i + 1);
        let i = i + 1 + m;
        if m > 15 || matches!(b[i], b'.' | b'-') {
            return None;
        }
        let r = v as f64 + f as f64 / TEN[m];
        let r = if neg { -r } else { r };
        return Some((i, r, r.to_bits()));
    }
    if n == 0 || b[i] == b'-' {
        return None;
    }
    let v = if neg { -(v as i64) } else { v as i64 };
    (v.unsigned_abs() < 1 << 47).then_some((i, v as f64, INT << 48 | v as u64 & LOW))
}
/// ¿Hay algún signo que pueda cambiar algo, o ser el principio de una palabra que lo cambie? Está
/// escrito sin saltos para que mire muchos a la vez.
#[inline(always)]
fn odd(b: &[u8; 32]) -> bool {
    let eq = |c: u8, k: u8| (c == k) as u8;
    b.iter().fold(0u8, |a, &c| {
        a | eq(c & 0xfe, b'(') | eq(c, b'%') | eq(c & 0xfd, b'<') | eq(c & 0xfd, b'[' & 0xfd) | eq(c, b'\\') | (c >= b'{') as u8 | eq(c, b'e') | eq(c, b's')
    }) != 0
}
/// Busca en el texto, según llega, sitios donde partirlo: un blanco fuera de cadenas, comentarios,
/// listas y diccionarios.
#[derive(Default)]
struct Cutter {
    p: usize,
    /// Último sitio bueno.
    cut: usize,
    str: u32,
    hex: bool,
    note: bool,
    nest: Vec<u8>,
}
impl Cutter {
    /// Mira hasta `to`, más o menos. False si hay algo tan raro que no se puede asegurar cómo lo
    /// leerá el lector normal.
    fn scan(&mut self, t: &[u8], to: usize) -> bool {
        // Tramo sin nada especial que se ha saltado, con sus blancos sin mirar.
        let mut flat = 0..0;
        let mut ok = true;
        // Hasta el penúltimo: algunos signos van de dos en dos.
        while ok && self.p < to && self.p + 8 < t.len() {
            if self.str == 0 && !self.hex && !self.note && self.nest.is_empty() {
                // Casi todo son cifras y blancos: de 32 en 32.
                let from = self.p;
                while let Some(b) = t.get(self.p..self.p + 32) {
                    if odd(b.try_into().unwrap()) {
                        break;
                    }
                    self.p += 32;
                }
                if self.p > from {
                    flat = from..self.p;
                    continue;
                }
            }
            // El bloque que tiene algo especial, de uno en uno.
            let end = (self.p + 32).min(t.len() - 8);
            ok = self.slow(t, end);
        }
        if let Some(k) = t[flat.clone()].iter().rposition(|c| matches!(c, b' ' | b'\n' | b'\r' | b'\t')) {
            self.cut = self.cut.max(flat.start + k + 1);
        }
        ok
    }
    fn slow(&mut self, t: &[u8], end: usize) -> bool {
        while self.p < end {
            let c = t[self.p];
            self.p += 1;
            if self.str > 0 {
                match c {
                    b'\\' => self.p += 1,
                    b'(' => self.str += 1,
                    b')' => self.str -= 1,
                    _ => {}
                }
                continue;
            }
            if self.hex {
                self.hex = c != b'>';
                continue;
            }
            if self.note {
                self.note = c != b'\n' && c != b'\r';
                continue;
            }
            // Casi todo son cifras.
            if c > b'>' && c < b'[' || c > b')' && c < b'<' {
                continue;
            }
            match c {
                b' ' | b'\n' | b'\r' | b'\t' if self.nest.is_empty() => self.cut = self.p,
                b'(' => self.str = 1,
                b'%' => self.note = true,
                b'[' => self.nest.push(c),
                b'<' if t[self.p] == b'<' => {
                    self.p += 1;
                    self.nest.push(c);
                }
                b'<' => self.hex = true,
                _ if self.nest.is_empty() => {}
                b']' if self.nest.last() == Some(&b'[') => drop(self.nest.pop()),
                b'>' if t[self.p] == b'>' && self.nest.last() == Some(&b'<') => {
                    self.p += 1;
                    self.nest.pop();
                }
                b']' | b'>' | b')' | b'{' | b'}' => return false,
                b'e' if t[self.p..].starts_with(b"ndobj") => return false,
                b's' if t[self.p..].starts_with(b"tream") => return false,
                _ => {}
            }
            if self.nest.len() > 50 {
                return false;
            }
        }
        true
    }
}
#[derive(Default)]
struct State {
    /// Trozos vivos y cuántos lectores faltan por acabar con cada uno.
    live: VecDeque<(Arc<Chunk>, usize)>,
    first: usize,
    /// Piezas de texto ya entregadas.
    done: usize,
    readers: usize,
    end: bool,
    /// Trozos ya leídos, para volver a llenarlos.
    spare: Vec<Chunk>,
    /// Hay algo que no se puede pasar por aquí (imágenes en línea): hay que pintar del modo normal.
    unfit: bool,
}
#[derive(Default)]
pub struct Pipe {
    s: Mutex<State>,
    cv: Condvar,
}
impl Pipe {
    /// Prepara la cadena para `n` lectores.
    pub fn new(n: usize) -> (Arc<Pipe>, Vec<Reader>) {
        let p = Arc::new(Pipe::default());
        p.s.lock().unwrap().readers = n;
        let r = (0..n).map(|_| Reader { p: p.clone(), i: 0, cur: None, k: 0, over: false, mk: 0, at: usize::MAX }).collect();
        (p, r)
    }
    pub fn unfit(&self) -> bool {
        self.s.lock().unwrap().unfit
    }
    fn close(&self, unfit: bool) {
        let mut s = self.s.lock().unwrap();
        s.end = true;
        s.unfit |= unfit;
        if unfit {
            s.live.clear();
        }
        self.cv.notify_all();
    }
    /// Entrega un trozo de la pieza `n`, detrás de los de las anteriores; espera si va muy adelantado.
    /// Con `last`, la pieza termina ahí; con `stop`, todo. False si no hay que seguir.
    fn send(&self, n: usize, c: Chunk, last: bool, stop: bool) -> bool {
        let mut s = self.s.lock().unwrap();
        while (s.done != n || s.live.len() >= AHEAD) && s.readers > 0 && !s.end {
            s = self.cv.wait(s).unwrap();
        }
        if s.readers == 0 || s.end {
            return false;
        }
        let k = s.readers;
        s.live.push_back((Arc::new(c), k));
        s.done += last as usize;
        s.end |= stop;
        self.cv.notify_all();
        !stop
    }
    fn blank(&self) -> Chunk {
        let old = self.s.lock().unwrap().spare.pop();
        old.unwrap_or_else(|| Chunk { t: Vec::with_capacity(TOKENS * 2), ..Default::default() })
    }
    /// Separa la pieza `n`. False si no hay que seguir.
    fn piece(&self, n: usize, text: &[u8]) -> bool {
        let mut w = Split::new(n == 0);
        w.out = self.blank();
        let mut l = Lexer::new(text, 0);
        l.content = true;
        loop {
            l.p = w.fast(text, l.p);
            // Sin blancos delante, el mismo nombre sale siempre igual.
            while matches!(text.get(l.p), Some(b' ' | b'\n' | b'\r' | b'\t')) {
                l.p += 1;
            }
            let start = l.p;
            let Some(o) = l.obj() else { break };
            if !w.push(&o, &text[start..l.p]) {
                self.close(true);
                return false;
            }
            if w.out.t.len() >= TOKENS * 4 {
                if !self.send(n, w.take(), false, false) {
                    return false;
                }
                w.out = self.blank();
            }
        }
        // Datos dañados a medias: ahí se para también el lector directo.
        self.send(n, w.take(), true, l.p < text.len())
    }
    /// Separa el texto que llega por `rx` hasta que se acaba.
    pub fn split(&self, rx: std::sync::mpsc::Receiver<Vec<u8>>) {
        // Si algo falla aquí, los lectores no se quedan esperando.
        struct Close<'a>(&'a Pipe);
        impl Drop for Close<'_> {
            fn drop(&mut self) {
                if std::thread::panicking() {
                    self.0.close(true);
                }
            }
        }
        let hands = std::thread::available_parallelism().map_or(1, |n| n.get()).div_ceil(3).min(6);
        let (tx, jobs) = std::sync::mpsc::sync_channel::<(usize, Arc<Vec<u8>>, std::ops::Range<usize>)>(hands);
        let jobs = Mutex::new(jobs);
        std::thread::scope(|s| {
            for _ in 0..hands {
                s.spawn(|| {
                    let _c = Close(self);
                    loop {
                        let job = jobs.lock().unwrap().recv();
                        let Ok((n, text, r)) = job else { return };
                        if !self.piece(n, &text[r]) {
                            // Lo que quede por leer ya no le sirve a nadie, pero hay que recogerlo.
                            while jobs.lock().unwrap().recv().is_ok() {}
                            return;
                        }
                    }
                });
            }
            let _c = Close(self);
            // Lo que ha quedado sin enviar del trozo anterior.
            let (mut rest, mut n) = (vec![], 0);
            let mut cut = Cutter::default();
            let mut fine = true;
            let mut send = |t: &Arc<Vec<u8>>, r| {
                n += 1;
                !self.s.lock().unwrap().end && tx.send((n - 1, t.clone(), r)).is_ok()
            };
            for b in rx {
                // Lo ya enviado de `text`.
                let mut from = 0;
                let mut text = b;
                if !rest.is_empty() {
                    // Los trozos grandes no se copian: solo el principio, para completar lo que quedaba.
                    let (old, big) = (rest.len(), text.len() > 2 * TEXT && rest.len() < TEXT);
                    rest.extend_from_slice(if big { &text[..TEXT] } else { &text });
                    if big && fine {
                        fine = cut.scan(&rest, TEXT);
                    }
                    if big && fine && cut.cut >= old {
                        if !send(&Arc::new(std::mem::take(&mut rest)), 0..cut.cut) {
                            return;
                        }
                        (cut.p, from) = (cut.p - old, cut.cut - old);
                        cut.cut = from;
                    } else {
                        if big {
                            rest.extend_from_slice(&text[TEXT..]);
                        }
                        text = std::mem::take(&mut rest);
                    }
                }
                let text = Arc::new(text);
                while fine && cut.p + 8 < text.len() {
                    let to = (from + TEXT).max(cut.p + 1);
                    fine = cut.scan(&text, to);
                    if fine && cut.p >= to && cut.cut > from {
                        if !send(&text, from..cut.cut) {
                            return;
                        }
                        from = cut.cut;
                    }
                }
                // Si no se ha enviado nada, se sigue con el mismo, sin copiarlo.
                rest = match Arc::try_unwrap(text) {
                    Ok(t) if from == 0 => t,
                    Ok(t) => t[from..].to_vec(),
                    Err(t) => t[from..].to_vec(),
                };
                cut.p -= from;
                cut.cut = cut.cut.saturating_sub(from);
            }
            let all = 0..rest.len();
            let _ = tx.send((n, Arc::new(rest), all));
            drop(tx);
        });
        self.close(false);
    }
}
/// Descomprime el contenido de la página y lo envía por orden.
pub fn feed(d: &Doc, page: usize, tx: std::sync::mpsc::SyncSender<Vec<u8>>) {
    let Some(p) = d.page(page) else { return };
    let one = |o: &Obj| {
        if let Obj::Stream(s) = d.resolve(o) {
            d.data_chunks(&s, &mut |b| tx.send(b).is_ok());
            let _ = tx.send(vec![b'\n']);
        }
    };
    match p.dict.get("Contents").map(|c| d.resolve(c)) {
        Some(Obj::Arr(a)) => a.iter().for_each(one),
        Some(o) => one(&o),
        None => {}
    }
}
pub struct Reader {
    p: Arc<Pipe>,
    i: usize,
    cur: Option<Arc<Chunk>>,
    k: usize,
    over: bool,
    /// Marca siguiente y elemento donde empieza.
    mk: usize,
    at: usize,
}
/// Nombres leídos hace poco: los que se repiten no se vuelven a crear.
pub type Memo = [Option<(usize, u64, Obj)>; 8];
impl Reader {
    /// La marca que empieza en el elemento que toca leer. Se ofrece una sola vez.
    #[inline]
    pub fn mark(&mut self) -> Option<Mark> {
        // La primera de un trozo se mira antes de leer nada de él.
        if self.cur.as_ref().is_none_or(|c| self.k >= c.t.len()) && !self.step() {
            return None;
        }
        if self.k != self.at {
            return None;
        }
        let c = &self.cur.as_ref()?.marks;
        let m = c[self.mk].m;
        self.mk += 1;
        self.at = c.get(self.mk).map_or(usize::MAX, |m| m.from);
        Some(m)
    }
    /// Añade a `path` lo que anunciaba la última marca, que es de una sola figura, sin la orden de
    /// pintarla. `cur` es el punto actual.
    pub fn trace(&mut self, path: &mut Path, cur: &mut (f64, f64)) {
        let Some(c) = &self.cur else { return };
        let (mut a, mut n) = ([0f64; 6], 0);
        for &v in &c.t[self.k..c.marks[self.mk - 1].to] {
            match v >> 48 {
                INT => a[n.min(5)] = (((v << 16) as i64) >> 16) as f64,
                OP => {
                    let to = (a[n.saturating_sub(2)], a[n.saturating_sub(1)]);
                    match (v & LOW) as u32 {
                        LINE => path.push(Seg::L(to.0, to.1)),
                        MOVE => path.push(Seg::M(to.0, to.1)),
                        CURVE => path.push(Seg::C(a[0], a[1], a[2], a[3], a[4], a[5])),
                        CURVE_V => path.push(Seg::C(cur.0, cur.1, a[0], a[1], a[2], a[3])),
                        CURVE_Y => path.push(Seg::C(a[0], a[1], a[2], a[3], a[2], a[3])),
                        CLOSE => path.push(Seg::Z),
                        RECT => path.push(Seg::R(a[0], a[1], a[2], a[3])),
                        _ => return,
                    }
                    *cur = match (v & LOW) as u32 {
                        RECT => (a[0], a[1]),
                        CLOSE => path.iter().rev().find_map(|s| if let Seg::M(x, y) = s { Some((*x, *y)) } else { None }).unwrap_or(*cur),
                        _ => to,
                    };
                    self.k += n + 1;
                    n = 0;
                    continue;
                }
                _ => a[n.min(5)] = f64::from_bits(v),
            }
            n += 1;
        }
    }
    /// Se salta entero lo que anunciaba la última marca.
    pub fn skip(&mut self) {
        if let Some(c) = &self.cur {
            let m = &c.marks[self.mk - 1];
            (self.k, self.mk) = (m.to, m.next);
            self.at = c.marks.get(self.mk).map_or(usize::MAX, |m| m.from);
        }
    }
    #[inline]
    pub fn obj(&mut self, memo: &mut Memo) -> Option<Obj> {
        loop {
            if let Some(c) = &self.cur {
                if let Some(&v) = c.t.get(self.k) {
                    self.k += 1;
                    return Some(match v >> 48 {
                        OP => {
                            let mut b = [0u8; 8];
                            b[..6].copy_from_slice(&v.to_le_bytes()[..6]);
                            let n = b.iter().position(|c| *c == 0).unwrap_or(8);
                            Obj::Op(b, n as u8)
                        }
                        INT => Obj::Int(((v << 16) as i64) >> 16),
                        STR => {
                            let at = (v & LOW) as usize;
                            let n = u32::from_le_bytes(c.rest[at..at + 4].try_into().unwrap()) as usize;
                            Obj::Str(c.rest[at + 4..at + 4 + n].into())
                        }
                        REST => {
                            let slot = &mut memo[(v as usize ^ v as usize >> 3) & 7];
                            if let Some((.., o)) = slot.as_ref().filter(|m| m.0 == self.i && m.1 == v) {
                                return Some(o.clone());
                            }
                            let mut l = Lexer::new(&c.rest, (v & LOW) as usize);
                            l.content = true;
                            let o = l.obj().unwrap_or(Obj::Null);
                            if let Obj::Name(_) = o {
                                *slot = Some((self.i, v, o.clone()));
                            }
                            o
                        }
                        _ => Obj::Real(f64::from_bits(v)),
                    });
                }
            }
            if !self.step() {
                return None;
            }
        }
    }
    /// Pasa al trozo siguiente, esperándolo si hace falta.
    fn step(&mut self) -> bool {
        if self.over {
            return false;
        }
        let mut s = self.p.s.lock().unwrap();
        if self.cur.take().is_some() {
            Self::release(&mut s, self.i);
            self.i += 1;
            self.p.cv.notify_all();
        }
        loop {
            if s.unfit {
                self.over = true;
                return false;
            }
            if let Some(c) = s.live.get(self.i - s.first) {
                (self.k, self.mk) = (0, 0);
                self.at = c.0.marks.first().map_or(usize::MAX, |m| m.from);
                self.cur = Some(c.0.clone());
                return true;
            }
            if s.end {
                self.over = true;
                return false;
            }
            s = self.p.cv.wait(s).unwrap();
        }
    }
    fn release(s: &mut State, i: usize) {
        if let Some(c) = i.checked_sub(s.first).and_then(|k| s.live.get_mut(k)) {
            c.1 -= 1;
        }
        while s.live.front().is_some_and(|c| c.1 == 0) {
            s.first += 1;
            if let Some(mut c) = s.live.pop_front().and_then(|c| Arc::try_unwrap(c.0).ok()).filter(|_| s.spare.len() < AHEAD) {
                c.t.clear();
                c.rest.clear();
                c.marks.clear();
                s.spare.push(c);
            }
        }
    }
}
impl Drop for Reader {
    /// Un lector que se va antes de tiempo no frena a los demás.
    fn drop(&mut self) {
        let Ok(mut s) = self.p.s.lock() else { return };
        s.readers -= 1;
        for i in self.i..s.first + s.live.len() {
            Self::release(&mut s, i);
        }
        self.p.cv.notify_all();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Lo que sale de la cadena tiene que ser lo mismo que da el lector directo.
    fn check(text: &[u8], cut: usize, readers: usize) {
        let (p, rs) = Pipe::new(readers);
        let mut l = Lexer::new(text, 0);
        l.content = true;
        let want: Vec<String> = std::iter::from_fn(|| l.obj()).map(|o| format!("{o:?}")).collect();
        std::thread::scope(|s| {
            let (tx, rx) = std::sync::mpsc::sync_channel(2);
            s.spawn(move || text.chunks(cut).for_each(|c| drop(tx.send(c.to_vec()))));
            s.spawn(move || p.split(rx));
            for (k, mut r) in rs.into_iter().enumerate() {
                let want = &want;
                s.spawn(move || {
                    // Uno de los lectores abandona a medias.
                    let n = if k == 1 { want.len() / 3 } else { usize::MAX };
                    let mut memo = Memo::default();
                    let got: Vec<String> = std::iter::from_fn(|| r.obj(&mut memo)).take(n).map(|o| format!("{o:?}")).collect();
                    assert_eq!(got.len(), want.len().min(n));
                    assert!(got.iter().zip(want).all(|(a, b)| a == b));
                });
            }
        });
    }
    #[test]
    fn igual_que_el_lector_directo() {
        let mut t = String::new();
        for i in 0..200_000 {
            t.push_str(&format!("{i} -{}.25 +.5 m /N{i} gs (te\\)x (y) {i}) Tj [1 (a) -2.5] TJ % nota {i}\n<</A[1 2]/B(x)>> DP {} 0 l f* ", i % 97, i as i64 * 1_000_000_007));
        }
        t.push_str(&format!("({}) Tj 99999999999999999999999 1 w opmuylarga true null q", "z".repeat(3_000_000)));
        check(t.as_bytes(), 70_001, 3);
        check(b"", 10, 2);
        check(b"1 2 m", 1, 1);
    }
    #[test]
    fn imagen_en_linea_no_apta() {
        let (p, mut rs) = Pipe::new(1);
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        tx.send(b"q 1 0 0 1 0 0 cm BI /W 1 /H 1 ID x EI Q".to_vec()).unwrap();
        drop(tx);
        p.split(rx);
        assert!(rs[0].obj(&mut Memo::default()).is_none() && p.unfit());
    }
    #[test]
    fn marcas() {
        let all = |t: &str| {
            let (p, mut rs) = Pipe::new(1);
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            tx.send(t.as_bytes().to_vec()).unwrap();
            drop(tx);
            p.split(rx);
            let (r, mut memo) = (&mut rs[0], Memo::default());
            let mut got = vec![];
            while r.obj(&mut memo).is_some() {
                got.extend(std::iter::from_fn(|| r.mark()));
            }
            got
        };
        let fill = |b| Mark::Fill(b);
        // Las sueltas, sin las tandas que las reúnen.
        let marks = |t: &str| all(t).into_iter().filter(|m| !matches!(m, Mark::Fills(_) | Mark::Subs(..) | Mark::Shows(_))).collect::<Vec<_>>();
        // Los subtrazados, solo si son muchos; y el que no se cierra, no.
        let many = |n: usize, end: &str| marks(&format!("0 g 5 5 m 6 6 l {} {end}", "0 0 m 3 0 l 3 4 l h ".repeat(n)));
        assert_eq!(many(12, "S"), [Mark::Sub([0., 0., 3., 4.], 12.); 12]);
        assert_eq!(many(12, "f").len(), 12);
        assert_eq!((many(5, "S"), many(5, "f")), (vec![], vec![fill([0., 0., 6., 6.])]));
        assert_eq!(marks("0 g 1 2 m 5 -3 l 4 9 l h f 1 g 0 0 2 -3 re f*"), [fill([1., -3., 5., 9.]), fill([0., -3., 2., 0.])]);
        assert_eq!(marks("0 g BT 1 2 Td (a) Tj ET BT /F 1 Tf 1 0 0 1 5 6 Tm [(a) -90 (bc)] TJ ET"), [Mark::Show([1., 0., 0., 1., 1., 2.], true, [1., 0.]), Mark::Show([1., 0., 0., 1., 5., 6.], false, [3., 90.])]);
        // Con un recorte pendiente, un trazado empezado o más de un texto no se puede saltar nada.
        for t in ["W 0 0 1 1 re f", "1 1 l 0 0 m 1 1 l f", "0 0 1 1 re S", "0 0 1 1 re W n", "BT 1 2 Td (a) Tj (b) Tj ET", "1 2 Td (a) Tj ET", "0 0 1 1 re 2 w f"] {
            assert_eq!(marks(&format!("0 g {t}")), [], "{t}");
        }
        // Tandas: la caja de todos, siempre que entre ellos no haya más que colores.
        let packs = |t: &str| all(&format!("1 j {t}")).into_iter().filter(|m| matches!(m, Mark::Fills(_) | Mark::Subs(..) | Mark::Shows(_))).collect::<Vec<_>>();
        let fills = |sep: &str| (0..64).map(|i| format!("{sep}{i} 2 3 4 re f ")).collect::<String>();
        // El último se lee siempre: es quien deja puesto el color.
        assert_eq!(packs(&fills("0 g ")), [Mark::Fills([0., 2., 65., 6.])]);
        assert!(packs(&fills("2 w ")).is_empty() && packs(&fills("q ")).is_empty() && packs("0 0 1 1 re f").is_empty());
        let text = |tf: &str| (0..64).map(|i| format!("BT {tf} 1 0 0 1 5 {i} Tm (ab) Tj ET ")).collect::<String>();
        assert!(matches!(packs(&text("/F 2 Tf"))[..], [Mark::Shows(Lines { b: [5., _, 5., 62.], turned: false, .. })]));
        assert!(packs(&text("/F 2 Tf 1 Ts")).is_empty());
    }
    /// La vía rápida da los mismos elementos que el lector normal, hasta el último bit.
    #[test]
    fn numeros() {
        let mut s = 5u32;
        let mut r = |n: usize| {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (s >> 8) as usize % n
        };
        let mut read = 0;
        for i in 0..200_000 {
            let mut t: Vec<u8> = vec![];
            for _ in 0..r(4) + if i % 2 == 0 { 0 } else { 14 } {
                t.push(b"0123456789"[r(10)]);
            }
            if r(3) > 0 {
                t.push(b'.');
                (0..r(if i % 5 == 0 { 18 } else { 9 })).for_each(|_| t.push(b"0123456789"[r(10)]));
            }
            if r(3) == 0 {
                t.insert(0, b"-+"[r(2)]);
            }
            if r(20) == 0 {
                let at = r(t.len() + 1);
                t.insert(at, b"-.+ ex(/"[r(8)]);
            }
            t.push(b" \n/(m-.["[r(8)]);
            t.extend([b' '; 64]);
            let Some((to, v, raw)) = number(&t, 0) else { continue };
            read += 1;
            let mut l = Lexer::new(&t, 0);
            l.content = true;
            let o = l.obj().unwrap();
            let mut w = Split::new(true);
            w.push(&o, &[]);
            let t = String::from_utf8_lossy(&t);
            assert_eq!((l.p, o.num().unwrap().to_bits(), w.out.t[0]), (to, v.to_bits(), raw), "{t}");
        }
        assert!(read > 100_000, "{read}");
    }
}
