//! Compact name storage for the S-IR: the string arena ([`Names`]) and the
//! interner ([`Interner`], [`Sym`]) of `q3acdc-base`. Pin names and cell
//! types are interned; cell, instance and net names live in arenas and are
//! named by their `u32` index.

pub use q3acdc_base::intern::{Interner, Names, Sym};
