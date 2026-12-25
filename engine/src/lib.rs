//! Colibrí: motor PDF escrito desde cero, sin dependencias.
#![allow(clippy::many_single_char_names, clippy::type_complexity)]
pub mod ccitt;
pub mod cff;
pub mod cmap;
pub mod color;
pub mod crypt;
pub mod doc;
pub mod enc;
pub mod filter;
pub mod font;
mod hint;
pub mod icc;
pub mod image;
pub mod interp;
pub mod jbig2;
pub mod jpeg;
pub mod jpx;
pub mod mq;
pub mod obj;
pub mod par;
pub mod pipe;
pub mod ps;
pub mod raster;
pub mod shade;
#[cfg(not(target_arch = "wasm32"))]
mod sys;
pub mod truetype;
pub mod type1;
pub mod annot;
pub mod api;
pub mod text;
#[cfg(target_arch = "wasm32")]
pub mod wasm;
