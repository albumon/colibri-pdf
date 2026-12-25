//! Perfiles ICC de entrada: de los componentes del espacio a sRGB, con la intención perceptual y
//! compensación del punto negro.
use std::sync::OnceLock;

pub struct Icc {
    pub n: usize,
    /// Curvas de entrada: 256 muestras por componente.
    cur: Vec<Vec<f32>>,
    kind: Kind,
    /// Colores de tinta ya calculados, para las fotos.
    inks: OnceLock<Inks>,
}
enum Kind {
    /// La curva ya da el gris de la pantalla.
    Gray,
    /// Luz lineal y matriz a sRGB lineal.
    Matrix([f32; 9]),
    Table(Table),
}
/// Rejilla de colores (`mft1`, `mft2` y `mAB `) y lo que se les hace después.
struct Table {
    /// Puntos por lado.
    dims: Vec<usize>,
    node: Vec<f32>,
    mid: Option<(Vec<Curve>, [f64; 12])>,
    out: Vec<Curve>,
    /// Los nodos son Lab y no XYZ; el factor corrige el Lab de 16 bits de la versión 2, cuyo 100
    /// no cae en 65535 sino en 65280.
    lab: Option<f64>,
    /// Luz del punto más oscuro.
    dark: f64,
}

fn u(b: &[u8], p: usize, n: usize) -> Option<usize> {
    Some(b.get(p..p.checked_add(n)?)?.iter().fold(0, |a, &x| a << 8 | x as usize))
}
fn s15(b: &[u8], p: usize) -> Option<f64> {
    Some(u(b, p, 4)? as u32 as i32 as f64 / 65536.)
}
/// Tabla de muestras equiespaciadas en `x` (0 a 1).
fn at(t: &[f64], x: f64) -> f64 {
    let p = x.clamp(0., 1.) * (t.len() - 1) as f64;
    let i = (p as usize).min(t.len().saturating_sub(2));
    t[i] + (t[(i + 1).min(t.len() - 1)] - t[i]) * (p - i as f64)
}

enum Curve {
    Gamma(f64),
    Table(Vec<f64>),
    Para(usize, [f64; 7]),
}
impl Curve {
    /// Curva en `p` y dónde acaba, alineada a 4 bytes.
    fn load(b: &[u8], p: usize) -> Option<(Curve, usize)> {
        let (c, e) = match b.get(p..p + 4)? {
            b"curv" => {
                let n = u(b, p + 8, 4)?;
                let e = p + 12 + n.checked_mul(2)?;
                let t = b.get(p + 12..e)?;
                (match n {
                    0 => Curve::Gamma(1.),
                    1 => Curve::Gamma(u(b, p + 12, 2)? as f64 / 256.),
                    _ => Curve::Table(t.chunks_exact(2).map(|c| (c[0] as f64 * 256. + c[1] as f64) / 65535.).collect()),
                }, e)
            }
            b"para" => {
                let k = u(b, p + 8, 2)?;
                let n = *[1, 3, 4, 5, 7].get(k)?;
                let mut v = [0.; 7];
                for (i, v) in v.iter_mut().enumerate().take(n) {
                    *v = s15(b, p + 12 + i * 4)?;
                }
                (Curve::Para(k, v), p + 12 + n * 4)
            }
            _ => return None,
        };
        Some((c, e.next_multiple_of(4)))
    }
    fn get(&self, x: f64) -> f64 {
        let y = match self {
            Curve::Gamma(g) => x.max(0.).powf(*g),
            Curve::Table(t) => at(t, x),
            Curve::Para(k, [g, a, b, c, d, e, f]) => {
                let pw = |o: f64| (a * x + b).max(0.).powf(*g) + o;
                match k {
                    0 => x.max(0.).powf(*g),
                    1 => if a * x + b >= 0. { pw(0.) } else { 0. },
                    2 => if a * x + b >= 0. { pw(*c) } else { *c },
                    3 => if x >= *d { pw(0.) } else { c * x },
                    _ => if x >= *d { pw(*e) } else { c * x + f },
                }
            }
        };
        if y.is_finite() { y } else { 0. }
    }
}

