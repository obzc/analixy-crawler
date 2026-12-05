//! HTML çıkarımı, sayfa kuralları ve tarama sonu analizleri.

pub mod extract;
pub mod rules;
pub mod site;

pub use extract::{LinkFact, PageFacts, extract};
