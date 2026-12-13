//! Beehive: packs MSU-1 games into single `.hive` files. See SPEC.md in the repo root.
//!
//! This library holds everything; `main.rs` is a thin command-line front end, and the
//! future desktop GUI will use the same library.

pub mod audio;
pub mod disc;
pub mod game;
pub mod manifest;
pub mod msu;
pub mod msumd;
pub mod pack;
pub mod seekable;
pub mod testpack;
pub mod verify;
