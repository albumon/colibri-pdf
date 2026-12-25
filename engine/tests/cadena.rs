//! Una página pesada repartida en franjas sale igual que pintada de una vez.
use colibri::doc::Doc;
use colibri::interp::Caches;
use colibri::raster::IRect;

/// Órdenes al azar (siempre las mismas), con todo lo que puede estorbar a quien se salta partes:
/// recortes pendientes, trazados a medias, renglones relativos y matrices.
fn content() -> String {
    let (mut t, mut s) = (String::new(), 7u32);
    let mut r = |n: u32| {
        s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (s >> 8) % n
    };
    for i in 0..60_000 {
        let (x, y, w, h) = (r(400), r(400), r(30) + 1, r(30) + 1);
        t += &format!("{}.{} 0.{} .5 rg ", 0, r(9), r(9));
        t += &match r(15) {
            0 => format!("q {x} {y} {w} {h} re W n 0 0 m 400 0 l 0 400 l f Q "),
            1 => format!("q {x} {y} {w} {h} re W {x} 0 m 400 {y} l 0 400 l f 0 0 400 400 re f Q "),
            2 => format!("q 1 0 .2 1 {x} {y} cm 0 0 {w} {h} re f* Q "),
            3 => format!("{x} {y} m {w} 0 l 1 w S "),
            4 => format!("BT /F {h} Tf {x} {y} Td (ab \\(c) Tj 0 -9 Td (de) Tj ET "),
            5 => format!("BT /F {h} Tf 1 0 0 1 {x} {y} Tm [(fg) -200 (h)] TJ ET "),
            6 => format!("BT /F 9 Tf .7 .7 -.7 .7 {x} {y} Tm (ijk) Tj T* (l) Tj ET "),
            7 => format!("BT /F 9 Tf 9 TL {x} {y} Td (m) ' ET % ) nota {i} (\n"),
            8 => format!("{x} {y} m {w} {h} {x} {h} {w} {y} c h {x} {y} {w} {h} re B "),
            9 => format!("{x} {y} m {w} {y} {x} {h} v {w} w h f "),
            10 => format!("{x} {y} {w} -{h} re /P <</A[1 2]/B(x)>> DP f "),
            // Trazados de muchas piezas, girados: cada franja se salta las que no le tocan.
            k @ (11 | 12) => {
                let mut p = format!("q .9 .3 -.3 .9 {x} {y} cm .{} w ", r(9));
                for j in 0..40 {
                    let (a, b) = (j % 8 * 5, j / 8 * w);
                    p += &format!("{a} {b} m {} {b} l {} {} l {a} {} l h ", a + 4, a + 4, b + h, b + h);
                }
                p + if k == 11 { "S Q " } else { "f* Q " }
            }
            13 => format!("BT /F .4 Tf .9 .3 -.3 .9 {x} {y} Tm (renglon diminuto e inclinado) Tj ET "),
            _ => format!("{x} {y} m {} {y} l {x} {} l f ", x + w, y + h),
        };
    }
    t
}
#[test]
fn franjas_iguales() {
    let c = content();
    assert!(c.len() > 2 << 20);
    let mut b = b"%PDF-1.7\n".to_vec();
    let mut at = vec![];
    for o in [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 400 400]/Contents 4 0 R/Resources<</Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>>".into(),
        format!("<</Length {}>>stream\n{c}\nendstream", c.len()),
    ] {
        at.push(b.len());
        b.extend(format!("{} 0 obj\n{o}\nendobj\n", at.len()).bytes());
    }
    let x = b.len();
    b.extend(b"xref\n0 5\n0000000000 65535 f \n");
    at.iter().for_each(|a| b.extend(format!("{a:010} 00000 n \n").bytes()));
    b.extend(format!("trailer<</Size 5/Root 1 0 R>>\nstartxref\n{x}\n%%EOF").bytes());
    let open = || Doc::open(Box::new(b.clone()), b"").ok();
    let d = open().unwrap();
    let draw = |n| colibri::par::page(&open, &d, &Caches::default(), 0, 1., IRect::new(0, 0, 400, 400), false, n).unwrap();
    let whole = draw(1);
    for n in [2, 5] {
        let n = whole.iter().zip(&draw(n)).filter(|(a, b)| a != b).count();
        assert_eq!(n, 0);
    }
}
