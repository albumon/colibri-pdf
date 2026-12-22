//! Reparto de una página entre hilos: cada uno abre el documento por su cuenta y pinta una franja.
use crate::doc::Doc;
use crate::interp::{self, Caches};
use crate::raster::IRect;
use std::sync::atomic::{AtomicUsize, Ordering};

/// Pinta la zona `r` de la página. Con `n` > 1 reparte franjas; `open` debe dar un documento nuevo.
/// Devuelve los píxeles por filas, o None si la página no se puede dibujar.
pub fn page(open: &(dyn Fn() -> Option<Doc> + Sync), doc: &Doc, c: &Caches, page: usize, scale: f64, r: IRect, night: bool, n: usize) -> Option<Vec<u32>> {
    if n < 2 || r.h() < 64 {
        return interp::render(doc, c, page, scale, r, night).map(|l| l.px);
    }
    // Una franja por hilo: cada una vuelve a leer el contenido de la página, y eso manda.
    let step = r.h().div_ceil(n);
    let mut px = vec![0u32; r.w() * r.h()];
    let next = std::sync::Mutex::new(px.chunks_mut(step * r.w()).enumerate());
    let bad = AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..n {
            let go = || {
                let Some(d) = open() else {
                    bad.fetch_add(1, Ordering::Relaxed);
                    return;
                };
                let c = Caches::default();
                loop {
                    let Some((i, out)) = next.lock().unwrap().next() else { break };
                    let y = r.y0 + (i * step) as i32;
                    let b = IRect::new(r.x0, y, r.x1, y + (out.len() / r.w()) as i32);
                    match interp::render(&d, &c, page, scale, b, night) {
                        Some(l) => out.copy_from_slice(&l.px),
                        None => {
                            bad.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                }
            };
            // Pila amplia: el contenido anidado no debe agotar la de un hilo normal.
            let _ = std::thread::Builder::new().stack_size(256 << 20).spawn_scoped(s, go);
        }
    });
    (bad.load(Ordering::Relaxed) == 0).then_some(px)
}
/// Hilos que conviene usar: las páginas corrientes tardan menos que arrancarlos.
pub fn threads(doc: &Doc, page: usize) -> usize {
    let n = std::thread::available_parallelism().map_or(1, |n| n.get());
    if doc.content_size(page) > 1 << 20 { n } else { 1 }
}
