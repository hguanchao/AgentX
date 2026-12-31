//! 「供应商接入」 (OpenCode provider/auth) plugin support.

pub mod host;
pub mod manager;
pub mod node;

pub use host::{HostMessage, ProviderHost};
pub use manager::{
    model_protocol, npm_base, PluginProtocol, ProviderAccountLapse, ProviderAccountView,
    ProviderCatalog, ProviderLoadError, ProviderManager, ProviderMethodView,
    ProviderModelSettings, ProviderModelView, ProviderView, SignInAuthorizeView, SignInStatus,
};
