//! Modelo de objetos PDF y analizador léxico.
/// Dispersión rápida para claves internas pequeñas (números de objeto, códigos, glifos).
#[derive(Default, Clone, Copy)]
pub struct Fast(u64);
impl std::hash::Hasher for Fast {
    fn finish(&self) -> u64 {
        self.0 ^ self.0 >> 29
    }
    fn write(&mut self, b: &[u8]) {
        for c in b.chunks(8) {
            self.write_u64(c.iter().fold(0, |a, v| a << 8 | *v as u64));
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (self.0.rotate_left(5) ^ v).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
    fn write_u32(&mut self, v: u32) {
        self.write_u64(v as u64)
    }
    fn write_u16(&mut self, v: u16) {
        self.write_u64(v as u64)
    }
    fn write_u8(&mut self, v: u8) {
        self.write_u64(v as u64)
    }
    fn write_usize(&mut self, v: usize) {
        self.write_u64(v as u64)
    }
}
pub type HashMap<K, V> = std::collections::HashMap<K, V, std::hash::BuildHasherDefault<Fast>>;

use std::rc::Rc;

pub type Name = Rc<str>;

#[derive(Clone, Debug)]
pub enum Obj {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    Str(Rc<[u8]>),
    Name(Name),
    Arr(Rc<Vec<Obj>>),
    Dict(Rc<Dict>),
    Stream(Rc<Stream>),
    Ref(u32, u16),
    /// Operador de un flujo de contenido (o palabra clave suelta).
    Op([u8; 8], u8),
}

#[derive(Clone, Debug, Default)]
pub struct Dict(pub Vec<(Name, Obj)>);

#[derive(Clone, Debug)]
pub enum Data {
    /// Rango del archivo: se lee del disco sólo cuando hace falta.
    File { off: u64, len: u64 },
    Mem(Rc<[u8]>),
}

#[derive(Debug)]
pub struct Stream {
    pub dict: Rc<Dict>,
    pub data: Data,
    pub id: (u32, u16),
}

impl Dict {
    pub fn get(&self, k: &str) -> Option<&Obj> {
        self.0.iter().find(|e| &*e.0 == k).map(|e| &e.1)
    }
    pub fn has(&self, k: &str) -> bool {
        self.get(k).is_some()
    }
}

impl Obj {
    pub fn num(&self) -> Option<f64> {
        match self {
            Obj::Int(i) => Some(*i as f64),
            Obj::Real(r) => Some(*r),
            _ => None,
        }
    }
    pub fn int(&self) -> Option<i64> {
        match self {
            Obj::Int(i) => Some(*i),
            Obj::Real(r) => Some(*r as i64),
            _ => None,
        }
    }
    pub fn name(&self) -> Option<&str> {
        if let Obj::Name(n) = self { Some(n) } else { None }
    }
    pub fn is_name(&self, s: &str) -> bool {
        self.name() == Some(s)
    }
    pub fn str(&self) -> Option<&[u8]> {
        if let Obj::Str(s) = self { Some(s) } else { None }
    }
    pub fn arr(&self) -> Option<&Rc<Vec<Obj>>> {
        if let Obj::Arr(a) = self { Some(a) } else { None }
    }
    /// Diccionario propio o el de un flujo.
    pub fn dict(&self) -> Option<&Rc<Dict>> {
        match self {
            Obj::Dict(d) => Some(d),
            Obj::Stream(s) => Some(&s.dict),
            _ => None,
        }
    }
    pub fn stream(&self) -> Option<&Rc<Stream>> {
        if let Obj::Stream(s) = self { Some(s) } else { None }
    }
    pub fn is_null(&self) -> bool {
        matches!(self, Obj::Null)
    }
    pub fn op(&self) -> Option<&[u8]> {
        if let Obj::Op(b, n) = self { Some(&b[..*n as usize]) } else { None }
    }
}

// Clases de carácter: 1 = espacio, 2 = delimitador, 0 = regular.
static CLASS: [u8; 256] = {
    let mut t = [0u8; 256];
    let ws = [0u8, 9, 10, 12, 13, 32];
    let mut i = 0;
    while i < ws.len() {
        t[ws[i] as usize] = 1;
        i += 1;
    }
    let dl = *b"()<>[]{}/%";
    i = 0;
    while i < dl.len() {
        t[dl[i] as usize] = 2;
        i += 1;
    }
    t
};
#[inline]
pub fn is_ws(b: u8) -> bool {
    CLASS[b as usize] == 1
}
#[inline]
pub fn is_reg(b: u8) -> bool {
    CLASS[b as usize] == 0
}
pub fn hexv(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub struct Lexer<'a> {
    pub b: &'a [u8],
    pub p: usize,
    /// Se intentó leer más allá del final: puede faltar ventana de archivo.
    pub hit_end: bool,
    /// En contenido de página no existen referencias indirectas.
    pub content: bool,
}

impl<'a> Lexer<'a> {
    pub fn new(b: &'a [u8], p: usize) -> Self {
        Lexer { b, p, hit_end: false, content: false }
    }
    #[inline]
    fn peek(&mut self) -> Option<u8> {
        match self.b.get(self.p) {
            Some(&c) => Some(c),
            None => {
                self.hit_end = true;
                None
            }
        }
    }
    pub fn skip_ws(&mut self) {
        // Lo normal es un solo separador.
        while self.b.get(self.p).is_some_and(|c| *c == b' ' || *c == b'\n') {
            self.p += 1;
        }
        while let Some(c) = self.peek() {
            if is_ws(c) {
                self.p += 1;
            } else if c == b'%' {
                while let Some(c) = self.peek() {
                    if c == b'\n' || c == b'\r' {
                        break;
                    }
                    self.p += 1;
                }
            } else {
                break;
            }
        }
    }
    pub fn keyword(&mut self, k: &[u8]) -> bool {
        self.skip_ws();
        if self.b.len() < self.p + k.len() {
            self.hit_end = true;
        }
        if self.b[self.p.min(self.b.len())..].starts_with(k) {
            self.p += k.len();
            true
        } else {
            false
        }
    }
    pub fn uint(&mut self) -> Option<u64> {
        self.skip_ws();
        let s = self.p;
        let mut v = 0u64;
        while let Some(c @ b'0'..=b'9') = self.peek() {
            v = v.wrapping_mul(10).wrapping_add((c - b'0') as u64);
            self.p += 1;
        }
        (self.p > s).then_some(v)
    }
    /// Siguiente objeto; `None` al acabarse los datos.
    pub fn obj(&mut self) -> Option<Obj> {
        self.obj_d(0)
    }
    fn obj_d(&mut self, depth: u32) -> Option<Obj> {
        self.skip_ws();
        let c = self.peek()?;
        match c {
            b'0'..=b'9' | b'+' | b'-' | b'.' => Some(self.number()),
            b'/' => Some(Obj::Name(self.name())),
            b'(' => Some(Obj::Str(self.string().into())),
            b'<' => {
                if self.b.get(self.p + 1) == Some(&b'<') {
                    self.p += 2;
                    Some(Obj::Dict(Rc::new(self.dict_body(depth))))
                } else {
                    Some(Obj::Str(self.hex().into()))
                }
            }
            b'[' => {
                self.p += 1;
                let mut v = Vec::new();
                loop {
                    self.skip_ws();
                    match self.peek() {
                        None => break,
                        Some(b']') => {
                            self.p += 1;
                            break;
                        }
                        _ => {}
                    }
                    if depth > 60 {
                        return None;
                    }
                    match self.obj_d(depth + 1) {
                        Some(Obj::Op(o, n)) => {
                            if &o[..n as usize] == b"endobj" {
                                break;
                            }
                        }
                        Some(o) => v.push(o),
                        None => break,
                    }
                }
                Some(Obj::Arr(Rc::new(v)))
            }
            b')' | b'>' | b']' | b'{' | b'}' => {
                self.p += 1;
                if c == b'>' && self.b.get(self.p) == Some(&b'>') {
                    self.p += 1;
                }
                let mut o = [0; 8];
                o[0] = c;
                Some(Obj::Op(o, 1))
            }
            _ => {
                let s = self.p;
                while let Some(c) = self.peek() {
                    if !is_reg(c) {
                        break;
                    }
                    self.p += 1;
                }
                let w = &self.b[s..self.p];
                Some(match w {
                    b"true" => Obj::Bool(true),
                    b"false" => Obj::Bool(false),
                    b"null" => Obj::Null,
                    _ => {
                        let mut o = [0; 8];
                        let n = w.len().min(8);
                        o[..n].copy_from_slice(&w[..n]);
                        Obj::Op(o, n as u8)
                    }
                })
            }
        }
    }
    fn dict_body(&mut self, depth: u32) -> Dict {
        let mut d = Vec::with_capacity(8);
        loop {
            self.skip_ws();
            match self.peek() {
                None => break,
                Some(b'>') => {
                    self.p += 1;
                    if self.peek() == Some(b'>') {
                        self.p += 1;
                    }
                    break;
                }
                Some(b'/') => {
                    let k = self.name();
                    if depth > 60 {
                        break;
                    }
                    self.skip_ws();
                    if self.peek() == Some(b'>') {
                        d.push((k, Obj::Null));
                        continue;
                    }
                    let save = self.p;
                    match self.obj_d(depth + 1) {
                        Some(Obj::Op(o, n)) => {
                            let w = &o[..n as usize];
                            if w == b"endobj" || w == b"stream" || w == b"endstrea" {
                                self.p = save;
                                break;
                            }
                        }
                        Some(v) => d.push((k, v)),
                        None => break,
                    }
                }
                _ => {
                    if depth > 60 {
                        break;
                    }
                    let save = self.p;
                    match self.obj_d(depth + 1) {
                        Some(Obj::Op(o, n)) if matches!(&o[..n as usize], b"endobj" | b"stream") => {
                            self.p = save;
                            break;
                        }
                        None => break,
                        _ => {}
                    }
                }
            }
        }
        Dict(d)
    }
    pub fn name(&mut self) -> Name {
        self.p += 1;
        let s = self.p;
        let mut plain = true;
        while let Some(c) = self.peek() {
            if !is_reg(c) {
                break;
            }
            plain &= c != b'#' && c < 128;
            self.p += 1;
        }
        let w = &self.b[s..self.p];
        if plain {
            return std::str::from_utf8(w).unwrap_or("").into();
        }
        let mut o = String::new();
        let mut i = 0;
        while i < w.len() {
            if w[i] == b'#' && i + 2 < w.len() {
                if let (Some(a), Some(b)) = (hexv(w[i + 1]), hexv(w[i + 2])) {
                    o.push((a * 16 + b) as char);
                    i += 3;
                    continue;
                }
            }
            o.push(w[i] as char);
            i += 1;
        }
        o.into()
    }
    /// Números corrientes: un signo, hasta 15 cifras a cada lado del punto y algo detrás que los
    /// cierre. Hace las mismas cuentas que `number`, así que da el mismo valor hasta el último bit.
    #[inline]
    fn quick(&mut self) -> Option<Obj> {
        const TEN: [f64; 16] = [1., 1e1, 1e2, 1e3, 1e4, 1e5, 1e6, 1e7, 1e8, 1e9, 1e10, 1e11, 1e12, 1e13, 1e14, 1e15];
        let b = self.b.get(self.p..)?;
        let mut i = 0;
        let neg = match b.first()? {
            b'-' => {
                i = 1;
                true
            }
            b'+' => {
                i = 1;
                false
            }
            _ => false,
        };
        let digits = |i: &mut usize| -> Option<(u64, usize)> {
            let (s, mut v) = (*i, 0u64);
            loop {
                let d = b.get(*i)?.wrapping_sub(b'0');
                if d > 9 {
                    let n = *i - s;
                    return (n <= 15).then_some((v, n));
                }
                v = v.wrapping_mul(10).wrapping_add(d as u64);
                *i += 1;
            }
        };
        let (v, n) = digits(&mut i)?;
        if b[i] == b'.' {
            i += 1;
            let (f, m) = digits(&mut i)?;
            if matches!(b[i], b'.' | b'-') {
                return None;
            }
            self.p += i;
            let r = v as f64 + f as f64 / TEN[m];
            return Some(Obj::Real(if neg { -r } else { r }));
        }
        // Un entero suelto puede empezar una referencia "n g R", salvo en el contenido de página.
        if n == 0 || b[i] == b'-' || !self.content && !neg {
            return None;
        }
        self.p += i;
        Some(Obj::Int(if neg { -(v as i64) } else { v as i64 }))
    }
    fn number(&mut self) -> Obj {
        if let Some(o) = self.quick() {
            return o;
        }
        self.number_slow()
    }
    fn number_slow(&mut self) -> Obj {
        let s = self.p;
        let mut neg = false;
        while let Some(c @ (b'+' | b'-')) = self.peek() {
            neg = c == b'-';
            self.p += 1;
        }
        let (mut v, mut digits) = (0i64, 0);
        let mut big = 0f64;
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => {
                    v = v.wrapping_mul(10).wrapping_add((c - b'0') as i64);
                    big = big * 10. + (c - b'0') as f64;
                    digits += 1;
                }
                b'-' if digits > 0 => {} // "12-34": Acrobat ignora el guion
                _ => break,
            }
            self.p += 1;
        }
        if self.peek() == Some(b'.') {
            self.p += 1;
            let (mut f, mut m) = (0f64, 1f64);
            while let Some(c) = self.peek() {
                match c {
                    b'0'..=b'9' => {
                        if m < 1e15 {
                            f = f * 10. + (c - b'0') as f64;
                            m *= 10.;
                        }
                    }
                    b'-' | b'.' => {}
                    _ => break,
                }
                self.p += 1;
            }
            let r = big + f / m;
            return Obj::Real(if neg { -r } else { r });
        }
        if digits == 0 {
            // Signo o basura: consumir la palabra para no quedarse en bucle.
            while let Some(c) = self.peek() {
                if !is_reg(c) {
                    break;
                }
                self.p += 1;
            }
            if self.p == s {
                self.p += 1;
            }
            return Obj::Int(0);
        }
        if digits > 18 {
            return Obj::Real(if neg { -big } else { big });
        }
        if !self.content && !neg {
            // ¿"n g R"?
            let save = self.p;
            if self.peek().is_some_and(is_ws) {
                self.skip_ws();
                let gs = self.p;
                let mut g = 0u32;
                while let Some(c @ b'0'..=b'9') = self.peek() {
                    g = g.wrapping_mul(10).wrapping_add((c - b'0') as u32);
                    self.p += 1;
                }
                if self.p > gs && self.p - gs < 6 {
                    self.skip_ws();
                    if self.peek() == Some(b'R') {
                        let nx = self.b.get(self.p + 1).copied();
                        if nx.is_none() {
                            self.hit_end = true;
                        }
                        if nx.map_or(true, |c| !is_reg(c)) {
                            self.p += 1;
                            return Obj::Ref(v as u32, g as u16);
                        }
                    }
                }
            }
            self.p = save;
        }
        Obj::Int(if neg { -v } else { v })
    }
    fn string(&mut self) -> Vec<u8> {
        self.p += 1;
        // Lo normal: sin paréntesis dentro ni nada que traducir.
        let b = &self.b[self.p.min(self.b.len())..];
        if let Some(n) = b.iter().position(|c| matches!(c, b'(' | b')' | b'\\' | b'\r')).filter(|n| b[*n] == b')') {
            self.p += n + 1;
            return b[..n].to_vec();
        }
        let mut o = Vec::new();
        let mut depth = 1;
        while let Some(c) = self.peek() {
            self.p += 1;
            match c {
                b'(' => {
                    depth += 1;
                    o.push(c);
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                    o.push(c);
                }
                b'\\' => {
                    let Some(e) = self.peek() else { break };
                    self.p += 1;
                    match e {
                        b'n' => o.push(10),
                        b'r' => o.push(13),
                        b't' => o.push(9),
                        b'b' => o.push(8),
                        b'f' => o.push(12),
                        b'\r' => {
                            if self.peek() == Some(b'\n') {
                                self.p += 1;
                            }
                        }
                        b'\n' => {}
                        b'0'..=b'7' => {
                            let mut v = (e - b'0') as u32;
                            for _ in 0..2 {
                                if let Some(c @ b'0'..=b'7') = self.peek() {
                                    v = v * 8 + (c - b'0') as u32;
                                    self.p += 1;
                                } else {
                                    break;
                                }
                            }
                            o.push(v as u8);
                        }
                        _ => o.push(e),
                    }
                }
                b'\r' => {
                    if self.peek() == Some(b'\n') {
                        self.p += 1;
                    }
                    o.push(b'\n');
                }
                _ => o.push(c),
            }
        }
        o
    }
    fn hex(&mut self) -> Vec<u8> {
        self.p += 1;
        let mut o = Vec::new();
        let mut hi = None;
        while let Some(c) = self.peek() {
            self.p += 1;
            if c == b'>' {
                break;
            }
            if let Some(v) = hexv(c) {
                match hi.take() {
                    None => hi = Some(v),
                    Some(h) => o.push(h * 16 + v),
                }
            }
        }
        if let Some(h) = hi {
            o.push(h * 16);
        }
        o
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numeros_rapidos_y_lentos_iguales() {
        let mut s = 3u64;
        let mut rnd = |n: u64| {
            s = s.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (s >> 33) % n
        };
        let mut quick = 0;
        for i in 0..300_000 {
            let mut t = String::new();
            for _ in 0..1 + rnd(if i % 9 == 0 { 24 } else { 9 }) {
                t.push(match rnd(40) {
                    0 => '-',
                    1 => '+',
                    2..=6 => '.',
                    7 => 'e',
                    _ => (b'0' + rnd(10) as u8) as char,
                });
            }
            t.push_str([" ", "\n", "/", "]", "m", ""][rnd(6) as usize]);
            for content in [true, false] {
                let (mut a, mut b) = (Lexer::new(t.as_bytes(), 0), Lexer::new(t.as_bytes(), 0));
                (a.content, b.content) = (content, content);
                let Some(x) = a.quick() else { continue };
                quick += 1;
                let y = b.number_slow();
                let same = match (&x, &y) {
                    (Obj::Real(p), Obj::Real(q)) => p.to_bits() == q.to_bits(),
                    (Obj::Int(p), Obj::Int(q)) => p == q,
                    _ => false,
                };
                assert!(same && a.p == b.p, "{t:?}: {x:?} en {} y {y:?} en {}", a.p, b.p);
            }
        }
        assert!(quick > 100_000);
    }
}
