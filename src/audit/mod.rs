//! HTML extraction, page rules and end-of-crawl analyses.

pub mod extract;
pub mod rules;
pub mod site;

pub use extract::{LinkFact, PageFacts, extract};
