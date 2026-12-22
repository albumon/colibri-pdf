//! Interfaz C mínima para WebAssembly. Cada worker tiene su propia instancia.
use crate::api::{self, Dests};
use crate::doc::{Doc, OpenErr, Source};
use crate::interp::{self, Caches, Layer};
use crate::raster::IRect;
use crate::text;
use std::cell::RefCell;

#[link(wasm_import_module = "h")]
extern "C" {
    /// Lectura síncrona de un rango del archivo (FileReaderSync en el worker).
    fn read(off: f64, ptr: *mut u8, len: usize);
    fn glyph(ch: u32, flags: u32, ptr: *mut u8) -> u32;
    fn log(ptr: *const u8, len: usize);
}
struct Host(u64);
impl Source for Host {
    fn len(&self) -> u64 {
        self.0
    }
    fn read(&self, off: u64, b: &mut [u8]) {
        unsafe { read(off as f64, b.as_mut_ptr(), b.len()) }
    }
}
fn host_glyph(ch: u32, fl: u32, o: &mut [u8]) -> bool {
    unsafe { glyph(ch, fl, o.as_mut_ptr()) != 0 }
}
#[derive(Default)]
struct State {
    doc: Option<Doc>,
    caches: Caches,
    dests: Option<Dests>,
    layer: Option<Layer>,
    out: Vec<u8>,
}
thread_local! {
    static S: RefCell<State> = Default::default();
}
fn put(s: &mut State, b: Vec<u8>) -> usize {
    s.out = b;
    s.out.len()
}
#[no_mangle]
pub extern "C" fn buf(n: usize) -> *mut u8 {
    S.with(|s| {
        let s = &mut *s.borrow_mut();
        s.out = vec![0; n];
        s.out.as_mut_ptr()
    })
}
#[no_mangle]
pub extern "C" fn out() -> *const u8 {
    S.with(|s| s.borrow().out.as_ptr())
}
/// 0 correcto, 1 no es PDF, 2 contraseña, 3 cifrado no admitido. La clave va en `buf`.
#[no_mangle]
pub extern "C" fn open(len: f64) -> u32 {
    std::panic::set_hook(Box::new(|i| {
        let m = i.to_string();
        unsafe { log(m.as_ptr(), m.len()) }
    }));
    S.with(|s| {
        let s = &mut *s.borrow_mut();
        s.caches = Caches::default();
        s.caches.host_fn.set(Some(host_glyph));
        s.dests = None;
        s.doc = None;
        match Doc::open(Box::new(Host(len as u64)), &s.out) {
            Ok(d) => {
                s.doc = Some(d);
                0
            }
            Err(OpenErr::NotPdf) => 1,
            Err(OpenErr::Password) => 2,
            Err(OpenErr::Unsupported) => 3,
        }
    })
}
/// Giro extra en grados para todo el documento.
#[no_mangle]
pub extern "C" fn turn(deg: i32) {
    S.with(|s| {
        if let Some(d) = &s.borrow().doc {
            d.turn.set(deg)
        }
    })
}
/// what: 0 datos, 1 tamaños (f32), 2 índice, 3 texto de página, 4 enlaces de página.
#[no_mangle]
pub extern "C" fn query(what: u32, page: usize) -> usize {
    S.with(|s| {
        let s = &mut *s.borrow_mut();
        let Some(d) = &s.doc else { return 0 };
        if matches!(what, 2 | 4) && s.dests.is_none() {
            s.dests = Some(Dests::new());
        }
        let b = match what {
            0 => api::info(d).into_bytes(),
            1 => api::sizes(d).iter().flat_map(|f| f.to_le_bytes()).collect(),
            2 => api::outline(d, s.dests.as_ref().unwrap()).into_bytes(),
            3 => api::runs(&text::page(d, &s.caches, page)).into_bytes(),
            5 => api::flat(&text::page(d, &s.caches, page)).into_bytes(),
            _ => api::links(d, s.dests.as_ref().unwrap(), page).into_bytes(),
        };
        put(s, b)
    })
}
/// Devuelve un puntero a w·h píxeles RGBA, o 0.
#[no_mangle]
pub extern "C" fn render(page: usize, scale: f64, x: i32, y: i32, w: i32, h: i32, night: u32) -> *const u32 {
    S.with(|s| {
        let s = &mut *s.borrow_mut();
        let Some(d) = &s.doc else { return std::ptr::null() };
        s.layer = None;
        s.layer = interp::render(d, &s.caches, page, scale, IRect::new(x, y, x + w, y + h), night != 0);
        s.layer.as_ref().map_or(std::ptr::null(), |l| l.px.as_ptr())
    })
}
