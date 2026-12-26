mod comun;
use comun::draw;

/// Una letra hecha con una imagen (Type3) deja su tinta, y no más, caiga donde caiga entre los píxeles.
#[test]
fn las_letras_de_puntos_no_engordan() {
    let font = "/Type/Font/Subtype/Type3/FontBBox[0 0 0 0]/FontMatrix[.1 0 0 .1 0 0]/FirstChar 97/LastChar 97/Widths[60]\
                /CharProcs<</a 6 0 R>>/Encoding<</Type/Encoding/Differences[97/a]>>/Resources<<>>/Length1 0";
    // Un cuadro lleno de 40 × 40 puntos de la letra, que a este tamaño son 2,4 píxeles.
    let glyph = [&b"60 0 0 0 40 40 d1 40 0 0 40 0 0 cm BI /W 8 /H 8 /IM true /BPC 1 /D [1 0] ID "[..], &[255; 8], b" EI"].concat();
    let c: String = (0..100).map(|i| format!("BT /F .6 Tf {} {} Td (a) Tj ET ", 5. + (i % 10) as f64 * 9.13, 5. + (i / 10) as f64 * 9.27)).collect();
    let ink = draw(100, 100, &c, "/Font<</F 5 0 R>>", &[(font, b""), ("", &glyph)]).iter().map(|p| 255 - p[0]).sum::<i32>() as f64 / 255.;
    let want = 100. * 2.4 * 2.4;
    assert!((ink / want - 1.).abs() < 0.05, "{ink} en vez de {want}");
}

/// Una fuente sin incrustar se lee aunque sus tablas de letras estén mal escritas: con el nombre de la
/// identidad en `/ToUnicode`, o con los CID dados con las órdenes de Unicode.
#[test]
fn tablas_de_letras_mal_escritas() {
    let go = |font: &str, s: &str, map: &[u8]| {
        draw(60, 40, &format!("BT /F 30 Tf 5 8 Td {s} Tj ET"), &format!("/Font<</F<</Type/Font/BaseFont/Helvetica{font}>>>>"), &[("/CMapName/A", map)])
    };
    let cid = "/Subtype/Type0/DescendantFonts[<</Type/Font/Subtype/CIDFontType2/BaseFont/Helvetica/DW 1000/CIDSystemInfo<</Registry(Adobe)/Ordering(Identity)/Supplement 0>>>>]";
    let want = go("/Subtype/Type1/Encoding/WinAnsiEncoding/FirstChar 72/LastChar 72/Widths[1000]", "(H)", b"");
    assert!(want.iter().any(|p| *p == [0; 3]));
    assert!(go(&format!("{cid}/Encoding/Identity-H/ToUnicode/Identity-H"), "<0048>", b"") == want);
    for m in ["1 beginbfchar <0048> <002b> endbfchar", "1 beginbfrange <0040> <004f> <0023> endbfrange"] {
        let m = format!("begincmap 1 begincodespacerange <0000> <ffff> endcodespacerange {m} endcmap");
        assert!(go(&format!("{cid}/Encoding 5 0 R"), "<0048>", m.as_bytes()) == want, "{m}");
    }
}
