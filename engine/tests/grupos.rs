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