const D50: [f64; 3] = [0.9642, 1., 0.8249];
/// XYZ (blanco D50) → sRGB lineal.
const X: [f64; 9] = [3.1338561, -1.6168667, -0.4906146, -0.9787684, 1.9161415, 0.033454, 0.0719453, -0.2289914, 1.4052427];
fn linear(p: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| (0..3).map(|j| X[i * 3 + j] * p[j]).sum())
}
fn gamma(v: f32) -> f32 {
    if v <= 0.0031308 { 12.92 * v } else { 1.055 * v.min(1.).powf(1. / 2.4) - 0.055 }
}
fn lab(l: f64, a: f64, b: f64) -> [f64; 3] {
    let m = (l + 16.) / 116.;
    let f = |x: f64| if x >= 6. / 29. { x * x * x } else { 108. / 841. * (x - 4. / 29.) };
    [f(m + a / 500.) * D50[0], f(m), f(m - b / 200.) * D50[2]]
}

/// `gamma` de 0 a 255, de una tabla: elevar a una potencia por punto se nota en las fotos grandes.
fn screen(v: f32) -> f32 {
    static T: OnceLock<Vec<f32>> = OnceLock::new();
    let t = T.get_or_init(|| (0..1026).map(|i| gamma((i as f32 / 1024.).powi(2)) * 255.).collect());
    // Por la raíz, las muestras quedan juntas donde la curva es más empinada.
    let p = v.clamp(0., 1.).sqrt() * 1024.;
    let i = p as usize;
    t[i] + (t[i + 1] - t[i]) * (p - i as f32)
}

impl Table {
    /// Interpola entre los 2ⁿ nodos que rodean el color.
    fn mix(&self, v: [f32; 4]) -> [f32; 3] {
        let mut near = [(0usize, 1f32); 16];
        for (j, d) in self.dims.iter().enumerate() {
            let p = v[j].clamp(0., 1.) * (d - 1) as f32;
            let k = (p as usize).min(d - 2);
            let f = p - k as f32;
            for i in (0..1 << j).rev() {
                let (a, w) = near[i];
                near[i * 2] = (a * d + k, w * (1. - f));
                near[i * 2 + 1] = (a * d + k + 1, w * f);
            }
        }
        near[..1 << self.dims.len()].iter().fold([0.; 3], |s, (i, w)| std::array::from_fn(|k| s[k] + self.node[i * 3 + k] * w))
    }
    fn xyz(&self, v: [f32; 3]) -> [f64; 3] {
        let mut v = v.map(|v| v as f64);
        if let Some((c, k)) = &self.mid {
            let w: [f64; 3] = std::array::from_fn(|i| c[i].get(v[i]));
            v = std::array::from_fn(|i| ((0..3).map(|j| k[i * 3 + j] * w[j]).sum::<f64>() + k[9 + i]).clamp(0., 1.));
        }
        v = std::array::from_fn(|i| self.out[i].get(v[i]));
        match self.lab {
            Some(k) => lab(v[0] * 100. * k, v[1] * 255. * k - 128., v[2] * 255. * k - 128.),
            None => v.map(|v| v * (1. + 32767. / 32768.)),
        }
    }
}

