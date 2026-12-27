//! Permanent Cargo-discovered harness for the PB2-D5 pure desktop page models.
//!
//! D5 intentionally does not touch the D4-owned `desktop/src/main.rs` wiring
//! in this phase. Including the new modules here makes `cargo test
//! --manifest-path desktop/Cargo.toml` compile and run their model/fixture
//! tests from a normal repository target, without a temporary external harness.

#![allow(dead_code)]

#[path = "../src/doctor.rs"]
mod doctor;

#[path = "../src/d5_models.rs"]
mod d5_models;

#[path = "../src/d5_render_fixture.rs"]
mod d5_render_fixture;
