//! 「供应商接入」 (OpenCode provider/auth) plugin support.

pub mod host;
pub mod manager;
pub mod node;
mod parse;
mod views;

pub use host::{HostMessage, ProviderHost};
pub use manager::ProviderManager;
pub use views::{
    model_protocol, npm_base, PluginProtocol, ProviderAccountLapse, ProviderAccountView,
    ProviderCatalog, ProviderCheckinRecord, ProviderLoadError, ProviderMethodView,
    ProviderModelSettings, ProviderModelView, ProviderOptionView, ProviderView,
    SignInAuthorizeView, SignInStatus,
};
