//! Benchmark contract for the reference-compatible desktop tour.
//! The source SHA pins the workload, rather than the upstream README.
mod plan;
pub use plan::Plan;

#[cfg(target_os = "linux")]
pub mod probe;

pub mod fixture;

#[cfg(target_os = "linux")]
pub mod report;

#[cfg(target_os = "linux")]
pub mod runner;
