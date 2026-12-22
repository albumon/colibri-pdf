//! Fax CCITT Grupos 3 y 4.
use crate::obj::Dict;

const WT: &str = "00110101 000111 0111 1000 1011 1100 1110 1111 10011 10100 00111 01000 001000 000011 110100 110101 101010 101011 0100111 0001100 0001000 0010111 0000011 0000100 0101000 0101011 0010011 0100100 0011000 00000010 00000011 00011010 00011011 00010010 00010011 00010100 00010101 00010110 00010111 00101000 00101001 00101010 00101011 00101100 00101101 00000100 00000101 00001010 00001011 01010010 01010011 01010100 01010101 00100100 00100101 01011000 01011001 01011010 01011011 01001010 01001011 00110010 00110011 00110100 11011 10010 010111 0110111 00110110 00110111 01100100 01100101 01101000 01100111 011001100 011001101 011010010 011010011 011010100 011010101 011010110 011010111 011011000 011011001 011011010 011011011 010011000 010011001 010011010 011000 010011011";
const BT: &str = "0000110111 010 11 10 011 0011 0010 00011 000101 000100 0000100 0000101 0000111 00000100 00000111 000011000 0000010111 0000011000 0000001000 00001100111 00001101000 00001101100 00000110111 00000101000 00000010111 00000011000 000011001010 000011001011 000011001100 000011001101 000001101000 000001101001 000001101010 000001101011 000011010010 000011010011 000011010100 000011010101 000011010110 000011010111 000001101100 000001101101 000011011010 000011011011 000001010100 000001010101 000001010110 000001010111 000001100100 000001100101 000001010010 000001010011 000000100100 000000110111 000000111000 000000100111 000000101000 000001011000 000001011001 000000101011 000000101100 000001011010 000001100110 000001100111 0000001111 000011001000 000011001001 000001011011 000000110011 000000110100 000000110101 0000001101100 0000001101101 0000001001010 0000001001011 0000001001100 0000001001101 0000001110010 0000001110011 0000001110100 0000001110101 0000001110110 0000001110111 0000001010010 0000001010011 0000001010100 0000001010101 0000001011010 0000001011011 0000001100100 0000001100101";
const XT: &str = "00000001000 00000001100 00000001101 000000010010 000000010011 000000010100 000000010101 000000010110 000000010111 000000011100 000000011101 000000011110 000000011111";

/// Tabla directa de 13 bits: (recorrido, longitud).
fn table(t: &str) -> Vec<(i16, u8)> {
    let mut o = vec![(-1, 0); 1 << 13];
    let mut put = |c: &str, run: i32| {
        let l = c.len();
        let v = usize::from_str_radix(c, 2).unwrap() << (13 - l);
        o[v..v + (1 << (13 - l))].fill((run as i16, l as u8));
    };
    for (i, c) in t.split(' ').enumerate() {
        put(c, if i < 64 { i as i32 } else { (i as i32 - 63) * 64 });
    }
    for (i, c) in XT.split(' ').enumerate() {
        put(c, 1792 + 64 * i as i32);
    }
    o
}
thread_local! {
    static TABS: &'static [Vec<(i16, u8)>; 2] = Box::leak(Box::new([table(WT), table(BT)]));
}

struct R<'a> {
    b: &'a [u8],
    p: usize,
}
impl R<'_> {
    fn peek(&self, n: usize) -> usize {
        let mut v = 0usize;
        let by = self.p >> 3;
        for i in 0..4 {
            v = v << 8 | self.b.get(by + i).copied().unwrap_or(0) as usize;
        }
        v >> (32 - n - (self.p & 7)) & ((1 << n) - 1)
    }
    fn end(&self) -> bool {
        self.p >= self.b.len() * 8
    }
}

pub struct Params {
    pub k: i64,
    pub cols: usize,
    pub rows: usize,
    pub align: bool,
    pub black1: bool,
}
impl Params {
    pub fn from(d: &Dict, h: usize) -> Params {
        let i = |k: &str, v: i64| d.get(k).and_then(|o| o.int()).unwrap_or(v);
        let b = |k: &str| matches!(d.get(k), Some(crate::obj::Obj::Bool(true)));
        let r = i("Rows", 0).max(0) as usize;
        Params { k: i("K", 0), cols: i("Columns", 1728).clamp(1, 1 << 16) as usize, rows: if r > 0 { r } else { h }, align: b("EncodedByteAlign"), black1: b("BlackIs1") }
    }
}

