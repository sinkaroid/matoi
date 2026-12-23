use std::sync::LazyLock;

use async_graphql::{Context, EmptyMutation, EmptySubscription, Object, Schema};
use axum::Json;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use serde::Deserialize;

use crate::error::AppError;
use crate::models::Post;
use crate::providers::ProviderKind;
use crate::service::{
    get_post, get_posts, get_query_completion, normalize_limit, resolve_base_url,
};
use crate::state::AppState;

pub type MatoiSchema = Schema<QueryRoot, EmptyMutation, EmptySubscription>;

struct BaseUrl(String);

pub struct QueryRoot;

#[derive(Clone, Copy)]
struct ProviderNode(ProviderKind);

fn base_url_from_ctx<'a>(ctx: &'a Context<'_>) -> &'a str {
    ctx.data_opt::<BaseUrl>()
        .map(|b| b.0.as_str())
        .unwrap_or("")
}

#[Object]
impl ProviderNode {
    async fn posts(
        &self,
        ctx: &Context<'_>,
        tags: Option<String>,
        limit: Option<i32>,
        page: Option<i32>,
        shuffle: Option<bool>,
    ) -> async_graphql::Result<Vec<Post>> {
        let state = ctx.data::<AppState>()?;
        let base_url = base_url_from_ctx(ctx);

        let raw_limit = limit.and_then(|l| usize::try_from(l).ok());
        let effective_limit = normalize_limit(&state.cfg, raw_limit);
        let effective_page = page
            .and_then(|p| usize::try_from(p).ok())
            .filter(|&p| p > 0)
            .unwrap_or(1);

        let posts = get_posts(
            state,
            self.0,
            tags.as_deref().unwrap_or(""),
            effective_limit,
            effective_page,
            shuffle.unwrap_or(false),
            base_url,
        )
        .await
        .map_err(|e| async_graphql::Error::new(e.to_string()))?;

        Ok(posts)
    }

    async fn post(&self, ctx: &Context<'_>, id: i64) -> async_graphql::Result<Option<Post>> {
        if id <= 0 {
            return Err(async_graphql::Error::new("Invalid post id"));
        }
        let state = ctx.data::<AppState>()?;
        let base_url = base_url_from_ctx(ctx);

        get_post(state, self.0, id, base_url)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))
    }

    async fn completion(
        &self,
        ctx: &Context<'_>,
        tags: String,
    ) -> async_graphql::Result<Vec<String>> {
        if tags.is_empty() {
            return Ok(Vec::new());
        }
        let state = ctx.data::<AppState>()?;
        let res = get_query_completion(state, self.0, &tags)
            .await
            .map_err(|e| async_graphql::Error::new(e.to_string()))?;
        Ok(res)
    }
}

#[Object(rename_fields = "snake_case")]
impl QueryRoot {
    async fn danbooru(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Danbooru)
    }
    async fn gelbooru(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Gelbooru)
    }
    #[graphql(name = "rule34")]
    async fn rule34(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Rule34)
    }
    async fn tbib(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Tbib)
    }
    async fn xbooru(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Xbooru)
    }
    async fn hypnohub(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Hypnohub)
    }
    async fn safebooru(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Safebooru)
    }
    async fn yandere(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Yandere)
    }
    async fn konachan_com(&self) -> ProviderNode {
        ProviderNode(ProviderKind::KonachanCom)
    }
    async fn konachan_net(&self) -> ProviderNode {
        ProviderNode(ProviderKind::KonachanNet)
    }
    #[graphql(name = "e621")]
    async fn e621(&self) -> ProviderNode {
        ProviderNode(ProviderKind::E621)
    }
    #[graphql(name = "e926")]
    async fn e926(&self) -> ProviderNode {
        ProviderNode(ProviderKind::E926)
    }
    async fn furbooru(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Furbooru)
    }
    async fn derpibooru(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Derpibooru)
    }
    async fn realbooru(&self) -> ProviderNode {
        ProviderNode(ProviderKind::Realbooru)
    }
}

static GRAPHQL_SCHEMA: LazyLock<MatoiSchema> = LazyLock::new(|| {
    Schema::build(QueryRoot, EmptyMutation, EmptySubscription)
        .limit_depth(8)
        .limit_complexity(128)
        .finish()
});

pub fn schema() -> &'static MatoiSchema {
    &GRAPHQL_SCHEMA
}

#[derive(Deserialize)]
pub struct GraphqlPayload {
    pub query: String,
    #[serde(default)]
    pub operation_name: Option<String>,
    #[serde(default)]
    pub variables: Option<serde_json::Value>,
}

