mod comun;
use comun::draw;

/// El texto de menos de medio píxel oscurece lo que le corresponde: la misma tinta que en grande, a
/// escala.
#[test]
fn el_texto_diminuto_deja_su_tinta() {
    let res = "/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>";
    let ink = |p: Vec<[i32; 3]>| p.iter().map(|c| 255 - c[0]).sum::<i32>() as f64;
    let big = ink(draw(400, 60, "BT /F 40 Tf 10 20 Td (HAMBURGUESA) Tj ET", res, &[]));
    for turn in ["1 0 0 1", ".8 .6 -.6 .8"] {
        // 2000 textos cien veces más pequeños: diez mil veces menos tinta cada uno.
        let c: String = (0..2000).map(|i| format!("BT /F .4 Tf {turn} {} {} Tm (HAMBURGUESA) Tj ET ", 5. + (i % 50) as f64 * 3.7, 5. + (i / 50) as f64 * 1.3)).collect();
        let small = ink(draw(200, 70, &c, res, &[]));
        let want = big * 2000. / 10_000.;
        assert!((small / want - 1.).abs() < 0.12, "{turn}: {small} en vez de {want}");
    }
}
/// Con un recorte de borde torcido, dentro sale igual que sin él y fuera no queda nada.
#[test]
fn el_texto_diminuto_respeta_el_recorte() {
    let res = "/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>";
    let c: String = (0..4000).map(|i| format!("BT /F .4 Tf 1 0 0 1 {} {} Tm (HAMBURGUESA) Tj ET ", (i % 50) as f64 * 4., (i / 50) as f64 * 1.3)).collect();
    let free = draw(200, 100, &c, res, &[]);
    let cut = draw(200, 100, &format!("20 0 m 180 0 l 120 100 l 80 100 l h W n {c}"), res, &[]);
    let mut seen = 0;
    for (k, (a, b)) in free.iter().zip(&cut).enumerate() {
        // Distancia a los dos lados inclinados.
        let (x, y) = ((k % 200) as f64 + 0.5, 100. - (k / 200) as f64 - 0.5);
        let d = (x - 20. - 0.6 * y).min(180. - 0.6 * y - x);
        if d > 2. {
            assert_eq!(a, b, "{x} {y}");
            seen += (a[0] < 250) as usize;
        } else if d < -2. {
            assert_eq!(*b, [255; 3], "{x} {y}");
        }
    }
    assert!(seen > 3000, "{seen}");
}
