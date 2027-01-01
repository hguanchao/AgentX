//! Built-in subscription provider host (Node runtime) backing the
//! WorkBuddy / QwenWork / Huawei Cloud / Raccoon / SenseNova / ZCode adapters.
#![forbid(unsafe_code)]

pub mod models_dev;
pub mod provider;
pub mod runtime;

use std::time::{SystemTime, UNIX_EPOCH};

pub use runtime::PluginManager;

/// Current Unix time in milliseconds.
pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}
