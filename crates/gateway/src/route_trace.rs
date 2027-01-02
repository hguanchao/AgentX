//! 最近请求的路由尝试记录：展示一次请求尝试过哪些上游、各自结果与耗时。

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

pub(crate) const MAX_TRACES: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RouteAttempt {
    pub provider_id: String,
    pub provider_name: String,
    /// 发往上游的模型名。
    pub model: String,
    pub protocol: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub latency_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RouteTrace {
    pub id: String,
    pub timestamp_ms: i64,
    pub requested_model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<String>,
    pub inbound_protocol: String,
    pub stream: bool,
    pub attempts: Vec<RouteAttempt>,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    pub total_ms: u64,
}

#[derive(Default)]
pub(crate) struct RouteTraceStore {
    traces: VecDeque<RouteTrace>,
}

impl RouteTraceStore {
    pub(crate) fn push(&mut self, trace: RouteTrace) {
        self.traces.push_front(trace);
        while self.traces.len() > MAX_TRACES {
            self.traces.pop_back();
        }
    }

    pub(crate) fn list(&self) -> Vec<RouteTrace> {
        self.traces.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn trace(id: &str) -> RouteTrace {
        RouteTrace {
            id: id.into(),
            timestamp_ms: 1,
            requested_model: "a/m".into(),
            agent: None,
            inbound_protocol: "openai".into(),
            stream: false,
            attempts: vec![],
            ok: true,
            status: Some(200),
            error: None,
            total_ms: 10,
        }
    }

    #[test]
    fn store_keeps_newest_traces_bounded() {
        let mut store = RouteTraceStore::default();
        for index in 0..(MAX_TRACES + 5) {
            store.push(trace(&format!("t-{index}")));
        }
        let list = store.list();
        assert_eq!(list.len(), MAX_TRACES);
        assert_eq!(list.first().unwrap().id, format!("t-{}", MAX_TRACES + 4));
        assert_eq!(list.last().unwrap().id, "t-5");
    }
}
