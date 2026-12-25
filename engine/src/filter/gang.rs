//! Un flujo Flate enorme, descomprimido entre varios hilos.
//!
//! El flujo se corta en partes iguales. En cada una se busca dónde empieza un bloque y se descomprime
//! desde ahí hasta el primer bloque de la parte siguiente. Las copias que miran más atrás de ese
//! comienzo quedan como huecos, que se rellenan cuando se sabe cómo acababa la parte anterior. Si el
//! comienzo de una parte no es justo el final de la anterior, esa parte se repite: lo que sale es
//! siempre lo mismo que descomprimiendo de corrido.
use super::*;
use std::collections::VecDeque;
use std::sync::{mpsc, Mutex};

/// Bytes comprimidos de cada parte, y los que se leen de más para acabar su último bloque.
const PART: u64 = 2 << 20;
const EXTRA: u64 = 512 << 10;
/// Lo más atrás que puede mirar una copia.
const WINDOW: usize = 32768;
/// Salida máxima de una parte: más allá se sigue de corrido, sin retener tanto.
const CAP: usize = 32 << 20;
/// Entre cuántos hilos conviene repartir un flujo de `len` bytes, si conviene.
pub fn team(len: u64) -> Option<usize> {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    (len >= 4 * PART && n > 2).then_some(n)
}

/// Un byte, o (desde `HOLE`) una posición de los 32 KB anteriores a la parte.
const HOLE: u16 = 0x8000;
impl Elem for u16 {
    #[inline(always)]
    fn lit(v: u8) -> u16 {
        v as u16
    }
}
struct Part {
    /// Primer bit y bit siguiente al último, desde el principio del flujo.
    start: Option<u64>,
    end: u64,
    /// Salida: primero con huecos y luego, si dejan de aparecer, sin ellos. De `raw`, desde `skip`.
    sym: Vec<u16>,
    raw: Vec<u8>,
    skip: usize,
    /// Ha llegado hasta donde debía. `last`: ahí termina el flujo.
    ok: bool,
    last: bool,
}
enum Job {
    /// Parte, dónde empiezan sus datos, los datos, su primer bit si se sabe y dónde parar.
    Open(usize, u64, Vec<u8>, Option<u64>, u64),
    /// Rellenar los huecos con el final de la parte anterior.
    Fill(usize, Part, Vec<u8>),
}
enum Done {
    Open(usize, Part),
    Fill(usize, Vec<u8>),
}

