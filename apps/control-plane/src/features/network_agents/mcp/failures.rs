//! rmcp 自己回 500 时，原因只写在回答正文里：读请求体出错那一处不写日志，别的几处只往 rmcp
//! 自己的日志目标写一句，生产的日志过滤不放它。错误汇总因此只看得到一行 `POST /mcp → 500`，
//! 查不出是哪一步（agent-room-ops#155）。这里在 500 的回答上把正文里的原因记成一条 WARN：
//! `reason` 归到几种固定的说法（进错误汇总的指纹），`cause` 是正文原样截短（只进样例）。

use axum::{
    body::Body,
    extract::Request,
    http::StatusCode,
    middleware::Next,
    response::{IntoResponse, Response},
};

/// rmcp 500 的正文是一句英文；比这还长就不读了，照样把回答交出去。
const MAX_BODY_BYTES: usize = 4096;
const MAX_CAUSE_CHARS: usize = 200;

/// rmcp 3.9 `internal_error_response` 的几种 `context`，见 `transport/streamable_http_server/tower.rs`。
const RMCP_CONTEXTS: [&str; 12] = [
    "accept message",
    "check session",
    "close session",
    "create session",
    "create session id header",
    "create standalone stream",
    "create stream",
    "empty response",
    "get service",
    "get session",
    "restore session",
    "serialize json response",
];

pub(super) async fn log_internal_errors(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    if response.status() != StatusCode::INTERNAL_SERVER_ERROR {
        return response;
    }
    let (parts, body) = response.into_parts();
    let Ok(bytes) = axum::body::to_bytes(body, MAX_BODY_BYTES).await else {
        tracing::warn!(reason = "unreadable", "远程 MCP 回了 500，原因读不出来");
        return (parts.status, parts.headers).into_response();
    };
    let text = String::from_utf8_lossy(&bytes);
    let cause: String = text.chars().take(MAX_CAUSE_CHARS).collect();
    tracing::warn!(reason = %reason(&text), cause = %cause, "远程 MCP 回了 500");
    Response::from_parts(parts, Body::from(bytes))
}

/// 正文归成几种固定的说法：读请求体出错（多半是对方没发完就断开了），rmcp 认得的那几步，别的。
fn reason(text: &str) -> String {
    if text.starts_with("Failed to read request body") {
        return "request_body_unreadable".to_owned();
    }
    text.strip_prefix("Encounter an error when ")
        .and_then(|rest| rest.split_once(':'))
        .map(|(context, _)| context)
        .filter(|context| RMCP_CONTEXTS.contains(context))
        .map_or_else(|| "other".to_owned(), |context| context.replace(' ', "_"))
}

#[cfg(test)]
mod tests {
    use axum::{Router, http::Request as HttpRequest, middleware, routing::post};
    use tower::ServiceExt;

    use super::*;

    #[test]
    fn rmcp_bodies_are_sorted_into_a_few_fixed_reasons() {
        assert_eq!(
            reason("Failed to read request body: error reading a body from connection"),
            "request_body_unreadable"
        );
        assert_eq!(
            reason(
                "Encounter an error when empty response: no response message received from handler"
            ),
            "empty_response"
        );
        assert_eq!(
            reason("Encounter an error when serialize json response: key must be a string"),
            "serialize_json_response"
        );
        assert_eq!(
            reason("Encounter an error when something new: oops"),
            "other"
        );
        assert_eq!(reason("panicked"), "other");
    }

    async fn answer(status: StatusCode, body: &'static str) -> (StatusCode, String) {
        let app = Router::new()
            .route("/mcp", post(move || async move { (status, body) }))
            .layer(middleware::from_fn(log_internal_errors));
        let response = app
            .oneshot(HttpRequest::post("/mcp").body(Body::empty()).unwrap())
            .await
            .unwrap();
        let status = response.status();
        let bytes = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        (status, String::from_utf8(bytes.to_vec()).unwrap())
    }

    #[tokio::test]
    async fn the_answer_passes_through_unchanged() {
        assert_eq!(
            answer(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to read request body: reset"
            )
            .await,
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "Failed to read request body: reset".to_owned()
            )
        );
        assert_eq!(
            answer(StatusCode::OK, "ok").await,
            (StatusCode::OK, "ok".to_owned())
        );
    }
}
