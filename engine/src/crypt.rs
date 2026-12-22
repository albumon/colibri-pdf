//! Cifrado estándar de PDF: RC4, AES-128/256 y las funciones resumen que necesita.
use crate::obj::*;

pub fn md5(data: &[u8]) -> [u8; 16] {
    const S: [u32; 16] = [7, 12, 17, 22, 5, 9, 14, 20, 4, 11, 16, 23, 6, 10, 15, 21];
    let k: Vec<u32> = (0..64).map(|i| ((i as f64 + 1.).sin().abs() * 4294967296.) as u32).collect();
    let mut h = [0x67452301u32, 0xefcdab89, 0x98badcfe, 0x10325476];
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend((data.len() as u64 * 8).to_le_bytes());
    for ch in m.chunks(64) {
        let w: Vec<u32> = ch.chunks(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect();
        let [mut a, mut b, mut c, mut d] = h;
        for i in 0..64 {
            let (f, g) = match i / 16 {
                0 => ((b & c) | (!b & d), i),
                1 => ((d & b) | (!d & c), (5 * i + 1) % 16),
                2 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | !d), (7 * i) % 16),
            };
            let t = a.wrapping_add(f).wrapping_add(k[i]).wrapping_add(w[g]);
            a = d;
            d = c;
            c = b;
            b = b.wrapping_add(t.rotate_left(S[i / 16 * 4 + i % 4]));
        }
        for (x, y) in h.iter_mut().zip([a, b, c, d]) {
            *x = x.wrapping_add(y);
        }
    }
    let mut o = [0; 16];
    for i in 0..4 {
        o[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_le_bytes());
    }
    o
}

pub fn rc4(key: &[u8], data: &[u8]) -> Vec<u8> {
    let mut s: [u8; 256] = std::array::from_fn(|i| i as u8);
    let mut j = 0u8;
    if key.is_empty() {
        return data.to_vec();
    }
    for i in 0..256 {
        j = j.wrapping_add(s[i]).wrapping_add(key[i % key.len()]);
        s.swap(i, j as usize);
    }
    let (mut i, mut j) = (0u8, 0u8);
    data.iter()
        .map(|&b| {
            i = i.wrapping_add(1);
            j = j.wrapping_add(s[i as usize]);
            s.swap(i as usize, j as usize);
            b ^ s[s[i as usize].wrapping_add(s[j as usize]) as usize]
        })
        .collect()
}

fn primes(n: usize) -> Vec<u64> {
    let mut v: Vec<u64> = vec![];
    let mut c = 2;
    while v.len() < n {
        if v.iter().all(|p| c % p != 0) {
            v.push(c);
        }
        c += 1;
    }
    v
}
/// Primeros 64 bits de la parte fraccionaria de la raíz (cuadrada o cúbica) de p.
fn frac_root(p: u64, cube: bool) -> u64 {
    // Búsqueda binaria de x tal que x^k <= p * 2^(64k), con enteros de 256 bits.
    fn mul(a: &[u64; 5], b: u128) -> [u64; 5] {
        let (lo, hi) = (b as u64, (b >> 64) as u64);
        let mut r = [0u64; 5];
        let mut c = 0u128;
        for i in 0..5 {
            let t = a[i] as u128 * lo as u128 + c;
            r[i] = t as u64;
            c = t >> 64;
        }
        c = 0;
        for i in 0..4 {
            let t = a[i] as u128 * hi as u128 + c + r[i + 1] as u128;
            r[i + 1] = t as u64;
            c = t >> 64;
        }
        r
    }
    let (mut lo, mut hi) = (0u128, 1u128 << 69);
    let mut target = [0u64; 5];
    target[if cube { 3 } else { 2 }] = p;
    while hi - lo > 1 {
        let m = (lo + hi) / 2;
        let mut r = mul(&[m as u64, (m >> 64) as u64, 0, 0, 0], m);
        if cube {
            r = mul(&r, m);
        }
        if r.iter().rev().le(target.iter().rev()) {
            lo = m
        } else {
            hi = m
        }
    }
    lo as u64
}

