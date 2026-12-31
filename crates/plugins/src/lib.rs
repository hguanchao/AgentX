//! AgentX plugin system: OpenCode provider/auth plugins («供应商接入») run
//! through Magpie's Node provider host, plus the Magpie market catalog they come from.
#![forbid(unsafe_code)]

pub mod install;
pub mod market;
pub mod models_dev;
pub mod package;
pub mod provider;
pub mod runtime;
pub mod store;

use std::time::{SystemTime, UNIX_EPOCH};

pub use market::{MarketItem, MarketSnapshot, MarketView};
pub use runtime::PluginManager;

/// Current Unix time in milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
