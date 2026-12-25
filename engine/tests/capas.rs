mod comun;
use comun::draw;

/// Con todas las capas encendidas, lo que pide «ninguna encendida» no se pinta.
#[test]
fn lo_que_pide_capas_apagadas_no_se_pinta() {
    let objs = ["/Type/OCG/Name(a)", "/Type/OCMD/OCGs[5 0 R]/P/AllOff", "/Type/OCMD/VE[/Not 5 0 R]", "/Type/OCMD/OCGs 5 0 R/P/AnyOff", "/Type/OCMD/OCGs[5 0 R]", "/Type/OCMD/VE[/Not[/Not 5 0 R]]"];
    let c: String = (0..6).map(|i| format!("/OC /P{i} BDC {} 0 10 10 re f EMC ", i * 10)).collect();
    let res: String = (0..6).map(|i| format!("/P{i} {} 0 R", i + 5)).collect();
    let p = draw(60, 10, &c, &format!("/Properties<<{res}>>"), &objs.map(|o| (o, &b""[..])));
    assert_eq!([0, 1, 2, 3, 4, 5].map(|i| p[305 + i * 10][0] == 0), [true, false, false, false, true, true]);
}
