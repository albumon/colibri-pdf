//! Intérprete de contenido: estado gráfico, pintura, composición y extracción de texto.
use crate::color::Cs;
use crate::doc::{norm, Doc};
use crate::font::{Char, Font, Glyph};
use crate::image::{self, bilinear, mix, mul, pack, Img};
use crate::obj::*;
use crate::pipe::{Lines, Mark, Memo, Reader};
use crate::raster::{self, IRect, Mat, Path, Raster, Seg, Sink, Stroke};
use crate::shade::{self, night};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Mutex, OnceLock};

pub struct Layer {
    pub r: IRect,
    pub px: Vec<u32>,
}
impl Layer {
    fn new(r: IRect, c: u32) -> Layer {
        let n = r.w() * r.h();
        // Pedir y devolver bloques grandes al sistema por cada grupo cuesta más que pintarlo.
        let old = SPARE.with(|s| {
            let mut s = s.borrow_mut();
            let i = s.iter().position(|v| (n..=n.saturating_mul(4)).contains(&v.capacity()))?;
            Some(s.swap_remove(i))
        });
        let px = match old {
            Some(mut v) => {
                v.clear();
                v.resize(n, c);
                v
            }
            None => {
                let mut v = vec![c; n];
                // Recién pedida, la memoria a cero no existe hasta que se toca, y leerla antes de
                // escribir la hace pasar dos veces por el sistema: se toca escribiendo.
                if c == 0 && n > 1 << 14 {
                    v.iter_mut().step_by(1 << 10).for_each(|p| *p = std::hint::black_box(0));
                }
                v
            }
        };
        Layer { r, px }
    }
    /// Deja la memoria para la siguiente capa.
    fn done(self) {
        let n = self.px.capacity();
        if (1 << 12..=SPARE_MAX).contains(&n) {
            SPARE.with(|s| {
                let mut s = s.borrow_mut();
                if s.iter().map(|v| v.capacity()).sum::<usize>() + n > SPARE_MAX {
                    s.clear();
                }
                s.push(self.px);
            });
        }
    }
    fn line(&self, y: i32, x0: i32, x1: i32) -> &[u32] {
        let o = (y - self.r.y0) as usize * self.r.w();
        &self.px[o + (x0 - self.r.x0) as usize..o + (x1 - self.r.x0) as usize]
    }
    #[inline]
    fn row(&mut self, y: i32, x0: i32, x1: i32) -> &mut [u32] {
        let o = (y - self.r.y0) as usize * self.r.w();
        &mut self.px[o + (x0 - self.r.x0) as usize..o + (x1 - self.r.x0) as usize]
    }
}
/// Píxeles que se guardan como mucho para reutilizar, por hilo.
const SPARE_MAX: usize = 4 << 20;
thread_local!(static SPARE: RefCell<Vec<Vec<u32>>> = const { RefCell::new(vec![]) });
/// Máscara de 8 bits; fuera de `r` vale `out`.
pub struct Mask {
    r: IRect,
    a: Vec<u8>,
    out: u8,
    /// Si está, sustituye a `a`.
    runs: Option<Runs>,
}
/// Recorte por tramos: por fila, intervalos cubiertos en orden. Lo que falta es cero.
#[derive(Default)]
struct Runs {
    /// Primer tramo de cada fila, con uno de más al final.
    at: Vec<u32>,
    v: Vec<(i32, i32, u8)>,
}
impl Runs {
    fn row(&self, i: usize) -> &[(i32, i32, u8)] {
        &self.v[self.at[i] as usize..self.at[i + 1] as usize]
    }
}
/// Reúne tramos según salen del rasterizador, cruzándolos con un recorte anterior.
struct Cut<'a> {
    y0: i32,
    o: Runs,
    old: Option<&'a Mask>,
    /// Posición en la fila del recorte anterior.
    k: usize,
}
impl Cut<'_> {
    fn end(mut self, rows: usize) -> Runs {
        self.o.at.resize(rows + 1, self.o.v.len() as u32);
        self.o
    }
    #[inline]
    fn put(&mut self, x0: i32, x1: i32, a: u8) {
        if a > 0 {
            let s = *self.o.at.last().unwrap() as usize;
            match self.o.v[s..].last_mut() {
                Some(l) if l.1 == x0 && l.2 == a => l.1 = x1,
                _ => self.o.v.push((x0, x1, a)),
            }
        }
    }
}
impl Sink for Cut<'_> {
    #[inline]
    fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
        let i = (y - self.y0) as usize;
        if self.o.at.len() <= i {
            self.o.at.resize(i + 1, self.o.v.len() as u32);
            self.k = 0;
        }
        let Some(m) = self.old else { return self.put(x0, x1, a) };
        if y < m.r.y0 || y >= m.r.y1 {
            return;
        }
        let row = m.runs.as_ref().unwrap().row((y - m.r.y0) as usize);
        while self.k < row.len() && row[self.k].1 <= x0 {
            self.k += 1;
        }
        let mut k = self.k;
        while k < row.len() && row[k].0 < x1 {
            let (p, q, b) = row[k];
            self.put(p.max(x0), q.min(x1), mul8(a, b));
            k += 1;
        }
    }
}
impl Mask {
    /// ¿Deja pasar `r` entero, sin tocarlo?
    fn open(&self, r: &IRect) -> bool {
        let Some(rs) = &self.runs else { return false };
        r.y0 >= self.r.y0 && r.y1 <= self.r.y1 && (r.y0..r.y1).all(|y| {
            let row = rs.row((y - self.r.y0) as usize);
            row.get(row.partition_point(|q| q.1 <= r.x0)).is_some_and(|q| q.0 <= r.x0 && q.1 >= r.x1 && q.2 == 255)
        })
    }
    #[inline]
    fn apply(&self, y: i32, x0: i32, cov: &mut [u8]) {
        let n = cov.len();
        if let Some(rs) = &self.runs {
            if y < self.r.y0 || y >= self.r.y1 {
                cov.fill(0);
                return;
            }
            let mut p = 0;
            let row = rs.row((y - self.r.y0) as usize);
            for &(a, b, m) in &row[row.partition_point(|r| r.1 <= x0)..] {
                if a >= x0.saturating_add(n as i32) {
                    break;
                }
                let (a, b) = ((a - x0).clamp(0, n as i32) as usize, (b - x0).clamp(0, n as i32) as usize);
                if a >= b {
                    continue;
                }
                cov[p..a].fill(0);
                if m < 255 {
                    cov[a..b].iter_mut().for_each(|c| *c = mul8(*c, m));
                }
                p = b;
            }
            cov[p..].fill(0);
            return;
        }
        let iny = y >= self.r.y0 && y < self.r.y1;
        let (a, b) = ((self.r.x0 - x0).clamp(0, n as i32) as usize, (self.r.x1 - x0).clamp(0, n as i32) as usize);
        let (a, b) = if iny && a < b { (a, b) } else { (n, n) };
        if self.out < 255 {
            let o = self.out;
            cov[..a].iter_mut().for_each(|c| *c = mul8(*c, o));
            cov[b..].iter_mut().for_each(|c| *c = mul8(*c, o));
        }
        if a < b {
            let o = (y - self.r.y0) as usize * self.r.w() + (x0 + a as i32 - self.r.x0) as usize;
            for (c, m) in cov[a..b].iter_mut().zip(&self.a[o..o + b - a]) {
                *c = mul8(*c, *m);
            }
        }
    }
}
#[inline(always)]
fn mul8(a: u8, b: u8) -> u8 {
    let t = a as u32 * b as u32 + 128;
    ((t + (t >> 8)) >> 8) as u8
}

#[derive(Clone)]
struct Paint {
    cs: Arc<Cs>,
    rgb: [u8; 3],
    pat: Option<(Obj, u32)>,
}
#[derive(Clone)]
struct Gs {
    ctm: Mat,
    clip: IRect,
    mask: Option<Rc<Mask>>,
    smask: Option<Rc<Mask>>,
    fill: Paint,
    stroke: Paint,
    line: Stroke,
    fa: f64,
    sa: f64,
    blend: Blend,
    font: Option<Rc<Font>>,
    size: f64,
    tc: f64,
    tw: f64,
    tz: f64,
    tl: f64,
    rise: f64,
    mode: i64,
    /// Funciones de transferencia por canal (/TR).
    tr: Option<Rc<[[u8; 256]; 3]>>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Blend {
    Normal,
    Multiply,
    Screen,
    Overlay,
    Darken,
    Lighten,
    Dodge,
    Burn,
    Hard,
    Soft,
    Difference,
    Exclusion,
    Hue,
    Saturation,
    Color,
    Luminosity,
}
fn blend_of(n: &str) -> Option<Blend> {
    use Blend::*;
    Some(match n {
        "Normal" | "Compatible" => Normal,
        "Multiply" => Multiply,
        "Screen" => Screen,
        "Overlay" => Overlay,
        "Darken" => Darken,
        "Lighten" => Lighten,
        "ColorDodge" => Dodge,
        "ColorBurn" => Burn,
        "HardLight" => Hard,
        "SoftLight" => Soft,
        "Difference" => Difference,
        "Exclusion" => Exclusion,
        "Hue" => Hue,
        "Saturation" => Saturation,
        "Color" => Color,
        "Luminosity" => Luminosity,
        _ => return None,
    })
}

struct GlyphBm {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    a: Vec<u8>,
}
#[derive(Hash, PartialEq, Eq, Clone, Copy)]
struct GKey(u32, u32, [u32; 4], u8, u8);

/// Dibuja un carácter con una fuente del sistema: 128×128, em de 96 px, origen (16, 96).
pub type HostGlyph = fn(ch: u32, flags: u32, out: &mut [u8]) -> bool;

/// Mosaicos dentro de mosaicos: en el navegador manda la pila de 4 MB.
const MOSAICS: u32 = if cfg!(target_arch = "wasm32") { 40 } else { 200 };

/// Lo que un grupo hereda de quien lo dibuja y puede verse en él.
#[derive(PartialEq, Eq, Hash)]
struct FKey(u8, u32, u32, [u8; 3], [u8; 3], [u64; 2], u8, bool);
/// Celda de mosaico: objeto, medidas, color (si no trae el suyo), modo noche y cómo se pinta (promediada,
/// girada y con las líneas finas sin engordar): a otra escala, una celda de las mismas medidas no es la misma.
#[derive(PartialEq, Eq, Hash)]
struct CKey(u32, i32, i32, Option<[u8; 3]>, bool, [bool; 3]);
/// Textura y sus reducciones sucesivas a la mitad.
struct Mips(Vec<Img>);
impl Mips {
    fn new(i: Img) -> Mips {
        let mut v = vec![i];
        while v.last().unwrap().w > 1 || v.last().unwrap().h > 1 {
            let a = v.last().unwrap();
            let (w, h) = (a.w.div_ceil(2), a.h.div_ceil(2));
            let mut px = Vec::with_capacity(w * h);
            for y in 0..h {
                for x in 0..w {
                    let g = |x: usize, y: usize| a.px[y.min(a.h - 1) * a.w + x.min(a.w - 1)];
                    let s = [g(2 * x, 2 * y), g(2 * x + 1, 2 * y), g(2 * x, 2 * y + 1), g(2 * x + 1, 2 * y + 1)];
                    let rb = s.iter().map(|p| p & 0xff00ff).sum::<u32>() + 0x20002;
                    let ag = s.iter().map(|p| p >> 8 & 0xff00ff).sum::<u32>() + 0x20002;
                    px.push((rb >> 2 & 0xff00ff) | (ag << 6 & 0xff00ff00));
                }
            }
            v.push(Img { w, h, px, stencil: false });
        }
        Mips(v)
    }
}
/// Celda pintada y, si es pequeña, sus sumas acumuladas para promediar por área.
struct Cell_ {
    w: usize,
    h: usize,
    px: Vec<u32>,
    sum: Vec<[f64; 4]>,
}
impl Cell_ {
    fn new(w: usize, h: usize, px: Vec<u32>, sums: bool) -> Cell_ {
        let mut sum = vec![];
        if sums {
            sum = vec![[0f64; 4]; (w + 1) * (h + 1)];
            for y in 0..h {
                let mut row = [0f64; 4];
                for x in 0..w {
                    let p = px[y * w + x];
                    for (k, r) in row.iter_mut().enumerate() {
                        *r += (p >> (8 * k) & 255) as f64;
                    }
                    let up = sum[y * (w + 1) + x + 1];
                    sum[(y + 1) * (w + 1) + x + 1] = std::array::from_fn(|k| up[k] + row[k]);
                }
            }
        }
        Cell_ { w, h, px, sum }
    }
    /// Suma de la celda repetida sin fin sobre [0, u] × [0, v], en píxeles de celda.
    fn upto(&self, u: f64, v: f64) -> [f64; 4] {
        let (w, h) = (self.w as f64, self.h as f64);
        let (a, b) = ((u / w).floor(), (v / h).floor());
        let part = |x: f64, y: f64| -> [f64; 4] {
            let (x, y) = (x.clamp(0., w), y.clamp(0., h));
            let (i, j) = ((x as usize).min(self.w - 1), (y as usize).min(self.h - 1));
            let (fx, fy) = (x - i as f64, y - j as f64);
            let g = |i: usize, j: usize| &self.sum[j * (self.w + 1) + i];
            let (p, q, r, s) = (g(i, j), g(i + 1, j), g(i, j + 1), g(i + 1, j + 1));
            std::array::from_fn(|k| (p[k] * (1. - fx) + q[k] * fx) * (1. - fy) + (r[k] * (1. - fx) + s[k] * fx) * fy)
        };
        let (x, y) = (u - a * w, v - b * h);
        if a == 0. && b == 0. {
            return part(x, y);
        }
        let (t, c, r, p) = (part(w, h), part(w, y), part(x, h), part(x, y));
        std::array::from_fn(|k| a * b * t[k] + a * c[k] + b * r[k] + p[k])
    }
    /// Color medio del rectángulo.
    fn mean(&self, u0: f64, v0: f64, u1: f64, v1: f64) -> u32 {
        // Cerca del origen, para no perder precisión en las restas.
        let (du, dv) = ((u0 / self.w as f64).floor() * self.w as f64, (v0 / self.h as f64).floor() * self.h as f64);
        let (u0, v0, u1, v1) = (u0 - du, v0 - dv, u1 - du, v1 - dv);
        let (a, b, c, d) = (self.upto(u0, v0), self.upto(u1, v0), self.upto(u0, v1), self.upto(u1, v1));
        let n = (u1 - u0) * (v1 - v0);
        let f = |k: usize| ((a[k] + d[k] - b[k] - c[k]) / n + 0.5).clamp(0., 255.) as u32;
        let al = f(3);
        pack(f(0).min(al), f(1).min(al), f(2).min(al), al)
    }
}

/// Cachés que sobreviven entre páginas y escalas.
#[derive(Default)]
pub struct Caches {
    fonts: RefCell<HashMap<u32, Rc<Font>>>,
    /// Fuentes escritas dentro de los recursos, sin número de objeto. Guardar el diccionario
    /// impide que su dirección se reutilice.
    inline: RefCell<HashMap<*const Dict, (Rc<Dict>, Rc<Font>)>>,
    glyphs: RefCell<HashMap<GKey, Rc<GlyphBm>>>,
    gbytes: Cell<usize>,
    images: RefCell<Vec<((u32, i32), Arc<Img>)>>,
    /// Imágenes en común con otros hilos que pintan la misma página.
    pub pool: Option<Arc<Pool>>,
    host: RefCell<HashMap<(char, u32), Option<Rc<Img>>>>,
    content: RefCell<Option<(usize, Rc<Vec<u8>>)>>,
    next_id: Cell<u32>,
    /// Grupos diminutos muy repetidos: dibujos por formulario y texturas ya hechas.
    seen: RefCell<HashMap<u32, u32>>,
    forms: RefCell<HashMap<FKey, Rc<Mips>>>,
    /// Formularios en los que algo puede mezclarse con el fondo.
    blends: RefCell<HashMap<u32, bool>>,
    /// Celdas de mosaico ya pintadas.
    cells: RefCell<HashMap<CKey, Rc<Cell_>>>,
    held: Cell<usize>,
    pub host_fn: Cell<Option<HostGlyph>>,
}
const IMG_CACHE: usize = 96 << 20;
/// Imágenes ya descodificadas que se reparten varios hilos: la primera vez la prepara uno y los
/// demás la esperan.
#[derive(Default)]
pub struct Pool(Mutex<HashMap<(u32, i32), Slot>>);
type Slot = Arc<OnceLock<Option<Arc<Img>>>>;
impl Pool {
    fn get(&self, key: (u32, i32), load: impl FnOnce() -> Option<Img>) -> Option<Arc<Img>> {
        let slot = {
            let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
            let held: usize = m.values().filter_map(|s| s.get()?.as_ref()).map(|i| i.px.len() * 4).sum();
            if held > IMG_CACHE {
                m.clear();
            }
            m.entry(key).or_default().clone()
        };
        slot.get_or_init(|| load().map(Arc::new)).clone()
    }
}

/// Carácter extraído, en puntos de página ya rotada (origen arriba a la izquierda).
pub struct TextChar {
    pub s: Rc<crate::text::Letter>,
    pub x: f32,
    pub y: f32,
    /// Vector de avance.
    pub dx: f32,
    pub dy: f32,
    pub size: f32,
    /// 1 negrita, 2 cursiva, 4 serif, 8 monoespaciada, 16 vertical
    pub flags: u8,
}

pub struct Render<'a> {
    doc: &'a Doc,
    c: &'a Caches,
    layer: Layer,
    rs: Raster,
    gs: Gs,
    stack: Vec<Gs>,
    base: Mat,
    night: bool,
    nocolor: bool,
    /// Dentro de una letra de fuente Type3.
    letter: bool,
    hidden: u32,
    depth: u32,
    cov: Vec<u8>,
    src: Vec<u32>,
    text: Option<Vec<TextChar>>,
    /// Mosaicos abiertos en este momento.
    path: Vec<u32>,
    calls: u32,
    /// Contenido de la página servido por otro hilo.
    pipe: Option<Reader>,
    page_area: f64,
    /// Dentro de un grupo de knockout: lo que había al empezarlo (None, transparente).
    knock: Option<Option<Rc<Layer>>>,
    /// Se está pintando solo la forma de un objeto: todo opaco, sin mezclas ni máscaras suaves.
    shape: bool,
}

