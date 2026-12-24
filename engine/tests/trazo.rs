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
