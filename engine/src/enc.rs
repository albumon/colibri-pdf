//! Codificaciones y nombres de glifo.
use std::collections::HashMap;

pub struct Tables {
    pub std: Vec<&'static str>,
    pub win: Vec<&'static str>,
    pub mac: Vec<&'static str>,
    pub cff: Vec<&'static str>,
    pub expert: Vec<&'static str>,
    pub expsub: Vec<&'static str>,
    pub macglyphs: Vec<&'static str>,
    pub symbol: Vec<&'static str>,
    pub zapf: Vec<&'static str>,
    /// Codificaciones de expertos (versalitas, ligaduras, cifras antiguas): la de CFF y la de PDF.
    pub expenc: Vec<&'static str>,
    pub macexp: Vec<&'static str>,
    agl: HashMap<&'static str, u32>,
    rev: HashMap<u32, &'static str>,
}

thread_local! {
    static T: &'static Tables = Box::leak(Box::new(load()));
}
pub fn t() -> &'static Tables {
    T.with(|t| *t)
}
fn load() -> Tables {
    let mut l = include_str!("../data/enc.txt").lines();
    let mut row = || -> Vec<&'static str> { l.next().unwrap().split(' ').map(|s| if s == "-" { "" } else { s }).collect() };
    let (std, win, mac, cff, expert, expsub, macglyphs, symbol, zapf) = (row(), row(), row(), row(), row(), row(), row(), row(), row());
    let a = row();
    let (expenc, macexp) = (row(), row());
    let agl: HashMap<_, _> = a.chunks_exact(2).map(|c| (c[0], u32::from_str_radix(c[1], 16).unwrap())).collect();
    let mut rev = HashMap::new();
    for c in a.chunks_exact(2) {
        rev.entry(agl[c[0]]).or_insert(c[0]);
    }
    for t in [&std, &win, &cff] {
        for n in t.iter() {
            if let Some(u) = agl.get(n) {
                rev.insert(*u, n);
            }
        }
    }
    Tables { std, win, mac, cff, expert, expsub, macglyphs, symbol, zapf, expenc, macexp, agl, rev }
}

/// Unicode de un nombre de glifo (AGL, uniXXXX, uXXXXX, sufijos).
pub fn name_uni(n: &str) -> Option<u32> {
    if let Some(u) = t().agl.get(n) {
        return Some(*u);
    }
    if let Some(i) = n.find('.') {
        return if i > 0 { name_uni(&n[..i]) } else { None };
    }
    if n.len() >= 7 && n.starts_with("uni") {
        if let Some(Ok(u)) = n.get(3..7).map(|h| u32::from_str_radix(h, 16)) {
            return Some(u);
        }
    }
    if n.len() >= 5 && n.starts_with('u') {
        if let Ok(u) = u32::from_str_radix(&n[1..], 16) {
            return Some(u);
        }
    }
    None
}
pub fn uni_name(u: u32) -> Option<&'static str> {
    t().rev.get(&u).copied()
}