/// De dónde salen las órdenes de un contenido.
enum Ops<'a> {
    Text(Lexer<'a>),
    Pipe(Reader, Memo),
}
impl Ops<'_> {
    #[inline]
    fn obj(&mut self) -> Option<Obj> {
        match self {
            Ops::Text(l) => l.obj(),
            Ops::Pipe(r, memo) => r.obj(memo),
        }
    }
}
enum Source<'b> {
    Solid(u32),
    Row(&'b dyn Fn(i32, i32, &mut [u32])),
}

// ---------- Destinos de cobertura ----------
struct Solid<'a> {
    l: &'a mut Layer,
    c: u32,
    opaque: bool,
}
impl Sink for Solid<'_> {
    #[inline]
    fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
        let c = self.c;
        let row = self.l.row(y, x0, x1);
        if a == 255 && self.opaque {
            row.fill(c);
        } else {
            let s = mul(c, a as u32);
            let ia = 255 - (s >> 24);
            for d in row {
                *d = s + mul(*d, ia);
            }
        }
    }
}
/// Color liso a través de un recorte por tramos.
struct Thru<'a, 'b> {
    s: Solid<'a>,
    m: &'b Mask,
    y: i32,
    k: usize,
}
impl Sink for Thru<'_, '_> {
    #[inline]
    fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
        if y < self.m.r.y0 || y >= self.m.r.y1 {
            return;
        }
        if y != self.y {
            (self.y, self.k) = (y, 0);
        }
        let row = self.m.runs.as_ref().unwrap().row((y - self.m.r.y0) as usize);
        while self.k < row.len() && row[self.k].1 <= x0 {
            self.k += 1;
        }
        let mut k = self.k;
        while k < row.len() && row[k].0 < x1 {
            let (p, q, b) = row[k];
            self.s.span(y, p.max(x0), q.min(x1), mul8(a, b));
            k += 1;
        }
    }
}
struct Cover<'a, 'b> {
    l: &'a mut Layer,
    cov: &'a mut Vec<u8>,
    buf: &'a mut Vec<u32>,
    src: &'b Source<'b>,
    masks: [Option<&'b Mask>; 2],
    alpha: u8,
    blend: Blend,
}
impl Sink for Cover<'_, '_> {
    #[inline]
    fn span(&mut self, _y: i32, x0: i32, x1: i32, a: u8) {
        let o = self.l.r.x0;
        self.cov[(x0 - o) as usize..(x1 - o) as usize].fill(a);
    }
    fn row(&mut self, y: i32, x0: i32, x1: i32) {
        let o = self.l.r.x0;
        let cov = &mut self.cov[(x0 - o) as usize..(x1 - o) as usize];
        composite(self.l, cov, self.buf, self.src, &self.masks, self.alpha, self.blend, y, x0);
        cov.fill(0);
    }
}
#[allow(clippy::too_many_arguments)]
fn composite(l: &mut Layer, cov: &mut [u8], buf: &mut Vec<u32>, src: &Source, masks: &[Option<&Mask>; 2], alpha: u8, blend: Blend, y: i32, x0: i32) {
    for m in masks.iter().flatten() {
        m.apply(y, x0, cov);
    }
    if alpha < 255 {
        cov.iter_mut().for_each(|c| *c = mul8(*c, alpha));
    }
    let n = cov.len();
    if buf.len() < n {
        buf.resize(n, 0);
    }
    let s = &mut buf[..n];
    match src {
        Source::Solid(c) => s.fill(*c),
        Source::Row(f) => f(y, x0, s),
    }
    let d = l.row(y, x0, x0 + n as i32);
    if blend == Blend::Normal {
        // De 16 en 16: casi todo es "nada", "todo opaco" o "todo cubierto".
        for ((d, s), c) in d.chunks_mut(16).zip(s.chunks(16)).zip(cov.chunks(16)) {
            let (or, and) = c.iter().fold((0, 255), |(o, a), v| (o | v, a & v));
            if or == 0 {
                continue;
            }
            if and == 255 {
                if s.iter().fold(u32::MAX, |a, p| a & p) >> 24 == 255 {
                    d.copy_from_slice(s);
                } else if s.iter().fold(0, |a, p| a | p) != 0 {
                    for (d, s) in d.iter_mut().zip(s) {
                        *d = s + mul(*d, 255 - (s >> 24));
                    }
                }
                continue;
            }
            for ((d, s), c) in d.iter_mut().zip(s).zip(c) {
                let p = mul(*s, *c as u32);
                *d = p + mul(*d, 255 - (p >> 24));
            }
        }
    } else {
        blend_row(d, s, cov, blend);
    }
}
fn blend_row(d: &mut [u32], s: &[u32], cov: &[u8], blend: Blend) {
    // Las mezclas corrientes se pueden hacer con enteros y sin deshacer la opacidad. `f` recibe
    // fondo y dibujo, premultiplicados, y sus opacidades; da el canal multiplicado por 255.
    #[inline(always)]
    fn go(d: &mut [u32], s: &[u32], cov: &[u8], f: impl Fn(u32, u32, u32, u32) -> u32) {
        for ((d, s), c) in d.iter_mut().zip(s).zip(cov) {
            let p = mul(*s, *c as u32);
            let (sa, da) = (p >> 24, *d >> 24);
            let a = (255 * (sa + da) - sa * da + 127) / 255;
            let g = |i: u32| ((f(*d >> i & 255, p >> i & 255, da, sa) + 127) / 255).min(a) << i;
            let v = g(0) | g(8) | g(16) | a << 24;
            *d = if sa == 0 { *d } else { v };
        }
    }
    // Lo que se ve de cada uno donde no está el otro.
    let rest = |b: u32, s: u32, da: u32, sa: u32| b * (255 - sa) + s * (255 - da);
    match blend {
        Blend::Multiply => go(d, s, cov, |b, s, da, sa| rest(b, s, da, sa) + b * s),
        Blend::Screen => go(d, s, cov, |b, s, _, _| 255 * (b + s) - b * s),
        Blend::Darken => go(d, s, cov, |b, s, da, sa| rest(b, s, da, sa) + (b * sa).min(s * da)),
        Blend::Lighten => go(d, s, cov, |b, s, da, sa| rest(b, s, da, sa) + (b * sa).max(s * da)),
        _ => {
            for ((d, s), c) in d.iter_mut().zip(s).zip(cov) {
                let p = mul(*s, *c as u32);
                if p >> 24 != 0 {
                    *d = blend_px(*d, p, blend);
                }
            }
        }
    }
}
fn blend_px(d: u32, s: u32, b: Blend) -> u32 {
    use Blend::*;
    let (sa, da) = ((s >> 24) as f32 / 255., (d >> 24) as f32 / 255.);
    let g = |p: u32, a: f32, i: u32| if a > 0. { ((p >> (8 * i) & 255) as f32 / 255. / a).min(1.) } else { 0. };
    let cs: [f32; 3] = std::array::from_fn(|i| g(s, sa, i as u32));
    let cb: [f32; 3] = std::array::from_fn(|i| g(d, da, i as u32));
    let hard = |b: f32, s: f32| if s <= 0.5 { b * 2. * s } else { b + 2. * s - 1. - b * (2. * s - 1.) };
    let lum = |c: [f32; 3]| 0.3 * c[0] + 0.59 * c[1] + 0.11 * c[2];
    let sat = |c: [f32; 3]| c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
    let set_lum = |c: [f32; 3], l: f32| {
        let k = l - lum(c);
        let c = c.map(|v| v + k);
        let (l, n, x) = (lum(c), c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        c.map(|v| {
            let mut v = v;
            if n < 0. {
                v = l + (v - l) * l / (l - n);
            }
            if x > 1. {
                v = l + (v - l) * (1. - l) / (x - l);
            }
            v
        })
    };
    let set_sat = |c: [f32; 3], s: f32| {
        let (n, x) = (c[0].min(c[1]).min(c[2]), c[0].max(c[1]).max(c[2]));
        if x > n { c.map(|v| (v - n) * s / (x - n)) } else { [0.; 3] }
    };
    let r: [f32; 3] = match b {
        Hue => set_lum(set_sat(cs, sat(cb)), lum(cb)),
        Saturation => set_lum(set_sat(cb, sat(cs)), lum(cb)),
        Color => set_lum(cs, lum(cb)),
        Luminosity => set_lum(cb, lum(cs)),
        _ => std::array::from_fn(|i| {
            let (b_, s) = (cb[i], cs[i]);
            match b {
                Multiply => b_ * s,
                Screen => b_ + s - b_ * s,
                Overlay => hard(s, b_),
                Darken => b_.min(s),
                Lighten => b_.max(s),
                Dodge => if b_ == 0. { 0. } else if s >= 1. { 1. } else { (b_ / (1. - s)).min(1.) },
                Burn => if b_ >= 1. { 1. } else if s <= 0. { 0. } else { 1. - ((1. - b_) / s).min(1.) },
                Hard => hard(b_, s),
                Soft => {
                    if s <= 0.5 {
                        b_ - (1. - 2. * s) * b_ * (1. - b_)
                    } else {
                        let q = if b_ <= 0.25 { ((16. * b_ - 12.) * b_ + 4.) * b_ } else { b_.sqrt() };
                        b_ + (2. * s - 1.) * (q - b_)
                    }
                }
                Difference => (b_ - s).abs(),
                Exclusion => b_ + s - 2. * b_ * s,
                _ => s,
            }
        }),
    };
    let f = |i: usize| (((1. - sa) * da * cb[i] + (1. - da) * sa * cs[i] + sa * da * r[i]) * 255. + 0.5) as u32;
    let a = ((sa + da - sa * da) * 255. + 0.5) as u32;
    pack(f(0).min(a), f(1).min(a), f(2).min(a), a)
}
/// Tramos cubiertos y su caja exacta.
struct Spans {
    v: Vec<(i32, i32, i32, u8)>,
    r: IRect,
}
impl Sink for Spans {
    #[inline]
    fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
        self.v.push((y, x0, x1, a));
        let r = if self.v.len() == 1 { IRect::new(x0, y, x1, y + 1) } else { self.r };
        self.r = IRect::new(r.x0.min(x0), r.y0.min(y), r.x1.max(x1), r.y1.max(y + 1));
    }
}
struct ToMask<'a> {
    r: IRect,
    a: &'a mut [u8],
}
impl Sink for ToMask<'_> {
    #[inline]
    fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
        let o = (y - self.r.y0) as usize * self.r.w();
        self.a[o + (x0 - self.r.x0) as usize..o + (x1 - self.r.x0) as usize].fill(a);
    }
}

/// Matriz de página (puntos PDF) a dispositivo y tamaño resultante en puntos.
pub fn page_matrix(crop: [f64; 4], rot: i32, s: f64) -> (Mat, f64, f64) {
    let (w, h) = (crop[2] - crop[0], crop[3] - crop[1]);
    let m = match rot {
        90 => Mat([0., s, s, 0., -crop[1] * s, -crop[0] * s]),
        180 => Mat([-s, 0., 0., s, crop[2] * s, -crop[1] * s]),
        270 => Mat([0., -s, -s, 0., crop[3] * s, crop[2] * s]),
        _ => Mat([s, 0., 0., -s, -crop[0] * s, crop[3] * s]),
    };
    if rot % 180 == 0 { (m, w, h) } else { (m, h, w) }
}

/// Dibuja la región `r` (en píxeles de la página completa a escala `scale`).
pub fn render(doc: &Doc, c: &Caches, page: usize, scale: f64, r: IRect, night_mode: bool) -> Option<Layer> {
    render_from(doc, c, page, scale, r, night_mode, None)
}
/// Con `pipe`, el contenido de la página llega ya separado en órdenes desde otro hilo.
pub fn render_from(doc: &Doc, c: &Caches, page: usize, scale: f64, r: IRect, night_mode: bool, pipe: Option<Reader>) -> Option<Layer> {
    let p = doc.page(page)?;
    let (m, w, h) = page_matrix(p.crop, p.rotate, scale * p.unit);
    let white = if night_mode { night([255; 3]) } else { [255; 3] };
    let mut x = Render::new(doc, c, r, pack(white[0] as u32, white[1] as u32, white[2] as u32, 255), m, night_mode);
    x.page_area = w * h * (scale * p.unit).powi(2);
    x.pipe = pipe;
    x.page(page, &p.dict);
    Some(x.layer)
}
/// Extrae el texto de la página sin pintar nada.
/// Hipotenusa sin raíz cuando un cateto es cero, que es lo normal en texto sin girar.
fn slant(x: f64, y: f64) -> f64 {
    if x == 0. { y.abs() } else { x.hypot(y) }
}
pub fn text(doc: &Doc, c: &Caches, page: usize) -> Option<Vec<TextChar>> {
    let p = doc.page(page)?;
    let (m, w, h) = page_matrix(p.crop, p.rotate, p.unit);
    let mut x = Render::new(doc, c, IRect::new(0, 0, 0, 0), 0, m, false);
    x.gs.clip = IRect::out([0., 0., w * p.unit, h * p.unit]);
    x.text = Some(vec![]);
    x.page(page, &p.dict);
    x.text
}

fn is_rect(p: &[Seg], m: &Mat) -> Option<[f64; 4]> {
    let mut v = vec![];
    for s in p {
        match *s {
            Seg::R(x, y, w, h) if v.is_empty() => v.extend(raster::corners(x, y, w, h).map(|p| m.pt(p.0, p.1))),
            Seg::M(x, y) if v.is_empty() => v.push(m.pt(x, y)),
            Seg::L(x, y) if !v.is_empty() => v.push(m.pt(x, y)),
            Seg::Z => {}
            _ => return None,
        }
        if v.len() > 5 {
            return None;
        }
    }
    if v.len() == 5 && v[4] == v[0] {
        v.pop();
    }
    if v.len() != 4 {
        return None;
    }
    let eq = |a: f64, b: f64| (a - b).abs() < 1e-3;
    let a = eq(v[0].1, v[1].1) && eq(v[1].0, v[2].0) && eq(v[2].1, v[3].1) && eq(v[3].0, v[0].0);
    let b = eq(v[0].0, v[1].0) && eq(v[1].1, v[2].1) && eq(v[2].0, v[3].0) && eq(v[3].1, v[0].1);
    (a || b).then(|| norm([v[0].0, v[0].1, v[2].0, v[2].1]))
}

impl<'a> Render<'a> {
    fn new(doc: &'a Doc, c: &'a Caches, r: IRect, bg: u32, base: Mat, night_: bool) -> Self {
        let k = if night_ { night([0; 3]) } else { [0; 3] };
        let black = Paint { cs: Arc::new(Cs::Gray), rgb: k, pat: None };
        Render {
            doc,
            c,
            layer: Layer::new(r, bg),
            rs: Raster::new(),
            gs: Gs {
                ctm: base,
                clip: r,
                mask: None,
                smask: None,
                fill: black.clone(),
                stroke: black,
                line: Stroke { width: 1., cap: 0, join: 0, miter: 10., dash: vec![], phase: 0. },
                fa: 1.,
                sa: 1.,
                blend: Blend::Normal,
                font: None,
                size: 1.,
                tc: 0.,
                tw: 0.,
                tz: 1.,
                tl: 0.,
                rise: 0.,
                mode: 0,
                tr: None,
            },
            stack: vec![],
            base,
            night: night_,
            nocolor: false,
            letter: false,
            hidden: 0,
            depth: 0,
            cov: vec![0; r.w() + 1],
            src: vec![],
            text: None,
            path: vec![],
            calls: 0,
            pipe: None,
            page_area: 0.,
            knock: None,
            shape: false,
        }
    }
    fn page(&mut self, i: usize, d: &Rc<Dict>) {
        // El contenido descomprimido se reutiliza entre teselas y niveles de zoom.
        let pipe = self.pipe.take();
        let hit = if pipe.is_some() { Some(Rc::new(vec![])) } else { None };
        let hit = hit.or_else(|| self.c.content.borrow().as_ref().filter(|c| c.0 == i).map(|c| c.1.clone()));
        let content = hit.unwrap_or_else(|| {
            let mut b = vec![];
            match self.doc.get(d, "Contents") {
                Obj::Stream(s) => b = self.doc.data(&s),
                Obj::Arr(a) => {
                    for o in a.iter() {
                        if let Obj::Stream(s) = self.doc.resolve(o) {
                            b.extend(self.doc.data(&s));
                            b.push(b'\n');
                        }
                    }
                }
                _ => {}
            }
            let b = Rc::new(b);
            *self.c.content.borrow_mut() = Some((i, b.clone()));
            b
        });
        // Algunas páginas dejan parte de los recursos sólo en el nodo padre.
        let mut res: Vec<(Name, Obj)> = vec![];
        let mut n = d.clone();
        for _ in 0..32 {
            if let Some(r) = self.doc.get(&n, "Resources").dict() {
                for (k, v) in &r.0 {
                    if !res.iter().any(|e| e.0 == *k) {
                        res.push((k.clone(), v.clone()));
                    }
                }
            }
            let Some(p) = self.doc.get(&n, "Parent").dict().cloned() else { break };
            n = p;
        }
        let res = Some(Rc::new(Dict(res)));
        let init = self.gs.clone();
        // La página es un grupo aislado, lo diga o no: se mezcla sobre fondo transparente y el papel se
        // pone al final (ISO 32000-1, 11.4.7).
        let iso = self.text.is_none() && res.as_deref().is_some_and(|r| self.blends_in(r, &mut vec![]));
        let paper = iso.then(|| std::mem::replace(&mut self.layer, Layer::new(init.clip, 0)));
        match pipe {
            Some(p) => self.run_from(Ops::Pipe(p, Memo::default()), res.as_deref()),
            None => self.run(&content, res.as_deref()),
        }
        self.stack.clear();
        self.hidden = 0;
        self.gs = init;
        if let Some(p) = paper {
            let l = std::mem::replace(&mut self.layer, p);
            self.blit_layer(&l, 1.);
            l.done();
        }
        self.annots(d);
    }
    fn annots(&mut self, d: &Dict) {
        let a = self.doc.get(d, "Annots");
        let Some(a) = a.arr() else { return };
        for o in a.iter() {
            let o = self.doc.resolve(o);
            let Some(an) = o.dict() else { continue };
            let fl = self.doc.get(an, "F").int().unwrap_or(0);
            if fl & (2 | 32) != 0 || self.doc.get(an, "Subtype").is_name("Popup") {
                continue;
            }
            if an.get("OC").is_some_and(|o| !self.doc.oc_visible(o)) {
                continue;
            }
            let ap = self.doc.get(an, "AP");
            let Some(ap) = ap.dict() else {
                if let Some(l) = crate::annot::look(self.doc, an) {
                    let save = self.gs.clone();
                    self.gs.fa = l.alpha;
                    self.gs.sa = l.alpha;
                    if l.multiply {
                        self.gs.blend = if self.night { Blend::Screen } else { Blend::Multiply };
                    }
                    self.run(l.content.as_bytes(), l.res.as_deref());
                    self.gs = save;
                }
                continue;
            };
            let mut n = self.doc.get(ap, "N");
            if let Obj::Dict(st) = &n {
                let s = self.doc.get(an, "AS");
                n = s.name().map_or(Obj::Null, |s| self.doc.get(st, s));
            }
            let Some(f) = n.stream().cloned() else { continue };
            let Some(r) = self.doc.nums(an, "Rect").filter(|r| r.len() == 4) else { continue };
            let r = norm([r[0], r[1], r[2], r[3]]);
            let bb = self.doc.nums(&f.dict, "BBox").filter(|r| r.len() == 4).map_or([0., 0., 1., 1.], |r| norm([r[0], r[1], r[2], r[3]]));
            let t = Mat::from(&self.doc.nums(&f.dict, "Matrix").unwrap_or_default()).bbox(bb);
            let (tw, th) = (t[2] - t[0], t[3] - t[1]);
            if tw <= 0. || th <= 0. {
                continue;
            }
            let (sx, sy) = ((r[2] - r[0]) / tw, (r[3] - r[1]) / th);
            let save = self.gs.clone();
            self.gs.ctm = Mat([sx, 0., 0., sy, r[0] - t[0] * sx, r[1] - t[1] * sy]).then(&self.gs.ctm);
            self.form(&f, None);
            self.gs = save;
        }
    }

