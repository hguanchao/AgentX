use serde::{Deserialize, Serialize};

/// Default model choice for one capability: automatic, disabled, or a
/// qualified `provider/model` id.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum CapabilityTarget {
    #[default]
    Auto,
    Off,
    Model(String),
}

impl CapabilityTarget {
    pub fn model_id(&self) -> Option<&str> {
        match self {
            Self::Model(value) => Some(value.trim()),
            _ => None,
        }
    }
}

/// Which provider performs web searches on behalf of models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SearchProviderChoice {
    #[default]
    Auto,
    Off,
    Provider(String),
}

impl SearchProviderChoice {
    pub fn provider_id(&self) -> Option<&str> {
        match self {
            Self::Provider(value) => Some(value.trim()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum SearchPreference {
    #[default]
    ProviderFirst,
    ApiFirst,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum NativeSearchMode {
    #[default]
    Native,
    Proxy,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SearchApiKind {
    #[default]
    Tavily,
    Brave,
    Exa,
    Searxng,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchApiConfig {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: SearchApiKind,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub api_keys: Vec<String>,
    #[serde(default)]
    pub base_url: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

fn default_true() -> bool {
    true
}

impl Default for SearchApiConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            kind: SearchApiKind::Tavily,
            name: String::new(),
            api_keys: Vec::new(),
            base_url: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchConfig {
    #[serde(default)]
    pub prefer: SearchPreference,
    #[serde(default)]
    pub provider: SearchProviderChoice,
    #[serde(default)]
    pub apis: Vec<SearchApiConfig>,
    #[serde(default)]
    pub native_models: NativeSearchMode,
    #[serde(default = "default_result_count")]
    pub result_count: u8,
    #[serde(default = "default_web_content_limit")]
    pub web_content_limit: u32,
}

fn default_result_count() -> u8 {
    6
}

fn default_web_content_limit() -> u32 {
    2048
}

impl Default for SearchConfig {
    fn default() -> Self {
        Self {
            prefer: SearchPreference::default(),
            provider: SearchProviderChoice::default(),
            apis: Vec::new(),
            native_models: NativeSearchMode::default(),
            result_count: default_result_count(),
            web_content_limit: default_web_content_limit(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilitiesConfig {
    #[serde(default)]
    pub vision: CapabilityTarget,
    #[serde(default)]
    pub image: CapabilityTarget,
    #[serde(default)]
    pub video: CapabilityTarget,
    #[serde(default)]
    pub speech_to_text: CapabilityTarget,
    #[serde(default)]
    pub text_to_speech: CapabilityTarget,
    #[serde(default = "default_image_resolution")]
    pub image_resolution: String,
    #[serde(default = "default_image_timeout_secs")]
    pub image_timeout_secs: u64,
    #[serde(default)]
    pub search: SearchConfig,
}

fn default_image_resolution() -> String {
    "auto".to_string()
}

fn default_image_timeout_secs() -> u64 {
    600
}

impl Default for CapabilitiesConfig {
    fn default() -> Self {
        Self {
            vision: CapabilityTarget::Auto,
            image: CapabilityTarget::Auto,
            video: CapabilityTarget::Auto,
            speech_to_text: CapabilityTarget::Auto,
            text_to_speech: CapabilityTarget::Auto,
            image_resolution: default_image_resolution(),
            image_timeout_secs: default_image_timeout_secs(),
            search: SearchConfig::default(),
        }
    }
}

fn valid_http_url(raw: &str) -> bool {
    url::Url::parse(raw)
        .map(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .unwrap_or(false)
}

impl CapabilitiesConfig {
    pub fn validate(&self) -> Result<(), String> {
        for (label, target) in [
            ("识图模型", &self.vision),
            ("生图模型", &self.image),
            ("视频生成", &self.video),
            ("语音转文字", &self.speech_to_text),
            ("文字转语音", &self.text_to_speech),
        ] {
            if let CapabilityTarget::Model(value) = target {
                let model = value.trim();
                if model.is_empty() || !model.contains('/') {
                    return Err(format!("{label}需为「供应商ID/模型ID」格式"));
                }
            }
        }
        if let SearchProviderChoice::Provider(value) = &self.search.provider {
            if value.trim().is_empty() {
                return Err("代搜供应商不能为空".into());
            }
        }
        let resolution = self.image_resolution.trim();
        if !resolution.eq_ignore_ascii_case("auto") {
            let Some((w, h)) = resolution.split_once('x') else {
                return Err("生图分辨率需为「宽x高」或 auto".into());
            };
            let width = w.parse::<u32>().ok();
            let height = h.parse::<u32>().ok();
            if !matches!(width, Some(64..=8192)) || !matches!(height, Some(64..=8192)) {
                return Err("生图分辨率需为 64–8192 像素的「宽x高」".into());
            }
        }
        if !(10..=3600).contains(&self.image_timeout_secs) {
            return Err("生图超时需为 10–3600 秒的整数".into());
        }
        if !(1..=20).contains(&self.search.result_count) {
            return Err("每次搜索结果条数需为 1–20 的整数".into());
        }
        if !(256..=8000).contains(&self.search.web_content_limit) {
            return Err("网页内容截取长度需为 256–8000 字节".into());
        }
        if self.search.apis.len() > 20 {
            return Err("搜索 API 最多配置 20 个".into());
        }
        let mut ids = std::collections::HashSet::new();
        for api in &self.search.apis {
            let id = api.id.trim();
            if id.is_empty() || !ids.insert(id.to_string()) {
                return Err("搜索 API ID 不能为空且不能重复".into());
            }
            if !api.base_url.trim().is_empty() && !valid_http_url(api.base_url.trim()) {
                return Err(format!("搜索 API「{}」地址需为 http/https 地址", api.name));
            }
            for key in &api.api_keys {
                if key.trim().is_empty() || key.contains(',') || key.chars().any(char::is_control) {
                    return Err(format!("搜索 API「{}」包含无效 API Key", api.name));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_legacy_configs_load() {
        let cfg = CapabilitiesConfig::default();
        assert!(cfg.validate().is_ok());
        let parsed: CapabilitiesConfig = serde_json::from_str("{}").unwrap();
        assert_eq!(parsed, cfg);
        assert_eq!(parsed.image_resolution, "auto");
        assert_eq!(parsed.image_timeout_secs, 600);
        assert_eq!(parsed.search.result_count, 6);
    }

    #[test]
    fn validation_rejects_bad_values() {
        let bad_image = CapabilitiesConfig {
            image: CapabilityTarget::Model("no-slash".into()),
            ..Default::default()
        };
        assert!(bad_image.validate().is_err());
        let bad_timeout = CapabilitiesConfig {
            image_timeout_secs: 1,
            ..Default::default()
        };
        assert!(bad_timeout.validate().is_err());
        let bad_count = CapabilitiesConfig {
            search: SearchConfig {
                result_count: 0,
                ..Default::default()
            },
            ..Default::default()
        };
        assert!(bad_count.validate().is_err());
        let mut cfg = CapabilitiesConfig::default();
        cfg.search.apis.push(SearchApiConfig {
            id: "t".into(),
            kind: SearchApiKind::Tavily,
            name: "Tavily".into(),
            api_keys: vec!["tvly-1".into(), "tvly-2".into()],
            base_url: String::new(),
            enabled: true,
        });
        assert!(cfg.validate().is_ok());
    }
}
