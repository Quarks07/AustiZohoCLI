//! Pure crawling core: URL normalization/scope, robots.txt parsing, HTML extraction, and chunking.

pub mod chunk;
pub mod engine;
pub mod error;
pub mod extract;
pub mod fetch;
pub mod robots;
pub mod url;
