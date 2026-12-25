use colibri::doc::Doc;
use std::time::Instant;

/// Un /Encrypt con cientos de claves de más, todas la misma referencia a otro diccionario igual: solo se
/// mira lo que hace falta para descifrar, no los millones de copias que saldrían al seguirlas todas.
#[test]
fn un_cifrado_en_abanico_no_se_copia_entero() {
    let fan = |k: u32| (0..400).map(|i| format!("/K{i} {k} 0 R ")).collect::<String>();
    let zeros = "00".repeat(32);
    let objs = [
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Kids[3 0 R]/Count 1>>".into(),
        "<</Type/Page/Parent 2 0 R/MediaBox[0 0 9 9]>>".into(),
        format!("<</Filter/Standard/V 2/R 3/Length 128/P -4/O<{zeros}>/U<{zeros}>{}>>", fan(5)),
        format!("<<{}>>", fan(6)),
        format!("<<{}>>", fan(7)),
        "<</A 1>>".into(),
    ];
    let mut b = "%PDF-1.7\n".to_string();
    let at: Vec<usize> = objs.iter().enumerate().map(|(i, o)| (b.len(), b += &format!("{} 0 obj\n{o}\nendobj\n", i + 1)).0).collect();
    let x = b.len();
    b += "xref\n0 8\n0000000000 65535 f \n";
    at.iter().for_each(|a| b += &format!("{a:010} 00000 n \n"));
    b += &format!("trailer<</Size 8/Root 1 0 R/Encrypt 4 0 R/ID[<00><00>]>>\nstartxref\n{x}\n%%EOF");
    let t = Instant::now();
    assert!(Doc::open(Box::new(b.into_bytes()), b"").is_err());
    assert!(t.elapsed().as_secs_f64() < 0.5, "{:?}", t.elapsed());
}
