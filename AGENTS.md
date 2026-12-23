# AGENTS.md

## Project Overview

Unified REST + GraphQL API gateway for booru imageboards.
Stack: Rust (2024 Edition), Axum 0.8 + Tokio, Reqwest (singleton pool + streaming proxy), Redis (`deadpool-redis`, fail-fast startup `PING` + keepalive), GraphQL (`async-graphql`), static Swagger UI (`docs/swagger.json`).

## Locked Decisions

- **Framework**: Axum 0.8 + Tokio + Tower (`tower-http` CORS/trace)
- **HTTP & Media Proxy**: One singleton `reqwest::Client` in `Arc<AppState>` + `Body::from_stream` chunked streaming (no full-body RAM buffering)
- **Cache**: `deadpool-redis` (fail-fast startup `PING` check + 12h keepalive)
- **GraphQL**: `async-graphql` + `async-graphql-axum` with depth/complexity bounds sharing exact service helpers with REST
- **HTML Scraping**: `scraper` with static `LazyLock<Option<Selector>>` and guarded pre-parse HTML slicing
- **Docs**: Static `docs/swagger.json` served at `/swagger`; `cargo docs-gen` (`src/bin/docs_gen.rs`) builds `docs/index.html` for GitHub Pages
- **Cargo Aliases**: `.cargo/config.toml` (`cargo run`, `cargo docs-gen`, `cargo chore-release`, `cargo lint`, `cargo fmt-check`, `cargo prod`, `cargo ver`)
- **CI/CD**: GitHub Actions (fmt/clippy/test, Auto-Release, Docker GHCR Push)
- **Container**: Multi-stage `rust:slim-bookworm` -> `debian:bookworm-slim` build (native Tokio/glibc defaults; tuning strictly opt-in)

## Project Structure

```
.
├── Cargo.toml
├── Cargo.lock
├── .cargo/
│   └── config.toml             # Cargo aliases (dev, prod, lint, fmt-check, docs-gen, chore-release, ver)
├── Dockerfile                  # Multi-stage Debian Bookworm container build
├── .dockerignore
├── .env.schema
├── docs/
│   └── swagger.json            # OpenAPI specification served at /swagger
├── services/                   # Sidecar images (flaresolverr + memapi, redis)
└── src/
    ├── main.rs                 # Entrypoint, CLI --version, graceful shutdown
    ├── bin/
    │   ├── chore_release.rs    # Bumps Cargo & Swagger versions (cargo chore-release)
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

### Anti-Slop & Lint Discipline
- **6+1 Crate-Root Lint Lock**: Enforce `#![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::undocumented_unsafe_blocks, clippy::indexing_slicing, clippy::string_slice, clippy::clone_on_ref_ptr))]` in `src/main.rs`, `src/bin/*.rs`, and `services/flaresolverr/memapi/src/main.rs` (no repetitive `#[allow(...)]` spam in `#[cfg(test)]`).
- **No Panic Workarounds**: Never bypass `unwrap_used`/`expect_used` using `Err(_) => panic!(...)` or `unreachable!(...)` inside `LazyLock` selectors or provider dispatchers — return `Option<Selector>` (`static_selector(...)` tested with `.is_some()`) or `Result<T, AppError>`.
- **Checked Indexing & Safe Slicing**: Never use unchecked indexing (`vec[i]`, `&s[start..end]`) on dynamic/parsed input (`clippy::indexing_slicing`, `clippy::string_slice`); use `.get(...)`, `.first()`, `.split_once()`, `.rsplit('/')`, or boundary-checked helpers.
- **Ownership & Zero-Churn**: Prefer borrowing (`&T`/`&str`) or move-consuming (`into_iter()`, `.remove(...)`) over `.clone()` loops; write `Arc::clone(&x)` for ref-counted handles; share static schemas/clients instead of rebuilding per request.
- **Typed Contracts**: Model known upstream/downstream payloads with explicit Serde structs/enums (`Option<T>`, `#[serde(untagged)]`) rather than `serde_json::Value` (reserve `Value` only for dynamic GraphQL `$variables`).
- **Strict `unsafe` & Async Safety**: Restrict `unsafe` to unavoidable FFI (`libc::malloc_trim`) with an explicit `// SAFETY:` invariant comment above every block. Never hold `std::sync::Mutex`/`RwLock` guards across `.await`, and offload blocking OS/FFI/trim work via `tokio::task::spawn_blocking`.
- **No Silent Error Swallowing**: Never discard `Result` via `let _ =` or `.ok()` unless intentionally best-effort and documented inline; redact `REDIS_URL`/`PROXY_URL` credentials with `sanitize_url_credentials` before logging via `tracing`.
- **Guarded DOM Pruning**: Slice HTML safely before building `scraper::Html`, drop `Html` before `.await`, and guard full-document fallback strictly with `if items.is_empty() && pruned.len() < html.len()`.

### General
- Always back claims with source code or observed tool output — no guessing.
- Must run `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, and `cargo build --release --locked --bin matoi` after changes (plus verify uncached live endpoints & `/metrics` RSS before claiming runtime numbers).
- Never leak private domains, proxy IPs, credentials, or `.env` values into tests, fixtures, docs, or commits (use `example.com` and `203.0.113.0/24`).
- Never hardcode host-specific allocator/Tokio throttles (`MALLOC_ARENA_MAX`, `MALLOC_MMAP_THRESHOLD_`, `TOKIO_WORKER_THREADS`, `MALLOC_TRIM`) in `Dockerfile` or `main.rs`; keep native defaults and expose tuning only as opt-in env flags.
- Dockerfile rule: never use dummy `echo "fn main() {}" > src/main.rs` layer-cache stubs before `COPY src ./src`.
- Use compact, trimmed inline real snippets in `#[cfg(test)]` — never commit raw `.html` fixture files or synthetic placeholders.

### Authentication & CORS
- Global `API_KEY` (`MATOI_API_KEY`) is required for `/api/*` via `?api_key=` or `Authorization: Bearer` (except `/api/*/media` which stays public).
- Global permissive CORS enabled via `tower_http::cors::CorsLayer`.

### Models & JSON Consistency
- Every provider list endpoint wraps posts as `{"success": true, "provider": "...", "count": N, "posts": [...]}` with `models::Post` (additive `artists`, `characters`, `copyrights`, `uploader` with `#[serde(default)]` alongside flat `tags`).
- Single-post detail (`GET /api/{provider}/post/{id}`) wraps `models::PostResponse` (`{"success": true, "provider": "...", "post": {...}}`, or HTTP **404** with `"post": null` when absent; **400** on invalid/non-positive ID).
- Query completion returns `{"success": true, "tags": [...]}` and is **never cached**.
- Empty list/completion results (`posts.is_empty()` or `tags.is_empty()`) return **HTTP 404** with `"success": false` and `[]` (never `null`).
