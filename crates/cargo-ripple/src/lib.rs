//! Shared identities for Rust source analysis, test discovery, and coverage collection.

pub mod baseline;
pub mod build;
pub mod capabilities;
pub mod collect;
pub mod collection;
pub mod config;
mod interrupt;
pub mod items;
pub mod nextest;
pub mod report;
pub mod status;

/// The workspace package name. Cargo's full package ID can contain a checkout path.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct PackageName(pub String);
