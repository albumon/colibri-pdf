//! Reparto del trabajo entre hilos.
#[cfg(not(target_arch = "wasm32"))]
use crate::{
    doc::Doc,
    interp::{self, Caches, Layer},
    raster::IRect,
};
use std::sync::atomic::{AtomicUsize, Ordering};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Arc;
use std::sync::{mpsc, Mutex};

/// Calcula f(0)..f(n), en orden; con `heavy`, repartido entre hilos. En WebAssembly, uno tras otro.
pub fn map<T: Send>(n: usize, heavy: bool, f: impl Fn(usize) -> T + Sync) -> Vec<T> {
    let threads = if heavy && !cfg!(target_arch = "wasm32") { std::thread::available_parallelism().map_or(1, |n| n.get()).min(n) } else { 1 };
    if threads < 2 {
        return (0..n).map(f).collect();
    }
    let next = AtomicUsize::new(0);
    let mut all: Vec<(usize, T)> = std::thread::scope(|s| {
        let t: Vec<_> = (0..threads)
            .map(|_| {
                s.spawn(|| {
                    let mut v = vec![];
                    loop {
                        let i = next.fetch_add(1, Ordering::Relaxed);
                        if i >= n {
                            return v;
                        }
                        v.push((i, f(i)));
                    }
                })
            })
            .collect();
        t.into_iter().flat_map(|t| t.join().unwrap_or_else(|e| std::panic::resume_unwind(e))).collect()
    });
    all.sort_unstable_by_key(|x| x.0);
    all.into_iter().map(|x| x.1).collect()
}

/// Hilos entre los que repartir una tarea.
fn hands(heavy: bool) -> usize {
    if heavy && !cfg!(target_arch = "wasm32") { std::thread::available_parallelism().map_or(1, |n| n.get()) } else { 1 }
}
/// Aplica `f` a cada elemento con su posición; con `heavy`, repartidos entre hilos.
pub fn each<T: Send>(v: impl Iterator<Item = T> + Send, heavy: bool, f: impl Fn(usize, T) + Sync) {
    let n = hands(heavy);
    if n < 2 {
        return v.enumerate().for_each(|(i, x)| f(i, x));
    }
    let v = Mutex::new(v.enumerate());
    let work = || loop {
        let Some((i, x)) = v.lock().unwrap_or_else(|e| e.into_inner()).next() else { return };
        f(i, x);
    };
    std::thread::scope(|s| {
        for _ in 1..n {
            s.spawn(work);
        }
        work();
    });
}
/// Trabajo en dos pasos: `read` va por orden en un solo hilo y llena un buzón; `write` lo vacía en
/// cualquiera. Los buzones se reutilizan.
pub fn relay<B: Default + Send, O: Send>(jobs: impl Iterator<Item = (usize, O)>, heavy: bool, mut read: impl FnMut(usize, &mut B), write: impl Fn(&mut B, O) + Sync) {
    let n = hands(heavy);
    if n < 2 {
        let mut b = B::default();
        for (y, o) in jobs {
            read(y, &mut b);
            write(&mut b, o);
        }
        return;
    }
    let (tx, rx) = mpsc::sync_channel::<(B, O)>(n * 2);
    let (back, spare) = mpsc::channel::<B>();
    let rx = Mutex::new(rx);
    let work = |back: mpsc::Sender<B>| loop {
        let Ok((mut b, o)) = rx.lock().unwrap_or_else(|e| e.into_inner()).recv() else { return };
        write(&mut b, o);
        let _ = back.send(b);
    };
    std::thread::scope(|s| {
        for _ in 1..n {
            let back = back.clone();
            s.spawn(|| work(back));
        }
        for (y, o) in jobs {
            let mut b = spare.try_recv().unwrap_or_default();
            read(y, &mut b);
            if tx.send((b, o)).is_err() {
                break;
            }
        }
        drop(tx);
        work(back);
    });
}