/// Puntos por lado de `Inks`.
const SIDE: usize = 17;
/// Por tinta y cantidad: el nodo de abajo (mitad alta) y, para ordenar de una vez, lo que pasa de él
/// (de 0 a 255) con el salto hasta el siguiente nodo debajo.
static NODES: [[u64; 256]; 4] = {
    let mut t = [[0; 256]; 4];
    let (mut i, mut step) = (0, SIDE * SIDE * SIDE);
    while i < 4 {
        let mut v = 0;
        while v < 256 {
            let k = if v == 255 { SIDE - 2 } else { v * (SIDE - 1) / 255 };
            t[i][v] = ((k * step) as u64) << 32 | ((v * (SIDE - 1) - k * 255) << 16 | step) as u64;
            v += 1;
        }
        (i, step) = (i + 1, step / SIDE);
    }
    t
};
/// Rejilla regular de colores sRGB por cantidades de tinta de 8 bits. Cada nodo lleva los tres canales
/// en un entero, con 21 bits para cada uno: caben el color por 32 y los pesos, que suman 255.
pub struct Inks(Vec<u64>);
impl Inks {
    /// Interpola en el símplex que contiene el color: bastan cinco nodos de los dieciséis.
    #[inline]
    pub fn rgb(&self, p: [u8; 4]) -> [u8; 3] {
        let t: [u64; 4] = std::array::from_fn(|i| NODES[i][p[i] as usize]);
        let mut at = (t[0] + t[1] + t[2] + t[3] >> 32) as usize;
        let mut f = t.map(|t| t as u32);
        for (a, b) in [(0, 1), (2, 3), (0, 2), (1, 3), (1, 2)] {
            (f[a], f[b]) = (f[a].max(f[b]), f[a].min(f[b]));
        }
        let mut o = self.0[at] * (255 - (f[0] >> 16)) as u64;
        for i in 0..4 {
            at += (f[i] & 0xffff) as usize;
            o += self.0[at] * ((f[i] >> 16) - if i < 3 { f[i + 1] >> 16 } else { 0 }) as u64;
        }
        [0, 21, 42].map(|k| (((o >> k & 0x1f_ffff) + 255 * 16) / (255 * 32)) as u8)
    }
}

/// El CMYK sin perfil: se toma por el de imprenta corriente (CGATS TR 001, el SWOP de toda la vida).
pub fn device() -> &'static Icc {
    static D: OnceLock<Icc> = OnceLock::new();
    D.get_or_init(|| Icc::load(include_bytes!("../data/cmyk.icc"), 4).expect("perfil incrustado"))
}

impl Icc {
    pub fn inks(&self) -> &Inks {
        self.inks.get_or_init(|| {
            let v = |i: usize| (i % SIDE) as f64 / (SIDE - 1) as f64;
            let node = |i: usize| self.color(&[v(i / SIDE.pow(3)), v(i / SIDE.pow(2)), v(i / SIDE), v(i)]);
            let part = |v: f32| (v.clamp(0., 255.) * 32. + 0.5) as u64;
            let slab = SIDE.pow(3);
            let mut t = vec![0; slab * SIDE];
            crate::par::each(t.chunks_mut(slab), true, |i, t| {
                for (j, t) in t.iter_mut().enumerate() {
                    let c = node(i * slab + j);
                    *t = part(c[0]) | part(c[1]) << 21 | part(c[2]) << 42;
                }
            });
            Inks(t)
        })
    }
    /// Lee el perfil; `n` son los componentes que declara el espacio.
    pub fn load(b: &[u8], n: usize) -> Option<Icc> {
        let space = match b.get(16..20)? {
            b"GRAY" => 1,
            b"RGB " => 3,
            b"CMYK" => 4,
            _ => return None,
        };
        if space != n || b.get(36..40)? != b"acsp" {
            return None;
        }
        let in_lab = match b.get(20..24)? {
            b"Lab " => true,
            b"XYZ " => false,
            _ => return None,
        };
        let tag = |k: &[u8; 4]| {
            let i = (0..u(b, 128, 4)?.min(200)).find(|i| b.get(132 + i * 12..136 + i * 12) == Some(k))?;
            let (p, l) = (u(b, 136 + i * 12, 4)?, u(b, 140 + i * 12, 4)?);
            b.get(p..p.checked_add(l)?)
        };
        if let Some(i) = tag(b"A2B0").or_else(|| tag(b"A2B1")).and_then(|t| Self::table(t, n, in_lab, *b.get(8)? >= 4)) {
            return Some(i);
        }
        let curve = |k| Some(Curve::load(tag(k)?, 0)?.0);
        let steps = |c: &Curve| (0..256).map(|i| c.get(i as f64 / 255.) as f32).collect::<Vec<_>>();
        if n == 1 {
            let c = curve(b"kTRC")?;
            // Con PCS Lab la curva da la claridad; con XYZ, la luz.
            let g = |v: f64| gamma(if in_lab { lab(v * 100., 0., 0.)[1] } else { v } as f32);
            return Some(Icc { n, cur: vec![(0..256).map(|i| g(c.get(i as f64 / 255.))).collect()], kind: Kind::Gray, inks: OnceLock::new() });
        }
        if n != 3 || in_lab {
            return None;
        }
        let mut m = [0f32; 9];
        for (j, k) in [b"rXYZ", b"gXYZ", b"bXYZ"].into_iter().enumerate() {
            let t = tag(k)?;
            let c = linear([s15(t, 8)?, s15(t, 12)?, s15(t, 16)?]);
            (0..3).for_each(|i| m[i * 3 + j] = c[i] as f32);
        }
        let cur = vec![steps(&curve(b"rTRC")?), steps(&curve(b"gTRC")?), steps(&curve(b"bTRC")?)];
        Some(Icc { n, cur, kind: Kind::Matrix(m), inks: OnceLock::new() })
    }

