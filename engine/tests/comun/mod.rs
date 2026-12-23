//! Un PDF mínimo de una página y el color de sus píxeles.
use colibri::doc::Doc;
use colibri::interp::{render, Caches};
use colibri::raster::IRect;

/// Página de `w` × `h` puntos con el contenido y los recursos dados; `objs` son los objetos 5, 6...
pub fn draw(w: i32, h: i32, content: &str, res: &str, objs: &[(&str, &[u8])]) -> Vec<[i32; 3]> {
    let mut b: Vec<u8> = b"%PDF-1.7\n".to_vec();
    let mut at = vec![];
    let mut add = |o: &[u8]| {
        at.push(b.len());
        b.extend(format!("{} 0 obj\n", at.len()).bytes());
        b.extend(o);
        b.extend(b"\nendobj\n");
    };
    let stream = |d: &str, s: &[u8]| [format!("<<{d}/Length {}>>stream\n", s.len()).as_bytes(), s, b"\nendstream"].concat();
    add(b"<</Type/Catalog/Pages 2 0 R>>");
    add(b"<</Type/Pages/Kids[3 0 R]/Count 1>>");
    add(format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {w} {h}]/Contents 4 0 R/Resources<<{res}>>>>").as_bytes());
    add(&stream("", content.as_bytes()));
    objs.iter().for_each(|(d, s)| add(&stream(d, s)));
    let x = b.len();
    b.extend(format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1).bytes());
    at.iter().for_each(|a| b.extend(format!("{a:010} 00000 n \n").bytes()));
    b.extend(format!("trailer<</Size {}/Root 1 0 R>>\nstartxref\n{x}\n%%EOF", at.len() + 1).bytes());
    let d = Doc::open(Box::new(b), b"").ok().unwrap();
    let l = render(&d, &Caches::default(), 0, 1., IRect::new(0, 0, w, h), false).unwrap();
    l.px.iter().map(|p| [0, 8, 16].map(|s| (p >> s & 255) as i32)).collect()
}
pub fn near(a: [i32; 3], b: [i32; 3], tol: i32) -> bool {
    a.iter().zip(b).all(|(a, b)| (a - b).abs() <= tol)
}