/// Pinta la zona `r` de la página. Con `n` > 1 reparte franjas; `open` debe dar un documento nuevo.
/// Devuelve los píxeles por filas, o None si la página no se puede dibujar.
#[cfg(not(target_arch = "wasm32"))]
pub fn page(open: &(dyn Fn() -> Option<Doc> + Sync), doc: &Doc, c: &Caches, page: usize, scale: f64, r: IRect, night: bool, n: usize) -> Option<Vec<u32>> {
    if n < 2 || r.h() < 64 {
        return interp::render(doc, c, page, scale, r, night).map(|l| l.px);
    }
    // Una franja por hilo, y el contenido servido a todas por una cadena común.
    let step = r.h().div_ceil(n);
    let bands = r.h().div_ceil(step);
    for piped in [true, false] {
        let mut px = vec![0u32; r.w() * r.h()];
        let bad = AtomicUsize::new(0);
        let (pipe, readers) = crate::pipe::Pipe::new(if piped { bands } else { 0 });
        let mut readers = readers.into_iter();
        std::thread::scope(|s| {
            if piped {
                let (tx, rx) = std::sync::mpsc::sync_channel(4);
                s.spawn(move || {
                    if let Some(d) = open() {
                        crate::pipe::feed(&d, page, tx);
                    }
                });
                s.spawn(|| pipe.split(rx));
            }
            for (i, out) in px.chunks_mut(step * r.w()).enumerate() {
                let (reader, bad) = (readers.next(), &bad);
                let go = move || {
                    let y = r.y0 + (i * step) as i32;
                    let b = IRect::new(r.x0, y, r.x1, y + (out.len() / r.w()) as i32);
                    let l = open().and_then(|d| interp::render_from(&d, &Caches::default(), page, scale, b, night, reader));
                    match l {
                        Some(l) => out.copy_from_slice(&l.px),
                        None => {
                            bad.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                };
                // Pila amplia: el contenido anidado no debe agotar la de un hilo normal.
                if std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, go).is_err() {
                    bad.fetch_add(1, Ordering::Relaxed);
                }
            }
        });
        // Con imágenes en línea la cadena no sirve: se repite leyendo cada hilo el contenido.
        if !piped || !pipe.unfit() {
            return (bad.load(Ordering::Relaxed) == 0).then_some(px);
        }
    }
    None
}
/// Franja de una página: por dónde empieza cada una se reparte según acaban las anteriores.
#[cfg(not(target_arch = "wasm32"))]
struct Job {
    page: usize,
    scale: f64,
    r: IRect,
    step: usize,
    next: AtomicUsize,
    pool: Arc<interp::Pool>,
    out: mpsc::Sender<(usize, Option<Layer>)>,
}
#[cfg(not(target_arch = "wasm32"))]
impl Job {
    /// Pinta franjas mientras queden.
    fn work(&self, d: &Doc, c: &mut Caches) {
        c.pool = Some(self.pool.clone());
        loop {
            let i = self.next.fetch_add(1, Ordering::Relaxed);
            let y = self.r.y0 as i64 + i as i64 * self.step as i64;
            if y >= self.r.y1 as i64 {
                break;
            }
            let b = IRect::new(self.r.x0, y as i32, self.r.x1, (y + self.step as i64).min(self.r.y1 as i64) as i32);
            let _ = self.out.send((i, interp::render(d, c, self.page, self.scale, b, false)));
        }
        c.pool = None;
    }
}
/// Hilos que ayudan a pintar páginas grandes. Se crean con la primera y conservan entre página y
/// página el documento abierto, los tipos de letra y las letras ya dibujadas.
#[cfg(not(target_arch = "wasm32"))]
pub struct Crew<'s, 'e> {
    s: &'s std::thread::Scope<'s, 'e>,
    open: &'e (dyn Fn() -> Option<Doc> + Sync),
    mates: Vec<mpsc::Sender<Arc<Job>>>,
}
#[cfg(not(target_arch = "wasm32"))]
impl<'s, 'e> Crew<'s, 'e> {
    pub fn new(s: &'s std::thread::Scope<'s, 'e>, open: &'e (dyn Fn() -> Option<Doc> + Sync)) -> Self {
        Crew { s, open, mates: vec![] }
    }
    fn hire(&mut self, n: usize) {
        while self.mates.len() < n {
            let (tx, rx) = mpsc::channel::<Arc<Job>>();
            let open = self.open;
            let go = move || {
                let Some(d) = open() else { return };
                let mut c = Caches::default();
                for j in rx {
                    j.work(&d, &mut c);
                }
            };
            if std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(self.s, go).is_err() {
                return;
            }
            self.mates.push(tx);
        }
    }
    /// Pinta la zona `r` de la página y devuelve sus franjas, de arriba abajo; None si no se puede.
    pub fn page(&mut self, doc: &Doc, c: &mut Caches, page: usize, scale: f64, r: IRect) -> Option<Vec<Layer>> {
        let n = std::thread::available_parallelism().map_or(1, |n| n.get());
        if n > 1 && doc.content_size(page) > 1 << 20 {
            return self::page(self.open, doc, c, page, scale, r, false, n).map(|px| vec![Layer { r, px }]);
        }
        // En una página corriente se tarda más en repartir que en pintar.
        if n < 2 || r.w() * r.h() < LARGE {
            return interp::render(doc, c, page, scale, r, false).map(|l| vec![l]);
        }
        self.hire(n - 1);
        let (tx, rx) = mpsc::channel();
        let step = r.h().div_ceil(n * 2).max(16);
        let j = Arc::new(Job { page, scale, r, step, next: AtomicUsize::new(0), pool: Arc::default(), out: tx });
        for m in &self.mates {
            let _ = m.send(j.clone());
        }
        j.work(doc, c);
        drop(j);
        // Se cierra solo cuando todos han soltado el encargo.
        let mut v: Vec<_> = rx.iter().take(r.h().div_ceil(step)).collect();
        v.sort_unstable_by_key(|x| x.0);
        (v.len() == r.h().div_ceil(step)).then(|| v.into_iter().map(|x| x.1).collect())?
    }
}
/// Píxeles a partir de los que se reparte una página ligera.
#[cfg(not(target_arch = "wasm32"))]
const LARGE: usize = 1 << 22;

#[cfg(test)]
mod tests {
    #[test]
    fn conserva_el_orden() {
        for heavy in [false, true] {
            assert_eq!(super::map(1000, heavy, |i| i * i), (0..1000).map(|i| i * i).collect::<Vec<_>>());
        }
        assert!(super::map(0, true, |i| i).is_empty());
    }
    #[test]
    fn todo_llega_a_su_sitio() {
        for heavy in [false, true] {
            let mut v = vec![0; 1000];
            super::each(v.iter_mut(), heavy, |i, o| *o = i * i);
            assert!(v.iter().enumerate().all(|(i, o)| *o == i * i));
            let mut v = vec![0; 1000];
            let mut sum = 0;
            let read = |i, b: &mut Vec<usize>| {
                sum += i;
                b.clear();
                b.push(sum);
            };
            super::relay(v.iter_mut().enumerate(), heavy, read, |b, o| *o = b[0]);
            assert!(v.iter().enumerate().all(|(i, o)| *o == i * (i + 1) / 2));
        }
    }
}
