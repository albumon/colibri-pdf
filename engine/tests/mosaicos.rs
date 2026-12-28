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

/// Un mismo mosaico usado a dos escalas en la página: la celda grande y la diminuta miden lo mismo en
/// memoria, pero no se pintan igual, y cada una tiene que salir como si la otra no estuviera.
#[test]
fn el_mismo_mosaico_a_dos_escalas() {
    let form = "/Type/XObject/Subtype/Form/BBox[0 0 40000 40000]/Resources<</Pattern<</P 5 0 R>>>>";
    let fill: &[u8] = b"/Pattern cs /P scn 0 0 40000 40000 re f";
    let (s, c) = 30f64.to_radians().sin_cos();
    // Celda de 64 px sin girar y celda de 16 px girada, que se pinta cuatro veces mayor.
    for (step, m) in [(64., "1 0 0 1 0 0".to_string()), (16., format!("{c} {s} {} {c} 0 0", -s))] {
        let h = step / 2.;
        let pat = format!("/PatternType 1/PaintType 1/TilingType 1/BBox[-{h} -{h} {h} {h}]/XStep {step}/YStep {step}/Matrix[{m}]");
        let cell = format!("1 0 0 rg -{h} -{h} {h} {step} re f 0 0 1 rg 0 -{h} {h} {step} re f");
        let big = "q 0 200 400 200 re W n /F Do Q ";
        let small = format!("q 0 0 400 200 re W n {} 0 0 {0} 0 0 cm /F Do Q ", 2. / step);
        let go = |page: &str| draw(400, 400, page, "/XObject<</F 6 0 R>>", &[(&pat, cell.as_bytes()), (form, fill)]);
        let (a, b) = (go(big), go(&small));
        for page in [format!("{big}{small}"), format!("{small}{big}")] {
            let p = go(&page);
            assert!(p[..400 * 200] == a[..400 * 200], "la grande cambia, paso {step}");
            assert!(p[400 * 200..] == b[400 * 200..], "la diminuta cambia, paso {step}");
        }
        assert!(a[..400 * 200].iter().any(|q| q[0] > 250 && q[2] < 5), "sin dibujo, paso {step}");
        let red = b[400 * 200..].iter().map(|q| q[0]).sum::<i32>() / (400 * 200);
        assert!((red - 127).abs() < 8, "sin promediar, paso {step}: {red}");
    }
}
