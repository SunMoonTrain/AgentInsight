mod app;
#[cfg(any(test, debug_assertions))]
mod demo;
mod engine;
mod env;
mod fmt;
mod hooks;
mod model;
mod server;
mod sound;
mod text;
mod tip;
mod transcript;
mod ui;
mod win;
pub use app::run;