fn at(d: &[u8], bit: u64) -> Bits<&[u8]> {
    let mut r = Bits { b: d, p: (bit / 8) as usize, acc: 0, n: 0, over: 0 };
    r.fill();
    r.take((bit % 8) as u32);
    r
}
/// 57 bits, por lo menos, desde `bit`.
fn peek(d: &[u8], bit: u64) -> u64 {
    let p = (bit / 8) as usize;
    d.get(p..p + 8).map_or(0, |b| u64::from_le_bytes(b.try_into().unwrap())) >> (bit % 8)
}
/// ¿Reparten estos códigos todas las combinaciones de bits, sin que falte ni sobre ninguna?
fn whole(l: &[u8]) -> bool {
    l.iter().filter(|l| **l > 0).map(|l| 1u32 << (15 - l)).sum::<u32>() == 1 << 15
}
/// ¿Empieza en `bit` un bloque con códigos propios? No hay marca que lo diga, pero su cabecera
/// cumple tantas condiciones que por casualidad casi nunca pasa.
fn block(d: &[u8], bit: u64) -> bool {
    let w = peek(d, bit);
    // No es el último, es del tipo 2 y no declara más códigos de los que existen.
    if w & 7 != 4 || w >> 3 & 31 > 29 || w >> 8 & 31 > 29 {
        return false;
    }
    let (nl, nd, nc) = ((w >> 3 & 31) as usize + 257, (w >> 8 & 31) as usize + 1, (w >> 13 & 15) as usize + 4);
    let c = peek(d, bit + 17);
    let mut cl = [0u8; 19];
    for (k, i) in ORDER.iter().take(nc).enumerate() {
        cl[*i] = (c >> (3 * k) & 7) as u8;
    }
    if !whole(&cl) {
        return false;
    }
    let mut r = at(d, bit + 17 + 3 * nc as u64);
    let h = Huff::new(&cl, 7, false);
    let mut l = [0u8; 320];
    let mut i = 0;
    while i < nl + nd {
        r.fill();
        let Some(s) = r.sym(&h) else { return false };
        let (v, n) = match s {
            0..=15 => (s as u8, 1),
            16 if i == 0 => return false,
            16 => (l[i - 1], 3 + r.bits(2)),
            17 => (0, 3 + r.bits(3)),
            _ => (0, 11 + r.bits(7)),
        };
        if i + n as usize > nl + nd {
            return false;
        }
        l[i..i + n as usize].fill(v);
        i += n as usize;
    }
    let far = &l[nl..nl + nd];
    r.over == 0 && l[256] > 0 && whole(&l[..nl]) && (whole(far) || far.iter().filter(|l| **l > 0).count() < 2)
}
/// Descomprime `d`, que empieza en el byte `base` del flujo, desde el bit `from` (o el primer bloque
/// que haya) hasta el primer bloque que empiece en `stop` o después. `back`: lo que salió justo antes.
fn open(d: &[u8], base: u64, from: Option<(u64, &[u8])>, stop: u64, spare: Vec<u16>) -> Part {
    let zero = base * 8;
    let end = (d.len() as u64 * 8).min(stop - zero);
    let mut p = Part { start: None, end: 0, sym: vec![], raw: vec![], skip: 0, ok: false, last: false };
    let Some(first) = from.map(|f| f.0 - zero).or_else(|| (0..end).find(|b| block(d, *b))) else { return p };
    p.start = Some(first + zero);
    let mut bit = first;
    if let Some((_, back)) = from {
        p.raw = back.to_vec();
        p.skip = back.len();
    } else {
        // Primero con huecos. Se deja en cuanto en los últimos 32 KB no queda ninguno.
        let mut o = spare;
        o.clear();
        o.reserve(d.len() * 5);
        o.extend((0..WINDOW as u16).map(|i| HOLE | i));
        let (mut w, mut keep, mut clean) = (WINDOW, WINDOW, false);
        let ok = blocks(&mut at(d, bit), 12, &mut o, &mut w, CAP, &mut |_, _| None, &mut |b, o, w| {
            (bit, keep) = (b, w);
            clean = o[w - WINDOW..w].iter().fold(0, |a, v| a | v) < HOLE;
            b < end && !clean
        });
        p.last = ok && bit < end && !clean;
        o.truncate(if p.last { w } else { keep });
        if !clean || bit >= end || !ok {
            p.end = bit + zero;
            p.ok = ok;
            p.sym = o;
            return p;
        }
        p.raw = o[keep - WINDOW..].iter().map(|v| *v as u8).collect();
        p.skip = WINDOW;
        p.sym = o;
    }
    let (mut w, mut keep) = (p.skip, p.skip);
    let ok = blocks(&mut at(d, bit), 12, &mut p.raw, &mut w, CAP, &mut |_, _| None, &mut |b, _, w| {
        (bit, keep) = (b, w);
        b < end
    });
    p.last = ok && bit < end;
    p.raw.truncate(if p.last { w } else { keep });
    p.ok = ok;
    p.end = bit + zero;
    p
}
impl Part {
    fn holes(&self) -> &[u16] {
        self.sym.get(WINDOW..).unwrap_or(&[])
    }
    /// Los últimos 32 KB, contando con los de antes.
    fn tail(&self, back: &[u8]) -> Vec<u8> {
        let (sym, raw) = (self.holes(), &self.raw[self.skip..]);
        let r = raw.len().min(WINDOW);
        let s = sym.len().min(WINDOW - r);
        let mut o = vec![0; WINDOW.saturating_sub(r + s + back.len())];
        o.extend_from_slice(&back[(back.len() + r + s).saturating_sub(WINDOW).min(back.len())..]);
        fill(&sym[sym.len() - s..], back, &mut o);
        o.extend_from_slice(&raw[raw.len() - r..]);
        o
    }
    /// Toda la salida, sin huecos.
    fn whole(&mut self, back: &[u8]) -> Vec<u8> {
        if self.holes().is_empty() && self.skip == 0 {
            return std::mem::take(&mut self.raw);
        }
        let raw = &self.raw[self.skip..];
        let mut o = Vec::with_capacity(self.holes().len() + raw.len());
        fill(self.holes(), back, &mut o);
        o.extend_from_slice(raw);
        o
    }
}
/// Añade `sym` a `o` con los huecos sacados de `back`.
fn fill(sym: &[u16], back: &[u8], o: &mut Vec<u8>) {
    // Lo que vale cada elemento posible: así no hay que distinguir.
    let mut t = vec![0u8; 1 << 16];
    (0..256).for_each(|i| t[i] = i as u8);
    t[HOLE as usize..][..back.len()].copy_from_slice(back);
    let t: &[u8; 1 << 16] = t[..].try_into().unwrap();
    o.extend(sym.iter().map(|v| t[*v as usize]));
}
/// `spare`: memoria de partes ya acabadas.
fn work(j: Job, spare: &Mutex<Vec<Vec<u16>>>) -> Done {
    match j {
        Job::Open(k, base, d, from, stop) => {
            let old = if from.is_none() { spare.lock().unwrap().pop() } else { None };
            Done::Open(k, open(&d, base, from.map(|b| (b, &[][..])), stop, old.unwrap_or_default()))
        }
        Job::Fill(k, mut p, back) => {
            let o = p.whole(&back);
            spare.lock().unwrap().push(std::mem::take(&mut p.sym));
            Done::Fill(k, o)
        }
    }
}