pub async fn graphql_handler(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(payload): Json<GraphqlPayload>,
) -> Result<Response, AppError> {
    if payload.query.trim().is_empty() {
        return Err(AppError::BadRequest("Missing GraphQL query".to_owned()));
    }

    let base_url = resolve_base_url(&state.cfg, &headers);

    let mut req = async_graphql::Request::new(payload.query)
        .data(state)
        .data(BaseUrl(base_url));
    if let Some(op) = payload.operation_name {
        req = req.operation_name(op);
    }
    if let Some(vars) = payload.variables
        && let Ok(parsed_vars) = serde_json::from_value::<async_graphql::Variables>(vars)
    {
        req = req.variables(parsed_vars);
    }

    let resp = schema().execute(req).await;
    let status = if resp.errors.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::BAD_REQUEST
    };

    Ok((status, Json(resp)).into_response())
}

pub async fn graphql_playground() -> Html<&'static str> {
    Html(
        r#"<!DOCTYPE html>
<html>
<head>
  <meta charset="utf-8" />
  <meta name="viewport" content="width=device-width, initial-scale=1.0">
  <title>Matoi GraphiQL</title>
  <style>
    body { height: 100vh; margin: 0; width: 100%; display: flex; flex-direction: column; overflow: hidden; font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, Helvetica, Arial, sans-serif; background-color: #fafafa; }
    #matoi-settings { padding: 16px 24px; background: #ffffff; border-bottom: 1px solid #eaeaea; display: flex; flex-wrap: wrap; gap: 12px; align-items: center; box-shadow: 0 1px 3px rgba(0,0,0,0.04); }
    #matoi-settings strong { font-size: 15px; color: #333; margin-right: 8px; }
    #matoi-settings input { padding: 8px 12px; border: 1px solid #e1e4e8; border-radius: 6px; font-size: 14px; outline: none; background-color: #f6f8fa; }
    #matoi-settings button { padding: 8px 16px; background: #2ea44f; color: white; border: 1px solid rgba(27, 31, 35, 0.15); border-radius: 6px; cursor: pointer; font-size: 14px; font-weight: 500; }
    #graphiql { flex: 1; }
  </style>
  <script src="https://unpkg.com/react@17/umd/react.production.min.js"></script>
  <script src="https://unpkg.com/react-dom@17/umd/react-dom.production.min.js"></script>
  <link rel="stylesheet" href="https://unpkg.com/graphiql/graphiql.min.css" />
</head>
<body>
  <div id="matoi-settings">
    <strong>Matoi Auth Settings</strong>
    <input type="text" id="api-key-input" placeholder="Enter MATOI_API_KEY" />
    <button onclick="saveApiKey()">Save &amp; Apply Key</button>
  </div>
  <div id="graphiql">Loading GraphiQL...</div>
  <script src="https://unpkg.com/graphiql/graphiql.min.js"></script>
  <script>
    const keyInput = document.getElementById('api-key-input');
    keyInput.value = localStorage.getItem('matoi_api_key') || '';
    function saveApiKey() { localStorage.setItem('matoi_api_key', keyInput.value); }
    function fetcher(graphQLParams) {
      const apiKey = localStorage.getItem('matoi_api_key') || '';
      const headers = { 'Accept': 'application/json', 'Content-Type': 'application/json' };
      if (apiKey) headers['Authorization'] = 'Bearer ' + apiKey;
      return fetch('/api/graphql', { method: 'post', headers, body: JSON.stringify(graphQLParams) }).then(r => r.json());
    }
    ReactDOM.render(React.createElement(GraphiQL, { fetcher }), document.getElementById('graphiql'));
  </script>
</body>
</html>"#,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_preserves_exact_provider_and_post_field_names() {
        let sdl = schema().sdl();

        for field in [
            "danbooru:",
            "gelbooru:",
            "rule34:",
            "tbib:",
            "xbooru:",
            "hypnohub:",
            "safebooru:",
            "yandere:",
            "konachan_com:",
            "konachan_net:",
            "e621:",
            "e926:",
            "furbooru:",
            "derpibooru:",
            "realbooru:",
            "matoi_file_url:",
            "artists:",
            "characters:",
            "copyrights:",
            "uploader:",
            "post(id:",
        ] {
            assert!(sdl.contains(field), "missing GraphQL field {field} in SDL");
        }
        assert!(!sdl.contains("rule_34:"));
        assert!(!sdl.contains("e_621:"));
        assert!(!sdl.contains("e_926:"));
    }
}
