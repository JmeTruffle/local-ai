//! Chat with the local runtime and conversation history (stage 3).

pub mod client;
pub mod reasoning;
pub mod service;
pub mod sse;
pub mod store;
pub mod title;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod contract_tests;
