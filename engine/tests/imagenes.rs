mod comun;
use comun::draw;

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
