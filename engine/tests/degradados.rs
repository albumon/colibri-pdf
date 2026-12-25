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