pub fn sha256(data: &[u8]) -> Vec<u8> {
    let p = primes(64);
    let k: Vec<u32> = p.iter().map(|&p| (frac_root(p, true) >> 32) as u32).collect();
    let mut h: Vec<u32> = p[..8].iter().map(|&p| (frac_root(p, false) >> 32) as u32).collect();
    let mut m = data.to_vec();
    m.push(0x80);
    while m.len() % 64 != 56 {
        m.push(0);
    }
    m.extend((data.len() as u64 * 8).to_be_bytes());
    for ch in m.chunks(64) {
        let mut w: Vec<u32> = ch.chunks(4).map(|c| u32::from_be_bytes(c.try_into().unwrap())).collect();
        for i in 16..64 {
            let a = w[i - 15];
            let b = w[i - 2];
            let s0 = a.rotate_right(7) ^ a.rotate_right(18) ^ (a >> 3);
            let s1 = b.rotate_right(17) ^ b.rotate_right(19) ^ (b >> 10);
            w.push(w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1));
        }
        let mut v = h.clone();
        for i in 0..64 {
            let s1 = v[4].rotate_right(6) ^ v[4].rotate_right(11) ^ v[4].rotate_right(25);
            let c = (v[4] & v[5]) ^ (!v[4] & v[6]);
            let t1 = v[7].wrapping_add(s1).wrapping_add(c).wrapping_add(k[i]).wrapping_add(w[i]);
            let s0 = v[0].rotate_right(2) ^ v[0].rotate_right(13) ^ v[0].rotate_right(22);
            let t2 = s0.wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
            v.rotate_right(1);
            v[4] = v[4].wrapping_add(t1);
            v[0] = t1.wrapping_add(t2);
        }
        for i in 0..8 {
            h[i] = h[i].wrapping_add(v[i]);
        }
    }
    h.iter().flat_map(|x| x.to_be_bytes()).collect()
}

struct Sha512 {
    k: Vec<u64>,
    h512: Vec<u64>,
    h384: Vec<u64>,
}
impl Sha512 {
    fn new() -> Self {
        let p = primes(80);
        Sha512 {
            k: p.iter().map(|&p| frac_root(p, true)).collect(),
            h512: p[..8].iter().map(|&p| frac_root(p, false)).collect(),
            h384: p[8..16].iter().map(|&p| frac_root(p, false)).collect(),
        }
    }
    fn hash(&self, data: &[u8], is384: bool) -> Vec<u8> {
        let mut h = if is384 { self.h384.clone() } else { self.h512.clone() };
        let mut m = data.to_vec();
        m.push(0x80);
        while m.len() % 128 != 112 {
            m.push(0);
        }
        m.extend((data.len() as u128 * 8).to_be_bytes());
        for ch in m.chunks(128) {
            let mut w: Vec<u64> = ch.chunks(8).map(|c| u64::from_be_bytes(c.try_into().unwrap())).collect();
            for i in 16..80 {
                let a = w[i - 15];
                let b = w[i - 2];
                let s0 = a.rotate_right(1) ^ a.rotate_right(8) ^ (a >> 7);
                let s1 = b.rotate_right(19) ^ b.rotate_right(61) ^ (b >> 6);
                w.push(w[i - 16].wrapping_add(s0).wrapping_add(w[i - 7]).wrapping_add(s1));
            }
            let mut v = h.clone();
            for i in 0..80 {
                let s1 = v[4].rotate_right(14) ^ v[4].rotate_right(18) ^ v[4].rotate_right(41);
                let c = (v[4] & v[5]) ^ (!v[4] & v[6]);
                let t1 = v[7].wrapping_add(s1).wrapping_add(c).wrapping_add(self.k[i]).wrapping_add(w[i]);
                let s0 = v[0].rotate_right(28) ^ v[0].rotate_right(34) ^ v[0].rotate_right(39);
                let t2 = s0.wrapping_add((v[0] & v[1]) ^ (v[0] & v[2]) ^ (v[1] & v[2]));
                v.rotate_right(1);
                v[4] = v[4].wrapping_add(t1);
                v[0] = t1.wrapping_add(t2);
            }
            for i in 0..8 {
                h[i] = h[i].wrapping_add(v[i]);
            }
        }
        let o: Vec<u8> = h.iter().flat_map(|x| x.to_be_bytes()).collect();
        o[..if is384 { 48 } else { 64 }].to_vec()
    }
}

