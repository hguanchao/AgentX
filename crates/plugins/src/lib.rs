//! AntX plugin system: OpenCode provider/auth plugins («供应商接入») run
//! through Magpie's Bun host, plus the Magpie market catalog they come from.
#![forbid(unsafe_code)]

pub mod install;
pub mod market;
pub mod models_dev;
pub mod package;
pub mod provider;
pub mod runtime;
pub mod store;

pub use market::{MarketItem, MarketSnapshot, MarketView};
pub use runtime::PluginManager;
