//! The expansion of the TypeScript generation derive macro.
//!
//! A procedural macro crate cannot export ordinary library functions, so this
//! library implements the expansion. A crate that re-exports the derive macro under its own name
//! passes the path through which generated code reaches the runtime crate's
//! `tsgen` module.

#![deny(missing_docs)]
#![forbid(unsafe_code)]

mod attrs;
mod codegen;
mod contract;
mod rename;
mod shape;
mod type_analysis;

pub use codegen::expand_ts_gen;
