mod comun;
use comun::draw;

/// Un mosaico girado tiene los bordes suaves: la tinta de cada píxel es la parte que cubre.
#[test]
fn el_mosaico_girado_no_sale_dentado() {
    let (s, c) = 30f64.to_radians().sin_cos();
    let pat = format!("/PatternType 1/PaintType 1/TilingType 1/BBox[0 0 20 20]/XStep 20/YStep 20/Matrix[{c} {s} {} {c} 0 0]", -s);
    let p = draw(200, 200, "/Pattern cs /P scn 0 0 200 200 re f", "/Pattern<</P 5 0 R>>", &[(&pat, b"0 0 10 20 re f")]);
    let mut worst = 0f64;
    for y in 0..200 {
        for x in 0..200 {
            // Franjas negras de 10 de cada 20: cobertura exacta por muestreo fino.
            let n = (0..256).filter(|k| {
                let (px, py) = (x as f64 + ((k % 16) as f64 + 0.5) / 16., 200. - y as f64 - ((k / 16) as f64 + 0.5) / 16.);
                (px * c + py * s).rem_euclid(20.) < 10.
            });
            let want = 255. - n.count() as f64 * 255. / 256.;
            worst = worst.max((p[y * 200 + x][0] as f64 - want).abs());
        }
    }
    assert!(worst < 80., "{worst}");
}

/// Dos mitades que se tocan tapan el fondo del mosaico: por la juntura no se transparenta, caiga donde caiga la
/// caja de la celda.
#[test]
fn las_piezas_que_se_tocan_no_dejan_juntura() {
    let (s, c) = 25f64.to_radians().sin_cos();
    for (step, m) in [(3.7, "1 0 0 1 0.3 0.6".to_string()), (17.3, format!("{c} {s} {} {c} 0 0", -s))] {
        for at in [0., -0.37 * step] {
            let (half, end) = (at + step / 2., at + step);
            let pat = format!("/PatternType 1/PaintType 1/TilingType 1/BBox[{at} {at} {end} {end}]/XStep {step}/YStep {step}/Matrix[{m}]");
            let h = step / 2.;
            let cell = format!("0 g {at} {at} {step} {step} re f 1 g {at} {at} {h} {step} re f {half} {at} {h} {step} re f");
            let p = draw(120, 120, "/Pattern cs /P scn 0 0 120 120 re f", "/Pattern<</P 5 0 R>>", &[(&pat, cell.as_bytes())]);
            let worst = p.iter().map(|q| q[0]).min().unwrap();
            assert!(worst > 250, "paso {step}, caja en {at}: {worst}");
        }
    }
}
