//! Runtime manager for the existing Bonsai (PrismML llama.cpp) install:
//! validation, launch policy, process ownership and lifecycle.

pub mod capabilities;
pub mod http;
pub mod install;
pub mod logs;
pub mod ports;
pub mod preflight;
pub mod process;
pub mod profile;
pub mod supervisor;
