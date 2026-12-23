//! Decodificador aritmético MQ, común a JBIG2 y JPEG 2000.
const QE: [(u16, u8, u8, u8); 47] = [
    (0x5601, 1, 1, 1), (0x3401, 2, 6, 0), (0x1801, 3, 9, 0), (0x0AC1, 4, 12, 0), (0x0521, 5, 29, 0), (0x0221, 38, 33, 0), (0x5601, 7, 6, 1),
    (0x5401, 8, 14, 0), (0x4801, 9, 14, 0), (0x3801, 10, 14, 0), (0x3001, 11, 17, 0), (0x2401, 12, 18, 0), (0x1C01, 13, 20, 0), (0x1601, 29, 21, 0),
    (0x5601, 15, 14, 1), (0x5401, 16, 14, 0), (0x5101, 17, 15, 0), (0x4801, 18, 16, 0), (0x3801, 19, 17, 0), (0x3401, 20, 18, 0), (0x3001, 21, 19, 0),
    (0x2801, 22, 19, 0), (0x2401, 23, 20, 0), (0x2201, 24, 21, 0), (0x1C01, 25, 22, 0), (0x1801, 26, 23, 0), (0x1601, 27, 24, 0), (0x1401, 28, 25, 0),
    (0x1201, 29, 26, 0), (0x1101, 30, 27, 0), (0x0AC1, 31, 28, 0), (0x09C1, 32, 29, 0), (0x08A1, 33, 30, 0), (0x0521, 34, 31, 0), (0x0441, 35, 32, 0),
    (0x02A1, 36, 33, 0), (0x0221, 37, 34, 0), (0x0141, 38, 35, 0), (0x0111, 39, 36, 0), (0x0085, 40, 37, 0), (0x0049, 41, 38, 0), (0x0025, 42, 39, 0),
    (0x0015, 43, 40, 0), (0x0009, 44, 41, 0), (0x0005, 45, 42, 0), (0x0001, 45, 43, 0), (0x5601, 46, 46, 0),
];
/// Por contexto: probabilidad y contextos siguientes si sale el símbolo más o el menos probable.
const NEXT: [u32; 128] = {
    let mut t = [0u32; 128];
    let mut i = 0;
    while i < 94 {
        let (qe, m, l, sw) = QE[i >> 1];
        let s = (i & 1) as u32;
        t[i] = qe as u32 | ((m as u32) << 1 | s) << 16 | ((l as u32) << 1 | (s ^ sw as u32)) << 24;
        i += 1;
    }
    t
};
/// Contexto: índice << 1 | símbolo más probable.
pub type Cx = u8;

#[derive(Clone, Copy)]
pub struct Mq<'a> {
    b: &'a [u8],
    p: usize,
    c: u32,
    a: u32,
    ct: i32,
}
impl<'a> Mq<'a> {
    pub fn new(b: &'a [u8]) -> Self {
        let mut m = Mq { b, p: 0, c: 0, a: 0x8000, ct: 0 };
        m.c = (m.at(0) as u32) << 16;
        m.bytein();
        m.c <<= 7;
        m.ct -= 7;
        m
    }
    #[inline(always)]
    fn at(&self, i: usize) -> u8 {
        self.b.get(i).copied().unwrap_or(0xff)
    }
    fn bytein(&mut self) {
        if self.at(self.p) == 0xff {
            if self.at(self.p + 1) > 0x8f {
                self.c += 0xff00;
                self.ct = 8;
            } else {
                self.p += 1;
                self.c += (self.at(self.p) as u32) << 9;
                self.ct = 7;
            }
        } else {
            self.p += 1;
            self.c += (self.at(self.p) as u32) << 8;
            self.ct = 8;
        }
    }
    #[inline(always)]
    pub fn bit(&mut self, cx: &mut Cx) -> u32 {
        let t = NEXT[*cx as usize];
        let qe = t & 0xffff;
        let mut d = (*cx & 1) as u32;
        self.a -= qe;
        if (self.c >> 16) < qe {
            // Intercambio LPS
            if self.a < qe {
                *cx = (t >> 16) as u8;
            } else {
                d ^= 1;
                *cx = (t >> 24) as u8;
            }
            self.a = qe;
        } else {
            self.c -= qe << 16;
            if self.a & 0x8000 != 0 {
                return d;
            }
            if self.a < qe {
                d ^= 1;
                *cx = (t >> 24) as u8;
            } else {
                *cx = (t >> 16) as u8;
            }
        }
        // Renormalizar de golpe, parando solo donde hace falta otro byte.
        let mut n = self.a.leading_zeros() as i32 - 16;
        while n > 0 {
            if self.ct == 0 {
                self.bytein();
            }
            let k = n.min(self.ct);
            self.a <<= k;
            self.c <<= k;
            self.ct -= k;
            n -= k;
        }
        d
    }
}
