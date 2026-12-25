mod comun;
use comun::{draw, near};

/// Un grupo no aislado cuya mezcla está en un formulario de dentro ve el fondo siempre, también
/// cuando se repite tanto que se guarda como textura.
#[test]
fn mezcla_dentro_de_un_grupo_repetido() {
    let mut page = "1 1 0 rg 0 0 400 10 re f".to_string();
    (0..40).for_each(|i| page += &format!(" q 1 0 0 1 {} 0 cm /X Do Q", i * 10));
    for (iso, want) in [("", [0, 255, 0]), ("/I true", [0, 255, 255])] {
        let g = format!("/Subtype/Form/BBox[0 0 10 10]/Group<</S/Transparency{iso}>>/Resources<</XObject<</Y 6 0 R>>>>");
        let y = "/Subtype/Form/BBox[0 0 10 10]/Resources<</ExtGState<</M<</BM/Multiply>>>>>>";
        let p = draw(400, 10, &page, "/XObject<</X 5 0 R>>", &[(&g, b"/Y Do"), (y, b"/M gs 0 1 1 rg 0 0 10 10 re f")]);
        for i in 0..40 {
            let c = p[5 * 400 + i * 10 + 5];
            assert!(near(c, want, 2), "{iso} {i}: {c:?}");
        }
    }
}

/// Un símbolo de líneas finas sale igual de oscuro la primera vez que la número cien.
#[test]
fn los_simbolos_repetidos_salen_todos_iguales() {
    let c: String = (0..100).map(|i| format!("q 1 0 0 1 {} {} cm /F Do Q ", i % 10 * 20, i / 10 * 20)).collect();
    let f = ("/Subtype/Form/BBox[0 0 20 20]/Group<</S/Transparency/I true>>", &b".15 w 2 2 m 18 18 l 2 18 m 18 2 l 2 2 16 16 re S"[..]);
    let p = draw(200, 200, &c, "/XObject<</F 5 0 R>>", &[f]);
    let ink = |x: usize, y: usize| (0..400).map(|k| 255 - p[(y + k / 20) * 200 + x + k % 20][0]).sum::<i32>() as f64;
    let (first, last) = (ink(0, 180), ink(180, 0));
    assert!((first / last - 1.).abs() < 0.15, "{first} {last}");
}

/// El alfa de los trazos de fuera no entra en un grupo; el de los rellenos se aplica al resultado.
#[test]
fn el_alfa_de_los_trazos_no_entra_en_un_grupo() {
    let c = "/A gs /G Do 1 0 0 1 20 0 cm /F Do";
    let ink = b"0 0 1 RG 20 w 0 10 m 20 10 l S";
    let g = "/Subtype/Form/BBox[0 0 20 20]/Group<</S/Transparency>>";
    let p = draw(40, 20, c, "/ExtGState<</A<</CA .5>>>>/XObject<</G 5 0 R/F 6 0 R>>", &[(g, ink), ("/Subtype/Form/BBox[0 0 20 20]", ink)]);
    assert!(near(p[10 * 40 + 10], [0, 0, 255], 1), "{:?}", p[10 * 40 + 10]);
    assert!(near(p[10 * 40 + 30], [127, 127, 255], 2), "{:?}", p[10 * 40 + 30]);
}

/// El papel no entra en la mezcla: donde no hay nada pintado sale el color tal cual, tenga la página
/// `/Group` o no, y esté la mezcla en la página o en un formulario.
#[test]
fn el_papel_no_se_mezcla() {
    let half = "1 0 0 rg 0 0 10 10 re f ";
    let gs = "/ExtGState<</D<</BM/Difference>>>>";
    let form = (format!("/Subtype/Form/BBox[0 0 20 10]/Resources<<{gs}>>"), &b"/D gs 0 1 0 rg 0 0 20 10 re f"[..]);
    for (c, res) in [("/D gs 0 1 0 rg 0 0 20 10 re f", gs), ("/F Do", "/XObject<</F 5 0 R>>")] {
        let p = draw(20, 10, &(half.to_string() + c), res, &[(&form.0, form.1)]);
        assert_eq!((p[5 * 20 + 5], p[5 * 20 + 15]), ([255, 255, 0], [0, 255, 0]), "{c}");
    }
}
