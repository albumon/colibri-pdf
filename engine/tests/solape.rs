mod comun;
use comun::{draw, near};

/// Una celda puede medir muchos pasos y tener el dibujo en el último: las repeticiones se solapan y
/// el dibujo sale en todas partes.
#[test]
fn la_celda_puede_medir_muchos_pasos() {
    for (steps, turn) in [(3, "1 0 0 1"), (6, "1 0 0 1"), (6, ".8 .6 -.6 .8"), (20, "1 0 0 1")] {
        let (side, at) = (steps * 10, steps * 10 - 10);
        let cell = format!("/Type/Pattern/PatternType 1/PaintType 1/TilingType 1/BBox[0 0 {side} {side}]/XStep 10/YStep 10/Matrix[{turn} 0 0]/Resources<<>>");
        let p = draw(100, 100, "/Pattern cs /P scn 0 0 100 100 re f", "/Pattern<</P 5 0 R>>", &[(&cell, format!("1 0 0 rg {at} {at} 10 10 re f").as_bytes())]);
        let red = p.iter().filter(|c| near(**c, [255, 0, 0], 8)).count();
        assert!(red > 9000, "{steps} pasos, {turn}: {red}");
    }
}
