mod comun;
use comun::draw;

/// Un degradado cuya función no va de la posición a los componentes del color no se pinta.
#[test]
fn la_funcion_tiene_que_cuadrar() {
    let go = |ty: &str, dom: &str, out: usize, code: &str| {
        let f = format!("/FunctionType 4/Domain[{dom}]/Range[{}]", "0 1 ".repeat(out));
        draw(20, 20, "/S sh", &format!("/Shading<</S<</ShadingType {ty}/ColorSpace/DeviceRGB/Function 5 0 R>>>>"), &[(&f, code.as_bytes())])[210] != [255; 3]
    };
    let line = "2/Coords[0 0 20 0]/Extend[true true]";
    let flat = "1/Matrix[20 0 0 20 0 0]";
    assert!(go(line, "0 1", 3, "{dup dup}"));
    assert!(!go(line, "0 1 0 1", 3, "{dup}"));
    assert!(!go(line, "0 1", 4, "{dup dup dup}"));
    assert!(go(flat, "0 1 0 1", 3, "{dup}"));
    assert!(!go(flat, "0 1", 3, "{dup dup}"));
    assert!(!go(flat, "0 1 0 1", 2, "{}"));
}

/// Los circulares corrientes se calculan de varios puntos en varios; con un `/BBox` que no recorta
/// nada, de uno en uno. Tienen que salir iguales.
#[test]
fn circulares_de_varios_en_varios() {
    let f = "/FunctionType 2/Domain[0 1]/C0[1 0 0]/C1[0 1 .5]/N 1";
    for c in ["30 30 0 30 30 25", "20 30 5 40 35 22", "10 10 12 45 45 3", "10 30 8 45 30 8", "15 15 2 40 40 9"] {
        for e in ["true true", "true false", "false true", "false false"] {
            let go = |b: &str| draw(61, 60, "/S sh", &format!("/Shading<</S<</ShadingType 3/ColorSpace/DeviceRGB/Function 5 0 R/Coords[{c}]/Extend[{e}]{b}>>>>"), &[(f, b"")]);
            let (a, b) = (go(""), go("/BBox[-999 -999 999 999]"));
            assert!(a == b, "{c} {e}");
            assert!(a.iter().any(|p| *p != [255; 3]));
        }
    }
}