const fn xtime(a: u8) -> u8 {
    (a << 1) ^ (if a & 0x80 != 0 { 0x1b } else { 0 })
}
const fn gmul(mut a: u8, mut b: u8) -> u8 {
    let mut r = 0;
    while b != 0 {
        if b & 1 != 0 {
            r ^= a;
        }
        a = xtime(a);
        b >>= 1;
    }
    r
}
static SBOX: [u8; 256] = {
    let mut t = [0u8; 256];
    let (mut p, mut q) = (1u8, 1u8);
    loop {
        p ^= xtime(p);
        q ^= q << 1;
        q ^= q << 2;
        q ^= q << 4;
        if q & 0x80 != 0 {
            q ^= 9;
        }
        t[p as usize] = q ^ q.rotate_left(1) ^ q.rotate_left(2) ^ q.rotate_left(3) ^ q.rotate_left(4) ^ 0x63;
        if p == 1 {
            break;
        }
    }
    t[0] = 0x63;
    t
};
static INV: [u8; 256] = {
    let mut t = [0u8; 256];
    let mut i = 0;
    while i < 256 {
        t[SBOX[i] as usize] = i as u8;
        i += 1;
    }
    t
};
/// Tabla de descifrado: InvSubBytes + InvMixColumns por columna.
static TD: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let s = INV[i];
        t[i] = u32::from_be_bytes([gmul(s, 14), gmul(s, 9), gmul(s, 13), gmul(s, 11)]);
        i += 1;
    }
    t
};

