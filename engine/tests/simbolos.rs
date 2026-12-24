mod comun;
use comun::draw;

/// Un símbolo repetido, girado y a media escala, sale casi igual desde su textura que dibujado.
#[test]
fn la_textura_de_un_simbolo_se_parece_a_dibujarlo() {
    let (s, c) = (20f64.to_radians().sin() * 0.45, 20f64.to_radians().cos() * 0.45);
    let page: String = (0..60).map(|i| format!("q {c} {s} {} {c} {} {} cm /F Do Q ", -s, i % 10 * 30 + 12, i / 10 * 30 + 3)).collect();
    // Rayas de menos de un píxel: es lo que peor lleva una reducción mal hecha.
    let f: String = (0..10).map(|i| format!("{:.1} 0 2 40 re f ", i as f64 * 4.0)).collect();
    let p = draw(300, 180, &page, "/XObject<</F 5 0 R>>", &[("/Subtype/Form/BBox[0 0 40 40]/Group<</S/Transparency/I true>>", f.as_bytes())]);
    let at = |x: usize, y: usize, k: usize| p[(150 + y - k / 10 * 30) * 300 + k % 10 * 30 + x][0];
    let d = (0..900).map(|i| (at(i % 30, i / 30, 0) - at(i % 30, i / 30, 50)).abs()).sum::<i32>() as f64 / 900.;
    assert!(d < 3., "{d}");
}