    fn table(t: &[u8], n: usize, in_lab: bool, v4: bool) -> Option<Icc> {
        let kind = t.get(..4)?;
        if u(t, 8, 1)? != n || u(t, 9, 1)? != 3 {
            return None;
        }
        let steps = |f: &dyn Fn(f64) -> f64| (0..256).map(|i| f(i as f64 / 255.).clamp(0., 1.) as f32).collect::<Vec<_>>();
        let size = |d: &[usize]| d.iter().try_fold(3usize, |a, d| if *d < 2 { None } else { a.checked_mul(*d) }).filter(|v| *v <= 3 << 20);
        // `k` muestras de 0 a 1 desde `p`, de `sz` bytes cada una.
        let take = |p: usize, k: usize, sz: usize| -> Option<Vec<f64>> {
            let max = if sz == 2 { 65535. } else { 255. };
            Some(t.get(p..p + k * sz)?.chunks_exact(sz).map(|c| c.iter().fold(0., |a, v| a * 256. + *v as f64) / max).collect())
        };
        let curves = |mut p: usize, k: usize| -> Option<Vec<Curve>> {
            let mut o = vec![];
            for _ in 0..k {
                let (c, e) = Curve::load(t, p)?;
                o.push(c);
                p = e;
            }
            Some(o)
        };
        let (cur, dims, node, mid, out);
        let mut lab = 1.;
        match kind {
            b"mft1" | b"mft2" => {
                let two = kind == b"mft2";
                let (sz, p) = if two { (2, 52) } else { (1, 48) };
                let (ni, no) = if two { (u(t, 48, 2)?, u(t, 50, 2)?) } else { (256, 256) };
                if !(2..=4096).contains(&ni) || !(2..=4096).contains(&no) {
                    return None;
                }
                dims = vec![u(t, 10, 1)?; n];
                let len = size(&dims)?;
                cur = take(p, ni * n, sz)?.chunks_exact(ni).map(|c| steps(&|x| at(c, x))).collect();
                node = take(p + ni * n * sz, len, sz)?;
                out = take(p + (ni * n + len) * sz, no * 3, sz)?.chunks_exact(no).map(|c| Curve::Table(c.to_vec())).collect();
                mid = None;
                if two {
                    lab = 65535. / 65280.;
                }
            }
            b"mAB " => {
                let off = |i: usize| u(t, 12 + i * 4, 4);
                let (b, mx, m, cl, a) = (off(0)?, off(1)?, off(2)?, off(3)?, off(4)?);
                if b == 0 || cl == 0 || a == 0 {
                    return None;
                }
                cur = curves(a, n)?.iter().map(|c| steps(&|x| c.get(x))).collect();
                dims = t.get(cl..cl + n)?.iter().map(|v| *v as usize).collect();
                node = take(cl + 20, size(&dims)?, u(t, cl + 16, 1)?.clamp(1, 2))?;
                out = curves(b, 3)?;
                mid = if m > 0 && mx > 0 {
                    let mut k = [0.; 12];
                    for (i, k) in k.iter_mut().enumerate() {
                        *k = s15(t, mx + i * 4)?;
                    }
                    Some((curves(m, 3)?, k))
                } else {
                    None
                };
            }
            _ => return None,
        }
        let mut t = Table { dims, node: node.iter().map(|v| *v as f32).collect(), mid, out, lab: in_lab.then_some(lab), dark: 0. };
        // Compensación del punto negro: lo más oscuro del perfil pasa a ser el negro de la pantalla.
        // La versión 4 fija de antemano cuál es.
        t.dark = if v4 {
            0.0034731
        } else {
            t.node.chunks_exact(3).map(|v| t.xyz([v[0], v[1], v[2]])[1]).fold(1., f64::min).clamp(0., 0.2)
        };
        Some(Icc { n, cur, kind: Kind::Table(t), inks: OnceLock::new() })
    }