pub struct Aes {
    rk: Vec<[u8; 16]>,
    dk: Vec<[u32; 4]>,
}
impl Aes {
    pub fn new(key: &[u8]) -> Self {
        let nk = key.len() / 4;
        let nr = nk + 6;
        let mut w: Vec<[u8; 4]> = key.chunks_exact(4).map(|c| c.try_into().unwrap()).collect();
        let mut rc = 1u8;
        for i in nk..4 * (nr + 1) {
            let mut t = w[i - 1];
            if i % nk == 0 {
                t = [SBOX[t[1] as usize] ^ rc, SBOX[t[2] as usize], SBOX[t[3] as usize], SBOX[t[0] as usize]];
                rc = xtime(rc);
            } else if nk > 6 && i % nk == 4 {
                t = t.map(|b| SBOX[b as usize]);
            }
            let p = w[i - nk];
            w.push(std::array::from_fn(|j| t[j] ^ p[j]));
        }
        let rk: Vec<[u8; 16]> = w.chunks(4).map(|c| std::array::from_fn(|i| c[i / 4][i % 4])).collect();
        let dk = rk
            .iter()
            .enumerate()
            .map(|(r, k)| {
                std::array::from_fn(|c| {
                    let b = [k[c * 4], k[c * 4 + 1], k[c * 4 + 2], k[c * 4 + 3]];
                    if r == 0 || r == nr {
                        u32::from_be_bytes(b)
                    } else {
                        (0..4).fold(0, |a, i| a ^ TD[SBOX[b[i] as usize] as usize].rotate_right(8 * i as u32))
                    }
                })
            })
            .collect();
        Aes { rk, dk }
    }
    fn enc(&self, b: &mut [u8; 16]) {
        let n = self.rk.len() - 1;
        for i in 0..16 {
            b[i] ^= self.rk[0][i];
        }
        for r in 1..=n {
            let s: [u8; 16] = std::array::from_fn(|i| SBOX[b[(i + 4 * (i % 4)) % 16] as usize]);
            for c in 0..4 {
                let a = &s[c * 4..c * 4 + 4];
                for i in 0..4 {
                    b[c * 4 + i] = self.rk[r][c * 4 + i]
                        ^ if r < n { xtime(a[i] ^ a[(i + 1) % 4]) ^ a[(i + 1) % 4] ^ a[(i + 2) % 4] ^ a[(i + 3) % 4] } else { a[i] };
                }
            }
        }
    }
    fn dec(&self, b: &[u8]) -> [u8; 16] {
        let n = self.dk.len() - 1;
        let mut s: [u32; 4] = std::array::from_fn(|c| u32::from_be_bytes(b[c * 4..c * 4 + 4].try_into().unwrap()) ^ self.dk[n][c]);
        for r in (1..n).rev() {
            s = std::array::from_fn(|c| {
                TD[(s[c] >> 24) as usize]
                    ^ TD[(s[(c + 3) % 4] >> 16 & 255) as usize].rotate_right(8)
                    ^ TD[(s[(c + 2) % 4] >> 8 & 255) as usize].rotate_right(16)
                    ^ TD[(s[(c + 1) % 4] & 255) as usize].rotate_right(24)
                    ^ self.dk[r][c]
            });
        }
        let mut o = [0; 16];
        for c in 0..4 {
            let v = u32::from_be_bytes([
                INV[(s[c] >> 24) as usize],
                INV[(s[(c + 3) % 4] >> 16 & 255) as usize],
                INV[(s[(c + 2) % 4] >> 8 & 255) as usize],
                INV[(s[(c + 1) % 4] & 255) as usize],
            ]) ^ self.dk[0][c];
            o[c * 4..c * 4 + 4].copy_from_slice(&v.to_be_bytes());
        }
        o
    }
    pub fn cbc_dec(&self, iv: &[u8], data: &[u8]) -> Vec<u8> {
        let mut o = Vec::with_capacity(data.len());
        let mut prev = iv;
        for ch in data.chunks_exact(16) {
            let d = self.dec(ch);
            o.extend((0..16).map(|i| d[i] ^ prev[i]));
            prev = ch;
        }
        o
    }
    fn cbc_enc(&self, iv: &[u8], data: &[u8]) -> Vec<u8> {
        let mut o = Vec::with_capacity(data.len());
        let mut prev: [u8; 16] = iv[..16].try_into().unwrap();
        for ch in data.chunks_exact(16) {
            for i in 0..16 {
                prev[i] ^= ch[i];
            }
            self.enc(&mut prev);
            o.extend(prev);
        }
        o
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Method {
    None,
    Rc4,
    Aes,
    Aes256,
}

pub struct Crypt {
    key: Vec<u8>,
    strm: Method,
    strf: Method,
    pub meta: bool,
}

const PAD: [u8; 32] = [
    0x28, 0xBF, 0x4E, 0x5E, 0x4E, 0x75, 0x8A, 0x41, 0x64, 0x00, 0x4E, 0x56, 0xFF, 0xFA, 0x01, 0x08, 0x2E, 0x2E, 0x00, 0xB6, 0xD0, 0x68,
    0x3E, 0x80, 0x2F, 0x0C, 0xA9, 0xFE, 0x64, 0x53, 0x69, 0x7A,
];

impl Crypt {
    /// `Ok(None)`: contraseña incorrecta. `Err`: esquema no admitido.
    pub fn new(d: &Dict, id0: &[u8], pw: &[u8]) -> Result<Option<Crypt>, ()> {
        let gi = |k: &str, def: i64| d.get(k).and_then(|o| o.int()).unwrap_or(def);
        let gs = |k: &str| d.get(k).and_then(|o| o.str()).unwrap_or(&[]).to_vec();
        if !d.get("Filter").map_or(true, |f| f.is_name("Standard")) {
            return Err(());
        }
        let v = gi("V", 0);
        let r = gi("R", 2);
        let mut n = (gi("Length", 40) / 8).clamp(5, 32) as usize;
        let (mut strm, mut strf) = (Method::Rc4, Method::Rc4);
        if v >= 4 {
            let cf = |k: &str| -> Method {
                let nm = d.get(k).and_then(|o| o.name()).unwrap_or("Identity");
                let f = d.get("CF").and_then(|o| o.dict()).and_then(|c| c.get(nm)).and_then(|o| o.dict());
                match f.and_then(|f| f.get("CFM")).and_then(|o| o.name()) {
                    Some("V2") => Method::Rc4,
                    Some("AESV2") => Method::Aes,
                    Some("AESV3") => Method::Aes256,
                    _ => Method::None,
                }
            };
            strm = cf("StmF");
            strf = cf("StrF");
            n = if v >= 5 { 32 } else { 16 };
        } else if v == 1 || v == 0 {
            n = 5;
        }
        let meta = !matches!(d.get("EncryptMetadata"), Some(Obj::Bool(false)));
        let (o, u) = (gs("O"), gs("U"));
        let p = gi("P", 0) as i32;
        let done = |key| Ok(Some(Crypt { key, strm, strf, meta }));
        if r >= 5 {
            if o.len() < 48 || u.len() < 48 {
                return Err(());
            }
            let pw = &pw[..pw.len().min(127)];
            let sha = Sha512::new();
            let h = |salt: &[u8], ud: &[u8]| hash_r6(&sha, r, pw, salt, ud);
            let (ik, enc) = if h(&u[32..40], &[]) == u[..32] {
                (h(&u[40..48], &[]), gs("UE"))
            } else if h(&o[32..40], &u[..48]) == o[..32] {
                (h(&o[40..48], &u[..48]), gs("OE"))
            } else {
                return Ok(None);
            };
            if enc.len() < 32 {
                return Err(());
            }
            return done(Aes::new(&ik).cbc_dec(&[0; 16], &enc[..32]));
        }
        // Hasta la revisión 4 la clave sale de un MD5: 16 bytes como mucho.
        let n = n.clamp(5, 16);
        let pad = |p: &[u8]| -> Vec<u8> { p.iter().chain(&PAD).take(32).copied().collect() };
        let user = |pw: &[u8]| -> Option<Vec<u8>> {
            let mut m = pad(pw);
            m.extend(&o[..o.len().min(32)]);
            m.extend(p.to_le_bytes());
            m.extend(id0);
            if r >= 4 && !meta {
                m.extend([255; 4]);
            }
            let mut k = md5(&m).to_vec();
            if r >= 3 {
                for _ in 0..50 {
                    k = md5(&k[..n]).to_vec();
                }
            }
            k.truncate(n);
            let ok = if r == 2 {
                rc4(&k, &PAD) == u.get(..32)?
            } else {
                let mut m = PAD.to_vec();
                m.extend(id0);
                let mut h = md5(&m).to_vec();
                for i in 0..20u8 {
                    let kk: Vec<u8> = k.iter().map(|b| b ^ i).collect();
                    h = rc4(&kk, &h);
                }
                h == u.get(..16)?
            };
            ok.then_some(k)
        };
        if let Some(k) = user(pw) {
            return done(k);
        }
        // ¿Contraseña de propietario?
        let mut k = md5(&pad(pw)).to_vec();
        if r >= 3 {
            for _ in 0..50 {
                k = md5(&k).to_vec();
            }
        }
        k.truncate(n);
        let mut up = o[..o.len().min(32)].to_vec();
        if r == 2 {
            up = rc4(&k, &up);
        } else {
            for i in (0..20u8).rev() {
                let kk: Vec<u8> = k.iter().map(|b| b ^ i).collect();
                up = rc4(&kk, &up);
            }
        }
        match user(&up) {
            Some(k) => done(k),
            None => Ok(None),
        }
    }
    fn run(&self, m: Method, id: (u32, u16), data: &[u8]) -> Vec<u8> {
        if m == Method::None {
            return data.to_vec();
        }
        let key = if m == Method::Aes256 {
            self.key.clone()
        } else {
            let mut k = self.key.clone();
            k.extend(&id.0.to_le_bytes()[..3]);
            k.extend(id.1.to_le_bytes());
            if m == Method::Aes {
                k.extend(b"sAlT");
            }
            md5(&k)[..(self.key.len() + 5).min(16)].to_vec()
        };
        if m == Method::Rc4 {
            return rc4(&key, data);
        }
        if data.len() < 32 {
            return vec![];
        }
        let mut o = Aes::new(&key).cbc_dec(&data[..16], &data[16..]);
        if let Some(&p) = o.last() {
            if (1..=16).contains(&p) {
                o.truncate(o.len() - p as usize);
            }
        }
        o
    }
    pub fn stream(&self, id: (u32, u16), data: &[u8]) -> Vec<u8> {
        self.run(self.strm, id, data)
    }
    /// Descifra en profundidad las cadenas de un objeto.
    pub fn walk(&self, id: (u32, u16), o: Obj) -> Obj {
        match o {
            Obj::Str(s) => Obj::Str(self.run(self.strf, id, &s).into()),
            Obj::Arr(a) => Obj::Arr(a.iter().map(|x| self.walk(id, x.clone())).collect::<Vec<_>>().into()),
            Obj::Dict(d) => Obj::Dict(self.walk_dict(id, &d).into()),
            o => o,
        }
    }
    pub fn walk_dict(&self, id: (u32, u16), d: &Dict) -> Dict {
        Dict(d.0.iter().map(|(k, v)| (k.clone(), self.walk(id, v.clone()))).collect())
    }
}

fn hash_r6(sha: &Sha512, r: i64, pw: &[u8], salt: &[u8], ud: &[u8]) -> Vec<u8> {
    let mut k = sha256(&[pw, salt, ud].concat());
    if r < 6 {
        return k;
    }
    let mut i = 0;
    loop {
        let k1 = [pw, &k, ud].concat().repeat(64);
        let e = Aes::new(&k[..16]).cbc_enc(&k[16..32], &k1);
        k = match e[..16].iter().map(|&b| b as u32).sum::<u32>() % 3 {
            0 => sha256(&e),
            1 => sha.hash(&e, true),
            _ => sha.hash(&e, false),
        };
        i += 1;
        if i >= 64 && *e.last().unwrap() as usize <= i - 32 {
            break;
        }
    }
    k.truncate(32);
    k
}

#[cfg(test)]
mod tests {
    use super::*;
    fn hx(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }
    #[test]
    fn hashes() {
        assert_eq!(hx(&md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(hx(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
        let s = Sha512::new();
        assert!(hx(&s.hash(b"abc", false)).starts_with("ddaf35a193617abacc417349ae204131"));
        assert!(hx(&s.hash(b"abc", true)).starts_with("cb00753f45a35e8bb5a03d699ac65007"));
    }
    #[test]
    fn aes_roundtrip() {
        let key: Vec<u8> = (0..16).collect();
        let pt: [u8; 16] = std::array::from_fn(|i| (i * 17) as u8);
        let a = Aes::new(&key);
        let ct = a.cbc_enc(&[0; 16], &pt);
        assert_eq!(hx(&ct), "69c4e0d86a7b0430d8cdb78070b4c55a");
        assert_eq!(a.cbc_dec(&[0; 16], &ct), pt);
        let k: Vec<u8> = (0..32).collect();
        let a = Aes::new(&k);
        assert_eq!(hx(&a.cbc_enc(&[0; 16], &pt)), "8ea2b7ca516745bfeafc49904b496089");
        assert_eq!(a.cbc_dec(&[0; 16], &a.cbc_enc(&[0; 16], &pt)), pt);
    }
}