/// Descomprime los `len` bytes que da `read` (posición y dónde dejarlos) entre `threads` hilos. `out`
/// recibe la salida por orden y dice si quiere más.
pub fn inflate(len: u64, threads: usize, read: &mut dyn FnMut(u64, &mut [u8]), out: &mut dyn FnMut(Vec<u8>) -> bool) {
    let n = len.div_ceil(PART) as usize;
    let mut data = |k: usize| {
        let a = k as u64 * PART;
        let mut b = vec![0; (PART + EXTRA).min(len - a) as usize];
        read(a, &mut b);
        b
    };
    let stop = |k: usize| if k + 1 < n { (k as u64 + 1) * PART * 8 } else { u64::MAX };
    let (tx, jobs) = mpsc::channel::<Job>();
    let (done, rx) = mpsc::channel::<Done>();
    let jobs = Mutex::new(jobs);
    let spare = Mutex::new(vec![]);
    // Bit por el que va lo ya ordenado y lo último que ha salido, por si hay que seguir de corrido.
    let mut rest: Option<(u64, Vec<u8>)> = None;
    std::thread::scope(|s| {
        for _ in 0..threads {
            let (jobs, spare, done) = (&jobs, &spare, done.clone());
            s.spawn(move || loop {
                let j = jobs.lock().unwrap().recv();
                let Ok(j) = j else { return };
                if done.send(work(j, spare)).is_err() {
                    return;
                }
            });
        }
        drop(done);
        // Partes pedidas, puestas en orden y entregadas; `total` se sabe al llegar al final.
        let (mut sent, mut set, mut gone, mut total) = (0, 0, 0, n);
        let mut opened: VecDeque<Option<Part>> = VecDeque::new();
        let mut ready: VecDeque<Option<Vec<u8>>> = VecDeque::new();
        let (mut bit, mut back) = (0, vec![]);
        while gone < total {
            while sent < n && sent < gone + threads + 2 {
                let d = data(sent);
                let from = (sent == 0).then(|| header(&d) as u64 * 8);
                bit = from.unwrap_or(bit);
                let _ = tx.send(Job::Open(sent, sent as u64 * PART, d, from, stop(sent)));
                opened.push_back(None);
                ready.push_back(None);
                sent += 1;
            }
            match rx.recv() {
                Ok(Done::Open(k, p)) if k >= set => opened[k - set] = Some(p),
                Ok(Done::Fill(k, v)) => ready[k - gone] = Some(v),
                // Partes de después del final.
                Ok(_) => {}
                Err(_) => return,
            }
            while set < total && opened.front().is_some_and(|p| p.is_some()) {
                let mut p = opened.pop_front().flatten().unwrap();
                if p.start != Some(bit) || !p.ok {
                    // No empezaba donde se creía: se repite, ya sabiendo lo de antes.
                    p = open(&data(set), set as u64 * PART, Some((bit, &back)), stop(set), vec![]);
                }
                if !p.ok {
                    // Datos dañados, bloques enormes o que se expanden sin medida.
                    rest = Some((bit, std::mem::take(&mut back)));
                    total = set;
                    break;
                }
                let next = p.tail(&back);
                bit = p.end;
                if p.last {
                    total = set + 1;
                }
                let _ = tx.send(Job::Fill(set, p, std::mem::replace(&mut back, next)));
                set += 1;
            }
            while ready.front().is_some_and(|v| v.is_some()) {
                gone += 1;
                if !out(ready.pop_front().flatten().unwrap()) {
                    rest = None;
                    drop(tx);
                    return;
                }
            }
        }
        drop(tx);
    });
    let Some((bit, back)) = rest else { return };
    let mut pos = bit / 8;
    let mut next = |b: &mut Vec<u8>| {
        let k = (len - pos).min(1 << 20) as usize;
        let a = b.len();
        b.resize(a + k, 0);
        read(pos, &mut b[a..]);
        pos += k as u64;
        pos < len
    };
    let mut c = Chunks { buf: vec![], next: &mut next, end: false };
    c.more(&mut 0);
    resume(c, bit % 8, &back, &mut |b| out(b.to_vec()));
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Escribe Deflate con códigos inventados: válido, aunque no comprima mucho.
    #[derive(Default)]
    struct Pack {
        z: Vec<u8>,
        acc: u64,
        n: u32,
        o: Vec<u8>,
        seed: u64,
    }
    impl Pack {
        fn put(&mut self, v: u64, k: u32) {
            self.acc |= v << self.n;
            self.n += k;
            while self.n >= 8 {
                self.z.push(self.acc as u8);
                self.acc >>= 8;
                self.n -= 8;
            }
        }
        /// Los códigos de Huffman van con el bit alto delante.
        fn code(&mut self, v: u32, k: u32) {
            self.put((v.reverse_bits() >> (32 - k)) as u64, k);
        }
        fn rnd(&mut self, m: u64) -> u64 {
            self.seed ^= self.seed << 13;
            self.seed ^= self.seed >> 7;
            self.seed ^= self.seed << 17;
            self.seed % m
        }
        /// Bloque con códigos propios: 226 símbolos de 8 bits y 60 de 9; distancias, 2 de 4 y 28 de 5.
        fn block(&mut self, items: usize, far: u64, last: bool) {
            self.put(last as u64 | 2 << 1 | 29 << 3 | 29 << 8 | 15 << 13, 17);
            // Códigos de longitud: solo 4, 5, 8 y 9, de dos bits.
            ORDER.iter().for_each(|i| self.put(if [4, 5, 8, 9].contains(i) { 2 } else { 0 }, 3));
            for i in 0..316 {
                self.code(if i < 226 { 2 } else if i < 286 { 3 } else if i < 288 { 0 } else { 1 }, 2);
            }
            let sym = |p: &mut Pack, s: u32| if s < 226 { p.code(s, 8) } else { p.code(452 + s - 226, 9) };
            for _ in 0..items {
                let d = 1 + self.rnd(far) as usize;
                if self.rnd(3) > 0 && d <= self.o.len() {
                    // Copia de 3 a 10 bytes.
                    let len = self.rnd(8) as usize;
                    sym(self, 257 + len as u32);
                    let k = DB.iter().rposition(|b| *b as usize <= d).unwrap();
                    if k < 2 { self.code(k as u32, 4) } else { self.code(4 + k as u32 - 2, 5) }
                    self.put((d - DB[k] as usize) as u64, (k as u32 / 2).saturating_sub(1));
                    (0..len + 3).for_each(|_| self.o.push(self.o[self.o.len() - d]));
                } else {
                    let v = self.rnd(256) as u8;
                    sym(self, v as u32);
                    self.o.push(v);
                }
            }
            sym(self, 256);
        }
        fn stored(&mut self, len: usize, last: bool) {
            self.put(last as u64, 3);
            self.put(0, (8 - self.n) % 8);
            self.put(len as u64, 16);
            self.put(!len as u64 & 0xffff, 16);
            for _ in 0..len {
                let v = self.rnd(256) as u8;
                self.put(v as u64, 8);
                self.o.push(v);
            }
        }
    }
    fn run(z: &[u8], max: usize) -> Vec<u8> {
        let mut o = vec![];
        inflate(z.len() as u64, 3, &mut |p, b| b.copy_from_slice(&z[p as usize..p as usize + b.len()]), &mut |b| {
            o.extend(b);
            o.len() < max
        });
        o
    }
    #[test]
    fn a_trozos_sale_lo_mismo() {
        for (kind, far) in [(0, 32768), (1, 300), (2, 32768)] {
            let mut p = Pack { z: vec![0x78, 0x9c], seed: 88172645463325252 + kind, ..Default::default() };
            // Copias lejanas (los huecos no se acaban nunca), cercanas, y mezcla con bloques sin comprimir.
            while p.z.len() < 7 << 20 {
                match kind {
                    2 if p.z.len() / (900 << 10) % 2 == 1 => p.stored(60_000, false),
                    _ => p.block(30_000, far, false),
                }
            }
            p.block(1000, far, true);
            p.put(0, 7);
            let (z, o) = (&p.z, &p.o);
            assert!(super::super::inflate(z) == *o, "de corrido {kind}");
            assert!(run(z, usize::MAX) == *o, "entre varios {kind}");
            // Con basura detrás, cortado y dañado: lo mismo que de corrido.
            let mut more = z.clone();
            more.extend_from_slice(&z[2..3 << 20]);
            assert!(run(&more, usize::MAX) == *o, "con más detrás {kind}");
            for (cut, bad) in [(5 << 20, None), (z.len(), Some(3 << 20))] {
                let mut z = z[..cut].to_vec();
                if let Some(b) = bad {
                    z[b..b + 40].fill(0xff);
                }
                let (a, b) = (super::super::inflate(&z), run(&z, usize::MAX));
                let k = a.len().min(b.len());
                assert!(a.len().abs_diff(b.len()) < 64 && a[..k] == b[..k], "{kind} {cut} {bad:?}: {} {}", a.len(), b.len());
            }
            assert!(run(z, 1000).len() >= 1000);
        }
    }
}