/// Devuelve filas empaquetadas a 1 bit y los bytes consumidos.
pub fn decode(b: &[u8], p: &Params) -> (Vec<u8>, usize) {
    let tabs = TABS.with(|t| *t);
    let mut r = R { b, p: 0 };
    let w = p.cols as i32;
    let rb = p.cols.div_ceil(8);
    let mut out: Vec<u8> = Vec::with_capacity((rb.saturating_mul(p.rows)).min(1 << 26));
    // Posiciones de cambio de color de la línea de referencia.
    let mut refl: Vec<i32> = vec![w, w, w];
    let mut cur: Vec<i32> = vec![];
    let mut nrows = 0;
    let run = |r: &mut R, black: usize| -> Option<i32> {
        let mut t = 0;
        loop {
            let (v, l) = tabs[black][r.peek(13)];
            if v < 0 {
                return None;
            }
            r.p += l as usize;
            t += v as i32;
            if v < 64 {
                return Some(t);
            }
        }
    };
    while !r.end() && (p.rows == 0 || nrows < p.rows) {
        if p.align {
            r.p = r.p.div_ceil(8) * 8;
        }
        let mut two_d = p.k < 0;
        if p.k >= 0 {
            // EOL opcional, con relleno de ceros.
            let save = r.p;
            let mut z = 0;
            while !r.end() && r.peek(1) == 0 {
                r.p += 1;
                z += 1;
            }
            if z >= 11 && !r.end() {
                r.p += 1;
                if p.k > 0 {
                    two_d = r.peek(1) == 0;
                    r.p += 1;
                }
                if r.peek(12) == 1 {
                    break; // RTC
                }
            } else {
                r.p = save;
                if r.end() {
                    break;
                }
            }
        } else if r.peek(24) == 0x001001 {
            r.p += 24;
            break;
        }
        cur.clear();
        let (mut a0, mut col) = (-1i32, 0usize);
        let mut ok = true;
        let mut bi = 0usize;
        while a0 < w {
            if !two_d {
                let Some(n) = run(&mut r, col) else {
                    ok = false;
                    break;
                };
                a0 = (a0.max(0) + n).min(w);
                cur.push(a0);
                col ^= 1;
                if a0 >= w {
                    break;
                }
                continue;
            }
            // b1: primer cambio a la derecha de a0 de color opuesto.
            while bi > 0 && refl[bi.min(refl.len() - 1)] > a0 {
                bi -= 1;
            }
            while bi < refl.len() - 1 && (refl[bi] <= a0 || bi & 1 != col) && refl[bi] < w {
                bi += 1;
            }
            let b1 = refl[bi].min(w);
            let b2 = refl.get(bi + 1).copied().unwrap_or(w).min(w);
            let v = r.peek(7);
            let (d, l) = if v & 64 != 0 {
                (0, 1)
            } else if v >> 4 == 0b011 {
                (1, 3)
            } else if v >> 4 == 0b010 {
                (-1, 3)
            } else if v >> 4 == 0b001 {
                r.p += 3;
                let (Some(x), Some(y)) = (run(&mut r, col), run(&mut r, col ^ 1)) else {
                    ok = false;
                    break;
                };
                let s = (a0.max(0) + x).min(w);
                a0 = (s + y).min(w);
                cur.push(s);
                cur.push(a0);
                continue;
            } else if v >> 3 == 1 {
                r.p += 4;
                a0 = b2;
                continue;
            } else {
                match v {
                    0b0000110 | 0b0000111 if v >> 1 == 3 => (2, 6),
                    0b0000100 | 0b0000101 => (-2, 6),
                    0b0000011 => (3, 7),
                    0b0000010 => (-3, 7),
                    _ => {
                        ok = false;
                        break;
                    }
                }
            };
            r.p += l;
            a0 = (b1 + d).clamp(a0.max(0), w);
            cur.push(a0);
            col ^= 1;
        }
        if !ok && cur.is_empty() && (p.k < 0 || r.end()) {
            break;
        }
        // Pintar los tramos negros.
        let s = out.len();
        out.resize(s + rb, 0);
        let line = &mut out[s..];
        for c in cur.chunks(2) {
            let (a, b) = (c[0].max(0) as usize, c.get(1).copied().unwrap_or(w) as usize);
            fill(line, a, b);
        }
        nrows += 1;
        cur.extend([w, w, w]);
        std::mem::swap(&mut refl, &mut cur);
        if !ok {
            if p.k < 0 {
                break;
            }
            // G3: resincronizar en el siguiente EOL.
            while !r.end() && r.peek(12) != 1 {
                r.p += 1;
            }
        }
    }
    if p.k < 0 && r.peek(24) == 0x001001 {
        r.p += 24;
    }
    if p.rows > 0 {
        out.resize(rb * p.rows, 0);
    }
    if !p.black1 {
        out.iter_mut().for_each(|v| *v = !*v);
    }
    (out, r.p.div_ceil(8))
}
fn fill(l: &mut [u8], a: usize, b: usize) {
    if b <= a {
        return;
    }
    let (i, j) = (a >> 3, (b - 1) >> 3);
    let (ma, mb) = (0xffu8 >> (a & 7), 0xffu8 << (7 - ((b - 1) & 7)));
    if i == j {
        l[i] |= ma & mb;
    } else {
        l[i] |= ma;
        l[i + 1..j].fill(255);
        l[j] |= mb;
    }
}