    pub fn rgb(&self, c: &[f64]) -> [u8; 3] {
        self.color(c).map(|v| (v + 0.5) as u8)
    }
    /// sRGB de 0 a 255.
    fn color(&self, c: &[f64]) -> [f32; 3] {
        let v: [f32; 4] = std::array::from_fn(|i| {
            let Some(t) = self.cur.get(i) else { return 0. };
            let p = c.get(i).map_or(0., |v| v.clamp(0., 1.)) as f32 * 255.;
            let k = (p as usize).min(254);
            t[k] + (t[k + 1] - t[k]) * (p - k as f32)
        });
        match &self.kind {
            Kind::Gray => [v[0].clamp(0., 1.) * 255.; 3],
            Kind::Matrix(m) => std::array::from_fn(|i| screen(m[i * 3] * v[0] + m[i * 3 + 1] * v[1] + m[i * 3 + 2] * v[2])),
            Kind::Table(t) => {
                let k = t.xyz(t.mix(v));
                linear(std::array::from_fn(|i| (k[i] - D50[i] * t.dark) / (1. - t.dark))).map(|v| screen(v as f32))
            }
        }
    }

    /// Si apenas se aparta de tomar los componentes como sRGB (o gris), no hace falta el perfil.
    pub fn plain(&self) -> bool {
        self.n < 4 && (0..729).all(|i| {
            let c = [i % 9, i / 9 % 9, i / 81].map(|v| v as f64 / 8.);
            let r = self.rgb(&c[..self.n]);
            (0..3).all(|k| (r[k] as f64 - c[k.min(self.n - 1)] * 255.).abs() < 3.5)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// La tabla rápida clava los nodos y, entre ellos, de media no llega a apartarse un nivel del perfil.
    #[test]
    fn tintas_de_tabla() {
        let (d, mut seed, mut sum) = (device(), 7u32, 0.);
        let exact = |p: [u8; 4]| d.color(&p.map(|v| v as f64 / 255.));
        let far = |p: [u8; 4]| d.inks().rgb(p).into_iter().zip(exact(p)).map(|(a, b)| (a as f32 - b).abs()).fold(0., f32::max);
        for i in 0..16 {
            // Con todo o nada de cada tinta se cae en un nodo.
            let p = [0, 1, 2, 3].map(|k| (i >> k & 1) as u8 * 255);
            assert!(far(p) < 0.6, "{p:?}");
        }
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            sum += far((seed ^ seed >> 15).to_be_bytes());
        }
        assert!(sum / 20_000. < 1., "{}", sum / 20_000.);
    }
}
