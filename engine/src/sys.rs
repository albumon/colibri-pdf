//! Letras del sistema, para el texto sin fuente incrustada que las de reserva no cubren (cirílico,
//! chino, japonés, coreano…). En el navegador de esto se encarga el lienzo.
use crate::cff::Cff;
use crate::obj::HashMap;
use crate::raster::{Mat, Path};
use crate::truetype::TrueType;
use std::cell::RefCell;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};

/// Aspecto que se busca.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Style {
    pub serif: bool,
    pub bold: bool,
    pub italic: bool,
}

const DIRS: [&str; 8] = [
    "/System/Library/Fonts/Supplemental/",
    "/System/Library/Fonts/",
    "/Library/Fonts/",
    "C:\\Windows\\Fonts\\",
    "/usr/share/fonts/truetype/liberation/",
    "/usr/share/fonts/truetype/dejavu/",
    "/usr/share/fonts/opentype/noto/",
    "/usr/share/fonts/truetype/",
];
/// Alfabetos europeos: normal, negrita, cursiva y negrita cursiva.
const SANS: [[&str; 4]; 4] = [
    ["Arial.ttf", "Arial Bold.ttf", "Arial Italic.ttf", "Arial Bold Italic.ttf"],
    ["arial.ttf", "arialbd.ttf", "ariali.ttf", "arialbi.ttf"],
    ["LiberationSans-Regular.ttf", "LiberationSans-Bold.ttf", "LiberationSans-Italic.ttf", "LiberationSans-BoldItalic.ttf"],
    ["DejaVuSans.ttf", "DejaVuSans-Bold.ttf", "DejaVuSans-Oblique.ttf", "DejaVuSans-BoldOblique.ttf"],
];
const SERIF: [[&str; 4]; 4] = [
    ["Times New Roman.ttf", "Times New Roman Bold.ttf", "Times New Roman Italic.ttf", "Times New Roman Bold Italic.ttf"],
    ["times.ttf", "timesbd.ttf", "timesi.ttf", "timesbi.ttf"],
    ["LiberationSerif-Regular.ttf", "LiberationSerif-Bold.ttf", "LiberationSerif-Italic.ttf", "LiberationSerif-BoldItalic.ttf"],
    ["DejaVuSerif.ttf", "DejaVuSerif-Bold.ttf", "DejaVuSerif-Italic.ttf", "DejaVuSerif-BoldItalic.ttf"],
];
/// Para lo demás, las que más cubren.
const WIDE: [&str; 14] = [
    "Arial Unicode.ttf",
    "Hiragino Sans GB.ttc",
    "STHeiti Medium.ttc",
    "AppleSDGothicNeo.ttc",
    "msyh.ttc",
    "msgothic.ttc",
    "malgun.ttf",
    "simsun.ttc",
    "NotoSansCJK-Regular.ttc",
    "droid/DroidSansFallbackFull.ttf",
    "wqy/wqy-zenhei.ttc",
    "wqy/wqy-microhei.ttc",
    "arphic/uming.ttc",
    "unfonts-core/UnDotum.ttf",
];

/// Un archivo del que solo se lee lo que hace falta: algunos pasan de 20 MB.
struct Face {
    f: File,
    t: TrueType,
    cff: Option<Cff>,
}
impl Face {
    fn open(p: &str) -> Option<Face> {
        let mut f = File::open(p).ok()?;
        let len = f.metadata().ok()?.len();
        let mut read = |at: usize, n: usize| -> Option<Vec<u8>> {
            if at as u64 + n as u64 > len {
                return None;
            }
            let mut b = vec![0; n];
            f.seek(SeekFrom::Start(at as u64)).ok()?;
            f.read_exact(&mut b).ok()?;
            Some(b)
        };
        let (t, cff) = TrueType::sparse(&mut read)?;
        let cff = match cff {
            Some(b) => Some(Cff::parse(b)?),
            None => None,
        };
        Some(Face { f, t, cff })
    }
    /// Contorno y avance, en unidades em.
    fn glyph(&mut self, ch: char) -> Option<(Path, f64)> {
        let g = self.t.lookup(self.t.uni_cmap()?, ch as u32);
        if g == 0 {
            return None;
        }
        let w = self.t.advance(g)?;
        if let Some(c) = &self.cff {
            let (p, m, _) = c.glyph(g);
            return Some((Mat(m).path(p), w));
        }
        let f = &mut self.f;
        self.t.fetch(g, &mut |at, b| f.seek(SeekFrom::Start(at)).and_then(|_| f.read_exact(b)).is_ok(), 0);
        Some((self.t.glyph(g), w))
    }
}
thread_local! {
    /// Archivos ya abiertos, o que no están.
    static FACES: RefCell<HashMap<&'static str, Option<Face>>> = Default::default();
}
/// Contorno y avance de un carácter con alguna fuente instalada.
pub fn glyph(ch: char, s: Style) -> Option<(Path, f64)> {
    let k = s.bold as usize + 2 * s.italic as usize;
    // Antes del chino y compañía están casi todos los alfabetos que cubren las fuentes corrientes.
    let near: &[_] = if (ch as u32) < 0x2e80 { if s.serif { &SERIF } else { &SANS } } else { &[] };
    FACES.with(|f| {
        let mut f = f.borrow_mut();
        near.iter().map(|v| v[k]).chain(WIDE).find_map(|n| {
            let face = f.entry(n).or_insert_with(|| DIRS.iter().find_map(|d| Face::open(&format!("{d}{n}"))));
            face.as_mut()?.glyph(ch)
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Leída a trozos, una fuente da los mismos contornos que entera. Usa las que haya.
    #[test]
    fn a_trozos_igual_que_entera() {
        for p in DIRS.iter().flat_map(|d| SANS.iter().chain(&SERIF).map(|v| v[0]).chain(WIDE).map(move |n| format!("{d}{n}"))) {
            let Some(mut f) = Face::open(&p).filter(|f| f.cff.is_none()) else { continue };
            let t = TrueType::parse(std::fs::read(&p).unwrap()).unwrap();
            for ch in "AéÑ가Жя一あ☃".chars() {
                let g = t.lookup(t.uni_cmap().unwrap(), ch as u32);
                let want = (g > 0).then(|| (t.glyph(g), t.advance(g).unwrap()));
                assert_eq!(format!("{:?}", f.glyph(ch)), format!("{want:?}"), "{p} {ch}");
            }
        }
        // Con las que cubren todo, hasta un ideograma sale con contorno.
        if WIDE.iter().any(|n| DIRS.iter().any(|d| std::path::Path::new(&format!("{d}{n}")).exists())) {
            let (p, w) = glyph('一', Style { serif: false, bold: false, italic: false }).unwrap();
            assert!(!p.is_empty() && w > 0.9);
        }
    }
    /// Con tantos píxeles, ejecutar las instrucciones de una fuente corriente apenas mueve nada.
    #[test]
    fn instrucciones_sin_sorpresas() {
        for p in DIRS.iter().flat_map(|d| SANS.iter().chain(&SERIF).flatten().map(move |n| format!("{d}{n}"))) {
            let Some(t) = std::fs::read(&p).ok().and_then(TrueType::parse) else { continue };
            let Some((far, n)) = t.far_from_hinted() else { continue };
            assert!(far * 20 < n, "{p}: {far} de {n}");
        }
    }
}
