//! Reparto del trabajo entre hilos.
#[cfg(not(target_arch = "wasm32"))]
use crate::{
    doc::Doc,
    interp::{self, Caches},
    raster::IRect,
};
use std::sync::atomic::{AtomicUsize, Ordering};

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
/// Hilos que conviene usar: las páginas corrientes tardan menos que arrancarlos.
#[cfg(not(target_arch = "wasm32"))]
pub fn threads(doc: &Doc, page: usize) -> usize {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    if doc.content_size(page) > 1 << 20 { n } else { 1 }
}

#[cfg(test)]
mod tests {
    #[test]
    fn conserva_el_orden() {
        for heavy in [false, true] {
            assert_eq!(super::map(1000, heavy, |i| i * i), (0..1000).map(|i| i * i).collect::<Vec<_>>());
        }
        assert!(super::map(0, true, |i| i).is_empty());
    }
}
