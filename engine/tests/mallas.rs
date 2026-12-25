mod comun;
use comun::{draw, near};

/// Una malla de triángulos no pinta fuera del `/BBox` de su degradado, tampoco girada.
#[test]
fn la_malla_respeta_su_caja() {
    let d = "/ShadingType 4/ColorSpace/DeviceGray/BitsPerCoordinate 8/BitsPerComponent 8/BitsPerFlag 8/Decode[0 100 0 100 0 1]";
    let t: Vec<u8> = [[0, 0, 0], [255, 0, 0], [0, 255, 0], [255, 0, 0], [0, 255, 0], [255, 255, 0]].iter().flat_map(|v| [0, v[0], v[1], v[2]]).collect();
    for (cm, hole) in [("", (75, 50)), ("0 1 -1 0 100 0 cm", (50, 25))] {
        for (bbox, want) in [("", [0; 3]), ("/BBox[0 0 50 100]", [255; 3])] {
            let p = draw(100, 100, &format!("{cm} /S sh"), "/Shading<</S 5 0 R>>", &[(&format!("{d}{bbox}"), &t)]);
            let at = |x: usize, y: usize| p[y * 100 + x];
            assert!(near(at(hole.0, hole.1), want, 0), "{cm} {bbox} {:?}", at(hole.0, hole.1));
            assert!(near(at(100 - hole.0, 100 - hole.1), [0; 3], 0) || cm.is_empty() && near(at(25, 50), [0; 3], 0));
        }
    }
}
