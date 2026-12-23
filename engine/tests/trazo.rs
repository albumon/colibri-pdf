mod comun;
use comun::{draw, near};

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
