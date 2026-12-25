mod comun;
use comun::{draw, near};

fn s15(v: f64) -> [u8; 4] {
    ((v * 65536.).round() as i32).to_be_bytes()
}
/// Perfil ICC con su cabecera y sus etiquetas.
fn profile(space: &str, pcs: &str, tags: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut b = vec![0; 128];
    b[8] = 2;
    b[16..20].copy_from_slice(space.as_bytes());
    b[20..24].copy_from_slice(pcs.as_bytes());
    b[36..40].copy_from_slice(b"acsp");
    b.extend((tags.len() as u32).to_be_bytes());
    let mut at = 132 + tags.len() * 12;
    for (k, d) in tags {
        b.extend(k.bytes());
        b.extend((at as u32).to_be_bytes());
        b.extend((d.len() as u32).to_be_bytes());
        at += d.len();
    }
    tags.iter().for_each(|t| b.extend(&t.1));
    b
}
fn xyz(v: [f64; 3]) -> Vec<u8> {
    [b"XYZ \0\0\0\0".to_vec(), v.map(s15).concat()].concat()
}
fn paint(icc: &[u8], n: usize, c: &str) -> [i32; 3] {
    draw(10, 10, &format!("/C cs {c} sc 0 0 10 10 re f"), "/ColorSpace<</C[/ICCBased 5 0 R]>>", &[(&format!("/N {n}"), icc)])[55]
}

/// Luz lineal con los primarios de sRGB, pero el rojo y el verde cambiados.
fn swapped() -> Vec<u8> {
    let line = b"curv\0\0\0\0\0\0\0\0".to_vec();
    let (r, g, b) = ([0.4361, 0.2225, 0.0139], [0.3851, 0.7169, 0.0971], [0.1431, 0.0606, 0.7141]);
    profile("RGB ", "XYZ ", &[("rXYZ", xyz(g)), ("gXYZ", xyz(r)), ("bXYZ", xyz(b)), ("rTRC", line.clone()), ("gTRC", line.clone()), ("bTRC", line)])
}

#[test]
fn matriz_y_curvas() {
    let p = swapped();
    for (c, want) in [("1 1 1", [255; 3]), ("1 0 0", [0, 255, 0]), ("0 .5 0", [188, 0, 0]), (".5 0 .2", [0, 188, 124])] {
        let got = paint(&p, 3, c);
        assert!(near(got, want, 2), "{c}: {got:?} en vez de {want:?}");
    }
    // Una imagen pasa por el mismo sitio.
    let d = "/Subtype/Image/Width 1/Height 1/BitsPerComponent 8/ColorSpace[/ICCBased 6 0 R]";
    let i = draw(10, 10, "10 0 0 10 0 0 cm /I Do", "/XObject<</I 5 0 R>>", &[(d, &[0, 128, 0]), ("/N 3", &p)])[55];
    assert!(near(i, [188, 0, 0], 2), "{i:?}");
}

#[test]
fn rejilla_de_tintas() {
    // Dos puntos por lado: la claridad es (1 - k)(1 - c/2), sin color.
    let mut t = b"mft1\0\0\0\0\x04\x03\x02\0".to_vec();
    t.extend([0; 36]);
    (0..4).for_each(|_| t.extend(0..=255u8));
    for i in 0..16 {
        let (c, k) = (i >> 3, i & 1);
        t.extend([(255 * (1 - k) / (1 + c)) as u8, 128, 128]);
    }
    (0..3).for_each(|_| t.extend(0..=255u8));
    let p = profile("CMYK", "Lab ", &[("A2B0", t)]);
    for (c, want) in [("0 0 0 0", 255), ("0 0 0 .5", 119), ("1 0 0 0", 119), ("0 1 1 1", 0)] {
        let got = paint(&p, 4, c);
        assert!(near(got, [want; 3], 2), "{c}: {got:?} en vez de {want}");
    }
    // Cortado por cualquier sitio vale el CMYK de siempre.
    let plain = paint(b"", 4, "1 0 0 0");
    for n in (0..p.len() - 1).step_by(97) {
        assert_eq!(paint(&p[..n], 4, "1 0 0 0"), plain, "{n}");
    }
}

#[test]
fn un_perfil_danado_no_rompe_la_pagina() {
    let p = swapped();
    for i in 0..p.len() {
        for v in [0, 1, 0x7f, 0xff] {
            let mut q = p.clone();
            q[i] = v;
            paint(&q, 3, ".5 .2 .1");
        }
    }
}

/// El CMYK sin perfil sale con los colores de imprenta de siempre, también en una foto.
#[test]
fn cmyk_de_dispositivo() {
    for (c, want) in [("0 0 1 0", [255, 242, 0]), ("1 0 0 0", [0, 174, 239]), ("0 1 0 0", [236, 0, 140]), ("0 0 0 1", [35, 31, 32]), ("0 0 0 0", [255; 3])] {
        let got = draw(10, 10, &format!("{c} k 0 0 10 10 re f"), "", &[])[55];
        assert!(near(got, want, 2), "{c}: {got:?} en vez de {want:?}");
    }
    // Con muchos puntos la foto va por la tabla rápida: tiene que dar lo mismo que el color suelto.
    let side = 300;
    let px: Vec<u8> = (0..side * side).flat_map(|i| [i % side * 255 / 299, i / side * 255 / 299, i % 7 * 40, i % 5 * 30].map(|v| v as u8)).collect();
    let d = format!("/Subtype/Image/Width {side}/Height {side}/BitsPerComponent 8/ColorSpace/DeviceCMYK");
    let p = draw(side as i32, side as i32, &format!("{side} 0 0 {side} 0 0 cm /I Do"), "/XObject<</I 5 0 R>>", &[(&d, &px)]);
    for i in (0..p.len()).step_by(4999) {
        let c = px[i * 4..i * 4 + 4].iter().map(|v| format!("{} ", *v as f64 / 255.)).collect::<String>();
        let want = draw(10, 10, &format!("{c} k 0 0 10 10 re f"), "", &[])[55];
        assert!(near(p[i], want, 8), "{c}: {:?} en vez de {want:?}", p[i]);
    }
}
