//! Built-in subscription provider host lifecycle.

use std::path::{Path, PathBuf};

/// Owns the provider host manager and its configuration directory.
pub struct PluginManager {
    config_dir: PathBuf,
    providers: crate::provider::ProviderManager,
}

impl PluginManager {
    pub fn new(config_dir: PathBuf) -> Self {
        let providers = crate::provider::ProviderManager::new(config_dir.clone());
        Self {
            config_dir,
            providers,
        }
    }

    /// Built-in subscription providers: accounts, models and sign-in flows.
    pub fn providers(&self) -> &crate::provider::ProviderManager {
        &self.providers
    }

    pub fn config_dir(&self) -> &Path {
        &self.config_dir
    }

    /// Starts a background sync of the built-in provider host when it is not
    /// running or the host files changed.
    pub fn kick_providers(&self, client: &reqwest::Client) {
        self.providers.kick(&self.config_dir, client);
    }
}
