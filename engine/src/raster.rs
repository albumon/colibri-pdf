//! Rasterizador de cobertura exacta con celdas dispersas.
//!
//! Cada arista acumula cobertura con signo en `acc`; un mapa de bits por fila marca
//! las celdas tocadas, de modo que al barrer sólo se visitan los bordes y los tramos
//! interiores se rellenan de golpe.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat(pub [f64; 6]);
impl Mat {
    pub const ID: Mat = Mat([1., 0., 0., 1., 0., 0.]);
    /// Aplica primero `self` y después `o`.
    pub fn then(&self, o: &Mat) -> Mat {
        let (a, b) = (&self.0, &o.0);
        Mat([
            a[0] * b[0] + a[1] * b[2],
            a[0] * b[1] + a[1] * b[3],
            a[2] * b[0] + a[3] * b[2],
            a[2] * b[1] + a[3] * b[3],
            a[4] * b[0] + a[5] * b[2] + b[4],
            a[4] * b[1] + a[5] * b[3] + b[5],
        ])
    }
    #[inline]
    pub fn pt(&self, x: f64, y: f64) -> (f64, f64) {
        let m = &self.0;
        (x * m[0] + y * m[2] + m[4], x * m[1] + y * m[3] + m[5])
    }
    /// Un contorno de letra, transformado.
    pub fn path(&self, p: Path) -> Path {
        p.into_iter()
            .map(|s| match s {
                Seg::M(x, y) => { let p = self.pt(x, y); Seg::M(p.0, p.1) }
                Seg::L(x, y) => { let p = self.pt(x, y); Seg::L(p.0, p.1) }
                Seg::C(a, b, c, d, e, f) => {
                    let (p, q, r) = (self.pt(a, b), self.pt(c, d), self.pt(e, f));
                    Seg::C(p.0, p.1, q.0, q.1, r.0, r.1)
                }
                // Los contornos de letra no llevan rectángulos.
                Seg::Z | Seg::R(..) => Seg::Z,
            })
            .collect()
    }
    pub fn det(&self) -> f64 {
        self.0[0] * self.0[3] - self.0[1] * self.0[2]
    }
    pub fn inv(&self) -> Option<Mat> {
        let d = self.det();
        if d.abs() < 1e-14 || !d.is_finite() {
            return None;
        }
        let m = &self.0;
        Some(Mat([
            m[3] / d,
            -m[1] / d,
            -m[2] / d,
            m[0] / d,
            (m[2] * m[5] - m[3] * m[4]) / d,
            (m[1] * m[4] - m[0] * m[5]) / d,
        ]))
    }
    pub fn scale(&self) -> f64 {
        self.det().abs().sqrt()
    }
    pub fn bbox(&self, r: [f64; 4]) -> [f64; 4] {
        let p = [self.pt(r[0], r[1]), self.pt(r[2], r[1]), self.pt(r[2], r[3]), self.pt(r[0], r[3])];
        let mut o = [f64::MAX, f64::MAX, f64::MIN, f64::MIN];
        for (x, y) in p {
            o = [o[0].min(x), o[1].min(y), o[2].max(x), o[3].max(y)];
        }
        o
    }
    pub fn from(v: &[f64]) -> Mat {
        if v.len() < 6 { Mat::ID } else { Mat([v[0], v[1], v[2], v[3], v[4], v[5]]) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Seg {
    M(f64, f64),
    L(f64, f64),
    C(f64, f64, f64, f64, f64, f64),
    Z,
    /// Rectángulo cerrado (x, y, ancho, alto): lo mismo que M, tres L y Z en un quinto del espacio.
    R(f64, f64, f64, f64),
}
/// Esquinas en el orden de la orden `re`.
pub fn corners(x: f64, y: f64, w: f64, h: f64) -> [(f64, f64); 4] {
    [(x, y), (x + w, y), (x + w, y + h), (x, y + h)]
}
pub type Path = Vec<Seg>;

/// Rectángulo entero semiabierto.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IRect {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}
impl IRect {
    pub fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        IRect { x0, y0, x1: x1.max(x0), y1: y1.max(y0) }
    }
    pub fn and(&self, o: &IRect) -> IRect {
        IRect::new(self.x0.max(o.x0), self.y0.max(o.y0), self.x1.min(o.x1), self.y1.min(o.y1))
    }
    pub fn empty(&self) -> bool {
        self.x1 <= self.x0 || self.y1 <= self.y0
    }
    pub fn w(&self) -> usize {
        (self.x1 - self.x0) as usize
    }
    pub fn h(&self) -> usize {
        (self.y1 - self.y0) as usize
    }
    pub fn out(r: [f64; 4]) -> IRect {
        let c = |v: f64| v.clamp(-1e8, 1e8);
        IRect::new(c(r[0]).floor() as i32, c(r[1]).floor() as i32, c(r[2]).ceil() as i32, c(r[3]).ceil() as i32)
    }
}

/// Recibe la cobertura: tramos constantes, y un aviso al acabar cada fila.
pub trait Sink {
    fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8);
    fn row(&mut self, _y: i32, _x0: i32, _x1: i32) {}
}

pub struct Raster {
    /// Lienzo: lo que suma cada píxel a la cobertura de su fila, y qué píxeles suman algo. En los
    /// demás, `acc` no vale nada.
    acc: Vec<f32>,
    bits: Vec<u64>,
    /// Primera columna y primera fila del lienzo, y su ancho en píxeles y en palabras de `bits`.
    left: usize,
    top: usize,
    st: usize,
    wpr: usize,
    r: IRect,
    ymin: i32,
    ymax: i32,
    pub any: bool,
    /// Aristas acumuladas: el redondeo de millones de ellas deja un resto visible.
    edges: u32,
    /// Lo que mide aquí un píxel de la página, que es hasta donde se engordan las líneas finas: más
    /// de 1 en lo que luego se va a reducir; 0 para dejar siempre el grosor real.
    pub pixel: f64,
    pub unseen: Unseen,
    /// Aristas apartadas para `dense`, cuando la hay.
    far: Vec<Edge>,
    dense: bool,
    /// Aristas a la espera de saber cuánto ocupan. Si son pocas, el lienzo se ajusta a ellas.
    wait: Vec<Side>,
    waiting: bool,
    spans: Vec<(i32, i32, u8)>,
    /// Memoria que se reutiliza de un trazo a otro: hay planos con millones de ellos.
    line_pts: Vec<(f64, f64)>,
    poly_pts: Vec<(f64, f64)>,
    /// Vértices del último círculo de remate, con radio 1, y la tolerancia relativa que los fijó.
    unit: Vec<(f64, f64)>,
    unit_tol: f64,
}
/// Arista recortada a la altura del lienzo, de arriba abajo.
#[derive(Clone, Copy)]
struct Edge {
    x: f32,
    dx: f32,
    y0: f32,
    y1: f32,
    dir: i16,
}
/// Arista recortada a la altura del lienzo, sin perder decimales.
#[derive(Clone, Copy)]
struct Side {
    x: f64,
    dx: f64,
    y0: f64,
    y1: f64,
    dir: f32,
}
impl Side {
    /// Filas que toca.
    fn rows(&self) -> (usize, usize) {
        (self.y0 as usize, up(self.y1) as usize)
    }
}
/// Las que esperan como mucho, y píxeles del recorte a partir de los que compensa.
const WAIT: usize = 512;
const ROOMY: usize = 1 << 14;
/// Cruces por píxel, de media, a partir de los cuales un relleno se muestrea.
const DENSE: f64 = 8.;
/// Muestras por píxel del relleno denso: líneas y puntos por línea. Los puntos salen casi gratis: solo
/// cuestan al sumar cada línea, no por arista.
const SY: usize = 8;
const SX: usize = 128;

const TOL: f64 = 0.1;

/// Redondeo hacia arriba de algo que no es negativo, sin llamar a ninguna función.
#[inline(always)]
fn up(v: f64) -> i32 {
    let t = v as i32;
    t + ((t as f64) < v) as i32
}
impl Raster {
    pub fn new() -> Self {
        Raster { acc: vec![], bits: vec![], left: 0, top: 0, st: 0, wpr: 0, r: IRect::new(0, 0, 0, 0), ymin: 0, ymax: 0, any: false, edges: 0, pixel: 1., unseen: Unseen::NONE, far: vec![], dense: false, wait: vec![], waiting: false, spans: vec![], line_pts: vec![], poly_pts: vec![], unit: vec![], unit_tol: f64::NAN }
    }
    /// Prepara el lienzo de acumulación. `bits` queda siempre a cero tras `sweep`.
    pub fn begin(&mut self, r: IRect) {
        self.r = r;
        self.ymin = i32::MAX;
        self.ymax = i32::MIN;
        self.any = false;
        self.edges = 0;
        self.dense = false;
        self.far.clear();
        self.wait.clear();
        self.waiting = r.w() * r.h() > ROOMY;
        if !self.waiting {
            self.canvas(0, r.w(), 0, r.h());
        }
    }
    /// Prepara el lienzo para esas columnas y filas.
    fn canvas(&mut self, x0: usize, x1: usize, y0: usize, y1: usize) {
        (self.left, self.top, self.st) = (x0, y0, x1 - x0 + 2);
        self.wpr = self.st.div_ceil(64);
        // La memoria nueva a cero no se reparte hasta que se escribe en ella.
        let (a, b) = (self.st * (y1 - y0), self.wpr * (y1 - y0));
        if self.acc.len() < a {
            self.acc = vec![0.; a.max(self.acc.len() * 2)];
        }
        if self.bits.len() < b {
            self.bits = vec![0; b.max(self.bits.len() * 2)];
        }
    }
    /// Demasiadas aristas para esperar: lienzo entero.
    #[cold]
    fn spill(&mut self) {
        self.waiting = false;
        self.canvas(0, self.r.w(), 0, self.r.h());
        let mut wait = std::mem::take(&mut self.wait);
        wait.drain(..).for_each(|e| self.rows(e));
        self.wait = wait;
    }
    #[inline(always)]
    fn add(&mut self, row: usize, x: usize, v: f32) {
        let x = x - self.left;
        let (a, b) = (&mut self.acc[row * self.st + x], &mut self.bits[row * self.wpr + (x >> 6)]);
        let k = 1 << (x & 63);
        // Sin leer lo que aún no vale: tocar memoria nueva dos veces cuesta el doble.
        *a = if *b & k == 0 { v } else { *a + v };
        *b |= k;
    }
    pub fn line(&mut self, x0: f64, y0: f64, x1: f64, y1: f64) {
        let (ox, oy) = (self.r.x0 as f64, self.r.y0 as f64);
        let (mut x0, mut y0, mut x1, mut y1) = (x0 - ox, y0 - oy, x1 - ox, y1 - oy);
        if y0 == y1 || !(x0 + x1 + y0 + y1).is_finite() {
            return;
        }
        let mut dir = 1f32;
        if y0 > y1 {
            std::mem::swap(&mut x0, &mut x1);
            std::mem::swap(&mut y0, &mut y1);
            dir = -1.;
        }
        let h = self.r.h() as f64;
        if y1 <= 0. || y0 >= h {
            return;
        }
        let dxdy = (x1 - x0) / (y1 - y0);
        if y0 < 0. {
            x0 -= y0 * dxdy;
            y0 = 0.;
        }
        if y1 > h {
            y1 = h;
        }
        self.any = true;
        let ys = y0 as i32;
        let ye = up(y1).min(self.r.h() as i32);
        self.ymin = self.ymin.min(ys);
        self.ymax = self.ymax.max(ye);
        if self.dense {
            self.far.push(Edge { x: x0 as f32, dx: dxdy as f32, y0: y0 as f32, y1: y1 as f32, dir: dir as i16 });
            return;
        }
        self.edges += 1;
        let e = Side { x: x0, dx: dxdy, y0, y1, dir };
        if self.waiting {
            if self.wait.len() < WAIT {
                self.wait.push(e);
                return;
            }
            self.spill();
        }
        self.rows(e);
    }
    /// Suma una arista al lienzo fila a fila.
    #[inline]
    fn rows(&mut self, Side { mut x, dx: dxdy, y0, y1, dir }: Side) {
        let w = self.r.w() as f64;
        for y in y0 as i32..up(y1) {
            let ya = y0.max(y as f64);
            let yb = y1.min((y + 1) as f64);
            let dy = yb - ya;
            let xn = x + dxdy * dy;
            let d = dir * dy as f32;
            let (a, b) = if x < xn { (x, xn) } else { (xn, x) };
            x = xn;
            let row = y as usize - self.top;
            if a >= w {
                continue; // a la derecha del recorte no afecta
            }
            let (a, b) = (a.max(0.), b.clamp(0., w));
            let ai = a as usize;
            let bi = up(b) as usize;
            if bi <= ai + 1 {
                let xm = (0.5 * (a + b) - ai as f64) as f32;
                self.add(row, ai, d - d * xm);
                self.add(row, ai + 1, d * xm);
            } else {
                let s = 1. / (b - a) as f32;
                let x0f = (a - ai as f64) as f32;
                let a0 = 0.5 * s * (1. - x0f) * (1. - x0f);
                let x1f = (b - bi as f64 + 1.) as f32;
                let am = 0.5 * s * x1f * x1f;
                self.add(row, ai, d * a0);
                if bi == ai + 2 {
                    self.add(row, ai + 1, d * (1. - a0 - am));
                } else {
                    let a1 = s * (1.5 - x0f);
                    self.add(row, ai + 1, d * (a1 - a0));
                    for xi in ai + 2..bi - 1 {
                        self.add(row, xi, d * s);
                    }
                    let a2 = a1 + (bi - ai - 3) as f32 * s;
                    self.add(row, bi - 1, d * (1. - a2 - am));
                }
                self.add(row, bi, d * am);
            }
        }
    }
    /// ¿Tantas aristas que cada píxel lo cruzan muchas? La suma de áreas deja de valer: donde se
    /// solapan trozos menores que un píxel, contaría dos veces lo mismo.
    fn crowded(&self, p: &[Seg], m: &Mat) -> bool {
        let (y0, y1) = (self.r.y0 as f64, self.r.y1 as f64);
        let full = self.r.w() as f64 * (y1 - y0) * DENSE;
        if self.any || (p.len() as f64) * 4. * (y1 - y0) < full {
            return false;
        }
        let (mut n, mut c) = (0., 0.);
        let clip = |y: f64| y.clamp(y0, y1);
        for g in p {
            let y = |x: f64, y: f64| clip(m.pt(x, y).1);
            match *g {
                Seg::M(a, b) => c = y(a, b),
                Seg::L(a, b) | Seg::C(_, _, _, _, a, b) => {
                    let d = y(a, b);
                    n += (d - c).abs();
                    c = d;
                }
                Seg::Z => {}
                Seg::R(a, b, w, h) => {
                    let q = corners(a, b, w, h).map(|p| y(p.0, p.1));
                    n += (0..4).map(|i| (q[i] - q[(i + 1) % 4]).abs()).sum::<f64>();
                    c = q[0];
                }
            }
        }
        n > full
    }
    /// Relleno denso: número de vueltas en una rejilla de puntos por píxel, fila a fila.
    fn sweep_dense(&mut self, evenodd: bool, sink: &mut impl Sink) {
        let w = self.r.w();
        let st = w * SX + 1;
        let mut far = std::mem::take(&mut self.far);
        far.sort_unstable_by_key(|e| e.y0 as u32);
        let mut acc = vec![0i16; st * SY];
        let mut cov = vec![0u16; w];
        let mut live: Vec<Edge> = vec![];
        let mut next = 0;
        for row in self.ymin..self.ymax {
            while next < far.len() && far[next].y0 as i32 <= row {
                live.push(far[next]);
                next += 1;
            }
            live.retain(|e| e.y1 > row as f32);
            if live.is_empty() {
                continue;
            }
            // Por tandas de aristas y línea a línea: cada línea cabe en la caché cercana.
            for live in live.chunks(1024) {
                for (s, acc) in acc.chunks_exact_mut(st).enumerate() {
                    let y = row as f32 + (s as f32 + 0.5) / SY as f32;
                    // Cada línea va corrida una fracción distinta: afina los bordes verticales.
                    let off = 1. - (s * 5 % SY) as f32 / SY as f32;
                    for e in live {
                        if e.y0 <= y && y < e.y1 {
                            let x = (e.x + e.dx * (y - e.y0)) * SX as f32 + off;
                            // Primera muestra a la derecha de la arista.
                            let c = &mut acc[(x.max(0.) as u32 as usize).min(st - 1)];
                            *c = c.wrapping_add(e.dir);
                        }
                    }
                }
            }
            cov.fill(0);
            for l in acc.chunks_exact_mut(st) {
                let mut v = 0i16;
                for (c, l) in cov.iter_mut().zip(l.chunks_exact_mut(SX)) {
                    let mut k = 0;
                    for a in l {
                        v = v.wrapping_add(std::mem::take(a));
                        k += if evenodd { v & 1 } else { (v != 0) as i16 };
                    }
                    *c += k as u16;
                }
                l[st - 1] = 0;
            }
            let yy = self.r.y0 + row;
            let (mut x, mut lo, mut hi) = (0, i32::MAX, 0);
            while x < w {
                let k = cov[x];
                let a = x;
                while x < w && cov[x] == k {
                    x += 1;
                }
                if k > 0 {
                    let v = (k as usize * 255 + SX * SY / 2) / (SX * SY);
                    lo = lo.min(a as i32);
                    hi = x as i32;
                    sink.span(yy, self.r.x0 + a as i32, self.r.x0 + x as i32, v as u8);
                }
            }
            if hi > lo {
                sink.row(yy, self.r.x0 + lo, self.r.x0 + hi);
            }
        }
        far.clear();
        self.far = far;
        self.any = false;
        self.dense = false;
    }
    pub fn path(&mut self, p: &[Seg], m: &Mat) {
        self.dense = self.crowded(p, m);
        let (mut s, mut c) = ((0., 0.), (0., 0.));
        for g in p {
            match *g {
                Seg::M(x, y) => {
                    self.line(c.0, c.1, s.0, s.1);
                    s = m.pt(x, y);
                    c = s;
                }
                Seg::L(x, y) => {
                    let q = m.pt(x, y);
                    self.line(c.0, c.1, q.0, q.1);
                    c = q;
                }
                Seg::C(x1, y1, x2, y2, x3, y3) => {
                    let (a, b, d) = (m.pt(x1, y1), m.pt(x2, y2), m.pt(x3, y3));
                    // Fuera de la banda vertical basta la cuerda.
                    let (lo, hi) = (c.1.min(a.1).min(b.1).min(d.1), c.1.max(a.1).max(b.1).max(d.1));
                    if hi <= self.r.y0 as f64 || lo >= self.r.y1 as f64 {
                        c = d;
                        continue;
                    }
                    let mut q = c;
                    flatten(c, a, b, d, TOL, |x, y| {
                        self.line(q.0, q.1, x, y);
                        q = (x, y);
                    });
                    c = d;
                }
                Seg::Z => {
                    self.line(c.0, c.1, s.0, s.1);
                    c = s;
                }
                Seg::R(x, y, w, h) => {
                    self.line(c.0, c.1, s.0, s.1);
                    let q = corners(x, y, w, h).map(|p| m.pt(p.0, p.1));
                    for i in 0..4 {
                        let (a, b) = (q[i], q[(i + 1) % 4]);
                        self.line(a.0, a.1, b.0, b.1);
                    }
                    (s, c) = (q[0], q[0]);
                }
            }
        }
        self.line(c.0, c.1, s.0, s.1);
    }
    fn poly(&mut self, p: &[(f64, f64)]) {
        // Orientación uniforme: las piezas se suman y nunca se cancelan.
        let mut a = 0.;
        for i in 0..p.len() {
            let (q, r) = (p[i], p[(i + 1) % p.len()]);
            a += q.0 * r.1 - q.1 * r.0;
        }
        for i in 0..p.len() {
            let (q, r) = (p[i], p[(i + 1) % p.len()]);
            if a > 0. {
                self.line(q.0, q.1, r.0, r.1)
            } else {
                self.line(r.0, r.1, q.0, q.1)
            }
        }
    }

