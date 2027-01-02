use serde::{Deserialize, Serialize};

/// 路由组把多个 `供应商ID/模型ID` 候选组合成一个虚拟模型，供客户端按策略选择。
pub const ROUTE_GROUP_PREFIX: &str = "group/";

/// 路由组选择候选的策略。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RouteGroupStrategy {
    /// 按候选顺序依次尝试，失败或额度耗尽时回退到下一个。
    #[default]
    Order,
    /// 每次请求从下一个候选开始轮询，失败时继续尝试后续候选。
    RoundRobin,
}

/// 持久化的路由组配置。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RouteGroupConfig {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub strategy: RouteGroupStrategy,
    /// 按优先级排列的候选，格式为 `供应商ID/模型ID`（模型可用别名）。
    #[serde(default)]
    pub candidates: Vec<String>,
}

fn default_true() -> bool {
    true
}

impl Default for RouteGroupConfig {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            enabled: true,
            strategy: RouteGroupStrategy::Order,
            candidates: Vec::new(),
        }
    }
}

impl RouteGroupConfig {
    /// 暴露给客户端的虚拟模型 ID：`group/<id>`。
    pub fn model_id(&self) -> String {
        format!("{ROUTE_GROUP_PREFIX}{}", self.id)
    }

    /// 判断请求的模型名是否指向本路由组。
    pub fn matches_model(&self, requested: &str) -> bool {
        requested.trim() == self.model_id()
    }

    /// 校验配置形状；供应商是否存在由管理 API 和运行期路由各自判断。
    pub fn validate(&self) -> Result<(), String> {
        if !crate::model::is_valid_provider_id(&self.id) {
            return Err(
                "路由组 ID 不合法：仅支持 1 至 64 位小写字母、数字、点、下划线或连字符".to_string(),
            );
        }
        if self.name.trim().is_empty() {
            return Err(format!("路由组「{}」名称不能为空", self.id));
        }
        if self.candidates.is_empty() {
            return Err(format!("路由组「{}」至少需要一个模型候选", self.name.trim()));
        }
        if self.candidates.len() > 32 {
            return Err(format!("路由组「{}」最多支持 32 个模型候选", self.name.trim()));
        }
        let mut seen = std::collections::HashSet::with_capacity(self.candidates.len());
        for raw in &self.candidates {
            let candidate = raw.trim();
            if candidate.is_empty() {
                return Err(format!("路由组「{}」的候选不能为空", self.name.trim()));
            }
            let Some((provider_id, model)) = candidate.split_once('/') else {
                return Err(format!(
                    "路由组「{}」的候选「{candidate}」格式无效：需为「供应商ID/模型ID」",
                    self.name.trim()
                ));
            };
            if provider_id.trim().is_empty() || model.trim().is_empty() {
                return Err(format!(
                    "路由组「{}」的候选「{candidate}」格式无效：需为「供应商ID/模型ID」",
                    self.name.trim()
                ));
            }
            if !seen.insert(candidate) {
                return Err(format!(
                    "路由组「{}」的候选「{candidate}」重复",
                    self.name.trim()
                ));
            }
        }
        Ok(())
    }

    /// 返回清理空白后的副本。
    pub fn normalized(mut self) -> Self {
        self.id = self.id.trim().to_string();
        self.name = self.name.trim().to_string();
        self.candidates = self
            .candidates
            .iter()
            .map(|candidate| candidate.trim().to_string())
            .filter(|candidate| !candidate.is_empty())
            .collect();
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(id: &str, candidates: &[&str]) -> RouteGroupConfig {
        RouteGroupConfig {
            id: id.into(),
            name: "快速模型".into(),
            enabled: true,
            strategy: RouteGroupStrategy::Order,
            candidates: candidates.iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn model_id_uses_group_prefix() {
        let g = group("fast", &["a/m1"]);
        assert_eq!(g.model_id(), "group/fast");
        assert!(g.matches_model("group/fast"));
        assert!(!g.matches_model("fast"));
        assert!(!g.matches_model("group/other"));
    }

    #[test]
    fn validation_accepts_qualified_candidates_and_rejects_bad_shapes() {
        assert!(group("fast", &["a/m1", "b/vendor/m2", "c/alias"]).validate().is_ok());

        let mut bad_id = group("Fast", &["a/m1"]);
        assert!(bad_id.validate().unwrap_err().contains("ID"));
        bad_id.id = "fast".into();
        assert!(bad_id.validate().is_ok());

        let mut no_name = group("fast", &["a/m1"]);
        no_name.name = " ".into();
        assert!(no_name.validate().unwrap_err().contains("名称"));

        let mut empty = group("fast", &[]);
        assert!(empty.validate().unwrap_err().contains("候选"));

        let mut no_slash = group("fast", &["m1"]);
        assert!(no_slash.validate().unwrap_err().contains("格式无效"));

        let mut duplicate = group("fast", &["a/m1", "a/m1"]);
        assert!(duplicate.validate().unwrap_err().contains("重复"));

        let mut too_many: Vec<String> = (0..33).map(|i| format!("a/m{i}")).collect();
        let mut big = group("fast", &[]);
        big.candidates = std::mem::take(&mut too_many);
        assert!(big.validate().unwrap_err().contains("最多支持 32"));
    }

    #[test]
    fn strategy_serializes_camel_case_and_defaults_to_order() {
        let parsed: RouteGroupConfig = serde_json::from_str(r#"{"id":"fast"}"#).unwrap();
        assert!(parsed.enabled);
        assert_eq!(parsed.strategy, RouteGroupStrategy::Order);
        assert_eq!(
            serde_json::to_value(RouteGroupStrategy::RoundRobin).unwrap(),
            serde_json::json!("roundRobin")
        );
    }

    #[test]
    fn normalized_trims_and_drops_empty_candidates() {
        let g = RouteGroupConfig {
            id: " fast ".into(),
            name: " 快速 ".into(),
            enabled: false,
            strategy: RouteGroupStrategy::RoundRobin,
            candidates: vec![" a/m1 ".into(), "  ".into(), "b/m2".into()],
        }
        .normalized();
        assert_eq!(g.id, "fast");
        assert_eq!(g.name, "快速");
        assert_eq!(g.candidates, vec!["a/m1", "b/m2"]);
    }
}
