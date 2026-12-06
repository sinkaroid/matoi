# AGENTS.md

## Project Overview

Unified REST + GraphQL API gateway for booru imageboards.
Stack: Rust (2024 Edition), Axum 0.8 + Tokio, Reqwest (singleton pool + streaming proxy), Redis (`deadpool-redis`, fail-fast startup `PING` + keepalive), GraphQL (`async-graphql`), static Swagger UI (`docs/swagger.json`).

## Locked Decisions

- **Framework**: Axum 0.8 + Tokio + Tower (`tower-http` CORS/trace)
- **HTTP & Media Proxy**: One singleton `reqwest::Client` in `Arc<AppState>` + `Body::from_stream` chunked streaming (no full-body RAM buffering)
- **Cache**: `deadpool-redis` (fail-fast startup `PING` check + 12h keepalive)
- **GraphQL**: `async-graphql` + `async-graphql-axum` with depth/complexity bounds sharing exact service helpers with REST
- **HTML Scraping**: `scraper` with static `LazyLock<Selector>` and guarded pre-parse HTML slicing
- **Docs**: Static `docs/swagger.json` served at `/swagger`; `cargo docs-gen` (`src/bin/docs_gen.rs`) builds `docs/index.html` for GitHub Pages
- **Cargo Aliases**: `.cargo/config.toml` (`cargo run`, `cargo docs-gen`, `cargo lint`, `cargo fmt-check`, `cargo prod`, `cargo ver`)
- **CI/CD**: GitHub Actions (fmt/clippy/test, Auto-Release, Docker GHCR Push)
- **Container**: Multi-stage `rust:slim-bookworm` -> `debian:bookworm-slim` build (native Tokio/glibc defaults; tuning strictly opt-in)

## Project Structure

```
.
├── Cargo.toml
├── Cargo.lock
├── .cargo/
│   └── config.toml             # Cargo aliases (dev, prod, lint, fmt-check, docs-gen, ver)
├── Dockerfile                  # Multi-stage Debian Bookworm container build
├── .dockerignore
├── .env.schema
├── docs/
│   └── swagger.json            # OpenAPI specification served at /swagger
├── services/                   # Third-party sidecar services (flaresolverr, redis)
└── src/
    ├── main.rs                 # Entrypoint, CLI --version, graceful shutdown
    ├── bin/
    │   └── docs_gen.rs         # Generates docs/index.html for GH Pages
    ├── config.rs               # Env loading & credential masking
    ├── error.rs                # Typed AppError -> JSON error envelope
    ├── models.rs               # Normalized Post + REST response wrappers
    ├── state.rs                # Shared AppState (singleton reqwest, cache, metrics)
    ├── cache.rs                # deadpool-redis fail-fast cache + keepalive
    ├── metrics.rs              # Zero-dep Prometheus exporter
    ├── middleware.rs           # API key auth & MatchedPath metrics middleware
    ├── proxy.rs                # Streaming media proxy with Range/Cache forwarding & SSRF guard
    ├── service.rs              # Shared post/completion & resolve_matoi_urls helpers
    ├── handlers.rs             # REST, system (/ & /ping & /metrics), and Swagger handlers
    ├── graphql.rs              # Unified GraphQL schema & GraphiQL playground
    ├── router.rs               # Route mapping and middleware wiring
    └── providers/              # Supported booru providers + inline real-world #[cfg(test)]
```

## Rules for Agents

### General
- Always back claims with source code or observed tool output — no guessing.
- Enforce `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used))]` in production paths.
- Must run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, and `cargo build --release --locked` after changes.
- Never leak private domains, proxy IPs, credentials, or `.env` values into tests, fixtures, docs, or commits (use `example.com` and `203.0.113.0/24`).
- Never hardcode host-specific allocator/Tokio throttles (`MALLOC_ARENA_MAX`, `MALLOC_MMAP_THRESHOLD_`, `TOKIO_WORKER_THREADS`, `MALLOC_TRIM`) in `Dockerfile` or `main.rs`; keep native defaults and expose tuning only as opt-in env flags.
- Use compact, trimmed inline real snippets in `#[cfg(test)]` — never commit raw `.html` fixture files or synthetic placeholders.

### Authentication & CORS
- Global `API_KEY` (`MATOI_API_KEY`) is required for `/api/*` via `?api_key=` or `Authorization: Bearer` (except `/api/*/media` which stays public).
- Global permissive CORS enabled via `tower_http::cors::CorsLayer`.

### Models & JSON Consistency
- Every provider endpoint wraps posts as `{"success": true, "provider": "...", "count": N, "posts": [...]}` with `models::Post`.
- Query completion returns `{"success": true, "tags": [...]}` and is **never cached**.
- Empty results (`posts.is_empty()` or `tags.is_empty()`) return **HTTP 404** with `"success": false` and `[]` (never `null`).
