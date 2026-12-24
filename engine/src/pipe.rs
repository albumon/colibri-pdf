//! Contenido de una página pesada en cadena: un hilo lo descomprime, otro lo parte por donde no
//! corta nada, unos cuantos separan cada pieza en órdenes y operandos, y varios lectores (uno por
//! franja) las consumen por orden según llegan. Nada se lee dos veces y solo se retienen los trozos
//! que a algún lector le quedan por ver.
//!
//! De paso se anota qué ocupa cada relleno y dónde empieza cada renglón suelto: a quien no le toquen
//! se los salta enteros.
use crate::doc::Doc;
use crate::obj::{Lexer, Obj};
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
    /// Colocar el renglón con esta matriz (o, si es relativo, con este desplazamiento) y mostrar un
    /// solo texto antes de cerrar el objeto de texto.
    Show([f64; 6], bool),
}
#[derive(Default)]
struct Chunk {
    t: Vec<u64>,
    rest: Vec<u8>,
    /// Primer elemento de cada marca y primero de después, por orden.
    marks: Vec<(usize, usize, Mark)>,
}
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
    /// Renglón en curso: dónde empieza, cómo se coloca y si ya se ha mostrado el texto.
    show: Option<(usize, [f64; 6], bool, bool)>,
    /// Dentro de un objeto de texto.
    text: bool,
}
impl Split {
    fn new(first: bool) -> Split {
        let out = Chunk { t: Vec::with_capacity(TOKENS), ..Default::default() };
        Split { out, names: [(0, 0); 8], k: 0, arg: 0, clean: first, fill: None, show: None, text: false }
    }
    /// Cierra el trozo y empieza otro; lo que estuviera a medias queda sin marca.
    fn take(&mut self) -> Chunk {
        let next = Split::new(self.clean && self.fill.is_none());
        std::mem::replace(self, next).out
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
            *o = match v >> 48 {
                INT => (((v << 16) as i64) >> 16) as f64,
                OP | REST | STR => return None,
                _ => f64::from_bits(*v),
            };
        }
        o.iter().all(|v| v.is_finite()).then_some(o)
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
        match op {
            b"m" | b"l" | b"v" | b"y" | b"re" | b"c" | b"h" => {
                if self.clean && matches!(op, b"m" | b"re") {
                    self.fill = Some((self.arg, [f64::MAX, f64::MAX, f64::MIN, f64::MIN]));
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
            b"f" | b"F" | b"f*" => {
                if let (Some((at, b)), true) = (self.fill.take(), none) {
                    self.out.marks.push((at, end + 1, Mark::Fill(b)));
                }
                self.clean = true;
            }
            b"S" | b"s" | b"B" | b"B*" | b"b" | b"b*" | b"n" => (self.fill, self.clean) = (None, true),
            // Recorte pendiente: lo aplica la siguiente orden de pintar.
            b"W" | b"W*" => (self.fill, self.clean) = (None, false),
            _ => self.fill = None,
        }
        // Renglones.
        self.text = self.text && op != b"ET" || op == b"BT";
        self.show = match op {
            b"Tm" if self.text => self.nums::<6>().map(|m| (self.arg, m, false, false)),
            b"Td" if self.text => self.nums::<2>().map(|d| (self.arg, [1., 0., 0., 1., d[0], d[1]], true, false)),
            b"Tj" | b"TJ" if end == self.arg + 1 => self.show.filter(|s| !s.3).map(|s| (s.0, s.1, s.2, true)),
            b"ET" => {
                if let (Some((at, m, rel, true)), true) = (self.show, none) {
                    self.out.marks.push((at, end, Mark::Show(m, rel)));
                }
                None
            }
            _ => None,
        };
    }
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
    /// False si hay algo tan raro que no se puede asegurar cómo lo leerá el lector normal.
    fn scan(&mut self, t: &[u8]) -> bool {
        // Hasta el penúltimo: algunos signos van de dos en dos.
        while self.p + 8 < t.len() {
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
    /// Separa la pieza `n`. False si no hay que seguir.
    fn piece(&self, n: usize, text: &[u8]) -> bool {
        let mut w = Split::new(n == 0);
        let mut l = Lexer::new(text, 0);
        l.content = true;
        loop {
            let start = l.p;
            let Some(o) = l.obj() else { break };
            if !w.push(&o, &text[start..l.p]) {
                self.close(true);
                return false;
            }
            if w.out.t.len() >= TOKENS * 4 && !self.send(n, w.take(), false, false) {
                return false;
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
        let (tx, jobs) = std::sync::mpsc::sync_channel::<(usize, Vec<u8>)>(hands);
        let jobs = Mutex::new(jobs);
        std::thread::scope(|s| {
            for _ in 0..hands {
                s.spawn(|| {
                    let _c = Close(self);
                    loop {
                        let job = jobs.lock().unwrap().recv();
                        let Ok((n, text)) = job else { return };
                        if !self.piece(n, &text) {
                            // Lo que quede por leer ya no le sirve a nadie, pero hay que recogerlo.
                            while jobs.lock().unwrap().recv().is_ok() {}
                            return;
                        }
                    }
                });
            }
            let _c = Close(self);
            let (mut text, mut n) = (vec![], 0);
            let mut cut = Cutter::default();
            let mut fine = true;
            for b in rx {
                text.extend_from_slice(&b);
                fine = fine && cut.scan(&text);
                if fine && text.len() >= TEXT && cut.cut > 0 {
                    let rest = text.split_off(cut.cut);
                    let piece = std::mem::replace(&mut text, rest);
                    cut.p -= cut.cut;
                    cut.cut = 0;
                    if self.s.lock().unwrap().end || tx.send((n, piece)).is_err() {
                        return;
                    }
                    n += 1;
                }
            }
            let _ = tx.send((n, text));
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
            d.data_chunks(&s, &mut |b| b.chunks(1 << 20).all(|b| tx.send(b.to_vec()).is_ok()));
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
        if self.k != self.at {
            return None;
        }
        let c = &self.cur.as_ref()?.marks;
        let m = c[self.mk].2;
        self.mk += 1;
        self.at = c.get(self.mk).map_or(usize::MAX, |m| m.0);
        Some(m)
    }
    /// Se salta entero lo que anunciaba la última marca.
    pub fn skip(&mut self) {
        if let Some(c) = &self.cur {
            self.k = c.marks[self.mk - 1].1;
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
                self.at = c.0.marks.first().map_or(usize::MAX, |m| m.0);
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
            s.live.pop_front();
            s.first += 1;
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
        let marks = |t: &str| {
            let (p, mut rs) = Pipe::new(1);
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            tx.send(t.as_bytes().to_vec()).unwrap();
            drop(tx);
            p.split(rx);
            let (r, mut memo) = (&mut rs[0], Memo::default());
            std::iter::from_fn(|| r.obj(&mut memo).map(|_| r.mark())).flatten().collect::<Vec<_>>()
        };
        let fill = |b| Mark::Fill(b);
        assert_eq!(marks("0 g 1 2 m 5 -3 l 4 9 l h f 1 g 0 0 2 -3 re f*"), [fill([1., -3., 5., 9.]), fill([0., -3., 2., 0.])]);
        assert_eq!(marks("0 g BT 1 2 Td (a) Tj ET BT /F 1 Tf 1 0 0 1 5 6 Tm [(a)] TJ ET"), [Mark::Show([1., 0., 0., 1., 1., 2.], true), Mark::Show([1., 0., 0., 1., 5., 6.], false)]);
        // Con un recorte pendiente, un trazado empezado o más de un texto no se puede saltar nada.
        for t in ["W 0 0 1 1 re f", "1 1 l 0 0 m 1 1 l f", "0 0 1 1 re S", "0 0 1 1 re W n", "BT 1 2 Td (a) Tj (b) Tj ET", "1 2 Td (a) Tj ET", "0 0 1 1 re 2 w f"] {
            assert_eq!(marks(&format!("0 g {t}")), [], "{t}");
        }
    }
}
