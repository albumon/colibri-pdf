//! Contenido de una página pesada en cadena: un hilo lo descomprime, otro lo separa en órdenes y
//! operandos, y varios lectores (uno por franja) las consumen según llegan. Nada se lee dos veces
//! y solo se retienen los trozos que a algún lector le quedan por ver.
use crate::doc::Doc;
use crate::obj::{Lexer, Obj};
use std::collections::VecDeque;
use std::sync::{Arc, Condvar, Mutex};

/// Trozos que el productor puede adelantarse a los lectores.
const AHEAD: usize = 32;
/// Órdenes y operandos por trozo.
const TOKENS: usize = 1 << 16;
/// Texto que se acumula antes de separar.
const TEXT: usize = 1 << 20;

// Cada elemento ocupa 8 bytes. Un número con decimales va tal cual; lo demás usa los patrones de
// "no es un número", que el lector de números nunca produce.
const OP: u64 = 0xfffc;
const INT: u64 = 0xfffd;
/// Cadena, nombre, lista…: posición en `rest`, donde se guarda su texto.
const REST: u64 = 0xfffe;
const LOW: u64 = (1 << 48) - 1;

struct Chunk {
    t: Vec<u64>,
    rest: Vec<u8>,
}
#[derive(Default)]
struct State {
    /// Trozos vivos y cuántos lectores faltan por acabar con cada uno.
    live: VecDeque<(Arc<Chunk>, usize)>,
    first: usize,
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
        let r = (0..n).map(|_| Reader { p: p.clone(), i: 0, cur: None, k: 0, over: false }).collect();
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
    /// Entrega un trozo; espera si va muy adelantado. False si ya no hay nadie leyendo.
    fn send(&self, c: Chunk) -> bool {
        let mut s = self.s.lock().unwrap();
        while s.live.len() >= AHEAD && s.readers > 0 {
            s = self.cv.wait(s).unwrap();
        }
        if s.readers == 0 {
            return false;
        }
        let n = s.readers;
        s.live.push_back((Arc::new(c), n));
        self.cv.notify_all();
        true
    }
    /// Separa el texto que llega por `rx` hasta que se acaba.
    pub fn split(&self, rx: std::sync::mpsc::Receiver<Vec<u8>>) {
        // Si algo falla aquí, los lectores no se quedan esperando.
        struct Close<'a>(&'a Pipe, bool);
        impl Drop for Close<'_> {
            fn drop(&mut self) {
                self.0.close(self.1);
            }
        }
        let mut done = Close(self, true);
        let mut text: Vec<u8> = vec![];
        let mut out = Chunk { t: Vec::with_capacity(TOKENS), rest: vec![] };
        let mut want = TEXT;
        let mut stop = false;
        loop {
            let more = match rx.recv() {
                Ok(b) => {
                    text.extend_from_slice(&b);
                    true
                }
                Err(_) => false,
            };
            if more && text.len() < want {
                continue;
            }
            let mut l = Lexer::new(&text, 0);
            l.content = true;
            let used = loop {
                let start = l.p;
                let o = l.obj();
                // Pegado al final puede faltar un pedazo: se repite cuando haya más texto.
                if more && l.p + 8 >= text.len() {
                    break start;
                }
                let Some(o) = o else {
                    // Datos dañados a medias: ahí se para también el lector directo.
                    stop |= l.p < text.len();
                    break l.p;
                };
                let v = match &o {
                    Obj::Real(r) if !r.is_nan() => r.to_bits(),
                    Obj::Int(i) if i.unsigned_abs() < 1 << 47 => INT << 48 | *i as u64 & LOW,
                    Obj::Op(b, n) if *n <= 6 => {
                        if &b[..*n as usize] == b"BI" {
                            return;
                        }
                        // Relleno con ceros: ninguna orden los lleva dentro.
                        b[..6].iter().rev().fold(OP, |v, b| v << 8 | *b as u64)
                    }
                    _ => {
                        let at = out.rest.len() as u64;
                        out.rest.extend_from_slice(&text[start..l.p]);
                        out.rest.push(b'\n');
                        REST << 48 | at
                    }
                };
                out.t.push(v);
                if out.t.len() >= TOKENS {
                    let full = std::mem::replace(&mut out, Chunk { t: Vec::with_capacity(TOKENS), rest: vec![] });
                    if !self.send(full) {
                        return;
                    }
                }
            };
            text.drain(..used);
            // Una cadena más larga que el margen: esperar el doble cada vez, no trozo a trozo.
            want = (text.len() * 2).max(TEXT);
            if !more || stop {
                break;
            }
        }
        done.1 = !self.send(out);
    }
}
/// Descomprime el contenido de la página y lo envía por orden.
pub fn feed(d: &Doc, page: usize, tx: std::sync::mpsc::SyncSender<Vec<u8>>) {
    let Some(p) = d.page(page) else { return };
    let one = |o: &Obj| {
        if let Obj::Stream(s) = d.resolve(o) {
            d.data_chunks(&s, &mut |b| tx.send(b.to_vec()).is_ok());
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
}
impl Reader {
    #[inline]
    pub fn obj(&mut self) -> Option<Obj> {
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
                        REST => {
                            let mut l = Lexer::new(&c.rest, (v & LOW) as usize);
                            l.content = true;
                            l.obj().unwrap_or(Obj::Null)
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
                self.cur = Some(c.0.clone());
                self.k = 0;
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
                    let got: Vec<String> = std::iter::from_fn(|| r.obj()).take(n).map(|o| format!("{o:?}")).collect();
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
        assert!(rs[0].obj().is_none() && p.unfit());
    }
}
