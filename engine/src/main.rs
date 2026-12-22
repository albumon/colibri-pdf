//! Interfaz de línea de comandos.
use colibri::doc::{Doc, Source};
use colibri::interp::{self, Caches};
use colibri::raster::IRect;
use std::fs::File;
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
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
fn open(p: &str, pw: &str) -> Doc {
    let f = File::open(p).unwrap_or_else(|e| fail(&format!("no se puede abrir {p}: {e}")));
    let n = f.metadata().map(|m| m.len()).unwrap_or(0);
    Doc::open(Box::new(Disk(f, n)), pw.as_bytes()).unwrap_or_else(|e| {
        fail(match e {
            colibri::doc::OpenErr::Password => "el documento pide contraseña (--clave)",
            colibri::doc::OpenErr::Unsupported => "cifrado no admitido",
            _ => "no es un PDF legible",
        })
    })
}
fn fail(m: &str) -> ! {
    eprintln!("error: {m}");
    std::process::exit(1)
}

const HELP: &str = "colibri — motor PDF sin dependencias

  colibri info    archivo.pdf
  colibri texto   archivo.pdf [--paginas 1-3]
  colibri dibuja  archivo.pdf [--paginas 1-3] [--escala 2] [--noche] [--salida prefijo]
  colibri prueba  archivo.pdf [--escala 1.5] [--hilos 1]

Opción común: --clave contraseña";

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let opt = |k: &str| a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).cloned();
    let (Some(cmd), Some(file)) = (a.first(), a.get(1)) else {
        println!("{HELP}");
        return;
    };
    let pw = opt("--clave").unwrap_or_default();
    let scale: f64 = opt("--escala").and_then(|s| s.parse().ok()).unwrap_or(1.5);
    let t0 = Instant::now();
    let doc = open(file, &pw);
    let n = doc.page_count();
    let t_open = t0.elapsed();
    let range: Vec<usize> = match opt("--paginas") {
        Some(s) => {
            let mut p = s.split('-').map(|x| x.parse::<usize>().unwrap_or(1).max(1));
            let a = p.next().unwrap_or(1);
            (a - 1..p.next().unwrap_or(a).min(n)).collect()
        }
        None => (0..n).collect(),
    };
    let night = a.iter().any(|x| x == "--noche");
    let threads: usize = opt("--hilos").and_then(|s| s.parse().ok()).unwrap_or(if cmd == "prueba" { 1 } else { std::thread::available_parallelism().map_or(1, |v| v.get()) });
    let draw = |doc: &Doc, c: &Caches, i: usize| {
        let p = doc.page(i)?;
        let (_, w, h) = interp::page_matrix(p.crop, p.rotate, scale);
        let k = scale * p.unit;
        interp::render(doc, c, i, scale, IRect::new(0, 0, (w * k).round().max(1.) as i32, (h * k).round().max(1.) as i32), night)
    };
    match &cmd[..] {
        "info" => println!("{}", colibri::api::info(&doc)),
        "texto" => {
            let c = Caches::default();
            let mut o = std::io::stdout().lock();
            for i in range {
                let _ = writeln!(o, "{}\x0c", colibri::text::plain(&colibri::text::page(&doc, &c, i)));
            }
        }
        "dibuja" | "prueba" => {
            let next = AtomicUsize::new(0);
            let out = opt("--salida").unwrap_or("pagina-".into());
            let save = cmd == "dibuja";
            let t = Instant::now();
            std::thread::scope(|s| {
                for _ in 0..threads.min(range.len().max(1)) {
                    s.spawn(|| {
                        let doc = open(file, &pw);
                        let c = Caches::default();
                        loop {
                            let k = next.fetch_add(1, Ordering::Relaxed);
                            let Some(&i) = range.get(k) else { break };
                            let Some(l) = draw(&doc, &c, i) else { continue };
                            if save {
                                let mut b = format!("P6 {} {} 255\n", l.r.w(), l.r.h()).into_bytes();
                                b.extend(l.px.iter().flat_map(|p| [*p as u8, (p >> 8) as u8, (p >> 16) as u8]));
                                if let Err(e) = std::fs::write(format!("{out}{:04}.ppm", i + 1), b) {
                                    fail(&e.to_string());
                                }
                            }
                        }
                    });
                }
            });
            let el = t.elapsed().as_secs_f64();
            eprintln!("apertura {:.2} ms · {} páginas en {:.1} ms · {:.0} páginas/s", t_open.as_secs_f64() * 1e3, range.len(), el * 1e3, range.len() as f64 / el);
        }
        _ => println!("{HELP}"),
    }
}
