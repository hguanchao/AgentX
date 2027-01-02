//! 路由诊断 API：返回最近请求的路由尝试记录。

use axum::extract::State;
use axum::Json;

use crate::route_trace::RouteTrace;
use crate::AppState;

pub(super) async fn list_route_traces(State(state): State<AppState>) -> Json<Vec<RouteTrace>> {
    Json(state.route_traces_snapshot())
}