    /// Vuelca la cobertura acumulada en `sink` y deja el lienzo vacío.
    pub fn sweep(&mut self, evenodd: bool, sink: &mut impl Sink) {
        if !self.any {
            return;
        }
        if self.dense {
            return self.sweep_dense(evenodd, sink);
        }
        self.any = false;
        if self.waiting {
            let mut wait = std::mem::take(&mut self.wait);
            self.sweep_few(evenodd, &wait, sink);
            wait.clear();
            self.wait = wait;
        } else {
            self.sweep_all(evenodd, sink);
        }
    }
    fn sweep_all(&mut self, evenodd: bool, sink: &mut impl Sink) {
        let x = self.r.x0;
        for y in self.ymin..self.ymax {
            let yy = self.r.y0 + y;
            let (lo, hi) = self.sweep_row(evenodd, y as usize - self.top, |a, b, c| sink.span(yy, x + a, x + b, c));
            if hi > lo {
                sink.row(yy, x + lo, x + hi);
            }
        }
    }
    /// Pocas aristas: basta un lienzo que las abarque.
    fn sweep_few(&mut self, evenodd: bool, wait: &[Side], sink: &mut impl Sink) {
        let w = self.r.w();
        let (y0, y1) = (self.ymin as usize, self.ymax as usize);
        let (mut lo, mut hi) = (f64::MAX, 0f64);
        for e in wait {
            let x = e.x + e.dx * (e.y1 - e.y0);
            lo = lo.min(e.x).min(x);
            hi = hi.max(e.x).max(x);
        }
        // Con holgura: sumando fila a fila se redondea de otra manera, y muy lejos, demasiado distinta.
        let far = lo < -1e6 || hi > 1e6;
        let (lo, hi) = if far { (0, w) } else { (((lo - 1.).max(0.) as usize).min(w), ((hi + 2.) as usize).min(w)) };
        if wait.len() > 8 || y1 - y0 < 8 || wait.iter().any(|e| e.dx != 0.) {
            self.canvas(lo, hi, y0, y1);
            wait.iter().for_each(|e| self.rows(*e));
            return self.sweep_all(evenodd, sink);
        }
        // Rectángulos: entre los extremos de las aristas, todas las filas son iguales.
        let mut cuts = [0; 32];
        for (c, e) in cuts.chunks_exact_mut(4).zip(wait) {
            let (a, b) = e.rows();
            c.copy_from_slice(&[a, a + 1, b - 1, b]);
        }
        let cuts = &mut cuts[..wait.len() * 4];
        cuts.sort_unstable();
        let mut spans = std::mem::take(&mut self.spans);
        let x = self.r.x0;
        for c in cuts.windows(2).filter(|c| c[0] < c[1]) {
            self.canvas(lo, hi, c[0], c[0] + 1);
            let y = c[0] as f64;
            for e in wait.iter().filter(|e| (e.rows().0..e.rows().1).contains(&c[0])) {
                self.rows(Side { y0: e.y0.max(y), y1: e.y1.min(y + 1.), ..*e });
            }
            spans.clear();
            let (a, b) = self.sweep_row(evenodd, 0, |a, b, c| spans.push((x + a, x + b, c)));
            if b <= a {
                continue;
            }
            for y in c[0]..c[1] {
                let yy = self.r.y0 + y as i32;
                spans.iter().for_each(|s| sink.span(yy, s.0, s.1, s.2));
                sink.row(yy, x + a, x + b);
            }
        }
        self.spans = spans;
    }
    /// Da los tramos de una fila del lienzo, la vacía y devuelve dónde empieza y acaba lo pintado.
    #[inline(always)]
    fn sweep_row(&mut self, evenodd: bool, row: usize, mut span: impl FnMut(i32, i32, u8)) -> (i32, i32) {
        let w = self.r.w();
        let eps = (self.edges as f32 * 2e-8).min(0.03);
        let conv = |v: f32| -> u8 {
            let v = v.abs();
            if v < eps {
                return 0;
            }
            let v = if evenodd {
                let t = v % 2.;
                if t > 1. { 2. - t } else { t }
            } else {
                v.min(1.)
            };
            (v * 255. + 0.5) as u8
        };
        let acc = &self.acc[row * self.st..(row + 1) * self.st];
        let bits = &mut self.bits[row * self.wpr..(row + 1) * self.wpr];
        let (mut v, mut x, mut a) = (0f32, 0usize, 0u8);
        let (mut lo, mut hi) = (i32::MAX, 0);
        for (wi, wd) in bits.iter_mut().enumerate() {
            let mut b = *wd;
            *wd = 0;
            while b != 0 {
                let k = wi * 64 + b.trailing_zeros() as usize;
                b &= b - 1;
                let i = self.left + k;
                let i2 = i.min(w);
                if i2 > x && a > 0 {
                    lo = lo.min(x as i32);
                    hi = i2 as i32;
                    span(x as i32, i2 as i32, a);
                }
                v += acc[k];
                x = i;
                a = conv(v);
            }
        }
        if a > 0 && x < w {
            lo = lo.min(x as i32);
            hi = w as i32;
            span(x as i32, w as i32, a);
        }
        (lo, hi)
    }
}

/// Aplana una cúbica con un número de tramos según su curvatura.
pub fn flatten(p0: (f64, f64), p1: (f64, f64), p2: (f64, f64), p3: (f64, f64), tol: f64, mut f: impl FnMut(f64, f64)) {
    let d1 = ((p0.0 - 2. * p1.0 + p2.0).powi(2) + (p0.1 - 2. * p1.1 + p2.1).powi(2)).sqrt();
    let d2 = ((p1.0 - 2. * p2.0 + p3.0).powi(2) + (p1.1 - 2. * p2.1 + p3.1).powi(2)).sqrt();
    let n = ((0.75 * d1.max(d2) / tol).sqrt().ceil()).clamp(1., 200.) as u32;
    for i in 1..n {
        let t = i as f64 / n as f64;
        let u = 1. - t;
        let (a, b, c, d) = (u * u * u, 3. * u * u * t, 3. * u * t * t, t * t * t);
        f(a * p0.0 + b * p1.0 + c * p2.0 + d * p3.0, a * p0.1 + b * p1.1 + c * p2.1 + d * p3.1);
    }
    f(p3.0, p3.1);
}

/// Superficie con signo que encierra el trazado; los agujeros, que giran al revés, restan.
pub fn area(p: &[Seg]) -> f64 {
    let (mut a, mut at, mut start) = (0., (0., 0.), (0., 0.));
    let mut to = |at: &mut (f64, f64), q: (f64, f64)| {
        a += at.0 * q.1 - at.1 * q.0;
        *at = q;
    };
    for g in p {
        match *g {
            Seg::M(x, y) => {
                to(&mut at, start);
                (at, start) = ((x, y), (x, y));
            }
            Seg::L(x, y) => to(&mut at, (x, y)),
            Seg::C(x1, y1, x2, y2, x3, y3) => flatten(at, (x1, y1), (x2, y2), (x3, y3), 1e-3, |x, y| to(&mut at, (x, y))),
            Seg::Z => to(&mut at, start),
            Seg::R(x, y, w, h) => {
                to(&mut at, start);
                corners(x, y, w, h).into_iter().enumerate().for_each(|(i, c)| if i == 0 { (at, start) = (c, c) } else { to(&mut at, c) });
                to(&mut at, start);
            }
        }
    }
    to(&mut at, start);
    a / 2.
}

#[derive(Clone, Debug)]
pub struct Stroke {
    pub width: f64,
    pub cap: u8,
    pub join: u8,
    pub miter: f64,
    pub dash: Vec<f64>,
    pub phase: f64,
}

/// Cobertura hasta la que un trazado cuenta como suelto y desde la que cuenta como apretado. Con 1,
/// sus líneas a un píxel ya bastarían para tapar la caja entera; ninguna figura simple llega.
const SPARSE: (f64, f64) = (1., 1.5);
/// Cuánto engordar hacia un píxel las líneas más finas que él: 1, del todo; 0, nada. Una línea suelta
/// necesita el píxel para verse; en un trazado tan apretado que las líneas ya se pisan, engordarlas
/// solo lo convierte en una mancha.
fn plump(p: &[Seg], m: &Mat, pixel: f64, unseen: &Unseen) -> f64 {
    // La caja, en espacio de usuario: sale la misma aunque cada franja de la página se salte lo suyo.
    let mut b = unseen.b;
    let (mut len, mut at, mut start) = (unseen.len * m.scale(), (0., 0.), (0., 0.));
    let far = |a: (f64, f64), b: (f64, f64)| {
        let d = (b.0 - a.0, b.1 - a.1);
        ((d.0 * m.0[0] + d.1 * m.0[2]).powi(2) + (d.0 * m.0[1] + d.1 * m.0[3]).powi(2)).sqrt()
    };
    let mut put = |q: (f64, f64)| b = [b[0].min(q.0), b[1].min(q.1), b[2].max(q.0), b[3].max(q.1)];
    for g in p {
        match *g {
            Seg::M(x, y) => (at, start) = ((x, y), (x, y)),
            Seg::L(x, y) => {
                put(at);
                put((x, y));
                len += far(at, (x, y));
                at = (x, y);
            }
            Seg::C(a, b, c, d, e, f) => {
                let (u, v, q) = ((a, b), (c, d), (e, f));
                [at, u, v, q].into_iter().for_each(&mut put);
                // Entre la cuerda y el polígono de control.
                len += (far(at, q) + far(at, u) + far(u, v) + far(v, q)) / 2.;
                at = q;
            }
            Seg::Z => {
                len += far(at, start);
                at = start;
            }
            Seg::R(x, y, w, h) => {
                let c = corners(x, y, w, h);
                c.into_iter().for_each(&mut put);
                len += 2. * (far(c[0], c[1]) + far(c[1], c[2]));
                (at, start) = (c[0], c[0]);
            }
        }
    }
    // Veces que las líneas, con un píxel de grosor, taparían la caja del trazado.
    let (w, h) = ((b[2] - b[0]) * m.0[0].hypot(m.0[1]), (b[3] - b[1]) * m.0[2].hypot(m.0[3]));
    let cover = len * pixel / ((w + pixel) * (h + pixel));
    ((SPARSE.1 - cover) / (SPARSE.1 - SPARSE.0)).clamp(0., 1.)
}

/// Lo que un trazado tenía fuera de la vista y no se ha llegado a leer: longitud y caja, en espacio de
/// usuario.
#[derive(Clone, Copy)]
pub struct Unseen {
    pub len: f64,
    pub b: [f64; 4],
}
impl Unseen {
    pub const NONE: Unseen = Unseen { len: 0., b: [f64::MAX, f64::MAX, f64::MIN, f64::MIN] };
    pub fn add(&mut self, b: [f64; 4], len: f64) {
        self.len += len;
        let o = &mut self.b;
        *o = [o[0].min(b[0]), o[1].min(b[1]), o[2].max(b[2]), o[3].max(b[3])];
    }
}

/// Convierte el trazo en piezas convexas y las acumula en el rasterizador.
/// Traza `p`. Devuelve la opacidad con que hay que pintarlo: menos de 1 si los guiones son tan
/// cortos que solo se ve su proporción.
pub fn stroke(rs: &mut Raster, p: &[Seg], m: &Mat, st: &Stroke) -> f64 {
    let sc = m.scale().max(1e-9);
    // Grosor en píxeles, con el mínimo ya aplicado.
    let one = rs.pixel;
    let slim = st.width * sc.min(m.0[0].hypot(m.0[1])).min(m.0[2].hypot(m.0[3])) < one;
    let fat = if !slim || st.width == 0. { 1. } else { plump(p, m, one, &rs.unseen) };
    // En proporción: si se sumara, un pelo de una centésima de píxel que ya casi no hay que engordar
    // acabaría con varias veces su tinta.
    let px = |w: f64| if w < one && w > 0. { w * (one / w).powf(fat) } else { w.max(one * fat) };
    // Los guiones se miden siempre en espacio de usuario, aunque el grosor vaya en píxeles.
    let mut thin = None;
    {
        // Escala muy desigual y línea fina: trazar en píxeles con grosor uniforme.
        let (sx, sy) = (m.0[0].hypot(m.0[1]), m.0[2].hypot(m.0[3]));
        let uneven = st.width * sx.min(sy) < one && sx.max(sy) > sx.min(sy) * 1.2 && m.det().abs() > 1e-12;
        if uneven && st.dash.iter().any(|d| *d > 0.) {
            thin = Some(px(st.width * sc) / 2.);
        } else if uneven {
            let mut q: Path = Vec::with_capacity(p.len());
            let t = |x: f64, y: f64| m.pt(x, y);
            for s in p {
                match *s {
                    Seg::M(x, y) => { let p = t(x, y); q.push(Seg::M(p.0, p.1)) }
                    Seg::L(x, y) => { let p = t(x, y); q.push(Seg::L(p.0, p.1)) }
                    Seg::C(a, b, c, d, e, f) => { let (p, r, s) = (t(a, b), t(c, d), t(e, f)); q.push(Seg::C(p.0, p.1, r.0, r.1, s.0, s.1)) }
                    Seg::Z => q.push(Seg::Z),
                    Seg::R(x, y, w, h) => {
                        // Transformado puede dejar de ser un rectángulo: se escribe por esquinas.
                        for (i, c) in corners(x, y, w, h).iter().enumerate() {
                            let p = t(c.0, c.1);
                            q.push(if i == 0 { Seg::M(p.0, p.1) } else { Seg::L(p.0, p.1) });
                        }
                        q.push(Seg::Z);
                    }
                }
            }
            let mut st = st.clone();
            st.width = px(st.width * sc);
            st.dash.clear();
            let ex = std::mem::replace(&mut rs.pixel, 0.);
            let fade = stroke(rs, &q, &Mat::ID, &st);
            rs.pixel = ex;
            return fade;
        }
    }
    // Más allá de millones de píxeles solo se perderían decimales.
    let mut hw = (st.width / 2.).min(1e7 / sc);
    // Grosor mínimo de un píxel en cada eje principal, salvo en trazados apretados.
    let (sx, sy) = ((m.0[0].hypot(m.0[1])).max(1e-9), (m.0[2].hypot(m.0[3])).max(1e-9));
    let smin = if m.det().abs() < 1e-12 { sx.max(sy) } else { sc };
    hw = hw.max(px(2. * hw * smin) / 2. / smin);
    // Lo más que el grosor se aparta del eje, en espacio de usuario.
    let mut reach = hw;
    if let Some(h) = thin {
        (hw, reach) = (h / sc, h / sx.min(sy));
    }
    let tol = TOL / sx.max(sy);
    let dsum: f64 = st.dash.iter().sum();
    // Con remates mucho mayores que los huecos la línea es continua.
    let solid = st.cap > 0 && st.dash.iter().all(|d| *d < hw * 0.2);
    let valid = !solid && !st.dash.is_empty() && dsum > 0. && st.dash.iter().all(|d| *d >= 0.);
    let dashed = valid && dsum * sc > 0.2;
    let mut fade = 1.;
    if valid && !dashed {
        let n = st.dash.len();
        let cap = if st.cap > 0 { 2. * hw } else { 0. };
        // Con un número impar de tramos, pintado y hueco se alternan y quedan a medias.
        let on: f64 = (0..2 * n).step_by(2).map(|i| st.dash[i % n]).sum();
        fade = ((on + cap * n as f64) / (2. * dsum)).clamp(0., 1.);
    }
    // Límites visibles en espacio de usuario para descartar guiones lejanos.
    let view = m.inv().map(|i| i.bbox([rs.r.x0 as f64, rs.r.y0 as f64, rs.r.x1 as f64, rs.r.y1 as f64]));
    let vis = view.map(|b| {
        let e = reach * st.miter.max(2.);
        [b[0] - e, b[1] - e, b[2] + e, b[3] + e]
    });
    // Con grosor en píxeles, los puntos se llevan antes a ellos.
    let mut dev: Vec<(f64, f64)> = vec![];
    let e = thin.unwrap_or(0.) * st.miter.max(2.);
    let dvis = Some([rs.r.x0 as f64 - e, rs.r.y0 as f64 - e, rs.r.x1 as f64 + e, rs.r.y1 as f64 + e]);
    let mut outline = |rs: &mut Raster, p: &[(f64, f64)], closed: bool| match thin {
        Some(h) => {
            dev.clear();
            dev.extend(p.iter().map(|p| m.pt(p.0, p.1)));
            dev.dedup();
            if dev.len() > 1 {
                outline(rs, &dev, closed, &Mat::ID, st, h, TOL, &dvis);
            }
        }
        None => outline(rs, p, closed, m, st, hw, tol, &vis),
    };
    // Un subcamino, ya aplanado en espacio de usuario.
    let mut sub = |rs: &mut Raster, pts: &mut Vec<(f64, f64)>, closed: bool| {
        if let Some(v) = &vis {
            // Entero fuera de la zona visible, con el grosor ya contado: ni se mira.
            let b = pts.iter().fold([f64::MAX, f64::MAX, f64::MIN, f64::MIN], |b, p| [b[0].min(p.0), b[1].min(p.1), b[2].max(p.0), b[3].max(p.1)]);
            if b[2] < v[0] || b[0] > v[2] || b[3] < v[1] || b[1] > v[3] {
                return;
            }
        }
        if closed && pts.len() > 1 && pts[0] != pts[pts.len() - 1] {
            let f = pts[0];
            pts.push(f);
        }
        let single = pts.len() == 1 || pts.iter().all(|q| *q == pts[0]);
        pts.dedup();
        if single {
            // Subtrazo degenerado: sólo se ve con remates redondos. Con remates cuadrados no hay
            // dirección que seguir y la norma (ISO 32000-1, 8.5.3.2) manda no pintar nada.
            if st.cap == 1 {
                match thin {
                    Some(h) => circle(rs, m.pt(pts[0].0, pts[0].1), h, &Mat::ID, TOL),
                    None => circle(rs, pts[0], hw, m, tol),
                }
            }
            return;
        }
        if !dashed {
            outline(rs, pts, closed);
            return;
        }
        let nd = st.dash.len();
        let mut ph = st.phase.rem_euclid(dsum * if nd % 2 == 1 { 2. } else { 1. });
        let (mut i, mut on) = (0, true);
        // Un guion de longitud cero justo al empezar también es un punto.
        while ph >= st.dash[i % nd] && !(on && ph == 0. && st.dash[i % nd] == 0.) {
            ph -= st.dash[i % nd];
            i += 1;
            on = !on;
            if i > 10_000 {
                break;
            }
        }
        let mut left = st.dash[i % nd] - ph;
        let mut seg = if on { vec![pts[0]] } else { vec![] };
        for k in 1..pts.len() {
            let (a, b) = (pts[k - 1], pts[k]);
            let len = (b.0 - a.0).hypot(b.1 - a.1);
            let mut pos = 0.;
            // Tramo visible del segmento, en distancia recorrida: fuera de él la fase avanza por
            // periodos enteros, sin generar guiones.
            let tot = dsum * if nd % 2 == 1 { 2. } else { 1. };
            let (ux, uy) = ((b.0 - a.0) / len, (b.1 - a.1) / len);
            // Cada guion es una franja perpendicular al segmento: basta proyectar la zona visible.
            if !(tot > len * 1e-12) {
                // Tan largo que un periodo se pierde en el redondeo.
                seg.push(b);
                continue;
            }
            let (from, to) = view.filter(|_| len > tot * 4.).map_or((0., len), |v| {
                let e = if st.cap > 0 { reach } else { 0. };
                let c = [(v[0], v[1]), (v[2], v[1]), (v[0], v[3]), (v[2], v[3])].map(|p| (p.0 - a.0) * ux + (p.1 - a.1) * uy);
                let (lo, hi) = c.iter().fold((f64::MAX, f64::MIN), |r, t| (r.0.min(*t), r.1.max(*t)));
                let far = [(v[0], v[1]), (v[2], v[1]), (v[0], v[3]), (v[2], v[3])].map(|p| (p.1 - a.1) * ux - (p.0 - a.0) * uy);
                if far.iter().all(|d| *d > reach) || far.iter().all(|d| *d < -reach) { (len, len) } else { ((lo - e).max(0.), (hi + e).min(len)) }
            });
            let at = |pos: f64| (a.0 + (b.0 - a.0) * pos / len, a.1 + (b.1 - a.1) * pos / len);
            let jump = |pos: &mut f64, until: f64, seg: &mut Vec<(f64, f64)>, on: bool| {
                let k = ((until - *pos) / tot).floor() - 1.;
                if k >= 1. {
                    *pos += k * tot;
                    seg.clear();
                    if on {
                        seg.push(at(*pos));
                    }
                }
            };
            jump(&mut pos, from, &mut seg, on);
            while len - pos > left {
                if pos > to {
                    jump(&mut pos, len, &mut seg, on);
                    if len - pos <= left {
                        break;
                    }
                }
                pos += left;
                let q = (a.0 + (b.0 - a.0) * pos / len, a.1 + (b.1 - a.1) * pos / len);
                if on {
                    if st.dash[i % nd] == 0. {
                        // Guion de longitud cero: un punto, o un cuadrado que sigue la línea.
                        let d = (ux * 1e-4 * hw, uy * 1e-4 * hw);
                        match (st.cap, thin) {
                            (0, _) => {}
                            (1, Some(h)) => circle(rs, m.pt(q.0, q.1), h, &Mat::ID, TOL),
                            (1, None) => circle(rs, q, hw, m, tol),
                            _ => outline(rs, &[(q.0 - d.0, q.1 - d.1), (q.0 + d.0, q.1 + d.1)], false),
                        }
                    } else {
                        seg.push(q);
                        if seg.len() > 1 {
                            outline(rs, &seg, false);
                        }
                    }
                    seg.clear();
                } else {
                    seg = vec![q];
                }
                on = !on;
                i += 1;
                left = st.dash[i % nd];
            }
            left -= len - pos;
            if on {
                seg.push(b);
            }
        }
        if on && seg.len() > 1 {
            outline(rs, &seg, false);
        }
    };
    let mut cur = std::mem::take(&mut rs.line_pts);
    cur.clear();
    let mut start = (0., 0.);
    for g in p {
        match *g {
            Seg::M(x, y) => {
                if cur.len() > 1 {
                    sub(rs, &mut cur, false);
                }
                cur.clear();
                start = (x, y);
                cur.push(start);
            }
            Seg::L(x, y) => {
                if cur.is_empty() {
                    cur.push(start);
                }
                cur.push((x, y));
            }
            Seg::C(a, b, c, d, e, f) => {
                if cur.is_empty() {
                    cur.push(start);
                }
                let q = *cur.last().unwrap();
                flatten(q, (a, b), (c, d), (e, f), tol, |x, y| cur.push((x, y)));
            }
            Seg::Z => {
                if !cur.is_empty() {
                    sub(rs, &mut cur, true);
                }
                cur.clear();
            }
            Seg::R(x, y, w, h) => {
                if cur.len() > 1 {
                    sub(rs, &mut cur, false);
                }
                cur.clear();
                cur.extend(corners(x, y, w, h));
                sub(rs, &mut cur, true);
                cur.clear();
                start = (x, y);
            }
        }
    }
    if cur.len() > 1 {
        sub(rs, &mut cur, false);
    }
    rs.line_pts = cur;
    fade
}

fn circle(rs: &mut Raster, c: (f64, f64), r: f64, m: &Mat, tol: f64) {
    let t = tol / r;
    if t != rs.unit_tol {
        let n = (std::f64::consts::PI / (1. - t.min(0.9)).acos()).ceil().clamp(6., 200.) as usize;
        rs.unit_tol = t;
        rs.unit.clear();
        rs.unit.extend((0..n).map(|i| (i as f64 / n as f64 * std::f64::consts::TAU).sin_cos()));
    }
    let mut v = std::mem::take(&mut rs.poly_pts);
    v.clear();
    v.extend(rs.unit.iter().map(|(s, k)| m.pt(c.0 + r * k, c.1 + r * s)));
    rs.poly(&v);
    rs.poly_pts = v;
}

/// El borde de un polígono convexo sencillo es el anillo entre otros dos: uno por fuera y otro por
/// dentro. Con dos líneas por lado basta, en vez de una pieza por lado y otra por esquina. Devuelve
/// false, sin pintar nada, si no es el caso.
fn ring(rs: &mut Raster, p: &[(f64, f64)], m: &Mat, st: &Stroke, hw: f64, tol: f64) -> bool {
    const MAX: usize = 12;
    let n = p.len() - 1;
    if !(3..=MAX).contains(&n) {
        return false;
    }
    let mut d = [(0., 0., 0.); MAX];
    for i in 0..n {
        let (x, y) = (p[i + 1].0 - p[i].0, p[i + 1].1 - p[i].1);
        let l = (x * x + y * y).sqrt();
        if !(l > 0.) {
            return false;
        }
        d[i] = (x / l, y / l, l);
    }
    // Todas las esquinas giran hacia el mismo lado y en total dan una sola vuelta.
    let (mut side, mut flips) = (0., 0);
    let mut turn = [(0., 0.); MAX];
    for i in 0..n {
        let (a, b) = (d[(i + n - 1) % n], d[i]);
        let (cr, dt) = (a.0 * b.1 - a.1 * b.0, a.0 * b.0 + a.1 * b.1);
        if cr.abs() > 1e-6 {
            if side == 0. {
                side = cr.signum();
            } else if side != cr.signum() {
                return false;
            }
        } else if dt < 0. {
            return false;
        }
        flips += ((a.0 >= 0.) != (b.0 >= 0.)) as u32;
        turn[i] = (cr.abs() / (1. + dt), dt);
    }
    // Por dentro, a cada lado le tiene que quedar algo.
    if side == 0. || flips > 2 || (0..n).any(|i| d[i].2 <= hw * (turn[i].0 + turn[(i + 1) % n].0)) {
        return false;
    }
    // Paso de los arcos: coseno de uno y de dos.
    let step = 2. * (1. - (tol / hw).min(0.9)).powi(2) - 1.;
    let twice = if step > 0. { 2. * step * step - 1. } else { -1. };
    let (mut o, mut k) = ([(0., 0.); 3 * MAX], 0);
    let mut inn = [(0., 0.); MAX];
    for i in 0..n {
        let (a, b, c, dt) = (d[(i + n - 1) % n], d[i], p[i], turn[i].1);
        // Normales hacia fuera de los dos lados, ya con el grosor.
        let (u, v) = ((a.1 * side * hw, -a.0 * side * hw), (b.1 * side * hw, -b.0 * side * hw));
        let mid = |f: f64| (c.0 + (u.0 + v.0) * f, c.1 + (u.1 + v.1) * f);
        let tip = 1. / (1. + dt);
        inn[i] = m.pt(mid(-tip).0, mid(-tip).1);
        let mut put = |q: (f64, f64)| {
            o[k] = m.pt(q.0, q.1);
            k += 1;
        };
        let sharp = st.join == 0 && ((1. + dt) / 2.).sqrt() * st.miter >= 1.;
        if turn[i].0 < 1e-6 || sharp {
            put(mid(tip));
            continue;
        }
        put((c.0 + u.0, c.1 + u.1));
        if st.join == 1 && dt < step && (dt < 0.95 || hw > tol * 40.) {
            if dt < twice {
                return false;
            }
            put(mid(1. / (2. + 2. * dt).sqrt()));
        }
        put((c.0 + v.0, c.1 + v.1));
    }
    // El de fuera suma, como todas las piezas de un trazo, y el de dentro resta.
    let o = &o[..k];
    let area: f64 = (0..k).map(|i| o[i].0 * o[(i + 1) % k].1 - o[i].1 * o[(i + 1) % k].0).sum();
    let mut go = |q: &[(f64, f64)], fwd: bool| {
        for i in 0..q.len() {
            let (a, b) = (q[i], q[(i + 1) % q.len()]);
            let (a, b) = if fwd { (a, b) } else { (b, a) };
            rs.line(a.0, a.1, b.0, b.1);
        }
    };
    go(o, area > 0.);
    go(&inn[..n], area <= 0.);
    true
}
#[allow(clippy::too_many_arguments)]
fn outline(rs: &mut Raster, p: &[(f64, f64)], closed: bool, m: &Mat, st: &Stroke, hw: f64, tol: f64, vis: &Option<[f64; 4]>) {
    if closed && ring(rs, p, m, st, hw, tol) {
        return;
    }
    // Una línea que solo va y vuelve se pinta una vez, con las uniones de remates: dos veces, sus bordes
    // contarían doble. Una unión de media vuelta que no es redonda no sobresale nada.
    let (p, closed, cap) = if closed && p.len() == 3 { (&p[..2], false, (st.join == 1) as _) } else { (p, closed, st.cap) };
    let n = p.len() - 1;
    let dir = |i: usize| {
        let (a, b) = (p[i], p[i + 1]);
        let l = ((b.0 - a.0).powi(2) + (b.1 - a.1).powi(2)).sqrt();
        if l == 0. { (1., 0.) } else { ((b.0 - a.0) / l, (b.1 - a.1) / l) }
    };
    let out = |a: (f64, f64), b: (f64, f64)| {
        vis.is_some_and(|v| a.0.max(b.0) < v[0] || a.0.min(b.0) > v[2] || a.1.max(b.1) < v[1] || a.1.min(b.1) > v[3])
    };
    for i in 0..n {
        let (mut a, mut b) = (p[i], p[i + 1]);
        let d = dir(i);
        if !out(a, b) {
            if !closed && cap == 2 {
                if i == 0 {
                    a = (a.0 - d.0 * hw, a.1 - d.1 * hw);
                }
                if i == n - 1 {
                    b = (b.0 + d.0 * hw, b.1 + d.1 * hw);
                }
            }
            let o = (-d.1 * hw, d.0 * hw);
            rs.poly(&[(a.0 + o.0, a.1 + o.1), (b.0 + o.0, b.1 + o.1), (b.0 - o.0, b.1 - o.1), (a.0 - o.0, a.1 - o.1)].map(|q| m.pt(q.0, q.1)));
        }
        // Unión con el tramo siguiente.
        let j = if i + 1 < n { i + 1 } else if closed { 0 } else { break };
        let c = p[i + 1];
        if out(c, c) {
            continue;
        }
        let e = dir(j);
        let cr = d.0 * e.1 - d.1 * e.0;
        let dt = d.0 * e.0 + d.1 * e.1;
        if cr.abs() < 1e-6 && dt > 0. {
            continue;
        }
        let s = if cr > 0. { -hw } else { hw };
        let a = (c.0 - d.1 * s, c.1 + d.0 * s);
        let b = (c.0 - e.1 * s, c.1 + e.0 * s);
        if st.join == 1 && (dt < 0.95 || hw > tol * 40.) {
            let a0 = (a.1 - c.1).atan2(a.0 - c.0);
            let mut da = (b.1 - c.1).atan2(b.0 - c.0) - a0;
            if da > std::f64::consts::PI {
                da -= std::f64::consts::TAU;
            } else if da < -std::f64::consts::PI {
                da += std::f64::consts::TAU;
            }
            // Si el trazo vuelve sobre sus pasos, el arco es media vuelta y podría ir por los dos lados: va
            // por fuera.
            if dt < 0. && da * s > 0. {
                da -= std::f64::consts::TAU.copysign(da);
            }
            let k = (da.abs() / (2. * (1. - (tol / hw).min(0.9)).acos())).ceil().clamp(1., 200.) as usize;
            let mut v = std::mem::take(&mut rs.poly_pts);
            v.clear();
            v.push(m.pt(c.0, c.1));
            for q in 0..=k {
                let (s, co) = (a0 + da * q as f64 / k as f64).sin_cos();
                v.push(m.pt(c.0 + hw * co, c.1 + hw * s));
            }
            rs.poly(&v);
            rs.poly_pts = v;
            continue;
        }
        // 1/sen(θ/2) con θ el ángulo interior.
        let half = ((1. + dt) / 2.).max(0.).sqrt();
        if st.join == 0 && half > 1e-6 && 1. / half <= st.miter {
            let l = hw / half;
            let bi = ((a.0 + b.0) / 2. - c.0, (a.1 + b.1) / 2. - c.1);
            let bl = bi.0.hypot(bi.1);
            if bl > 1e-12 {
                let t = (c.0 + bi.0 / bl * l, c.1 + bi.1 / bl * l);
                rs.poly(&[c, a, t, b].map(|q| m.pt(q.0, q.1)));
                continue;
            }
        }
        rs.poly(&[c, a, b].map(|q| m.pt(q.0, q.1)));
    }
    if !closed && cap == 1 {
        for (c, d) in [(p[0], dir(0)), (p[n], dir(n - 1))].iter().enumerate().map(|(i, (c, d))| (*c, if i == 0 { (-d.0, -d.1) } else { *d })) {
            if out(c, c) {
                continue;
            }
            let a0 = d.1.atan2(d.0) - std::f64::consts::FRAC_PI_2;
            let k = (std::f64::consts::PI / (2. * (1. - (tol / hw).min(0.9)).acos())).ceil().clamp(3., 100.) as usize;
            let v: Vec<_> = (0..=k)
                .map(|q| {
                    let (s, co) = (a0 + std::f64::consts::PI * q as f64 / k as f64).sin_cos();
                    m.pt(c.0 + hw * co, c.1 + hw * s)
                })
                .collect();
            rs.poly(&v);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Con un grosor descomunal el arco de la unión redonda sigue teniendo pocos tramos.
    #[test]
    fn union_enorme() {
        struct Sum(usize);
        impl Sink for Sum {
            fn span(&mut self, _y: i32, x0: i32, x1: i32, a: u8) {
                self.0 += if a == 255 { (x1 - x0) as usize } else { 0 };
            }
        }
        for w in [1e4, 1e24, 1e300] {
            let mut rs = Raster::new();
            rs.begin(IRect::new(0, 0, 40, 40));
            let p = [Seg::M(10., 10.), Seg::L(30., 10.), Seg::L(30., 30.)];
            stroke(&mut rs, &p, &Mat::ID, &Stroke { width: w, cap: 1, join: 1, miter: 10., dash: vec![], phase: 0. });
            let mut s = Sum(0);
            rs.sweep(false, &mut s);
            assert!(s.0 == 1600, "{w}: {}", s.0);
        }
    }
    /// El borde de un polígono convexo sale igual con el anillo que pieza a pieza (que es como va si
    /// tiene demasiados lados: aquí, los mismos partidos en trozos).
    #[test]
    fn anillo_igual_que_por_piezas() {
        struct Px(Vec<u8>);
        impl Sink for Px {
            fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
                self.0[(y * 60 + x0) as usize..(y * 60 + x1) as usize].fill(a);
            }
        }
        let shapes: [&[(f64, f64)]; 4] = [
            &[(10., 10.), (50., 10.), (50., 45.), (10., 45.)],
            &[(10., 45.), (50., 45.), (50., 10.), (10., 10.)],
            &[(12., 14.), (45., 9.), (52., 40.), (30., 52.), (9., 35.)],
            &[(10., 10.), (50., 12.), (14., 50.)],
        ];
        for (k, p) in shapes.iter().enumerate() {
            for join in 0..3 {
                for w in [0.6, 3., 9.] {
                    for m in [Mat::ID, Mat([0.8, 0.3, -0.3, 0.8, 12., -2.]), Mat([-0.9, 0., 0., 0.9, 58., 2.])] {
                        let draw = |parts: usize| {
                            let mut q = vec![];
                            for i in 0..p.len() {
                                let (a, b) = (p[i], p[(i + 1) % p.len()]);
                                for j in 0..parts {
                                    let t = j as f64 / parts as f64;
                                    let c = (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t);
                                    q.push(if q.is_empty() { Seg::M(c.0, c.1) } else { Seg::L(c.0, c.1) });
                                }
                            }
                            q.push(Seg::Z);
                            let mut rs = Raster::new();
                            rs.begin(IRect::new(0, 0, 60, 60));
                            stroke(&mut rs, &q, &m, &Stroke { width: w, cap: 0, join, miter: 10., dash: vec![], phase: 0. });
                            let mut o = Px(vec![0; 3600]);
                            rs.sweep(false, &mut o);
                            o.0
                        };
                        let (a, b) = (draw(1), draw(5));
                        // En las esquinas las piezas se pisan y suman algo de más.
                        let far = a.iter().zip(&b).filter(|(a, b)| a.abs_diff(**b) > 3).count();
                        assert!(far <= 6 * p.len(), "figura {k}, unión {join}, grosor {w}: {far}");
                        assert!(a.iter().zip(&b).all(|(a, b)| a.abs_diff(*b) < 90), "figura {k}, unión {join}, grosor {w}");
                    }
                }
            }
        }
    }
    /// Trazos de longitud cero: un disco con remates redondos y nada con los demás.
    #[test]
    fn trazo_de_longitud_cero() {
        struct Sum(f64);
        impl Sink for Sum {
            fn span(&mut self, _y: i32, x0: i32, x1: i32, a: u8) {
                self.0 += (x1 - x0) as f64 * a as f64 / 255.;
            }
        }
        for (cap, want) in [(0, 0.), (1, std::f64::consts::PI * 25.), (2, 0.)] {
            for p in [vec![Seg::M(20., 20.), Seg::L(20., 20.)], vec![Seg::M(20., 20.), Seg::L(20., 20.), Seg::Z]] {
                let mut rs = Raster::new();
                rs.begin(IRect::new(0, 0, 40, 40));
                stroke(&mut rs, &p, &Mat::ID, &Stroke { width: 10., cap, join: 0, miter: 10., dash: vec![], phase: 0. });
                let mut s = Sum(0.);
                rs.sweep(false, &mut s);
                assert!((s.0 - want).abs() < 3., "remate {cap}: {}", s.0);
            }
        }
    }
    /// Los guiones miden lo que dice la norma aunque la matriz escale distinto en cada eje.
    #[test]
    fn guiones_con_escala_desigual() {
        struct Row(i32, Vec<u8>);
        impl Sink for Row {
            fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
                if y == self.0 {
                    self.1[x0 as usize..x1 as usize].fill(a);
                }
            }
        }
        for w in [0.1, 8.] {
            // Diez por uno: guiones y huecos de 2 unidades son 20 píxeles en horizontal.
            let mut rs = Raster::new();
            rs.begin(IRect::new(0, 0, 100, 20));
            let m = Mat([10., 0., 0., 1., 0., 0.]);
            stroke(&mut rs, &[Seg::M(0., 10.5), Seg::L(10., 10.5)], &m, &Stroke { width: w, cap: 0, join: 0, miter: 10., dash: vec![2.], phase: 1. });
            let mut r = Row(10, vec![0; 100]);
            rs.sweep(false, &mut r);
            let want: Vec<bool> = (0..100).map(|x| (x + 10) / 20 % 2 == 0).collect();
            assert!(r.1.iter().map(|a| *a > 127).eq(want), "grosor {w}: {:?}", r.1);
        }
    }
    /// Ajustar el lienzo a las aristas da lo mismo, bit a bit, que usarlo entero.
    #[test]
    fn lienzo_ajustado() {
        struct All(Vec<(i32, i32, i32, u8)>);
        impl Sink for All {
            fn span(&mut self, y: i32, x0: i32, x1: i32, a: u8) {
                self.0.push((y, x0, x1, a));
            }
            fn row(&mut self, y: i32, x0: i32, x1: i32) {
                self.0.push((y, x0, x1, 0));
            }
        }
        let mut s = 7u32;
        let mut next = |n: u32| {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s % n
        };
        let (mut a, mut b) = (Raster::new(), Raster::new());
        for i in 0..3000 {
            let r = IRect::new(-20, 5, 280, 155);
            let mut p = vec![];
            for _ in 0..1 + next(3) {
                // Rectángulos o polígonos, a veces en parte fuera, con decimales o sin ellos.
                let k = [1., 8., 1000.][next(3) as usize];
                let mut c = |n: u32| next(n * k as u32) as f64 / k - 60.;
                if i % 3 == 0 {
                    p.push(Seg::R(c(400), c(300), c(200), c(200)));
                } else {
                    p.push(Seg::M(c(400), c(300)));
                    p.extend((0..5).map(|j| Seg::L(c(400) * if i == 100 + j { 1e9 } else { 1. }, c(300))));
                    p.push(Seg::Z);
                }
            }
            let (mut u, mut v) = (All(vec![]), All(vec![]));
            a.begin(r);
            a.path(&p, &Mat::ID);
            assert!(a.waiting);
            a.sweep(i % 2 == 0, &mut u);
            b.begin(r);
            b.path(&p, &Mat::ID);
            b.spill();
            b.sweep(i % 2 == 0, &mut v);
            assert!(!u.0.is_empty() || v.0.is_empty());
            assert_eq!(u.0, v.0, "{i}");
        }
    }
}
