use axum::Router;
use axum::extract::{Path, Query, State};
use axum::http::HeaderMap;
use axum::middleware::{Next, from_fn_with_state};
use axum::routing::{get, post};
use tower_http::cors::CorsLayer;

use crate::graphql::{graphql_handler, graphql_playground};
use crate::handlers::{
    CompletionQuery, PostsQuery, completion_for_provider, home, metrics, ping, post_for_provider,
    posts_for_provider, swagger_json, swagger_ui,
};
use crate::middleware::{prometheus_middleware, require_api_key};
use crate::providers::ProviderKind;
use crate::proxy::{MediaQuery, proxy_media_for_provider};
use crate::state::AppState;

pub fn build_router(state: AppState) -> Router {
    let mut protected_api = Router::new();

    for provider in ProviderKind::ALL {
        let slug = provider.slug();
        protected_api = protected_api
            .route(
                &format!("/{slug}/posts"),
                get(
                    move |st: State<AppState>, h: HeaderMap, q: Query<PostsQuery>| async move {
                        posts_for_provider(provider, st, h, q).await
                    },
                ),
            )
            .route(
                &format!("/{slug}/post/{{id}}"),
                get(
                    move |st: State<AppState>, h: HeaderMap, id: Path<String>| async move {
                        post_for_provider(provider, st, h, id).await
                    },
                ),
            )
            .route(
                &format!("/{slug}/query_completion"),
                get(
                    move |st: State<AppState>, q: Query<CompletionQuery>| async move {
                        completion_for_provider(provider, st, q).await
                    },
                ),
            );
    }

    if state.cfg.enable_graphql {
        protected_api = protected_api.route("/graphql", post(graphql_handler));
    }

    let protected_api = protected_api.layer(from_fn_with_state(state.clone(), require_api_key));

    let mut public_media = Router::new();
    for provider in ProviderKind::ALL {
        let slug = provider.slug();
        public_media = public_media.route(
            &format!("/api/{slug}/media"),
            get(
                move |st: State<AppState>, h: HeaderMap, q: Query<MediaQuery>| async move {
                    proxy_media_for_provider(provider, st, h, q).await
                },
            ),
        );
    }

    let mut app = Router::new()
        .route("/", get(home))
        .route("/ping", get(ping))
        .route("/metrics", get(metrics))
        .route("/swagger", get(swagger_ui))
        .route("/swagger/", get(swagger_ui))
        .route("/swagger/doc.json", get(swagger_json))
        .merge(public_media)
        .nest("/api", protected_api);

    if state.cfg.enable_graphql {
        app = app.route("/graphql", get(graphql_playground));
    }

    let app = app
        .layer(from_fn_with_state(state.clone(), prometheus_middleware))
        .layer(CorsLayer::permissive())
        .with_state(state.clone());

    if state.cfg.enable_logs {
        app.layer(from_fn_with_state(state, log_requests))
    } else {
        app
    }
}

async fn log_requests(
    State(_state): State<AppState>,
    req: axum::extract::Request,
    next: Next,
) -> axum::response::Response {
    let method = req.method().clone();
    let uri = req.uri().clone();
    let start = std::time::Instant::now();
    let resp = next.run(req).await;
    tracing::info!(
        "{} {} -> {} ({:?})",
        method,
        uri,
        resp.status().as_u16(),
        start.elapsed()
    );
    resp
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::time::Duration;
    use tokio::net::TcpListener;

    fn test_config() -> Config {
        Config {
            host: "127.0.0.1".to_owned(),
            port: 0,
            resolver_url: String::new(),
            user_agent: "matoi-test/1.0".to_owned(),
            enable_logs: false,
            enable_graphql: true,
            api_key: "test-key-secret".to_owned(),
            redis_url: "redis://127.0.0.1:63999".to_owned(), // dummy URL for offline router test
            redis_expire_cache: Duration::from_secs(60),
            post_rest_return_limit: 100,
            flaresolverr_url: String::new(),
            e621_api_id: String::new(),
            e621_api_key: String::new(),
            e926_api_id: String::new(),
            e926_api_key: String::new(),
            furbooru_api_key: String::new(),
            derpibooru_api_key: String::new(),
            danbooru_api_id: String::new(),
            danbooru_api_key: String::new(),
            gelbooru_api_key: String::new(),
            gelbooru_user_id: String::new(),
            rule34_api_id: String::new(),
            rule34_api_key: String::new(),
            insecure_tls: false,
            malloc_trim: false,
            proxy_url: None,
            proxy_media: false,
            upstream_connect_timeout: Duration::from_secs(10),
            upstream_timeout: Duration::from_secs(30),
        }
    }

    #[tokio::test]
    async fn router_auth_metrics_swagger_and_ssrf_guards() {
        let state = AppState::new_for_test(test_config()).unwrap();
        let app = build_router(state);
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        // 1. /ping & /swagger & /graphql UI (unprotected)
        let ping_resp = client.get(format!("{base}/ping")).send().await.unwrap();
        assert_eq!(ping_resp.status(), reqwest::StatusCode::OK);

        let swag_resp = client.get(format!("{base}/swagger")).send().await.unwrap();
        assert_eq!(swag_resp.status(), reqwest::StatusCode::OK);

        let gql_ui = client.get(format!("{base}/graphql")).send().await.unwrap();
        assert_eq!(gql_ui.status(), reqwest::StatusCode::OK);

        // 2. Protected routes enforce API key
        let unauth = client
            .get(format!("{base}/api/danbooru/posts"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        // 3. Invalid media proxy SSRF URL blocked cleanly without auth
        let ssrf = client
            .get(format!(
                "{base}/api/danbooru/media?url=http%3A%2F%2F127.0.0.1%3A8080%2Fsecret"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(ssrf.status(), reqwest::StatusCode::BAD_REQUEST);

        // 4. Query completion requires tags parameter & post endpoint validates id
        let bad_qc = client
            .get(format!(
                "{base}/api/danbooru/query_completion?api_key=test-key-secret"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_qc.status(), reqwest::StatusCode::BAD_REQUEST);

        let bad_post_unauth = client
            .get(format!("{base}/api/danbooru/post/12707421"))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_post_unauth.status(), reqwest::StatusCode::UNAUTHORIZED);

        let bad_post_id = client
            .get(format!(
                "{base}/api/danbooru/post/invalid?api_key=test-key-secret"
            ))
            .send()
            .await
            .unwrap();
        assert_eq!(bad_post_id.status(), reqwest::StatusCode::BAD_REQUEST);

        // 5. /metrics exports Prometheus format with normalized route labels
        let metrics_resp = client
            .get(format!("{base}/metrics"))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
        assert!(metrics_resp.contains("http_requests_total"));
        assert!(metrics_resp.contains("route=\"/api/danbooru/posts\""));
        assert!(metrics_resp.contains("process_resident_set_size_bytes"));
        assert!(metrics_resp.contains("process_virtual_memory_bytes"));
        assert!(metrics_resp.contains("process_start_time_seconds"));
        assert!(metrics_resp.contains("process_uptime_seconds"));
        assert!(metrics_resp.contains("process_cpu_seconds_total"));
        assert!(metrics_resp.contains("system_total_memory_bytes"));
        assert!(metrics_resp.contains("tokio_worker_threads"));
        assert!(metrics_resp.contains("tokio_global_queue_depth"));
        assert!(metrics_resp.contains("eventloop_lag_seconds"));

        server.abort();
    }
}
