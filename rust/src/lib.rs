//! sb — Second Brain reference runtime library (Rust).
//!
//! The binary (`main.rs`) is a thin CLI over this crate; the integration
//! tests in `tests/` drive both the library API and the built binary.

pub mod audit;
pub mod check;
pub mod config;
pub mod distill;
pub mod embed;
pub mod facade;
pub mod frontmatter;
pub mod gendocs;
pub mod mcp;
pub mod model;
pub mod ops;
pub mod pack;
pub mod plugins_reg;
pub mod sandbox;
pub mod search;
pub mod store;
pub mod update;
pub mod util;
pub mod verify;

pub const VERSION: &str = "0.4.10";