    // ---------- Pintura ----------
    fn paint(&mut self, evenodd: bool, src: Source, alpha: f64) {
        if let Some(t) = self.gs.tr.clone() {
            let f = |p: u32| {
                let a = p >> 24;
                let k = |i: usize, s: u32| if a == 0 { 0 } else { t[i][((p >> s & 255) * 255 / a).min(255) as usize] as u32 * a / 255 };
                pack(k(0, 0), k(1, 8), k(2, 16), a)
            };
            self.gs.tr = None;
            match src {
                Source::Solid(c) => self.paint(evenodd, Source::Solid(f(c)), alpha),
                Source::Row(r) => {
                    let g = |y: i32, x: i32, o: &mut [u32]| {
                        r(y, x, o);
                        o.iter_mut().for_each(|p| *p = f(*p));
                    };
                    self.paint(evenodd, Source::Row(&g), alpha)
                }
            }
            self.gs.tr = Some(t);
            return;
        }
        let gs = &self.gs;
        let al = (alpha.clamp(0., 1.) * 255. + 0.5) as u8;
        if let (Source::Solid(c), None, None, Blend::Normal) = (&src, &gs.mask, &gs.smask, gs.blend) {
            let c = mul(*c, al as u32);
            self.rs.sweep(evenodd, &mut Solid { l: &mut self.layer, c, opaque: c >> 24 == 255 });
            return;
        }
        if let (Source::Solid(c), Some(m), None, Blend::Normal) = (&src, gs.mask.as_deref().filter(|m| m.runs.is_some()), &gs.smask, gs.blend) {
            let c = mul(*c, al as u32);
            self.rs.sweep(evenodd, &mut Thru { s: Solid { l: &mut self.layer, c, opaque: c >> 24 == 255 }, m, y: i32::MIN, k: 0 });
            return;
        }
        let (m, s) = (gs.mask.clone(), gs.smask.clone());
        let mut sink =
            Cover { l: &mut self.layer, cov: &mut self.cov, buf: &mut self.src, src: &src, masks: [m.as_deref(), s.as_deref()], alpha: al, blend: gs.blend };
        self.rs.sweep(evenodd, &mut sink);
    }
    fn solid(p: &Paint) -> u32 {
        pack(p.rgb[0] as u32, p.rgb[1] as u32, p.rgb[2] as u32, 255)
    }
    /// Pinta lo acumulado en el rasterizador con el color o patrón actual.
    fn paint_cur(&mut self, evenodd: bool, stroke: bool) {
        let p = if stroke { &self.gs.stroke } else { &self.gs.fill };
        let a = if stroke { self.gs.sa } else { self.gs.fa };
        match p.pat.clone() {
            None => {
                let c = Self::solid(p);
                self.paint(evenodd, Source::Solid(c), a)
            }
            Some((pat, id)) => {
                let rgb = p.rgb;
                // La cobertura pasa a ser recorte y el patrón se pinta a través de él.
                let mut sp = Spans { v: vec![], r: IRect::new(0, 0, 0, 0) };
                self.rs.sweep(evenodd, &mut sp);
                if sp.v.is_empty() {
                    return;
                }
                let mut m = Mask { r: sp.r, a: vec![0; sp.r.w() * sp.r.h()], out: 0, runs: None };
                let mut to = ToMask { r: m.r, a: &mut m.a };
                sp.v.iter().for_each(|s| to.span(s.0, s.1, s.2, s.3));
                self.pattern(&pat, id, rgb, m, a);
            }
        }
    }
    /// Pinta un objeto con `f`. En un grupo de knockout sustituye a los anteriores en vez de
    /// mezclarse con ellos: se compone con lo que había al empezar el grupo (ISO 32000-1, 11.4.6).
    /// `soft`: si algo en él puede no ser opaco. Un objeto opaco ya tapa lo que tiene debajo.
    fn element(&mut self, soft: bool, mut f: impl FnMut(&mut Self)) {
        let knock = self.knock.take();
        let r = self.gs.clip;
        let Some(init) = knock.as_ref().filter(|_| soft && self.hidden == 0 && self.text.is_none() && !r.empty()) else {
            f(self);
            self.knock = knock;
            return;
        };
        let gs = self.gs.clone();
        let mut pass = |x: &mut Self, shape: bool| {
            x.gs = gs.clone();
            x.gs.blend = Blend::Normal;
            if shape {
                (x.gs.fa, x.gs.sa, x.gs.smask) = (1., 1., None);
            }
            x.shape = shape;
            let prev = std::mem::replace(&mut x.layer, Layer::new(r, 0));
            f(x);
            x.shape = false;
            std::mem::replace(&mut x.layer, prev)
        };
        // Dos veces: dónde pinta, y qué pinta con su opacidad.
        let mut shape = pass(self, true);
        let mut l = pass(self, false);
        for y in r.y0..r.y1 {
            let base = init.as_ref().map(|i| i.line(y, r.x0, r.x1));
            let d = self.layer.row(y, r.x0, r.x1);
            for (i, ((d, s), k)) in d.iter_mut().zip(l.row(y, r.x0, r.x1)).zip(shape.row(y, r.x0, r.x1)).enumerate() {
                let k = *k >> 24;
                if k == 0 && *s == 0 {
                    continue;
                }
                let b = base.map_or(0, |b| b[i]);
                let c = if gs.blend == Blend::Normal || *s == 0 { *s + mul(b, 255 - (*s >> 24)) } else { blend_px(b, *s, gs.blend) };
                // Donde el objeto no llega queda lo anterior; en los bordes, la parte que toca.
                let g = |sh: u32| {
                    let v = |p: u32| (p >> sh & 255) as i32;
                    (v(c) + ((255 - k as i32) * (v(*d) - v(b)) + 127).div_euclid(255)).clamp(0, 255) as u32
                };
                let a = g(24);
                *d = pack(g(0).min(a), g(8).min(a), g(16).min(a), a);
            }
        }
        self.gs.clone_from(&gs);
        self.knock = knock;
    }
    /// ¿El estado actual pinta algo que no sea opaco?
    fn soft(&self, stroke: bool) -> bool {
        let g = &self.gs;
        (if stroke { g.sa } else { g.fa }) < 1. || g.blend != Blend::Normal || g.smask.is_some()
    }
    /// ¿Puede haber transparencia en un contenido con estos recursos?
    fn has_soft(&self, res: &Dict) -> bool {
        let (g, x) = (self.doc.get(res, "ExtGState"), self.doc.get(res, "XObject"));
        let any = |o: &Obj, f: &dyn Fn(&Dict) -> bool| {
            o.dict().is_some_and(|d| {
                d.0.iter().any(|e| match self.doc.resolve(&e.1) {
                    Obj::Dict(d) => f(&d),
                    Obj::Stream(s) => f(&s.dict),
                    _ => false,
                })
            })
        };
        self.has_blend(res)
            || any(&g, &|d| ["ca", "CA"].iter().any(|k| self.doc.get(d, k).num().is_some_and(|v| v < 1.)) || self.doc.get(d, "SMask").dict().is_some())
            || any(&x, &|d| ["SMask", "Group"].iter().any(|k| !self.doc.get(d, k).is_null()))
    }
    /// ¿Queda fuera del recorte un relleno con esta caja? Con holgura, por lo que se ensanchan los finos.
    fn beyond(&self, b: [f64; 4], reach: f64) -> bool {
        let (b, c, e) = (self.gs.ctm.bbox(b), self.gs.clip, reach + 2.);
        c.empty() || b[2] < c.x0 as f64 - e || b[0] > c.x1 as f64 + e || b[3] < c.y0 as f64 - e || b[1] > c.y1 as f64 + e
    }
    /// Lo que un trazo puede apartarse de su línea, en píxeles; infinito si la matriz deforma y no se
    /// puede medir en espacio de usuario.
    fn reach(&self) -> f64 {
        let (m, l) = (&self.gs.ctm.0, &self.gs.line);
        let (a, b) = (m[0] * m[0] + m[1] * m[1], m[2] * m[2] + m[3] * m[3]);
        let even = (a - b).abs() <= a * 1e-9 && (m[0] * m[2] + m[1] * m[3]).abs() <= a * 1e-9;
        if even { (l.width * a.sqrt()).max(self.rs.pixel) * l.miter.max(2.) } else { f64::INFINITY }
    }
    /// ¿Queda por completo encima o debajo del recorte el texto que empieza en `tm`? `n`: sus bytes y
    /// lo que suman sus ajustes, en milésimas.
    fn beyond_line(&self, tm: &Mat, n: [f64; 2]) -> bool {
        let g = &self.gs;
        let Some(f) = g.font.as_ref().filter(|f| g.mode < 4 && !f.vertical && f.type3.is_none()) else { return false };
        let m = Mat([g.size * g.tz, 0., 0., g.size, 0., g.rise]).then(tm).then(&g.ctm);
        let mut ext = slant(m.0[0], m.0[1]).max(slant(m.0[2], m.0[3])) * 2.5;
        if m.0[1] != 0. {
            // Inclinado: lo más que puede subir o bajar de punta a punta.
            let t = tm.then(&g.ctm);
            ext += ((n[0] * f.widest() + n[1] / 1000.) * g.size.abs() + n[0] * (g.tc.abs() + g.tw.abs())) * g.tz.abs() * t.0[1].abs();
        }
        let (y, r) = (m.0[5], g.clip);
        y + ext < r.y0 as f64 || y - ext > r.y1 as f64
    }
    /// Lo mismo con una tanda de renglones que usan el tipo de letra puesto.
    fn beyond_lines(&self, n: &Lines) -> bool {
        let g = &self.gs;
        let Some(f) = g.font.as_ref().filter(|f| g.mode < 4 && g.rise == 0. && !f.vertical && f.type3.is_none()) else { return false };
        let m = &g.ctm.0;
        let k = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2] + m[3] * m[3]).sqrt();
        let size = if n.sized { 1. } else { g.size.abs() };
        let mut ext = n.em * size * g.tz.abs().max(1.) * 2.5;
        if n.turned || m[1] != 0. {
            ext += ((n.run[0] * f.widest() + n.run[1]) * size + n.run[2] * (g.tc.abs() + g.tw.abs())) * g.tz.abs();
        }
        let (b, r, ext) = (g.ctm.bbox(n.b), g.clip, ext * k);
        b[3] + ext < r.y0 as f64 || b[1] - ext > r.y1 as f64
    }
    fn fill(&mut self, p: &[Seg], m: &Mat, evenodd: bool) {
        if self.gs.clip.empty() {
            return;
        }
        self.rs.begin(self.gs.clip);
        // Los rectángulos más finos que un píxel (filetes de tablas) no deben desvanecerse.
        if let Some(mut r) = is_rect(p, m) {
            for i in 0..2 {
                let one = self.rs.pixel;
                if r[i + 2] - r[i] < one && one != 1. {
                    let (c, w) = ((r[i] + r[i + 2]) / 2., (r[i + 2] - r[i]).max(0.75 * one));
                    (r[i], r[i + 2]) = (c - w / 2., c + w / 2.);
                } else if r[i + 2] - r[i] < one {
                    let c = (r[i] + r[i + 2]) / 2.;
                    let (a, w) = (c.floor(), (r[i + 2] - r[i]).max(0.75));
                    let c = c.clamp(a + w / 2., a + 1. - w / 2.);
                    r[i] = c - w / 2.;
                    r[i + 2] = c + w / 2.;
                }
            }
            // Fuera del recorte: nada que rellenar (con patrones, tampoco).
            let c = self.gs.clip;
            if r[2] < c.x0 as f64 || r[0] > c.x1 as f64 || r[3] < c.y0 as f64 || r[1] > c.y1 as f64 {
                return;
            }
            self.rs.line(r[0], r[1], r[0], r[3]);
            self.rs.line(r[2], r[3], r[2], r[1]);
        } else {
            self.rs.path(p, m);
        }
        self.paint_cur(evenodd, false);
    }
    fn stroke(&mut self, p: &[Seg], m: &Mat) {
        if self.gs.clip.empty() {
            return;
        }
        self.rs.begin(self.gs.clip);
        let fade = raster::stroke(&mut self.rs, p, m, &self.gs.line);
        let sa = self.gs.sa;
        self.gs.sa *= fade;
        self.paint_cur(false, true);
        self.gs.sa = sa;
    }
    /// Rellena y traza como un solo objeto (ISO 32000-1, 11.7.4.4): donde el trazo pisa el relleno
    /// solo se ve el trazo, compuesto con lo que había antes de los dos.
    fn fill_stroke(&mut self, p: &[Seg], m: &Mat, evenodd: bool) {
        if !self.soft(true) || self.gs.clip.empty() || self.text.is_some() {
            self.fill(p, m, evenodd);
            return self.stroke(p, m);
        }
        // Por dónde pasa el trazo y qué hay debajo.
        self.rs.begin(self.gs.clip);
        let fade = (raster::stroke(&mut self.rs, p, m, &self.gs.line) * 255. + 0.5) as u8;
        let mut sp = Spans { v: vec![], r: IRect::new(0, 0, 0, 0) };
        self.rs.sweep(false, &mut sp);
        let mut under: Vec<u32> = vec![];
        sp.v.iter().for_each(|s| under.extend(self.layer.line(s.0, s.1, s.2)));
        self.fill(p, m, evenodd);
        let mut under = &under[..];
        let mut cov = vec![];
        for &(y, x0, x1, a) in &sp.v {
            let (b, rest) = under.split_at((x1 - x0) as usize);
            under = rest;
            cov.clear();
            cov.resize(b.len(), mul8(a, fade));
            if let Some(m) = &self.gs.mask {
                m.apply(y, x0, &mut cov);
            }
            for ((d, b), k) in self.layer.row(y, x0, x1).iter_mut().zip(b).zip(&cov) {
                *d = if *k == 255 { *b } else { mul(*d, 255 - *k as u32) + mul(*b, *k as u32) };
            }
        }
        self.stroke(p, m);
    }
    fn full(&mut self) {
        let r = self.gs.clip;
        self.rs.begin(r);
        self.rs.line(r.x0 as f64, r.y0 as f64, r.x0 as f64, r.y1 as f64);
    }
    fn clip(&mut self, p: &[Seg], m: &Mat, evenodd: bool) {
        if let Some(r) = is_rect(p, m) {
            // Tolerancia para que un borde casi entero no gane un píxel.
            self.gs.clip = self.gs.clip.and(&IRect::out([r[0] + 1e-3, r[1] + 1e-3, r[2] - 1e-3, r[3] - 1e-3]));
            return;
        }
        if p.is_empty() {
            self.gs.clip = IRect::new(0, 0, 0, 0);
            return;
        }
        let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let mut add = |x: f64, y: f64| {
            let q = m.pt(x, y);
            bb = [bb[0].min(q.0), bb[1].min(q.1), bb[2].max(q.0), bb[3].max(q.1)];
        };
        for s in p {
            match *s {
                Seg::M(x, y) | Seg::L(x, y) => add(x, y),
                Seg::C(a, b, c, d, e, f) => {
                    add(a, b);
                    add(c, d);
                    add(e, f);
                }
                Seg::Z => {}
                Seg::R(x, y, w, h) => raster::corners(x, y, w, h).iter().for_each(|p| add(p.0, p.1)),
            }
        }
        let r = self.gs.clip.and(&IRect::out(bb));
        self.gs.clip = r;
        if r.empty() || self.text.is_some() {
            return;
        }
        self.rs.begin(r);
        self.rs.path(p, m);
        let old = self.gs.mask.take();
        let thin = old.as_deref().filter(|o| o.runs.is_some());
        let mut c = Cut { y0: r.y0, o: Runs::default(), old: thin, k: 0 };
        self.rs.sweep(evenodd, &mut c);
        let runs = c.end(r.h());
        if let (Some(o), None) = (&old, thin) {
            // El recorte anterior es una máscara densa (patrón o imagen): se combinan en denso.
            let mut a = vec![0; r.w() * r.h()];
            for (i, row) in a.chunks_mut(r.w()).enumerate() {
                for &(p, q, v) in runs.row(i) {
                    row[(p - r.x0) as usize..(q - r.x0) as usize].fill(v);
                }
                o.apply(r.y0 + i as i32, r.x0, row);
            }
            self.gs.mask = Some(Rc::new(Mask { r, a, out: 0, runs: None }));
            return;
        }
        self.gs.mask = Some(Rc::new(Mask { r, a: vec![], out: 0, runs: Some(runs) }));
    }

    // ---------- Patrones y degradados ----------
    fn pattern(&mut self, pat: &Obj, id: u32, rgb: [u8; 3], m: Mask, alpha: f64) {
        let Some(d) = pat.dict().cloned() else { return };
        let pm = Mat::from(&self.doc.nums(&d, "Matrix").unwrap_or_default()).then(&self.base);
        // Límites reales de la máscara.
        let (mut bx, w) = ([i32::MAX, i32::MAX, i32::MIN, i32::MIN], m.r.w());
        for (i, row) in m.a.chunks(w.max(1)).enumerate() {
            if let Some(a) = row.iter().position(|v| *v > 0) {
                let b = row.iter().rposition(|v| *v > 0).unwrap();
                let y = m.r.y0 + i as i32;
                bx = [bx[0].min(m.r.x0 + a as i32), bx[1].min(y), bx[2].max(m.r.x0 + b as i32 + 1), y + 1];
            }
        }
        if bx[2] < bx[0] {
            return;
        }
        let area = IRect::new(bx[0], bx[1], bx[2], bx[3]);
        let save = self.gs.clone();
        let mut m = m;
        if let Some(o) = &self.gs.mask {
            for (i, row) in m.a.chunks_mut(w).enumerate() {
                o.apply(m.r.y0 + i as i32, m.r.x0, row);
            }
        }
        self.gs.clip = area;
        self.gs.mask = Some(Rc::new(m));
        if self.doc.get(&d, "PatternType").int() == Some(2) {
            let sh = self.doc.get(&d, "Shading");
            if let Some(f) = shade::shader(self.doc, &sh, None, &pm, area, self.night) {
                let bg = sh.dict().and_then(|x| Some((self.doc.nums(x, "Background")?, Cs::load(self.doc, x.get("ColorSpace")?, None)?)));
                self.full();
                if let Some((c, cs)) = bg {
                    let c = cs.rgb(&c);
                    let c = if self.night { night(c) } else { c };
                    let c = pack(c[0] as u32, c[1] as u32, c[2] as u32, 255);
                    // De una vez: en dos pasadas, el fondo asomaría en los bordes de lo que se rellena.
                    let g = |y: i32, x: i32, o: &mut [u32]| {
                        f(y, x, o);
                        o.iter_mut().filter(|p| **p >> 24 < 255).for_each(|p| *p += mul(c, 255 - (*p >> 24)));
                    };
                    self.paint(false, Source::Row(&g), alpha);
                } else {
                    self.paint(false, Source::Row(&*f), alpha);
                }
            }
        } else if let Obj::Stream(s) = pat {
            self.tiling(s, id, rgb, &pm, area, alpha);
        }
        self.gs = save;
    }
    fn tiling(&mut self, s: &Rc<Stream>, _id: u32, rgb: [u8; 3], pm: &Mat, area: IRect, alpha: f64) {
        let d = &s.dict;
        let Some(bb) = self.doc.nums(d, "BBox").filter(|b| b.len() == 4).map(|b| norm([b[0], b[1], b[2], b[3]])) else { return };
        let gn = |k: &str| self.doc.get(d, k).num().unwrap_or(0.).abs();
        let (mut xs, mut ys) = (gn("XStep"), gn("YStep"));
        if xs < 1e-6 {
            xs = bb[2] - bb[0];
        }
        if ys < 1e-6 {
            ys = bb[3] - bb[1];
        }
        let Some(inv) = pm.inv() else { return };
        // Un mosaico no puede contenerse a sí mismo.
        if s.id.0 > 0 && self.path.contains(&s.id.0) {
            return;
        }
        if self.depth > MOSAICS || !(xs > 0.) || !(ys > 0.) {
            return;
        }
        let u = inv.bbox([area.x0 as f64, area.y0 as f64, area.x1 as f64, area.y1 as f64]);
        let (i0, i1) = (((u[0] - bb[2]) / xs).floor() as i64, ((u[2] - bb[0]) / xs).ceil() as i64);
        let (j0, j1) = (((u[1] - bb[3]) / ys).floor() as i64, ((u[3] - bb[1]) / ys).ceil() as i64);
        let n = (i1 - i0 + 1).saturating_mul(j1 - j0 + 1);
        let colored = self.doc.get(d, "PaintType").int() != Some(2);
        let res = self.doc.get(d, "Resources").dict().cloned();
        let content = self.doc.data(s);
        let k = if self.night { night([0; 3]) } else { [0; 3] };
        let p = Paint { cs: Arc::new(Cs::Gray), rgb: if colored { k } else { rgb }, pat: None };
        let setup = |g: &mut Gs| {
            g.fill = p.clone();
            g.stroke = p.clone();
            g.line = Stroke { width: 1., cap: 0, join: 0, miter: 10., dash: vec![], phase: 0. };
            g.fa = 1.;
            g.sa = 1.;
            g.blend = Blend::Normal;
            g.smask = None;
            g.mask = None;
        };
        let boxp = [Seg::M(bb[0], bb[1]), Seg::L(bb[2], bb[1]), Seg::L(bb[2], bb[3]), Seg::L(bb[0], bb[3]), Seg::Z];
        let (sx, sy) = (pm.0[0].hypot(pm.0[1]), pm.0[2].hypot(pm.0[3]));
        let (cw, ch) = ((xs * sx).abs(), (ys * sy).abs());
        let nested = || res.as_deref().is_some_and(|r| self.doc.get(r, "Pattern").dict().is_some_and(|d| !d.0.is_empty()));
        let fine = cw.min(ch) < 16. && (cw.min(ch) < 4. || nested());
        // Lo mismo, medido en la página aunque esto se esté pintando ampliado: ahí engordar las líneas
        // finas de cada celda oscurecería el conjunto.
        let page = cw.min(ch) / self.rs.pixel.max(1.);
        let tiny = fine || page < 16. && (page < 4. || nested());
        let direct = n <= 9 && !fine || cw * ch > 4e6;
        let nc = std::mem::replace(&mut self.nocolor, !colored);
        self.depth += 1;
        self.path.push(s.id.0);
        let old = self.gs.clone();
        if direct && n <= 4000 {
            // Pocas repeticiones: ejecutar el contenido tal cual sobre una capa.
            let prev = std::mem::replace(&mut self.layer, Layer::new(area, 0));
            let cov = std::mem::replace(&mut self.cov, vec![0; area.w() + 1]);
            for j in j0..=j1 {
                for i in i0..=i1 {
                    self.gs = old.clone();
                    setup(&mut self.gs);
                    self.gs.clip = area;
                    self.gs.ctm = Mat([1., 0., 0., 1., i as f64 * xs, j as f64 * ys]).then(pm);
                    let m = self.gs.ctm;
                    self.clip(&boxp, &m, false);
                    if !self.gs.clip.empty() {
                        self.sub(&content, res.as_deref(), m);
                    }
                }
            }
            self.gs = old;
            self.cov = cov;
            let l = std::mem::replace(&mut self.layer, prev);
            self.blit_layer(&l, alpha);
            l.done();
        } else {
            // Celda única a resolución de dispositivo, muestreada con módulo. Las diminutas y
            // las que llevan otros mosaicos dentro se pintan más grandes, y cada píxel promedia la zona exacta que cubre.
            // Las giradas se pintan a cuatro veces su tamaño (menos si la celda es enorme) y cada píxel
            // promedia 16 muestras: con una sola, los bordes de la celda saldrían dentados.
            let turned = !fine && (pm.0[1].abs() > 1e-9 || pm.0[2].abs() > 1e-9);
            // Un mosaico dentro de otro ya ampliado no se amplía otra vez.
            let more = if self.rs.pixel > 0. { 4. / self.rs.pixel } else { 1. };
            let k = if turned { more.min((4e6 / (cw * ch)).sqrt()).clamp(1., 4.) } else { 1. };
            // En las que se promedian da igual que la celda salga algo mayor: con un número redondo de
            // píxeles, y empezando en la esquina de su caja, los bordes y las mitades caen entre dos
            // píxeles, y donde dos piezas se tocan no se transparenta el fondo.
            let up = |c: f64| if fine { (c / 64.).ceil().max(1.) * 64. } else if turned { (c * k / 8.).ceil() * 8. } else { c * k };
            let (w, h) = ((up(cw).round().max(1.)) as i32, (up(ch).round().max(1.)) as i32);
            let (cx, cy) = if fine || turned { (bb[0], bb[1]) } else { (0., 0.) };
            let to = Mat([w as f64 / xs, 0., 0., h as f64 / ys, -cx * w as f64 / xs, -cy * h as f64 / ys]);
            let key = CKey(s.id.0, w, h, (!colored).then_some(rgb), self.night, [fine, turned, tiny]);
            let hit = if s.id.0 > 0 { self.c.cells.borrow().get(&key).cloned() } else { None };
            let cell_of = |me: &mut Self| -> Rc<Cell_> {
            let cell = IRect::new(0, 0, w, h);
            let prev = std::mem::replace(&mut me.layer, Layer::new(cell, 0));
            let cov = std::mem::replace(&mut me.cov, vec![0; w as usize + 1]);
            // El BBox puede exceder el paso: pintar también los vecinos.
            let (a0, a1) = (((bb[0] - cx) / xs).floor() as i64, ((bb[2] - cx) / xs).ceil() as i64 - 1);
            let (b0, b1) = (((bb[1] - cy) / ys).floor() as i64, ((bb[3] - cy) / ys).ceil() as i64 - 1);
            // El dibujo puede estar en cualquier parte de una celda de muchos pasos: se miran todos,
            // salvo que sean una barbaridad.
            let far = if (a1 - a0 + 1).saturating_mul(b1 - b0 + 1) <= 1024 { 1024 } else { 16 };
            for j in -b1.min(b0 + far)..=-b0 {
                for i in -a1.min(a0 + far)..=-a0 {
                    me.gs = old.clone();
                    setup(&mut me.gs);
                    me.gs.clip = cell;
                    let m = Mat([1., 0., 0., 1., i as f64 * xs, j as f64 * ys]).then(&to);
                    me.gs.ctm = m;
                    me.clip(&boxp, &m, false);
                    me.sub(&content, res.as_deref(), m);
                }
            }
            me.gs = old.clone();
            me.cov = cov;
            let l = std::mem::replace(&mut me.layer, prev);
            Rc::new(Cell_::new(w as usize, h as usize, l.px, fine))
            };
            let l = match hit {
                Some(l) => l,
                None => {
                    let ex = self.rs.pixel;
                    self.rs.pixel *= if tiny { 0. } else { k };
                    let shape = std::mem::replace(&mut self.shape, false);
                    let l = cell_of(self);
                    self.shape = shape;
                    self.rs.pixel = ex;
                    if key.0 > 0 {
                        self.hold(l.px.len() * if fine { 36 } else { 4 });
                        self.c.cells.borrow_mut().insert(key, l.clone());
                    }
                    l
                }
            };
            self.gs = old;
            let q = inv.then(&to);
            let f = |y: i32, x0: i32, o: &mut [u32]| {
                let (wf, hf) = (w as f64, h as f64);
                if fine && (q.0[1].abs() > 1e-9 || q.0[2].abs() > 1e-9) {
                    // Girado: 16 cajas pequeñas dentro del cuadrilátero que cubre cada píxel.
                    let (eu, ev) = ((q.0[0].abs() + q.0[2].abs()) / 8., (q.0[1].abs() + q.0[3].abs()) / 8.);
                    for (i, p) in o.iter_mut().enumerate() {
                        let mut s = [0u32; 4];
                        for k in 0..16 {
                            let (u, v) = q.pt(x0 as f64 + i as f64 + (k % 4) as f64 / 4. + 0.125, y as f64 + (k / 4) as f64 / 4. + 0.125);
                            let c = l.mean(u - eu, v - ev, u + eu, v + ev);
                            s.iter_mut().enumerate().for_each(|(j, t)| *t += c >> (8 * j) & 255);
                        }
                        *p = pack((s[0] + 8) / 16, (s[1] + 8) / 16, (s[2] + 8) / 16, (s[3] + 8) / 16);
                    }
                    return;
                }
                if fine {
                    let (u, v) = q.pt(x0 as f64, y as f64);
                    let (du, dv) = (q.0[0], q.0[3]);
                    let (v0, v1) = (v.min(v + dv), v.max(v + dv));
                    for (i, p) in o.iter_mut().enumerate() {
                        let u = u + du * i as f64;
                        *p = l.mean(u.min(u + du), v0, u.max(u + du), v1);
                    }
                    return;
                }
                if turned {
                    // Posición dentro de la celda en 32 bits: dar la vuelta sale gratis.
                    let turn = |v: f64, m: f64| ((v / m).rem_euclid(1.) * 4294967296.) as u64 as u32;
                    let d: [(u32, u32); 16] = std::array::from_fn(|k| {
                        let (a, b) = ((k % 4) as f64 / 4. + 0.125, (k / 4) as f64 / 4. + 0.125);
                        (turn(a * q.0[0] + b * q.0[2], wf), turn(a * q.0[1] + b * q.0[3], hf))
                    });
                    let (u, v) = q.pt(x0 as f64, y as f64);
                    let (mut u, mut v) = (turn(u, wf), turn(v, hf));
                    let (du, dv) = (turn(q.0[0], wf), turn(q.0[1], hf));
                    let at = |v: u32, m: i32| (v as u64 * m as u64 >> 32) as usize;
                    for p in o.iter_mut() {
                        let (mut rb, mut ag) = (0x80008, 0x80008);
                        for (a, b) in &d {
                            let c = l.px[at(v.wrapping_add(*b), h) * w as usize + at(u.wrapping_add(*a), w)];
                            rb += c & 0xff00ff;
                            ag += c >> 8 & 0xff00ff;
                        }
                        *p = (rb >> 4 & 0xff00ff) | (ag << 4 & 0xff00ff00);
                        (u, v) = (u.wrapping_add(du), v.wrapping_add(dv));
                    }
                    return;
                }
                let wrap = |v: f64, m: f64| if v >= 0. && v < m { v } else { (v - m * (v / m).floor()).clamp(0., m - 1e-6) };
                let (u, v) = q.pt(x0 as f64 + 0.5, y as f64 + 0.5);
                let (mut u, mut v) = (wrap(u, wf), wrap(v, hf));
                if q.0[1].abs() < 1e-12 {
                    let row = &l.px[v as usize * w as usize..][..w as usize];
                    for p in o.iter_mut() {
                        *p = row[u as usize];
                        u = wrap(u + q.0[0], wf);
                    }
                } else {
                    for p in o.iter_mut() {
                        *p = l.px[v as usize * w as usize + u as usize];
                        u = wrap(u + q.0[0], wf);
                        v = wrap(v + q.0[1], hf);
                    }
                }
            };
            self.full();
            self.paint(false, Source::Row(&f), alpha);
        }
        self.depth -= 1;
        self.path.pop();
        self.nocolor = nc;
    }
    /// Ejecuta contenido anidado con su propia matriz base (la usan los patrones).
    fn sub(&mut self, b: &[u8], res: Option<&Dict>, base: Mat) {
        let st = std::mem::take(&mut self.stack);
        let ob = std::mem::replace(&mut self.base, base);
        self.run(b, res);
        self.base = ob;
        self.stack = st;
    }
    fn blit_layer(&mut self, l: &Layer, alpha: f64) {
        let c = self.gs.clip;
        self.gs.clip = c.and(&l.r);
        if !self.gs.clip.empty() {
            self.full();
            let f = |y: i32, x0: i32, o: &mut [u32]| {
                let p = (y - l.r.y0) as usize * l.r.w() + (x0 - l.r.x0) as usize;
                o.copy_from_slice(&l.px[p..p + o.len()]);
            };
            self.paint(false, Source::Row(&f), alpha);
        }
        self.gs.clip = c;
    }

    // ---------- Formularios y grupos ----------
    fn has_blend(&self, res: &Dict) -> bool {
        let g = self.doc.get(res, "ExtGState");
        g.dict().is_some_and(|g| {
            g.0.iter().any(|e| {
                self.doc.resolve(&e.1).dict().is_some_and(|d| !matches!(self.doc.get(d, "BM"), Obj::Null) && !self.doc.get(d, "BM").is_name("Normal"))
            })
        })
    }
    /// ¿Algo dibujado con estos recursos, a cualquier profundidad, puede mezclarse con el fondo?
    /// Lo que hay dentro de un grupo aislado no lo alcanza.
    fn blends_in(&self, res: &Dict, seen: &mut Vec<u32>) -> bool {
        if self.has_blend(res) {
            return true;
        }
        ["XObject", "Pattern"].iter().any(|k| {
            let l = self.doc.get(res, k);
            l.dict().is_some_and(|l| {
                l.0.iter().any(|e| {
                    if let Obj::Ref(n, _) = e.1 {
                        if seen.contains(&n) {
                            return false;
                        }
                        // Con recursos desmedidos no se mira más: se supone que sí.
                        if seen.len() >= 1000 {
                            return true;
                        }
                        seen.push(n);
                    }
                    let o = self.doc.resolve(&e.1);
                    let Some(x) = o.stream() else { return false };
                    let g = self.doc.get(&x.dict, "Group");
                    if g.dict().is_some_and(|g| matches!(self.doc.get(g, "I"), Obj::Bool(true))) {
                        return false;
                    }
                    let r = self.doc.get(&x.dict, "Resources");
                    r.dict().is_some_and(|r| self.blends_in(r, seen))
                })
            })
        })
    }
    /// Lo mismo para un formulario; se recuerda si sus recursos son suyos.
    fn blends(&self, f: &Stream, res: Option<&Dict>) -> bool {
        let Some(res) = res else { return false };
        let own = f.id.0 > 0 && !self.doc.get(&f.dict, "Resources").is_null();
        if let Some(b) = own.then(|| self.c.blends.borrow().get(&f.id.0).copied()).flatten() {
            return b;
        }
        let b = self.blends_in(res, &mut vec![f.id.0]);
        if own {
            self.c.blends.borrow_mut().insert(f.id.0, b);
        }
        b
    }
    fn form(&mut self, f: &Rc<Stream>, pres: Option<&Dict>) {
        if self.knock.is_some() && !self.doc.get(&f.dict, "Group").is_null() {
            // Un grupo dentro de otro de knockout es un solo objeto.
            let res = self.doc.get(&f.dict, "Resources").dict().cloned();
            let soft = self.soft(false) || res.as_deref().or(pres).is_some_and(|r| self.has_soft(r));
            return self.element(soft, |x| x.form_one(f, pres));
        }
        self.form_one(f, pres)
    }
    fn form_one(&mut self, f: &Rc<Stream>, pres: Option<&Dict>) {
        // Un formulario no puede dibujarse a sí mismo, ni a través de otros.
        if self.depth > 24 || self.gs.clip.empty() || f.id.0 > 0 && self.path.contains(&f.id.0) {
            return;
        }
        // Formularios que se multiplican en cada nivel: tope de trabajo por página.
        self.calls += 1;
        if self.calls > 3_000_000 {
            return;
        }
        self.path.push(f.id.0);
        self.form_in(f, pres);
        self.path.pop();
    }
    fn form_in(&mut self, f: &Rc<Stream>, pres: Option<&Dict>) {
        let d = f.dict.clone();
        let res = self.doc.get(&d, "Resources").dict().cloned();
        let res = res.as_deref().or(pres);
        let save = self.gs.clone();
        let m = Mat::from(&self.doc.nums(&d, "Matrix").unwrap_or_default());
        self.gs.ctm = m.then(&self.gs.ctm);
        let ctm = self.gs.ctm;
        if let Some(b) = self.doc.nums(&d, "BBox").filter(|b| b.len() == 4) {
            self.clip(&[Seg::M(b[0], b[1]), Seg::L(b[2], b[1]), Seg::L(b[2], b[3]), Seg::L(b[0], b[3]), Seg::Z], &ctm, false);
        }
        if !self.gs.clip.empty() {
            let grp = self.doc.get(&d, "Group");
            let ko = self.text.is_none()
                && !self.shape
                && grp.dict().is_some_and(|x| matches!(self.doc.get(x, "K"), Obj::Bool(true)))
                && res.is_some_and(|r| self.has_soft(r));
            let blends = self.text.is_none() && !grp.is_null() && self.blends(f, res);
            let g = &self.gs;
            let needs = self.text.is_none()
                && grp.dict().is_some_and(|x| {
                    g.fa < 1.
                        || ko
                        || g.blend != Blend::Normal
                        || g.smask.is_some()
                        || (matches!(self.doc.get(x, "I"), Obj::Bool(true)) && blends)
                });
            let isolated = self.text.is_none()
                && !ko
                && !self.shape
                && grp.dict().is_some_and(|x| matches!(self.doc.get(x, "I"), Obj::Bool(true)) || !blends);
            if isolated && self.form_texture(f, res, &ctm) {
                self.gs = save;
                return;
            }
            let b = self.doc.data(f);
            self.depth += 1;
            if needs {
                let r = self.gs.clip;
                let outer = self.gs.clone();
                // Grupo no aislado con mezclas dentro: pinta sobre una copia del fondo
                // y después se interpola entre fondo y copia.
                let over = outer.blend == Blend::Normal
                    && grp.dict().is_some_and(|x| !matches!(self.doc.get(x, "I"), Obj::Bool(true)))
                    && blends;
                let mut fresh = Layer::new(r, 0);
                if over {
                    for y in r.y0..r.y1 {
                        fresh.row(y, r.x0, r.x1).copy_from_slice(self.layer.row(y, r.x0, r.x1));
                    }
                }
                let init = over.then(|| Rc::new(Layer { r, px: fresh.px.clone() }));
                let knock = std::mem::replace(&mut self.knock, ko.then_some(init));
                let prev = std::mem::replace(&mut self.layer, fresh);
                let cov = std::mem::replace(&mut self.cov, vec![0; r.w() + 1]);
                self.gs.mask = None;
                self.gs.smask = None;
                self.gs.fa = 1.;
                self.gs.sa = 1.;
                self.gs.blend = Blend::Normal;
                self.sub(&b, res, ctm);
                self.gs = outer;
                self.cov = cov;
                self.knock = knock;
                let mut l = std::mem::replace(&mut self.layer, prev);
                if over {
                    let al = (self.gs.fa.clamp(0., 1.) * 255. + 0.5) as u8;
                    let mut m = vec![0u8; r.w()];
                    for y in r.y0..r.y1 {
                        m.fill(al);
                        for k in [&self.gs.mask, &self.gs.smask].into_iter().flatten() {
                            k.apply(y, r.x0, &mut m);
                        }
                        for ((d, s), &a) in self.layer.row(y, r.x0, r.x1).iter_mut().zip(l.row(y, r.x0, r.x1)).zip(&m) {
                            *d = mul(*d, 255 - a as u32) + mul(*s, a as u32);
                        }
                    }
                } else {
                    self.blit_layer(&l, self.gs.fa);
                }
                l.done();
            } else {
                if grp.dict().is_some() {
                    // Un grupo empieza con los trazos opacos: su alfa es solo para objetos sueltos.
                    self.gs.sa = 1.;
                }
                self.sub(&b, res, ctm);
            }
            self.depth -= 1;
        }
        self.gs = save;
    }
    /// Un grupo aislado dibujado muchas veces a tamaño diminuto se pinta una vez, con de sobra
    /// resolución, y se coloca como imagen reducida. Devuelve si lo ha hecho.
    fn form_texture(&mut self, f: &Rc<Stream>, res: Option<&Dict>, ctm: &Mat) -> bool {
        const TINY: f64 = 64.;
        const SIDE: f64 = 256.;
        let Some(b) = self.doc.nums(&f.dict, "BBox").filter(|b| b.len() == 4).map(|b| norm([b[0], b[1], b[2], b[3]])) else { return false };
        let (bw, bh) = (b[2] - b[0], b[3] - b[1]);
        let (sx, sy) = (ctm.0[0].hypot(ctm.0[1]) * bw, ctm.0[2].hypot(ctm.0[3]) * bh);
        let g = &self.gs;
        if f.id.0 == 0 || !(sx.max(sy) <= TINY) || !(sx.min(sy) > 0.) || g.fill.pat.is_some() || g.stroke.pat.is_some() || !g.line.dash.is_empty() || g.font.is_some() || g.tr.is_some() {
            return false;
        }
        // Las primeras veces se dibuja tal cual: lo normal en un documento es no pasar de ahí.
        {
            let mut seen = self.c.seen.borrow_mut();
            let n = seen.entry(f.id.0).or_default();
            *n += 1;
            if *n <= 24 {
                return false;
            }
        }
        let l = &g.line;
        // Lo que medirá un píxel de la página en la textura, por cuartos de octava: así las
        // líneas finas salen igual que las veces que se dibuja tal cual.
        let pixel = match self.rs.pixel * SIDE / sx.max(sy) {
            p if p > 0. => ((p.log2() * 4.).round() / 4.).exp2().clamp(SIDE / TINY, 32.),
            _ => 0.,
        };
        let key = FKey((pixel * 4.) as u8, f.id.0, l.cap as u32 * 4 + l.join as u32, g.fill.rgb, g.stroke.rgb, [l.width.to_bits(), l.miter.to_bits()], self.nocolor as u8, self.night);
        let hit = self.c.forms.borrow().get(&key).cloned();
        let m = match hit {
            Some(m) => m,
            None => {
                let k = SIDE / bw.max(bh);
                let (w, h) = ((bw * k).ceil().max(4.), (bh * k).ceil().max(4.));
                let r = IRect::new(0, 0, w as i32, h as i32);
                let to = Mat([w / bw, 0., 0., -h / bh, -b[0] * w / bw, b[3] * h / bh]);
                let ex = std::mem::replace(&mut self.rs.pixel, pixel);
                let l = self.isolated(f, res, r, &to);
                self.rs.pixel = ex;
                let m = Rc::new(Mips::new(Img { w: r.w(), h: r.h(), px: l.px, stencil: false }));
                self.hold(r.w() * r.h() * 6);
                self.c.forms.borrow_mut().insert(key, m.clone());
                m
            }
        };
        // El nivel con entre dos y cuatro muestras por píxel: al colocarlo se promedian cuatro puntos.
        let mut lv = 0;
        while lv + 1 < m.0.len() && m.0[lv + 1].w as f64 >= 2. * sx && m.0[lv + 1].h as f64 >= 2. * sy {
            lv += 1;
        }
        let place = Mat([bw, 0., 0., bh, b[0], b[1]]).then(ctm);
        let night = std::mem::replace(&mut self.night, false);
        self.draw_img(&m.0[lv], &place, false, true);
        self.night = night;
        true
    }
    /// Pinta el contenido de un formulario sobre una capa propia transparente.
    fn isolated(&mut self, f: &Rc<Stream>, res: Option<&Dict>, r: IRect, to: &Mat) -> Layer {
        let save = self.gs.clone();
        let prev = std::mem::replace(&mut self.layer, Layer::new(r, 0));
        let cov = std::mem::replace(&mut self.cov, vec![0; r.w() + 1]);
        let g = &mut self.gs;
        (g.mask, g.smask, g.fa, g.sa, g.blend, g.clip, g.ctm) = (None, None, 1., 1., Blend::Normal, r, *to);
        let b = self.doc.data(f);
        self.depth += 1;
        self.sub(&b, res, *to);
        self.depth -= 1;
        self.gs = save;
        self.cov = cov;
        std::mem::replace(&mut self.layer, prev)
    }
    /// Cuenta memoria retenida por texturas y celdas; al pasar de 64 MB se empieza de cero.
    fn hold(&mut self, bytes: usize) {
        let n = self.c.held.get() + bytes;
        self.c.held.set(n);
        if n > 64 << 20 {
            self.c.forms.borrow_mut().clear();
            self.c.cells.borrow_mut().clear();
            self.c.held.set(bytes);
        }
    }
    fn soft_mask(&mut self, d: &Dict) -> Option<Rc<Mask>> {
        let g = self.doc.get(d, "G");
        let f = g.stream()?.clone();
        let r = self.gs.clip;
        if r.empty() || self.depth > 12 {
            return None;
        }
        let lum = !self.doc.get(d, "S").is_name("Alpha");
        if lum && d.get("BC").is_none() && self.doc.data(&f).len() < 6 && self.doc.get(&f.dict, "Group").dict().is_some_and(|g| self.doc.get(g, "CS").is_name("DeviceCMYK")) {
            return None; // Máscara CMYK vacía («q Q»): los visores la ignoran.
        }
        let tr = d.get("TR").and_then(|o| crate::color::Func::load(self.doc, o));
        let mut bc = 0u8;
        if lum {
            let cs = self.doc.get(&f.dict, "Group").dict().and_then(|g| Cs::load(self.doc, g.get("CS")?, None));
            if let (Some(c), Some(cs)) = (self.doc.nums(d, "BC"), cs) {
                let c = cs.rgb(&c);
                bc = ((c[0] as u32 * 77 + c[1] as u32 * 151 + c[2] as u32 * 28) >> 8) as u8;
            }
        }
        let save = self.gs.clone();
        let prev = std::mem::replace(&mut self.layer, Layer::new(r, 0));
        let cov = std::mem::replace(&mut self.cov, vec![0; r.w() + 1]);
        let nt = std::mem::replace(&mut self.night, false);
        let k = Paint { cs: Arc::new(Cs::Gray), rgb: [0; 3], pat: None };
        self.gs.mask = None;
        self.gs.smask = None;
        self.gs.fa = 1.;
        self.gs.sa = 1.;
        self.gs.blend = Blend::Normal;
        self.gs.fill = k.clone();
        self.gs.stroke = k;
        let knock = self.knock.take();
        self.form(&f, None);
        self.knock = knock;
        self.gs = save;
        self.night = nt;
        self.cov = cov;
        let l = std::mem::replace(&mut self.layer, prev);
        let map: Vec<u8> = (0..256).map(|v| tr.as_ref().map_or(v as u8, |f| (f.eval(&[v as f64 / 255.]).first().copied().unwrap_or(0.).clamp(0., 1.) * 255. + 0.5) as u8)).collect();
        let out = map[if lum { bc as usize } else { 0 }];
        let mut a = vec![out; l.px.len()];
        for (o, p) in a.chunks_mut(64).zip(l.px.chunks(64)) {
            if p.iter().fold(0, |a, p| a | p) == 0 {
                continue;
            }
            for (o, p) in o.iter_mut().zip(p) {
                let al = p >> 24;
                let v = if lum { (((p & 255) * 77 + (p >> 8 & 255) * 151 + (p >> 16 & 255) * 28) >> 8) + bc as u32 * (255 - al) / 255 } else { al };
                *o = map[v.min(255) as usize];
            }
        }
        l.done();
        Some(Rc::new(Mask { r, a, out, runs: None }))
    }

    // ---------- Imágenes ----------
    fn image(&mut self, s: &Rc<Stream>, res: Option<&Dict>) {
        if self.gs.clip.empty() || self.text.is_some() {
            return;
        }
        let ctm = self.gs.ctm;
        let bb = ctm.bbox([0., 0., 1., 1.]);
        if IRect::out(bb).and(&self.gs.clip).empty() {
            return;
        }
        let w = self.doc.get2(&s.dict, "Width", "W").num().unwrap_or(1.);
        let h = self.doc.get2(&s.dict, "Height", "H").num().unwrap_or(1.);
        let (dw, dh) = (ctm.0[0].hypot(ctm.0[1]).max(0.5), ctm.0[2].hypot(ctm.0[3]).max(0.5));
        let known = !self.doc.get2(&s.dict, "Width", "W").is_null();
        let scale = if known { (w / dw).min(h / dh).clamp(1e-6, 64.) } else { 1. };
        let flat = ctm.0[1].abs() < 1e-6 && ctm.0[2].abs() < 1e-6;
        let key = (s.id.0, (scale.log2() * 4.).floor() as i32 * 2 + flat as i32);
        let hit = if s.id.0 > 0 { self.c.images.borrow().iter().position(|e| e.0 == key) } else { None };
        let img = if let Some(i) = hit {
            let mut c = self.c.images.borrow_mut();
            let e = c.remove(i);
            c.push(e.clone());
            e.1
        } else {
            let load = || image::load(self.doc, s, res, scale, flat);
            let i = match &self.c.pool {
                Some(p) if s.id.0 > 0 => p.get(key, load),
                _ => load().map(Arc::new),
            };
            let Some(i) = i else { return };
            if s.id.0 > 0 {
                let mut c = self.c.images.borrow_mut();
                c.push((key, i.clone()));
                let mut tot: usize = c.iter().map(|e| e.1.px.len() * 4).sum();
                while tot > IMG_CACHE && c.len() > 1 {
                    tot -= c.remove(0).1.px.len() * 4;
                }
            }
            i
        };
        let mut conv = None;
        if self.night && !img.stencil && (bb[2] - bb[0]) * (bb[3] - bb[1]) > self.page_area * 0.5 {
            // Página escaneada: si es papel claro, también se oscurece.
            let step = (img.px.len() / 4096).max(1);
            let (mut t, mut n) = (0u32, 0u32);
            for p in img.px.iter().step_by(step) {
                t += (p & 255) + (p >> 8 & 255) + (p >> 16 & 255);
                n += 3;
            }
            if t / n > 170 {
                let px = img.px.iter().map(|p| { let c = night([*p as u8, (p >> 8) as u8, (p >> 16) as u8]); pack(c[0] as u32, c[1] as u32, c[2] as u32, 255) }).collect();
                conv = Some(Img { w: img.w, h: img.h, px, stencil: false });
            }
        }
        let smooth = matches!(self.doc.get2(&s.dict, "Interpolate", "I"), Obj::Bool(true));
        // Una letra hecha con una imagen va donde le toca: ajustada a píxeles enteros engordaría.
        self.draw_img(conv.as_ref().unwrap_or(&img), &ctm, !self.letter, smooth);
    }
    fn draw_img(&mut self, img: &Img, ctm: &Mat, snap: bool, smooth: bool) {
        let bb = ctm.bbox([0., 0., 1., 1.]);
        let axis = ctm.0[1].abs() < 1e-6 && ctm.0[2].abs() < 1e-6 || ctm.0[0].abs() < 1e-6 && ctm.0[3].abs() < 1e-6;
        let mut m = *ctm;
        if axis && snap {
            // Ajustar a píxeles enteros: las imágenes troceadas no dejan costuras.
            let r = IRect::out([bb[0] + 0.01, bb[1] + 0.01, bb[2] - 0.01, bb[3] - 0.01]);
            let (w, h) = ((bb[2] - bb[0]).max(1e-9), (bb[3] - bb[1]).max(1e-9));
            let f = Mat([
                r.w().max(1) as f64 / w, 0., 0., r.h().max(1) as f64 / h,
                r.x0 as f64 - bb[0] * r.w().max(1) as f64 / w,
                r.y0 as f64 - bb[1] * r.h().max(1) as f64 / h,
            ]);
            m = m.then(&f);
        }
        let Some(inv) = m.inv() else { return };
        self.rs.begin(self.gs.clip);
        self.rs.path(&[Seg::M(0., 0.), Seg::L(1., 0.), Seg::L(1., 1.), Seg::L(0., 1.), Seg::Z], &m);
        let (iw, ih) = (img.w as f64, img.h as f64);
        let q = inv.then(&Mat([iw, 0., 0., -ih, 0., ih]));
        // Reducción residual entre 1× y 2×: promediar 2×2 muestras evita el dentado.
        let step = (q.0[0].hypot(q.0[1])).max(q.0[2].hypot(q.0[3]));
        let one = q.0[1].abs() < 1e-9 && q.0[2].abs() < 1e-9 && (q.0[0] - 1.).abs() < 1e-6 && (q.0[3] - 1.).abs() < 1e-6;
        let col = Self::solid(&self.gs.fill);
        let st = img.stencil;
        // Muestras diminutas muy ampliadas (muestrarios, códigos QR): bordes nítidos.
        let hard = !smooth && if st { step < 0.15 && img.w * img.h < 1024 } else { step < 0.4 && (step < 0.15 || img.w * img.h < 40_000) };
        let two = step > 1.25;
        // Solo la parte de la página que toca la imagen.
        let bm = m.bbox([0., 0., 1., 1.]);
        let clip = self.gs.clip.and(&IRect::out([bm[0] - 1., bm[1] - 1., bm[2] + 1., bm[3] + 1.]));
        if clip.empty() {
            return;
        }
        // Sin giro, la reducción es exacta: cada píxel promedia la zona de la imagen que le toca en
        // su sitio de verdad, sin el ajuste a píxeles enteros.
        let flat = q.0[1].abs() < 1e-9 && q.0[2].abs() < 1e-9;
        // Girada un cuarto de vuelta es lo mismo sobre la imagen traspuesta, pero ajustada a píxeles
        // enteros: suele ser un escaneo a página completa.
        let turned = !hard && !flat && q.0[0].abs() < 1e-9 && q.0[3].abs() < 1e-9;
        let swap = |q: Mat| if turned { Mat([q.0[1], 0., 0., q.0[2], q.0[5], q.0[4]]) } else { q };
        let (pw, ph) = if turned { (img.h, img.w) } else { (img.w, img.h) };
        let flat = flat || turned;
        let area = (two && !hard && flat).then(|| if turned { Some(inv) } else { ctm.inv() }).flatten().map(|inv| {
            let q = swap(inv.then(&Mat([iw, 0., 0., -ih, 0., ih])));
            let cols = image::Area::new(clip.w(), pw, |i| (q.pt((clip.x0 + i as i32) as f64, 0.).0, q.pt((clip.x0 + i as i32 + 1) as f64, 0.).0));
            let rows = image::Area::new(clip.h(), ph, |i| (q.pt(0., (clip.y0 + i as i32) as f64).1, q.pt(0., (clip.y0 + i as i32 + 1) as f64).1));
            let (lo, hi) = cols.span();
            (cols, rows, lo, hi)
        });
        let sep = (!one && !hard && area.is_none() && flat).then(|| {
            let q = swap(q);
            let mut t = Vec::with_capacity(clip.w());
            let (mut lo, mut hi) = (usize::MAX, 0);
            for x in clip.x0..clip.x1 {
                let s = image::tap(q.pt(x as f64 + 0.5, 0.).0, pw);
                lo = lo.min(s.0 as usize);
                hi = hi.max(s.1 as usize + 1);
                t.push(s);
            }
            let v: Vec<_> = (clip.y0..clip.y1).map(|y| image::tap(q.pt(0., y as f64 + 0.5).1, ph)).collect();
            (t, v, lo.min(hi), hi)
        });
        // Varias franjas ya son varios hilos.
        let heavy = clip.w() * clip.h() > 1 << 18 && self.c.pool.is_none();
        // Las muestras que hacen falta, por filas; si está girada, traspuestas.
        let side = match (&area, &sep) {
            (Some((_, rows, lo, hi)), _) => Some((*lo, *hi, rows.span())),
            (_, Some((_, v, lo, hi))) => Some((*lo, *hi, v.iter().fold((usize::MAX, 0), |a, s| (a.0.min(s.0 as usize), a.1.max(s.1 as usize + 1))))),
            _ => None,
        };
        let crossed = side.filter(|_| turned).map(|(lo, hi, (a, b))| (image::transposed(img, lo..hi, a..b, heavy), a));
        // Tramo útil de la fila `j`.
        let strip = |j: usize, lo: usize, hi: usize| match &crossed {
            Some((px, a)) => &px[(j - a) * (hi - lo)..(j - a + 1) * (hi - lo)],
            None => &img.px[j * img.w + lo..j * img.w + hi],
        };
        // Pinta el tramo de la fila `y` que empieza en `x0`. En `at` y `acc` queda la última fila
        // sumada, porque una fila puede llegar en varios tramos.
        let row = |y: i32, x0: i32, o: &mut [u32], (at, acc, mixed): &mut (i32, Vec<u64>, Vec<u32>)| {
            let (mut u, mut v) = q.pt(x0 as f64 + 0.5, y as f64 + 0.5);
            let (du, dv) = (q.0[0], q.0[1]);
            if let Some((cols, rows, lo, hi)) = &area {
                if *at != y {
                    *at = y;
                    acc.clear();
                    acc.resize(hi.saturating_sub(*lo), 0);
                    let (j, w) = rows.get((y - clip.y0) as usize);
                    for (j, w) in (j..).zip(w) {
                        image::add_row(acc, strip(j, *lo, *hi), *w);
                    }
                }
                for (i, p) in o.iter_mut().enumerate() {
                    let (k, w) = cols.get((x0 - clip.x0) as usize + i);
                    *p = image::sum_cols(&acc[k - lo..], w);
                }
            } else if let Some((tab, taps, lo, hi)) = &sep {
                if *at != y {
                    *at = y;
                    mixed.resize(hi - lo, 0);
                    let (a, b, t) = taps[(y - clip.y0) as usize];
                    image::mix_rows(strip(a as usize, *lo, *hi), strip(b as usize, *lo, *hi), t, mixed);
                }
                for (p, t) in o.iter_mut().zip(&tab[(x0 - clip.x0) as usize..]) {
                    *p = mix(mixed[t.0 as usize - lo], mixed[t.1 as usize - lo], t.2);
                }
            } else if one {
                let r = (v.max(0.) as usize).min(img.h - 1) * img.w;
                for (i, p) in o.iter_mut().enumerate() {
                    *p = img.px[r + ((u + i as f64).max(0.) as usize).min(img.w - 1)];
                }
            } else if hard {
                for p in o.iter_mut() {
                    *p = img.px[(v.max(0.) as usize).min(img.h - 1) * img.w + (u.max(0.) as usize).min(img.w - 1)];
                    u += du;
                    v += dv;
                }
            } else if two {
                let (ax, ay, bx, by) = ((q.0[0] / 4.) as f32, (q.0[1] / 4.) as f32, (q.0[2] / 4.) as f32, (q.0[3] / 4.) as f32);
                for p in o.iter_mut() {
                    let (x, y) = (u as f32, v as f32);
                    let s = [bilinear(img, x - ax - bx, y - ay - by), bilinear(img, x + ax - bx, y + ay - by), bilinear(img, x - ax + bx, y - ay + by), bilinear(img, x + ax + bx, y + ay + by)];
                    let rb: u32 = s.iter().map(|s| s & 0xff00ff).sum::<u32>() + 0x20002;
                    let ag: u32 = s.iter().map(|s| s >> 8 & 0xff00ff).sum::<u32>() + 0x20002;
                    *p = (rb >> 2 & 0xff00ff) | (ag << 6 & 0xff00ff00);
                    u += du;
                    v += dv;
                }
            } else {
                for p in o.iter_mut() {
                    *p = bilinear(img, u as f32, v as f32);
                    u += du;
                    v += dv;
                }
            }
            if st {
                o.iter_mut().for_each(|p| *p = mul(col, *p >> 24));
            }
        };
        // Una imagen grande se calcula entera por adelantado, entre todos los hilos.
        let whole = (heavy && cfg!(not(target_arch = "wasm32"))).then(|| {
            const TALL: usize = 16;
            let mut px = vec![0u32; clip.w() * clip.h()];
            crate::par::each(px.chunks_mut(clip.w() * TALL), true, |i, o| {
                let mut t = (i32::MIN, vec![], vec![]);
                for (k, o) in o.chunks_exact_mut(clip.w()).enumerate() {
                    row(clip.y0 + (i * TALL + k) as i32, clip.x0, o, &mut t);
                }
            });
            px
        });
        let last = RefCell::new((i32::MIN, vec![], vec![]));
        let f = |y: i32, x0: i32, o: &mut [u32]| match &whole {
            Some(px) => {
                let i = (y - clip.y0) as usize * clip.w() + (x0 - clip.x0) as usize;
                o.copy_from_slice(&px[i..i + o.len()]);
            }
            None => row(y, x0, o, &mut last.borrow_mut()),
        };
        if st && self.gs.fill.pat.is_some() {
            // Plantilla rellena con patrón: la imagen es la máscara.
            let r = self.gs.clip;
            let mut l = Layer::new(r, 0);
            let mut cov = vec![0; r.w() + 1];
            let mut buf = vec![];
            let src = Source::Row(&f);
            self.rs.sweep(false, &mut Cover { l: &mut l, cov: &mut cov, buf: &mut buf, src: &src, masks: [None, None], alpha: 255, blend: Blend::Normal });
            let mk = Mask { r, a: l.px.iter().map(|p| (p >> 24) as u8).collect(), out: 0, runs: None };
            let (pat, id) = self.gs.fill.pat.clone().unwrap();
            let (rgb, a) = (self.gs.fill.rgb, self.gs.fa);
            self.pattern(&pat, id, rgb, mk, a);
            return;
        }
        let a = self.gs.fa;
        self.paint(false, Source::Row(&f), a);
    }

    // ---------- Texto ----------
    fn font(&mut self, o: &Obj) -> Option<Rc<Font>> {
        let id = if let Obj::Ref(n, _) = o { *n } else { 0 };
        if id > 0 {
            if let Some(f) = self.c.fonts.borrow().get(&id) {
                return Some(f.clone());
            }
        }
        let r = self.doc.resolve(o);
        let d = r.dict()?;
        if id == 0 {
            if let Some((_, f)) = self.c.inline.borrow().get(&Rc::as_ptr(d)) {
                return Some(f.clone());
            }
        }
        self.c.next_id.set(self.c.next_id.get() + 1);
        let f = Rc::new(Font::load(self.doc, d, self.c.next_id.get()));
        if id > 0 {
            self.c.fonts.borrow_mut().insert(id, f.clone());
        } else {
            let mut m = self.c.inline.borrow_mut();
            // Recursos releídos muchas veces dan direcciones nuevas: no acumular sin fin.
            if m.len() >= 256 {
                m.clear();
            }
            m.insert(Rc::as_ptr(d), (d.clone(), f.clone()));
        }
        Some(f)
    }
    fn show(&mut self, s: &[u8], tm: &mut Mat, tclip: &mut Path, res: Option<&Dict>) {
        if self.knock.is_none() {
            return self.show_in(s, tm, tclip, res);
        }
        let (at, n) = (*tm, tclip.len());
        self.element(self.soft(false) || self.soft(true), |x| {
            *tm = at;
            tclip.truncate(n);
            x.show_in(s, tm, tclip, res);
        });
    }
    fn show_in(&mut self, s: &[u8], tm: &mut Mat, tclip: &mut Path, res: Option<&Dict>) {
        let Some(font) = self.gs.font.clone() else { return };
        let (size, tz, rise) = (self.gs.size, self.gs.tz, self.gs.rise);
        let (tc, tw) = (self.gs.tc, self.gs.tw);
        let ctm = self.gs.ctm;
        let vis = self.hidden == 0;
        let f = font.clone();
        if self.text.is_none() && self.beyond_line(tm, [s.len() as f64, 0.]) {
            // Solo avanza.
            font.chars(s, |c| {
                let adv = (c.w * size + tc + if c.space { tw } else { 0. }) * tz;
                *tm = Mat([1., 0., 0., 1., adv, 0.]).then(tm);
            });
            return;
        }
        if vis && self.speck(&font, s, tm) {
            return;
        }
        font.chars(s, |c| {
            let adv = if f.vertical { c.w * size + tc + if c.space { tw } else { 0. } } else { (c.w * size + tc + if c.space { tw } else { 0. }) * tz };
            let mut m = Mat([size * tz, 0., 0., size, 0., rise]).then(tm).then(&ctm);
            if f.vertical {
                m = Mat([1., 0., 0., 1., -c.v.0, -c.v.1]).then(&m);
            }
            if self.text.is_some() {
                self.record(&f, &c, &m, tm, &ctm, size, tz);
            } else if vis {
                self.draw_char(&f, &c, &m, tclip, res);
            }
            *tm = if f.vertical { Mat([1., 0., 0., 1., 0., adv]) } else { Mat([1., 0., 0., 1., adv, 0.]) }.then(tm);
        });
    }
    /// Texto de menos de medio píxel de alto: no hay letras que ver, solo cuánto oscurecen. Se suma la
    /// tinta de los caracteres que caen en cada píxel y se pinta de una vez. Devuelve si lo ha hecho.
    fn speck(&mut self, f: &Font, s: &[u8], tm: &mut Mat) -> bool {
        let g = &self.gs;
        let to = tm.then(&g.ctm);
        let (vx, vy) = ((to.0[0] * g.tz, to.0[1] * g.tz), (to.0[2], to.0[3]));
        let em = slant(vx.0, vx.1).max(slant(vy.0, vy.1)) * g.size.abs();
        let plain = g.smask.is_none() && g.blend == Blend::Normal && g.tr.is_none() && g.fill.pat.is_none();
        if !(em < 0.5) || !plain || g.mode != 0 || f.vertical || f.type3.is_some() || self.text.is_some() {
            return false;
        }
        let (size, tz, tc, tw, clip) = (g.size, g.tz, g.tc, g.tw, g.clip);
        let col = mul(Self::solid(&g.fill), (g.fa.clamp(0., 1.) * 255. + 0.5) as u32);
        // Cada letra cuenta en su centro, a un tercio de la altura del cuerpo.
        let up = size / 3. + g.rise;
        let (x0, y0) = (to.0[4] + vy.0 * up, to.0[5] + vy.1 * up);
        let det = (vx.0 * vy.1 - vx.1 * vy.0).abs() * size * size;
        let (mut adv, mut ink, mut at) = (0., 0f64, (i32::MIN, i32::MIN));
        let (layer, mask) = (&mut self.layer, g.mask.as_deref());
        let mut flush = |at: (i32, i32), ink: f64| {
            let mut a = [(ink.min(1.) * 255. + 0.5) as u8];
            if a[0] > 0 && at.0 >= clip.x0 && at.0 < clip.x1 && at.1 >= clip.y0 && at.1 < clip.y1 {
                if let Some(m) = mask {
                    m.apply(at.1, at.0, &mut a);
                }
                let d = &mut layer.row(at.1, at.0, at.0 + 1)[0];
                let c = mul(col, a[0] as u32);
                *d = c + mul(*d, 255 - (c >> 24));
            }
        };
        f.chars(s, |c| {
            let w = c.w * size;
            let u = adv + w / 2.;
            let q = ((x0 + vx.0 * u).floor() as i32, (y0 + vx.1 * u).floor() as i32);
            if q != at {
                flush(at, ink);
                (at, ink) = (q, 0.);
            }
            ink += f.ink(&c) as f64 * det;
            adv += w + tc + if c.space { tw } else { 0. };
        });
        flush(at, ink);
        *tm = Mat([1., 0., 0., 1., adv * tz, 0.]).then(tm);
        true
    }
    #[allow(clippy::too_many_arguments)]
    fn record(&mut self, f: &Font, c: &Char, m: &Mat, tm: &Mat, ctm: &Mat, size: f64, tz: f64) {
        let Some(s) = f.letter(c) else { return };
        let t = tm.then(ctm).0;
        let (dx, dy) = if f.vertical { (t[2] * c.w * size, t[3] * c.w * size) } else { (t[0] * c.w * size * tz, t[1] * c.w * size * tz) };
        let h = match &f.type3 {
            // En Type 3 el cuerpo depende de la matriz de la fuente.
            Some(t3) => slant(m.0[2], m.0[3]) * (t3.matrix.0[3].abs() * 1000.).clamp(0.2, 20.).min(1.),
            None => slant(m.0[2], m.0[3]),
        };
        let (x, y) = (m.0[4], m.0[5]);
        let r = self.gs.clip;
        if !(h > 0.) || x < r.x0 as f64 - 2. || x > r.x1 as f64 + 2. || y < r.y0 as f64 - 2. || y > r.y1 as f64 + h + 2. {
            return;
        }
        let flags = f.bold as u8 | (f.italic as u8) << 1 | (f.serif as u8) << 2 | (f.mono as u8) << 3 | (f.vertical as u8) << 4;
        if let Some(t) = &mut self.text {
            t.push(TextChar { s, x: x as f32, y: y as f32, dx: dx as f32, dy: dy as f32, size: h as f32, flags });
        }
    }
    fn draw_char(&mut self, f: &Rc<Font>, c: &Char, m: &Mat, tclip: &mut Path, res: Option<&Dict>) {
        let mode = self.gs.mode;
        if f.type3.is_some() {
            if mode != 3 {
                self.type3(f, c, m, res);
            }
            return;
        }
        if mode == 3 {
            return;
        }
        let (x, y) = (m.0[4], m.0[5]);
        let em = m.0[0].hypot(m.0[1]).max(m.0[2].hypot(m.0[3]));
        let r = self.gs.clip;
        let ext = em * 2.5;
        if x + ext < r.x0 as f64 || x - ext > r.x1 as f64 || y + ext < r.y0 as f64 || y - ext > r.y1 as f64 || !em.is_finite() {
            return;
        }
        let small = em < 96. && self.gs.tr.is_none() && mode == 0 && self.gs.fill.pat.is_none();
        if small && em > 0. {
            // Ruta rápida: mapa de bits en caché con posición a 1/4 de píxel.
            let (qx, qy) = ((x * 4.).round(), (y * 4.).round());
            let (sx, sy) = (qx.rem_euclid(4.) as u8, qy.rem_euclid(4.) as u8);
            let b = |i: usize| (m.0[i] as f32).to_bits();
            let k = GKey(f.id, c.cid, [b(0), b(1), b(2), b(3)], sx, sy);
            let hit = self.c.glyphs.borrow().get(&k).cloned();
            let g = match hit {
                Some(g) => g,
                None => {
                    let g = f.glyph(c);
                    let Glyph::Path(p) = &*g else {
                        self.host_glyph(&g, f, m);
                        return;
                    };
                    let q = Mat([m.0[0], m.0[1], m.0[2], m.0[3], sx as f64 / 4., sy as f64 / 4.]);
                    let g = Rc::new(self.glyph_bm(p, &q));
                    self.cache_glyph(k, g.clone());
                    g
                }
            };
            self.blit_glyph(&g, (qx / 4.).floor() as i32, (qy / 4.).floor() as i32);
            return;
        }
        let g = f.glyph(c);
        let Glyph::Path(p) = &*g else {
            self.host_glyph(&g, f, m);
            return;
        };
        if p.is_empty() {
            return;
        }
        if matches!(mode, 0 | 4) {
            self.fill(p, m, false);
        }
        if matches!(mode, 1 | 2 | 5 | 6) {
            // El grosor está en unidades de usuario, el contorno en em.
            let k = m.scale() / self.gs.ctm.scale().max(1e-12);
            let mut line = self.gs.line.clone();
            line.width /= k.max(1e-12);
            line.dash.iter_mut().for_each(|d| *d /= k.max(1e-12));
            line.phase /= k.max(1e-12);
            let old = std::mem::replace(&mut self.gs.line, line);
            if matches!(mode, 2 | 6) {
                self.fill_stroke(p, m, false);
            } else {
                self.stroke(p, m);
            }
            self.gs.line = old;
        }
        if mode >= 4 {
            tclip.extend(p.iter().map(|s| match *s {
                Seg::M(x, y) => { let p = m.pt(x, y); Seg::M(p.0, p.1) }
                Seg::L(x, y) => { let p = m.pt(x, y); Seg::L(p.0, p.1) }
                Seg::C(a, b, c, d, e, f) => { let (p, q, r) = (m.pt(a, b), m.pt(c, d), m.pt(e, f)); Seg::C(p.0, p.1, q.0, q.1, r.0, r.1) }
                Seg::Z | Seg::R(..) => Seg::Z,
            }));
        }
    }
    fn cache_glyph(&self, k: GKey, g: Rc<GlyphBm>) {
        let n = self.c.gbytes.get() + g.a.len() + 96;
        let mut c = self.c.glyphs.borrow_mut();
        if n > 24 << 20 {
            c.clear();
            self.c.gbytes.set(0);
        } else {
            self.c.gbytes.set(n);
        }
        c.insert(k, g);
    }
    fn glyph_bm(&mut self, p: &[Seg], m: &Mat) -> GlyphBm {
        let mut bb = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        let mut add = |x: f64, y: f64| {
            let q = m.pt(x, y);
            bb = [bb[0].min(q.0), bb[1].min(q.1), bb[2].max(q.0), bb[3].max(q.1)];
        };
        for s in p {
            match *s {
                Seg::M(x, y) | Seg::L(x, y) => add(x, y),
                Seg::C(a, b, c, d, e, f) => {
                    add(a, b);
                    add(c, d);
                    add(e, f)
                }
                Seg::Z | Seg::R(..) => {}
            }
        }
        if bb[2] < bb[0] || !(bb[2] - bb[0] < 4000.) || !(bb[3] - bb[1] < 4000.) {
            return GlyphBm { x: 0, y: 0, w: 0, h: 0, a: vec![] };
        }
        let r = IRect::out(bb);
        let mut a = vec![0; r.w() * r.h()];
        self.rs.begin(r);
        self.rs.path(p, m);
        self.rs.sweep(false, &mut ToMask { r, a: &mut a });
        GlyphBm { x: r.x0, y: r.y0, w: r.w() as i32, h: r.h() as i32, a }
    }
    fn blit_glyph(&mut self, g: &GlyphBm, x: i32, y: i32) {
        let r = IRect::new(x + g.x, y + g.y, x + g.x + g.w, y + g.y + g.h);
        let v = r.and(&self.gs.clip);
        if v.empty() {
            return;
        }
        let mut col = Self::solid(&self.gs.fill);
        if let Some(t) = &self.gs.tr {
            col = pack(t[0][(col & 255) as usize] as u32, t[1][(col >> 8 & 255) as usize] as u32, t[2][(col >> 16 & 255) as usize] as u32, 255);
        }
        let al = (self.gs.fa.clamp(0., 1.) * 255. + 0.5) as u8;
        let plain = self.gs.smask.is_none() && self.gs.blend == Blend::Normal && self.gs.mask.as_ref().is_none_or(|m| m.open(&v));
        let c = mul(col, al as u32);
        let (m, s) = (self.gs.mask.clone(), self.gs.smask.clone());
        for yy in v.y0..v.y1 {
            let o = (yy - r.y0) as usize * g.w as usize;
            let a = &g.a[o + (v.x0 - r.x0) as usize..o + (v.x1 - r.x0) as usize];
            if plain {
                let d = self.layer.row(yy, v.x0, v.x1);
                for (d, &a) in d.iter_mut().zip(a) {
                    if a == 255 && al == 255 {
                        *d = c;
                    } else if a > 0 {
                        let s = mul(c, a as u32);
                        *d = s + mul(*d, 255 - (s >> 24));
                    }
                }
            } else {
                let cov = &mut self.cov[..a.len()];
                cov.copy_from_slice(a);
                composite(&mut self.layer, cov, &mut self.src, &Source::Solid(col), &[m.as_deref(), s.as_deref()], al, self.gs.blend, yy, v.x0);
                cov.fill(0);
            }
        }
    }
    fn host_glyph(&mut self, g: &Glyph, f: &Font, m: &Mat) {
        let Glyph::Host(ch) = g else { return };
        let Some(hf) = self.c.host_fn.get() else { return };
        let fl = f.bold as u32 | (f.italic as u32) << 1 | (f.serif as u32) << 2 | (f.mono as u32) << 3;
        let img = self.c.host.borrow().get(&(*ch, fl)).cloned();
        let img = img.unwrap_or_else(|| {
            let mut a = vec![0u8; 128 * 128];
            let r = hf(*ch as u32, fl, &mut a).then(|| Rc::new(Img { w: 128, h: 128, px: a.iter().map(|&v| pack(v as u32, v as u32, v as u32, v as u32)).collect(), stencil: true }));
            self.c.host.borrow_mut().insert((*ch, fl), r.clone());
            r
        });
        if let Some(i) = img {
            const E: f64 = 128. / 96.;
            let q = Mat([E, 0., 0., E, -16. / 96., -32. / 96.]).then(m);
            self.draw_img(&i, &q, false, true);
        }
    }
    fn type3(&mut self, f: &Rc<Font>, c: &Char, m: &Mat, res: Option<&Dict>) {
        let t = f.type3.as_ref().unwrap();
        let Some(Some(p)) = t.procs.get(c.code as usize) else { return };
        if self.depth > 6 {
            return;
        }
        let m = t.matrix.then(m);
        let b = |i: usize| (m.0[i] as f32).to_bits();
        let (qx, qy) = ((m.0[4] * 4.).round(), (m.0[5] * 4.).round());
        let (sx, sy) = (qx.rem_euclid(4.) as u8, qy.rem_euclid(4.) as u8);
        let k = GKey(f.id, c.code, [b(0), b(1), b(2), b(3)], sx, sy);
        let (ox, oy) = ((qx / 4.).floor() as i32, (qy / 4.).floor() as i32);
        if let Some(g) = self.c.glyphs.borrow().get(&k).cloned() {
            if self.gs.fill.pat.is_none() {
                self.blit_glyph(&g, ox, oy);
                return;
            }
        }
        let content = self.doc.data(p);
        let r = t.res.as_deref().or(res);
        // ¿Glifo sin color propio (d1)? Entonces se puede cachear como máscara.
        let mut l = Lexer::new(&content, 0);
        l.content = true;
        let mut st = vec![];
        let mut d1 = None;
        while let Some(o) = l.obj() {
            if let Some(op) = o.op() {
                if op == b"d1" && st.len() >= 6 {
                    d1 = Some(st.clone());
                }
                break;
            }
            st.push(o.num().unwrap_or(0.));
            if st.len() > 8 {
                break;
            }
        }
        let save = self.gs.clone();
        self.depth += 1;
        // Se guarda para otras veces: con su opacidad, aunque ahora solo interese la forma.
        let shape = std::mem::replace(&mut self.shape, false);
        let nc = self.nocolor;
        let letter = std::mem::replace(&mut self.letter, true);
        let q = Mat([m.0[0], m.0[1], m.0[2], m.0[3], sx as f64 / 4., sy as f64 / 4.]);
        let bb = d1.as_ref().map(|d| IRect::out(q.bbox([d[2], d[3], d[4], d[5]]))).filter(|r| r.w() > 0 && r.h() > 0 && r.w() < 256 && r.h() < 256);
        self.gs.line = Stroke { width: 1., cap: 0, join: 0, miter: 10., dash: vec![], phase: 0. };
        if let (Some(bb), None) = (bb, &self.gs.fill.pat) {
            let bb = IRect::new(bb.x0 - 2, bb.y0 - 2, bb.x1 + 2, bb.y1 + 2);
            self.nocolor = true;
            let prev = std::mem::replace(&mut self.layer, Layer::new(bb, 0));
            let cov = std::mem::replace(&mut self.cov, vec![0; bb.w() + 1]);
            self.gs.ctm = q;
            self.gs.clip = bb;
            self.gs.mask = None;
            self.gs.smask = None;
            self.gs.fa = 1.;
            self.gs.sa = 1.;
            self.gs.blend = Blend::Normal;
            self.sub(&content, r, q);
            self.cov = cov;
            let l = std::mem::replace(&mut self.layer, prev);
            self.gs = save;
            let g = Rc::new(GlyphBm { x: bb.x0, y: bb.y0, w: bb.w() as i32, h: bb.h() as i32, a: l.px.iter().map(|p| (p >> 24) as u8).collect() });
            self.cache_glyph(k, g.clone());
            self.blit_glyph(&g, ox, oy);
        } else {
            self.nocolor |= d1.is_some();
            self.gs.ctm = m;
            self.gs.stroke = self.gs.fill.clone();
            self.sub(&content, r, m);
            self.gs = save;
        }
        self.nocolor = nc;
        self.letter = letter;
        self.shape = shape;
        self.depth -= 1;
    }

    // ---------- Estado ----------
    fn set_color(&mut self, stroke: bool, cs: Arc<Cs>, c: &[f64], pat: Option<(Obj, u32)>) {
        if self.nocolor {
            return;
        }
        let rgb = match (&*cs, &pat) {
            (Cs::Pattern(Some(b)), Some(_)) => b.rgb(c),
            _ => cs.rgb(c),
        };
        let rgb = if self.night { night(rgb) } else { rgb };
        let p = Paint { cs, rgb, pat };
        if stroke { self.gs.stroke = p } else { self.gs.fill = p }
    }
    fn ext_gs(&mut self, d: &Dict) {
        let tr = ["TR2", "TR"].iter().find_map(|k| Some(self.doc.resolve(d.get(k)?)));
        if let Some(o) = tr {
            let ld = |o: &Obj| crate::color::Func::load(self.doc, o).filter(|f| !matches!(f, crate::color::Func::Identity));
            let fs: Vec<_> = match &o {
                Obj::Arr(a) if a.len() >= 3 => a[..3].iter().map(ld).collect(),
                Obj::Name(_) => vec![None],
                o => vec![ld(o)],
            };
            self.gs.tr = fs.iter().any(|f| f.is_some()).then(|| {
                Rc::new(std::array::from_fn(|i| {
                    let f = &fs[i.min(fs.len() - 1)];
                    std::array::from_fn(|v| f.as_ref().map_or(v as u8, |f| (f.eval(&[v as f64 / 255.]).first().copied().unwrap_or(0.).clamp(0., 1.) * 255. + 0.5) as u8))
                }))
            });
        }
        for (k, v) in &d.0 {
            if self.shape && matches!(&**k, "CA" | "ca" | "BM" | "SMask") {
                continue;
            }
            let v = if &**k == "Font" { v.clone() } else { self.doc.resolve(v) };
            let n = v.num();
            match (&**k, n) {
                ("LW", Some(n)) => self.gs.line.width = n.abs(),
                ("LC", Some(n)) => self.gs.line.cap = n as u8,
                ("LJ", Some(n)) => self.gs.line.join = n as u8,
                ("ML", Some(n)) => self.gs.line.miter = n,
                ("CA", Some(n)) => self.gs.sa = n,
                ("ca", Some(n)) => self.gs.fa = n,
                ("D", _) => {
                    if let Some(a) = v.arr().filter(|a| a.len() == 2) {
                        let ds = self.doc.resolve(&a[0]).arr().map(|a| self.doc.num_arr(a)).unwrap_or_default();
                        self.gs.line.dash = ds;
                        self.gs.line.phase = self.doc.resolve(&a[1]).num().unwrap_or(0.);
                    }
                }
                ("Font", _) => {
                    if let Some(a) = self.doc.resolve(&v).arr().filter(|a| a.len() == 2).cloned() {
                        self.gs.font = self.font(&a[0]);
                        self.gs.size = self.doc.resolve(&a[1]).num().unwrap_or(1.);
                    }
                }
                ("BM", _) => {
                    let b = match &v {
                        Obj::Arr(a) => a.iter().find_map(|o| self.doc.resolve(o).name().and_then(blend_of)),
                        o => o.name().and_then(blend_of),
                    }
                    .unwrap_or(Blend::Normal);
                    self.gs.blend = match (self.night, b) {
                        (true, Blend::Multiply) => Blend::Screen,
                        (true, Blend::Screen) => Blend::Multiply,
                        (true, Blend::Darken) => Blend::Lighten,
                        (true, Blend::Lighten) => Blend::Darken,
                        (true, Blend::Burn) => Blend::Dodge,
                        (true, Blend::Dodge) => Blend::Burn,
                        (_, b) => b,
                    };
                }
                ("SMask", _) => {
                    if self.text.is_none() {
                        self.gs.smask = match &v {
                            Obj::Dict(m) => self.soft_mask(m),
                            _ => None,
                        }
                    }
                }
                _ => {}
            }
        }
    }

    // ---------- Bucle principal ----------
    pub fn run(&mut self, b: &[u8], res: Option<&Dict>) {
        let mut l = Lexer::new(b, 0);
        l.content = true;
        self.run_from(Ops::Text(l), res)
    }
    fn run_from(&mut self, mut l: Ops, res: Option<&Dict>) {
        let doc = self.doc;
        let sub = |k: &str| res.map(|r| doc.get(r, k)).and_then(|o| o.dict().cloned()).unwrap_or_default();
        let (xobj, fonts, gstates, spaces, pats, shades) = (sub("XObject"), sub("Font"), sub("ExtGState"), sub("ColorSpace"), sub("Pattern"), sub("Shading"));
        let mut csmap: HashMap<Name, Option<Arc<Cs>>> = HashMap::default();
        let mut st: Vec<Obj> = Vec::with_capacity(16);
        let mut path: Path = vec![];
        let mut cur = (0., 0.);
        let mut wclip: Option<bool> = None;
        // Alcance de los trazos del trazado en curso, si ha hecho falta.
        let mut reach: Option<f64> = None;
        let (mut tm, mut tlm) = (Mat::ID, Mat::ID);
        let mut tclip: Path = vec![];
        let base_depth = self.stack.len();
        let mut mc: Vec<bool> = vec![];
        let hid0 = self.hidden;
        let texting = self.text.is_some();
        loop {
            // Lo que se sabe de antemano que cae fuera del recorte se salta sin leerlo.
            if let Ops::Pipe(r, _) = &mut l {
                while let Some(k) = r.mark() {
                    let out = st.is_empty() && match k {
                        Mark::Sub(b, len) | Mark::Subs(b, len) => {
                            let reach = *reach.get_or_insert_with(|| self.reach());
                            let out = self.beyond(b, reach);
                            if out {
                                if self.rs.unseen.len == 0. {
                                    // Que no parezca que el trazado solo tiene lo que queda.
                                    path.push(Seg::M(b[0], b[1]));
                                }
                                self.rs.unseen.add(b, len);
                            }
                            out
                        }
                        Mark::Fill(b) | Mark::Fills(b) => path.is_empty() && self.beyond(b, 0.),
                        Mark::Shows(n) => self.text.is_none() && self.beyond_lines(&n),
                        Mark::Show(m, rel, n) => self.text.is_none() && self.beyond_line(&if rel { Mat(m).then(&tlm) } else { Mat(m) }, n),
                    };
                    if out {
                        r.skip();
                    } else if st.is_empty() && matches!(k, Mark::Fill(_) | Mark::Sub(..)) {
                        r.trace(&mut path, &mut cur);
                        if let Mark::Fill(_) = k {
                            break;
                        }
                    }
                }
            }
            let Some(o) = l.obj() else { break };
            let Some(op) = o.op() else {
                if st.len() < 4096 {
                    st.push(o);
                }
                continue;
            };
            let n = |i: usize| st.get(i).and_then(|o| o.num()).unwrap_or(0.);
            // Algunos generadores dejan operandos de más: contar desde el final.
            let len = st.len();
            let e = |k: usize, i: usize| if len >= k { n(len - k + i) } else { n(i) };
            let vis = self.hidden == 0 && !texting;
            match op {
                b"q" => {
                    if self.stack.len() < 512 {
                        self.stack.push(self.gs.clone());
                    }
                }
                b"Q" => {
                    if self.stack.len() > base_depth {
                        self.gs = self.stack.pop().unwrap();
                    }
                }
                b"cm" => self.gs.ctm = Mat([e(6, 0), e(6, 1), e(6, 2), e(6, 3), e(6, 4), e(6, 5)]).then(&self.gs.ctm),
                b"w" => self.gs.line.width = n(0).abs(),
                b"J" => self.gs.line.cap = n(0) as u8,
                b"j" => self.gs.line.join = n(0) as u8,
                b"M" => self.gs.line.miter = n(0),
                b"d" => {
                    self.gs.line.dash = st.first().and_then(|o| o.arr()).map(|a| a.iter().filter_map(|o| o.num()).collect()).unwrap_or_default();
                    self.gs.line.phase = n(1);
                }
                b"gs" => {
                    if let Some(d) = st.first().and_then(|o| o.name()).and_then(|k| doc.get(&gstates, k).dict().cloned()) {
                        self.ext_gs(&d);
                    }
                }
                // --- trazados ---
                b"m" => {
                    cur = (e(2, 0), e(2, 1));
                    path.push(Seg::M(cur.0, cur.1));
                }
                b"l" => {
                    cur = (e(2, 0), e(2, 1));
                    path.push(if path.is_empty() { Seg::M(cur.0, cur.1) } else { Seg::L(cur.0, cur.1) });
                }
                b"c" => {
                    if path.is_empty() {
                        path.push(Seg::M(e(6, 0), e(6, 1)));
                    }
                    cur = (e(6, 4), e(6, 5));
                    path.push(Seg::C(e(6, 0), e(6, 1), e(6, 2), e(6, 3), cur.0, cur.1));
                }
                b"v" => {
                    path.push(Seg::C(cur.0, cur.1, e(4, 0), e(4, 1), e(4, 2), e(4, 3)));
                    cur = (e(4, 2), e(4, 3));
                }
                b"y" => {
                    cur = (e(4, 2), e(4, 3));
                    path.push(Seg::C(e(4, 0), e(4, 1), cur.0, cur.1, cur.0, cur.1));
                }
                b"h" => {
                    path.push(Seg::Z);
                    if let Some(Seg::M(x, y)) = path.iter().rev().find(|s| matches!(s, Seg::M(..))) {
                        cur = (*x, *y);
                    }
                }
                b"re" => {
                    let (x, y, w, h) = (e(4, 0), e(4, 1), e(4, 2), e(4, 3));
                    path.push(Seg::R(x, y, w, h));
                    cur = (x, y);
                }
                b"W" => wclip = Some(false),
                b"W*" => wclip = Some(true),
                b"S" | b"s" | b"f" | b"F" | b"f*" | b"B" | b"B*" | b"b" | b"b*" | b"n" => {
                    if matches!(op[0], b's' | b'b') {
                        path.push(Seg::Z);
                    }
                    let m = self.gs.ctm;
                    if vis && !path.is_empty() {
                        let eo = op.last() == Some(&b'*');
                        match op[0] {
                            b'f' | b'F' => self.element(self.soft(false), |x| x.fill(&path, &m, eo)),
                            b'S' | b's' => self.element(self.soft(true), |x| x.stroke(&path, &m)),
                            b'B' | b'b' => self.element(self.soft(false) || self.soft(true), |x| x.fill_stroke(&path, &m, eo)),
                            _ => {}
                        }
                    }
                    if let Some(eo) = wclip.take() {
                        self.clip(&path, &m, eo);
                    }
                    path.clear();
                    reach = None;
                    self.rs.unseen = raster::Unseen::NONE;
                }
                // --- color ---
                b"g" | b"G" => self.set_color(op == b"G", Arc::new(Cs::Gray), &[n(0)], None),
                b"rg" | b"RG" => self.set_color(op == b"RG", Arc::new(Cs::Rgb), &[n(0), n(1), n(2)], None),
                b"k" | b"K" => self.set_color(op == b"K", Arc::new(Cs::Cmyk), &[n(0), n(1), n(2), n(3)], None),
                b"cs" | b"CS" => {
                    if let Some(Obj::Name(k)) = st.first() {
                        let c = csmap.entry(k.clone()).or_insert_with(|| {
                            let v = doc.get(&spaces, k);
                            Cs::load(doc, if v.is_null() { &st[0] } else { &v }, res)
                        });
                        if let Some(c) = c.clone() {
                            let i = c.initial();
                            self.set_color(op == b"CS", c, &i, None);
                        }
                    }
                }
                b"sc" | b"scn" | b"SC" | b"SCN" => {
                    let s = op[0] == b'S';
                    let cs = if s { self.gs.stroke.cs.clone() } else { self.gs.fill.cs.clone() };
                    let c: Vec<f64> = st.iter().filter_map(|o| o.num()).collect();
                    match st.last() {
                        Some(Obj::Name(k)) => {
                            let p = doc.get(&pats, k);
                            let id = if let Some(Obj::Ref(n, _)) = pats.get(k) { *n } else { 0 };
                            if !p.is_null() {
                                self.set_color(s, cs, &c, Some((p, id)));
                            }
                        }
                        _ => self.set_color(s, cs, &c, None),
                    }
                }
                b"sh" => {
                    if let (true, Some(k)) = (vis && !self.gs.clip.empty(), st.first().and_then(|o| o.name())) {
                        let sh = doc.get(&shades, k);
                        let m = self.gs.ctm;
                        if let Some(f) = shade::shader(doc, &sh, res, &m, self.gs.clip, self.night) {
                            self.element(self.soft(false), |x| {
                                x.full();
                                let a = x.gs.fa;
                                x.paint(false, Source::Row(&*f), a);
                            });
                        }
                    }
                }
                // --- objetos externos ---
                b"Do" => {
                    if let Some(x) = st.first().and_then(|o| o.name()).and_then(|k| doc.get(&xobj, k).stream().cloned()) {
                        let ok = x.dict.get("OC").is_none_or(|o| doc.oc_visible(o));
                        if ok && self.hidden == 0 {
                            if doc.get(&x.dict, "Subtype").is_name("Image") {
                                self.element(self.soft(false), |r| r.image(&x, res));
                            } else {
                                self.form(&x, res);
                            }
                        }
                    }
                }
                b"BI" => {
                    // Por la cadena nunca llega una imagen en línea.
                    let Ops::Text(l) = &mut l else { continue };
                    let b = l.b;
                    let mut d = vec![];
                    loop {
                        match l.obj() {
                            Some(Obj::Name(k)) => match l.obj() {
                                Some(v) => d.push((k, v)),
                                None => break,
                            },
                            Some(_) | None => break,
                        }
                    }
                    // Si hay clave corta y larga, en línea manda la corta.
                    for (s, f) in [("W", "Width"), ("H", "Height"), ("BPC", "BitsPerComponent"), ("CS", "ColorSpace"), ("F", "Filter"), ("DP", "DecodeParms"), ("D", "Decode"), ("IM", "ImageMask")] {
                        if d.iter().any(|e: &(Name, Obj)| &*e.0 == s) {
                            d.retain(|e| &*e.0 != f);
                        }
                    }
                    let d = Rc::new(Dict(d));
                    let s = (l.p + 1).min(b.len());
                    let end = self.inline_end(b, s, &d, res);
                    let x = Rc::new(Stream { dict: d, data: Data::Mem(b[s..end.0].into()), id: (0, 0) });
                    l.p = end.1;
                    if vis {
                        self.element(self.soft(false), |r| r.image(&x, res));
                    }
                }
                // --- texto ---
                b"BT" => {
                    tm = Mat::ID;
                    tlm = Mat::ID;
                }
                b"ET" => {
                    if !tclip.is_empty() {
                        let p = std::mem::take(&mut tclip);
                        self.clip(&p, &Mat::ID, false);
                    }
                }
                b"Tf" => {
                    if let Some(k) = st.first().and_then(|o| o.name()) {
                        self.gs.font = match fonts.get(k) {
                            Some(f) => self.font(f),
                            // Recurso inexistente: Helvetica, como hacen los demás visores.
                            None if self.c.fonts.borrow().contains_key(&u32::MAX) => self.c.fonts.borrow().get(&u32::MAX).cloned(),
                            None => {
                                let nm = |s: &str| Obj::Name(s.into());
                                let d = Dict(vec![("Subtype".into(), nm("Type1")), ("BaseFont".into(), nm("Helvetica")), ("Encoding".into(), nm("WinAnsiEncoding"))]);
                                let f = self.font(&Obj::Dict(Rc::new(d)));
                                self.c.fonts.borrow_mut().extend(f.clone().map(|f| (u32::MAX, f)));
                                f
                            }
                        };
                    }
                    self.gs.size = n(1);
                }
                b"Tc" => self.gs.tc = n(0),
                b"Tw" => self.gs.tw = n(0),
                b"Tz" => self.gs.tz = n(0) / 100.,
                b"TL" => self.gs.tl = n(0),
                b"Ts" => self.gs.rise = n(0),
                b"Tr" => self.gs.mode = n(0) as i64,
                b"Td" | b"TD" => {
                    if op == b"TD" {
                        self.gs.tl = -n(1);
                    }
                    tlm = Mat([1., 0., 0., 1., n(0), n(1)]).then(&tlm);
                    tm = tlm;
                }
                b"Tm" => {
                    tlm = Mat([e(6, 0), e(6, 1), e(6, 2), e(6, 3), e(6, 4), e(6, 5)]);
                    tm = tlm;
                }
                b"T*" | b"'" | b"\"" => {
                    if op == b"\"" {
                        self.gs.tw = n(0);
                        self.gs.tc = n(1);
                    }
                    tlm = Mat([1., 0., 0., 1., 0., -self.gs.tl]).then(&tlm);
                    tm = tlm;
                    if let Some(s) = st.last().and_then(|o| o.str()) {
                        self.show(s, &mut tm, &mut tclip, res);
                    }
                }
                b"Tj" => {
                    if let Some(s) = st.last().and_then(|o| o.str()) {
                        self.show(s, &mut tm, &mut tclip, res);
                    }
                }
                b"TJ" => {
                    if let Some(a) = st.last().and_then(|o| o.arr()) {
                        let vert = self.gs.font.as_ref().is_some_and(|f| f.vertical);
                        for x in a.iter() {
                            if let Some(s) = x.str() {
                                self.show(s, &mut tm, &mut tclip, res);
                            } else if let Some(k) = x.num() {
                                let d = -k / 1000. * self.gs.size;
                                tm = if vert { Mat([1., 0., 0., 1., 0., d]) } else { Mat([1., 0., 0., 1., d * self.gs.tz, 0.]) }.then(&tm);
                            }
                        }
                    }
                }
                // --- contenido marcado ---
                b"BDC" | b"BMC" => {
                    let mut h = false;
                    if st.first().is_some_and(|o| o.is_name("OC")) {
                        if let Some(k) = st.get(1).and_then(|o| o.name()) {
                            let pr = sub("Properties");
                            h = pr.get(k).is_some_and(|o| !doc.oc_visible(o));
                        }
                    }
                    self.hidden += h as u32;
                    mc.push(h);
                }
                b"EMC" => {
                    if mc.pop() == Some(true) {
                        self.hidden -= 1;
                    }
                }
                _ => {}
            }
            st.clear();
        }
        self.hidden = hid0;
        if self.stack.len() > base_depth {
            self.gs = self.stack[base_depth].clone();
            self.stack.truncate(base_depth);
        }
    }
    /// Fin de una imagen en línea: (fin de datos, posición tras EI).
    fn inline_end(&self, b: &[u8], s: usize, d: &Dict, res: Option<&Dict>) -> (usize, usize) {
        let mut from = s;
        let raw = self.doc.get2(d, "Filter", "F").is_null();
        if raw {
            let g = |a: &str, c: &str| self.doc.get2(d, a, c).int().unwrap_or(0).max(0) as usize;
            let mask = matches!(self.doc.get2(d, "ImageMask", "IM"), Obj::Bool(true));
            let nc = if mask { 1 } else { Cs::load(self.doc, &self.doc.get2(d, "ColorSpace", "CS"), res).map_or(1, |c| c.n()) };
            let bpc = if mask { 1 } else { g("BitsPerComponent", "BPC").max(1) };
            from = (s + (g("Width", "W") * nc * bpc).div_ceil(8) * g("Height", "H")).min(b.len());
        }
        let mut i = from;
        let mut doubt = None;
        while i + 1 < b.len() {
            if b[i] == b'E' && b[i + 1] == b'I' && (i == s || is_ws(b[i - 1]) || i == from) && b.get(i + 2).is_none_or(|c| is_ws(*c)) {
                let e = if i > s && is_ws(b[i - 1]) && i - 1 >= from { i - 1 } else { i };
                // Lo que sigue debe parecer contenido, no datos binarios, salvo que esté justo donde se
                // sabe que acaban.
                let t = &b[i + 2..(i + 14).min(b.len())];
                if raw && i <= from + 2 || t.iter().all(|c| (32..127).contains(c) || is_ws(*c) && *c != 0) {
                    return (e, i + 2);
                }
                doubt = doubt.or(Some((e, i + 2)));
            }
            i += 1;
        }
        // Antes que perder el resto de la página, el primero que podía serlo.
        doubt.unwrap_or((b.len(), b.len()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Las mezclas con enteros dan lo mismo que la fórmula de la norma.
    #[test]
    fn mezclas_con_enteros() {
        let mut s = 5u32;
        let mut px = || {
            s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a = [0, 255, s >> 24, 128][(s >> 9 & 3) as usize];
            pack((s >> 10 & 255) * a / 255, (s >> 16 & 255) * a / 255, (s >> 22 & 255) * a / 255, a)
        };
        for b in [Blend::Multiply, Blend::Screen, Blend::Darken, Blend::Lighten] {
            let (d, s): (Vec<u32>, Vec<u32>) = (0..200_000).map(|_| (px(), px())).unzip();
            let mut o = d.clone();
            blend_row(&mut o, &s, &vec![255; d.len()], b);
            for ((o, d), s) in o.iter().zip(&d).zip(&s) {
                let want = if s >> 24 == 0 { *d } else { blend_px(*d, *s, b) };
                assert_eq!(*o, want, "{b:?} {d:08x} {s:08x}");
            }
        }
    }
    /// Dos cuadros a media opacidad en un grupo de knockout: el segundo no se mezcla con el primero.
    #[test]
    fn knockout() {
        let run = |k: &str| {
            let form = "/A gs 1 1 0 rg 0 0 10 10 re f 0 1 0 rg 0 0 5 10 re f";
            let page = "0 0 1 rg 0 0 10 10 re f /X Do";
            let body = [
                "<</Type/Catalog/Pages 2 0 R>>".to_string(),
                "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 10 10]/Contents 4 0 R/Resources<</XObject<</X 5 0 R>>>>>>".into(),
                format!("<</Length {}>>stream\n{page}\nendstream", page.len()),
                format!(
                    "<</Type/XObject/Subtype/Form/BBox[0 0 10 10]/Group<</S/Transparency/K {k}>>/Resources<</ExtGState<</A<</ca .5>>>>>>/Length {}>>stream\n{form}\nendstream",
                    form.len()
                ),
            ];
            let mut b = "%PDF-1.4\n".to_string();
            let mut at = vec![];
            for (i, o) in body.iter().enumerate() {
                at.push(b.len());
                b += &format!("{} 0 obj\n{o}\nendobj\n", i + 1);
            }
            let x = b.len();
            b += "xref\n0 6\n0000000000 65535 f \n";
            at.iter().for_each(|a| b += &format!("{a:010} 00000 n \n"));
            b += &format!("trailer<</Size 6/Root 1 0 R>>\nstartxref\n{x}\n%%EOF");
            let d = Doc::open(Box::new(b.into_bytes()), b"").ok().unwrap();
            let l = render(&d, &Caches::default(), 0, 1., IRect::new(0, 0, 10, 10), false).unwrap();
            [2, 7].map(|x| [0, 8, 16].map(|s| (l.px[50 + x] >> s & 255) as i32))
        };
        let near = |a: [[i32; 3]; 2], b: [[i32; 3]; 2]| a.iter().flatten().zip(b.iter().flatten()).all(|(a, b)| (a - b).abs() <= 2);
        let (y, n) = (run("true"), run("false"));
        assert!(near(y, [[0, 128, 128], [128, 128, 128]]), "{y:?}");
        assert!(near(n, [[64, 191, 64], [128, 128, 128]]), "{n:?}");
    }
}
