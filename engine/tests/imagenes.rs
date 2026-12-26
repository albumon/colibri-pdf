mod comun;
use comun::{draw, near};

/// Al reducir una imagen, cada píxel es la media exacta de la zona que cubre, aunque la imagen no
/// empiece en un píxel entero.
#[test]
fn la_reduccion_es_por_area_exacta() {
    let d = "/Subtype/Image/Width 100/Height 15/BitsPerComponent 8/ColorSpace/DeviceGray";
    // Una columna y una fila blancas sobre negro.
    let px: Vec<u8> = (0..1500).map(|i| if i % 100 == 37 || i / 100 == 7 { 255 } else { 0 }).collect();
    let p = draw(20, 20, "q 10 0 0 8 4.5 3.2 cm /I Do Q", "/XObject<</I 5 0 R>>", &[(d, &px)]);
    let img = |x: f64, y: f64| {
        let (u, v) = ((x - 4.5) * 10., 15. - (20. - 3.2 - y) * 15. / 8.);
        if u as i32 == 37 || v as i32 == 7 { 255. } else { 0. }
    };
    for y in 9..15 {
        for x in 5..14 {
            let want = (0..1600).map(|k| img(x as f64 + ((k % 40) as f64 + 0.5) / 40., y as f64 + ((k / 40) as f64 + 0.5) / 40.)).sum::<f64>() / 1600.;
            let got = p[y * 20 + x][0] as f64;
            assert!((got - want).abs() < 4., "{x} {y}: {got} en vez de {want}");
        }
    }
}

/// Un color hecho con una imagen de un solo punto y una máscara fina: la máscara conserva su detalle.
#[test]
fn un_punto_con_mascara_fina() {
    let sm = "/Subtype/Image/Width 256/Height 256/BitsPerComponent 1/ColorSpace/DeviceGray";
    let c = "/Subtype/Image/Width 1/Height 1/BitsPerComponent 8/ColorSpace/DeviceGray/SMask 6 0 R";
    // Rayas de dos puntos: negro, papel, negro, papel…
    let p = draw(256, 256, "q 256 0 0 256 0 0 cm /I Do Q", "/XObject<</I 5 0 R>>", &[(c, &[0]), (sm, &[0xcc; 32 * 256])]);
    for (i, p) in p.iter().enumerate() {
        assert_eq!(p[0], if i % 4 < 2 { 0 } else { 255 }, "{} {}", i % 256, i / 256);
    }
}

/// Un escaneo girado un cuarto de vuelta en la página se ve igual que derecho.
#[test]
fn girada_igual_que_derecha() {
    let d = "/Subtype/Image/Width 90/Height 160/BitsPerComponent 8/ColorSpace/DeviceGray";
    let px: Vec<u8> = (0..90 * 160).map(|i: u32| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    // Reducida por áreas y ampliada.
    for (w, h) in [(50, 100), (120, 200)] {
        let a = draw(w, h, &format!("q {w} 0 0 {h} 0 0 cm /I Do Q"), "/XObject<</I 5 0 R>>", &[(d, &px)]);
        let left = draw(h, w, &format!("q 0 {w} -{h} 0 {h} 0 cm /I Do Q"), "/XObject<</I 5 0 R>>", &[(d, &px)]);
        let right = draw(h, w, &format!("q 0 -{w} {h} 0 0 {w} cm /I Do Q"), "/XObject<</I 5 0 R>>", &[(d, &px)]);
        for y in 0..h {
            for x in 0..w {
                let p = a[(y * w + x) as usize][0];
                let l = left[((w - 1 - x) * h + y) as usize][0];
                let r = right[(x * h + h - 1 - y) as usize][0];
                assert!((p - l).abs() < 3 && (p - r).abs() < 3, "{x} {y}: {p} {l} {r}");
            }
        }
    }
}
/// Una foto grande, que se reparte entre hilos, da los mismos colores que a trozos.
#[test]
fn grande_igual_que_a_trozos() {
    let (w, h) = (1000, 800);
    let px: Vec<u8> = (0..w * h * 3).map(|i: usize| (i * i / 977 + i / 3000) as u8).collect();
    let d = |h: usize| format!("/Subtype/Image/Width {w}/Height {h}/BitsPerComponent 8/ColorSpace/DeviceRGB");
    let whole = draw(500, 400, "q 500 0 0 400 0 0 cm /I Do Q", "/XObject<</I 5 0 R>>", &[(&d(h), &px)]);
    let (a, b) = px.split_at(w * 3 * h / 2);
    let parts = draw(500, 400, "q 500 0 0 200 0 200 cm /I Do Q q 500 0 0 200 0 0 cm /J Do Q", "/XObject<</I 5 0 R/J 6 0 R>>", &[(&d(h / 2), a), (&d(h / 2), b)]);
    assert!(whole == parts);
}

/// Una imagen grande que se reduce según se lee sale igual que si se descomprime entera antes.
#[test]
fn al_vuelo_igual_que_entera() {
    let (w, h) = (1501, 1203);
    for (cs, n) in [("/DeviceRGB", 3), ("[/Indexed/DeviceRGB 1<20406080a0ff>]", 1)] {
        // La paleta es de un byte por punto: hace falta más alto para llegar al mismo tamaño.
        let h = h * 3 / n;
        let top = if n == 1 { 2 } else { 256 };
        let px: Vec<u8> = (0..w * h * n).map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 24) as u8 / 2 + (i / w / n % 128) as u8).map(|v| (v as usize % top) as u8).collect();
        let hex: Vec<u8> = px.iter().flat_map(|v| format!("{v:02x}").into_bytes()).collect();
        let d = format!("/Subtype/Image/Width {w}/Height {h}/BitsPerComponent 8/ColorSpace{cs}");
        let go = |d: &str, s: &[u8]| draw(300, 240, "q 300 0 0 240 0 0 cm /I Do Q", "/XObject<</I 5 0 R>>", &[(d, s)]);
        assert!(go(&d, &px) == go(&format!("{d}/Filter/ASCIIHexDecode"), &hex), "{cs}");
    }
}

/// Lo que sigue a una imagen en línea no se pierde aunque detrás de `EI` haya bytes nulos, que valen
/// como espacios.
#[test]
fn tras_ei_puede_haber_nulos() {
    for (d, px) in [("/BPC 8/CS/G", "\u{1}\u{2}\u{3}\u{4}"), ("/BPC 8/CS/G/F/AHx", "01020304>")] {
        let c = format!("q 10 0 0 10 0 0 cm BI /W 2/H 2{d} ID {px}\r\nEI \0Q \0\n0 0 1 rg 20 20 20 20 re f");
        let p = draw(60, 60, &c, "", &[]);
        assert!(near(p[55 * 60 + 5], [3; 3], 2), "{d}");
        assert_eq!((p[30 * 60 + 30], p[5 * 60 + 5]), ([0, 0, 255], [255; 3]), "{d}");
    }
}
