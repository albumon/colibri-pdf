mod comun;
use comun::{draw, near};

/// Un guion de longitud cero con remate redondo es un punto entero, también el primero de la línea.
#[test]
fn los_guiones_de_longitud_cero_son_puntos_enteros() {
    let at = |p: &[[i32; 3]], x: usize| p[20 * 100 + x][0];
    let p = draw(100, 40, "1 J 12 w [0 25] 0 d 20 20 m 90 20 l S", "", &[]);
    for c in [20, 45, 70] {
        assert!([c - 4, c - 1, c + 1, c + 4].iter().all(|x| at(&p, *x) < 10), "punto {c}");
        assert!(at(&p, c - 9) > 245 && at(&p, c + 9) > 245, "hueco {c}");
    }
    // Con remate recto no se ve nada; con remate cuadrado, un cuadrado.
    let p = draw(100, 40, "12 w [0 25] 0 d 20 20 m 90 20 l S", "", &[]);
    assert!(p.iter().all(|c| c[0] > 245));
    let p = draw(100, 40, "2 J 12 w [0 25] 0 d 20 20 m 90 20 l S", "", &[]);
    assert!([16, 24].iter().all(|x| p[25 * 100 + x][0] < 10));
}

/// Con transparencia, donde el trazo pisa el relleno solo se ve el trazo sobre el fondo.
#[test]
fn relleno_y_trazo_son_un_objeto() {
    let res = "/ExtGState<</A<</ca .9/CA .4>>/M<</ca 1/CA .5/BM/Multiply>>>>";
    let run = |gs: &str| {
        let p = draw(40, 40, &format!("1 1 0 rg 0 0 40 40 re f /{gs} gs 1 0 0 rg 0 0 1 RG 10 w 10 10 20 20 re B"), res, &[]);
        // Fuera, mitad exterior del trazo, mitad interior y centro.
        [2, 7, 12, 20].map(|x| p[20 * 40 + x])
    };
    let want = [[255, 255, 0], [153, 153, 102], [153, 153, 102], [255, 26, 0]];
    let got = run("A");
    assert!(got.iter().zip(want).all(|(a, b)| near(*a, b, 2)), "{got:?}");
    // Azul multiplicado por amarillo, negro: a media opacidad, medio amarillo.
    let got = run("M");
    let want = [[255, 255, 0], [128, 128, 0], [128, 128, 0], [255, 0, 0]];
    assert!(got.iter().zip(want).all(|(a, b)| near(*a, b, 2)), "{got:?}");
}

/// Una línea suelta más fina que un píxel se ve entera; muchas apretadas conservan su grosor real.
#[test]
fn las_lineas_finas_solo_engordan_si_estan_sueltas() {
    let mean = |p: &[[i32; 3]]| p.iter().map(|c| c[0]).sum::<i32>() as f64 / p.len() as f64;
    let p = draw(40, 40, ".1 w 0 20.5 m 40 20.5 l S", "", &[]);
    assert!(p[20 * 40 + 20][0] < 10 || p[19 * 40 + 20][0] < 10);
    // Ochenta líneas de una décima cada medio píxel: tapan un quinto de la página.
    let c: String = (0..80).map(|i| format!("0 {0} m 40 {0} l ", i as f64 / 2. + 0.25)).collect();
    let p = draw(40, 40, &format!(".1 w {c} S"), "", &[]);
    assert!((mean(&p) - 204.).abs() < 6., "{}", mean(&p));
}

/// Un relleno de miles de agujas finísimas da el tono de lo que cubren, sin grano.
#[test]
fn las_agujas_apretadas_dan_un_tono_liso() {
    // 200 agujas de 0,0025 de ancho por píxel, cada una con su inclinación y en su sitio al azar.
    let mut r = 1u64;
    let mut rnd = || {
        r = r.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        (r >> 40) as f64 / (1u64 << 24) as f64
    };
    let c: String = (0..40_000).map(|i| { let (x, d) = (i as f64 * 0.005 + rnd() * 0.0025, rnd() * 0.002); format!("{x:.4} 0 m {:.4} 40 l {:.4} 40 l {:.4} 0 l h ", x + d, x + d + 0.0025, x + 0.0025) }).collect();
    let p = draw(200, 40, &format!("{c} f"), "", &[]);
    let v: Vec<f64> = (10..30).flat_map(|y| (10..190).map(move |x| y * 200 + x)).map(|i| p[i][0] as f64).collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    assert!((mean - 127.5).abs() < 2. && sd < 3., "{mean} {sd}");
}

/// Líneas de una cincuentava de píxel, casi tan juntas como para no engordarlas nada: dejan más o menos
/// su tinta, no varias veces más.
#[test]
fn las_lineas_apretadas_no_se_oscurecen_de_golpe() {
    let c = (0..32).fold(".02 w ".to_string(), |c, i| c + &format!("{:.3} 10 m {:.3} 30 l ", 10. + i as f64 * 20. / 31., 10. + i as f64 * 20. / 31.)) + "S";
    let ink = draw(40, 40, &c, "", &[]).iter().map(|p| 255 - p[0]).sum::<i32>() as f64;
    let real = 32. * 20. * 0.02 * 255.;
    assert!(ink > real * 0.5 && ink < real * 2.5, "{ink} en vez de {real}");
}

/// Una línea que se cierra sobre sí misma tiene una unión en cada extremo: con uniones redondas acaba en
/// dos medias lunas, como la línea abierta con remates redondos, vaya hacia donde vaya.
#[test]
fn la_linea_que_vuelve_sobre_si_misma_tiene_dos_puntas_redondas() {
    for i in 0..24 {
        let (s, c) = (i as f64 * 0.27).sin_cos();
        let line = format!("{:.3} {:.3} m {:.3} {:.3} l", 50. - 25. * c, 50. - 25. * s, 50. + 25. * c, 50. + 25. * s);
        let a = draw(100, 100, &format!("20 w 1 j {line} h S"), "", &[]);
        let b = draw(100, 100, &format!("20 w 1 J {line} S"), "", &[]);
        let far = a.iter().zip(&b).map(|(p, q)| (p[0] - q[0]).abs()).max().unwrap();
        assert!(far < 4, "giro {i}: {far}");
    }
}

/// Un trazado que llega a un punto y vuelve por donde vino tiene ahí media luna, no por dentro.
#[test]
fn el_pico_de_media_vuelta_es_redondo_por_fuera() {
    for i in 0..24 {
        let (s, c) = (i as f64 * 0.27).sin_cos();
        let at = |t: f64| format!("{:.3} {:.3}", 50. + t * c, 50. + t * s);
        let p = draw(100, 100, &format!("20 w 1 j {} m {} l {} l S", at(-20.), at(20.), at(-10.)), "", &[]);
        let tip = p[(50. - 27. * s) as usize * 100 + (50. + 27. * c) as usize];
        assert!(near(tip, [0; 3], 8), "giro {i}: {tip:?}");
    }
}
