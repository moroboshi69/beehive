//! Beehive: packs MSU-1, MSU-MD, Sega CD, PC Engine CD and Saturn games into single `.hive`
//! files, and makes `.chd` files of disc games (PSP discs as DVD `.chd`s). See SPEC.md in the repo root.
//!
//! This library holds everything; `main.rs` is a thin command-line front end, and the
//! desktop app (gui/) uses the same library.

pub mod audio;
pub mod cdsector;
pub mod chd_info;
pub mod chd_write;
pub mod disc;
pub mod discgame;
pub mod game;
pub mod hive;
pub mod manifest;
pub mod measure;
pub mod media;
pub mod msu;
pub mod multidisc;
pub mod pack;
pub mod psp;
pub mod seekable;
pub mod testpack;
pub mod verify;
