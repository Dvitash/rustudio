//! `rustudio scenario`: named, composable play scenarios for agents and CI.
//!
//! A scenario is a TOML file in a game's `scenarios/` folder: its initial
//! state (`args`, setup steps, earlier `before` sessions sharing saved
//! data), players (`clients`), inputs, camera, probes, captures and
//! expected results. `scenario run NAME` resolves it (composition in
//! def.rs), turns it into a self-contained plan (plan.rs, Luau in luau.rs),
//! runs each session as a child rustudio on the CPU without a renderer,
//! several at a time (run.rs), and judges the records the in-game runtime
//! printed (report.rs). Sessions run on `--fixed-dt` with a seed by default,
//! so two runs of an unchanged scenario give the same records; every run
//! writes a replay file that `scenario replay` plays again and compares.

pub mod cli;
pub mod def;
pub mod luau;
pub mod plan;
pub mod report;
pub mod run;
