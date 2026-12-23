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
