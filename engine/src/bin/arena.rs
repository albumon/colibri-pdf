//! Adaptador para pdf-arena: `colibri-arena fichero.pdf LADO_PX PREFIJO PAGINA...`
//! Dibuja cada página con el lado mayor a LADO_PX en PREFIJO_pN.ppm y escribe una línea JSON por paso.
use colibri::doc::{Doc, Source};
use colibri::interp::{self, Caches};
use colibri::raster::IRect;
use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicIsize, AtomicUsize, Ordering};
use std::time::Instant;

struct Disk(File, u64);
impl Source for Disk {
    fn len(&self) -> u64 {
        self.1
    }
    fn read(&self, off: u64, buf: &mut [u8]) {
        #[cfg(unix)]
        let _ = std::os::unix::fs::FileExt::read_exact_at(&self.0, buf, off);
        #[cfg(not(unix))]
        {
            use std::io::{Read, Seek, SeekFrom};
            let mut f = &self.0;
            let _ = f.seek(SeekFrom::Start(off)).and_then(|_| f.read_exact(buf));
        }
    }
}
fn open(p: &str) -> Option<Doc> {
    let f = File::open(p).ok()?;
    let n = f.metadata().ok()?.len();
    Doc::open(Box::new(Disk(f, n)), b"").ok()
}
/// Tope de memoria: un archivo malicioso acaba en un error limpio, no con la máquina de rodillas.
const MAX_MEM: isize = 16 << 30;
/// Tope de tiempo por página, con el mismo fin.
const MAX_TIME: u64 = 42;
struct Capped;
static HELD: AtomicIsize = AtomicIsize::new(0);
/// Lo que cada hilo tiene pedido sin haberlo sumado aún: con una sola cuenta, los hilos se pasarían
/// el tiempo quitándosela unos a otros.
const LOT: isize = 1 << 20;
thread_local!(static OWN: std::cell::Cell<isize> = const { std::cell::Cell::new(0) });
/// Suma `n` bytes. False si se pasa del tope.
#[inline]
fn count(n: isize) -> bool {
    let due = OWN.try_with(|o| {
        let v = o.get() + n;
        let small = v.abs() < LOT;
        o.set(if small { v } else { 0 });
        if small { 0 } else { v }
    });
    let v = due.unwrap_or(n);
    v == 0 || HELD.fetch_add(v, Ordering::Relaxed) + v <= MAX_MEM
}
static LAST: AtomicUsize = AtomicUsize::new(0);
extern "C" {
    fn _exit(c: i32) -> !;
}
fn give_up(why: &[u8]) -> ! {
    // Sin reservar memoria: puede llamarse desde el propio asignador.
    let mut b = [0u8; 160];
    let mut n = 0;
    let mut put = |s: &[u8]| {
        for c in s {
            if n < b.len() {
                b[n] = *c;
                n += 1;
            }
        }
    };
    let p = LAST.load(Ordering::Relaxed);
    let mut d = [0u8; 20];
    let (mut i, mut v) = (20, p);
    while v > 0 {
        i -= 1;
        d[i] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    if p > 0 {
        put(b"{\"paso\":\"pagina\",\"n\":");
        put(&d[i..]);
        put(b",\"error\":\"");
    } else {
        put(b"{\"paso\":\"abrir\",\"error\":\"");
    }
    put(why);
    put(b"\"}\n");
    let _ = std::io::stdout().write_all(&b[..n]);
    let _ = std::io::stdout().flush();
    unsafe { _exit(1) }
}
unsafe impl GlobalAlloc for Capped {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if !count(l.size() as isize) {
            give_up(b"demasiada memoria");
        }
        System.alloc(l)
    }
    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if !count(l.size() as isize) {
            give_up(b"demasiada memoria");
        }
        System.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        count(-(l.size() as isize));
        System.dealloc(p, l)
    }
}
#[global_allocator]
static ALLOC: Capped = Capped;

fn say(s: String) {
    let mut o = std::io::stdout().lock();
    let _ = writeln!(o, "{s}");
    let _ = o.flush();
}
fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    if a.len() < 4 {
        eprintln!("uso: colibri-arena fichero.pdf LADO_PX PREFIJO PAGINA [PAGINA...]");
        std::process::exit(2);
    }
    // Vigilante: si una página no acaba a tiempo, error y fuera.
    std::thread::spawn(|| {
        let (mut seen, mut t) = (0, Instant::now());
        loop {
            std::thread::sleep(std::time::Duration::from_millis(200));
            let p = LAST.load(Ordering::Relaxed);
            if p != seen {
                (seen, t) = (p, Instant::now());
            }
            if t.elapsed().as_secs() >= MAX_TIME {
                give_up(b"demasiado trabajo");
            }
        }
    });
    // El contenido puede anidarse mucho: hilo principal con pila de sobra.
    let t = std::thread::Builder::new().stack_size(512 << 20).spawn(move || run(&a)).expect("hilo");
    std::process::exit(t.join().unwrap_or(1));
}
fn run(a: &[String]) -> i32 {
    say(format!("{{\"paso\":\"motor\",\"nombre\":\"Colibrí\",\"version\":\"{}\"}}", env!("CARGO_PKG_VERSION")));
    let t = Instant::now();
    let Some(doc) = open(&a[0]) else {
        say("{\"paso\":\"abrir\",\"error\":\"no se puede abrir\"}".into());
        return 1;
    };
    let count = doc.page_count();
    say(format!("{{\"paso\":\"abrir\",\"s\":{:.6},\"paginas\":{count}}}", t.elapsed().as_secs_f64()));
    let side: f64 = a[1].parse::<f64>().unwrap_or(1000.).clamp(1., 20000.);
    let again = || open(&a[0]);
    std::thread::scope(|s| pages(a, &doc, side, colibri::par::Crew::new(s, &again)))
}
fn pages(a: &[String], doc: &Doc, side: f64, mut crew: colibri::par::Crew) -> i32 {
    let mut c = Caches::default();
    for n in a[3..].iter().filter_map(|n| n.parse::<usize>().ok()).filter(|n| *n > 0) {
        LAST.store(n, Ordering::Relaxed);
        let t = Instant::now();
        let done = doc.page(n - 1).and_then(|p| {
            let (_, w, h) = interp::page_matrix(p.crop, p.rotate, 1.);
            let (w, h) = (w * p.unit, h * p.unit);
            let m = w.max(h);
            let f = |v: f64| ((side * v / m + 0.5) as i32).max(1);
            let r = IRect::new(0, 0, f(w), f(h));
            let px = crew.page(doc, &mut c, n - 1, side / m, r)?;
            Some((px, r, w, h))
        });
        let Some((px, r, w, h)) = done else {
            say(format!("{{\"paso\":\"pagina\",\"n\":{n},\"error\":\"no se puede dibujar\"}}"));
            continue;
        };
        say(format!("{{\"paso\":\"pagina\",\"n\":{n},\"s\":{:.6},\"pt\":[{w:.3},{h:.3}],\"px\":[{},{}]}}", t.elapsed().as_secs_f64(), r.w(), r.h()));
        let mut b = format!("P6\n{} {}\n255\n", r.w(), r.h()).into_bytes();
        b.extend(px.iter().flat_map(|l| &l.px).flat_map(|p| [*p as u8, (p >> 8) as u8, (p >> 16) as u8]));
        if std::fs::write(format!("{}_p{n}.ppm", a[2]), b).is_err() {
            eprintln!("no se puede escribir {}_p{n}.ppm", a[2]);
            return 1;
        }
    }
    0
}
