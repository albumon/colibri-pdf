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
        t += &match r(19) {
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
            // Tandas: rellenos y renglones seguidos, que se saltan de una vez.
            k @ (14 | 15) if i % 8 == 0 => (0..70)
                .map(|j| {
                    let color = if k == 14 { format!(".{} .5 .{} rg ", r(10), r(10)) } else if j == 0 { "/DeviceGray cs ".into() } else { format!(".{} sc ", r(10)) };
                    match r(3) {
                        0 => format!("{color}{} {} {w} {h} re f ", x + j % 9 * 3, y + j / 9 * 3),
                        1 => format!("{color}{} {} m {w} 9 -{h} -5 7 {h} c h f* ", x + j % 9 * 3, y + j / 9 * 3),
                        _ => format!("{} {} m {x} {y} l +{h}. .5 l f ", x + j % 9 * 3, y + j / 9 * 3),
                    }
                })
                .collect(),
            k @ (16 | 17) if i % 8 == 0 => (0..70)
                .map(|j| {
                    let (a, b) = (x + j % 9 * 4, y + j / 9 * 5);
                    let font = if k == 16 { format!("/F {} Tf ", r(6) + 1) } else { String::new() };
                    let turn = ["1 0 0 1", ".8 .6 -.6 .8", "0 .5 -.5 0"][r(3) as usize];
                    format!("BT {font}{turn} {a} {b} Tm (r{j}) Tj ET ")
                })
                .collect(),
            13 => format!("BT /F .4 Tf .9 .3 -.3 .9 {x} {y} Tm (renglon diminuto e inclinado) Tj ET "),
            _ => format!("{x} {y} m {} {y} l {x} {} l f ", x + w, y + h),
        };
    }
    t
}
/// Página de lado `side` con una letra `F` y una imagen `I`.
fn pdf(side: u32, c: &str) -> Vec<u8> {
    let mut b = b"%PDF-1.7\n".to_vec();
    let mut at = vec![];
    for o in [
        "<</Type/Catalog/Pages 2 0 R>>".to_string(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {side} {side}]/Contents 4 0 R/Resources<</XObject<</I 5 0 R>>/Font<</F<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>>>>>>>"),
        format!("<</Length {}>>stream\n{c}\nendstream", c.len()),
        format!("<</Subtype/Image/Width 80/Height 60/BitsPerComponent 8/ColorSpace/DeviceGray/Length 4800>>stream\n{}\nendstream", (0..4800).map(|i| (32 + i * 7 % 90) as u8 as char).collect::<String>()),
    ] {
        at.push(b.len());
        b.extend(format!("{} 0 obj\n{o}\nendobj\n", at.len()).bytes());
    }
    let x = b.len();
    b.extend(b"xref\n0 6\n0000000000 65535 f \n");
    at.iter().for_each(|a| b.extend(format!("{a:010} 00000 n \n").bytes()));
    b.extend(format!("trailer<</Size 6/Root 1 0 R>>\nstartxref\n{x}\n%%EOF").bytes());
    b
}
#[test]
fn franjas_iguales() {
    let c = content();
    assert!(c.len() > 2 << 20);
    let b = pdf(400, &c);
    let open = || Doc::open(Box::new(b.clone()), b"").ok();
    let d = open().unwrap();
    let draw = |n| colibri::par::page(&open, &d, &Caches::default(), 0, 1., IRect::new(0, 0, 400, 400), false, n).unwrap();
    let whole = draw(1);
    for n in [2, 5] {
        let n = whole.iter().zip(&draw(n)).filter(|(a, b)| a != b).count();
        assert_eq!(n, 0);
    }
}
/// Al ampliar una página ligera se reparte entre hilos que siguen vivos en la siguiente.
#[test]
fn ampliada_igual() {
    let c: String = (0..60).map(|i| format!("0.{} g BT /F {} Tf {} {} Td (Renglon {i}) Tj ET q {} 9 -9 40 {} {} cm /I Do Q ", i % 9, i + 5, i * 5, i * 7, i + 20, i * 6 + 20, 390 - i * 6)).collect();
    let b = pdf(420, &c);
    let open = || Doc::open(Box::new(b.clone()), b"").ok();
    let d = open().unwrap();
    std::thread::scope(|s| {
        let mut crew = colibri::par::Crew::new(s, &open);
        for side in [2100, 2500, 300] {
            let r = IRect::new(0, 0, side, side);
            let k = side as f64 / 420.;
            let whole = colibri::interp::render(&d, &Caches::default(), 0, k, r, false).unwrap().px;
            let parts = crew.page(&d, &mut Caches::default(), 0, k, r).unwrap();
            assert!(side < 2000 || parts.len() > 1 || std::thread::available_parallelism().map_or(1, |n| n.get()) < 2);
            assert!(parts.iter().flat_map(|l| &l.px).eq(&whole), "{side}");
        }
    });
}
