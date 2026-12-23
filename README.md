# matoi

Unified REST + GraphQL API gateway for booru imageboards

<a href="https://github.com/sinkaroid/matoi/actions/workflows/playground.yml"><img src="https://github.com/sinkaroid/matoi/actions/workflows/playground.yml/badge.svg"></a>
<a href="https://qlty.sh/gh/sinkaroid/projects/matoi"><img src="https://qlty.sh/gh/sinkaroid/projects/matoi/maintainability.svg" alt="Maintainability" /></a>

<a href="https://sinkaroid.github.io/matoi"><img align="right" src="resources/project/images/matoi-s.webp" width="300"></a>

- [matoi](#)
  - [The problem](#the-problem)
  - [The solution](#the-solution)
  - [Features & capabilities](#features)
  - [Supported providers](#supported-providers)
  - [Prerequisites + Installation](#prerequisites)
    - [Docker](#docker)
    - [Manual](#manual)
    - [Configuration](#configuration)
  - [REST & GraphQL API reference](#api-reference)
    - [Query completion](#query-completion)
    - [Posts](#posts)
    - [Media proxy](#media-proxy)
    - [GraphQL schema & playground](#graphql)
    - [Response format](#response-format)
    - [Error handling](#error-handling)
  - [API key authentication & caching](#authentication)
  - [Upstream proxy & FlareSolverr bypass](#proxy--flaresolverr)
  - [Tests](#tests)
  - [Microservices](#microservices)

---

## The problem

Many users consume booru imageboards as a source of data when building applications. However, each imageboard has its own API format, authentication requirements, and response structure — Danbooru speaks JSON, Gelbooru speaks XML, Rule34 has its own quirks, and none of them agree on field names.

Users end up writing adapter after adapter, maintaining boilerplate for every booru variant. It's exhausting, error-prone, and a massive time sink.

## The solution

Matoi acts as a unified REST and GraphQL gateway across all supported booru providers. Change the provider name in the URL and get the exact same JSON schema back:

```json
{
  "success": true,
  "provider": "...",
  "count": 100,
  "posts": [
    {
      "id": 0,
      "directory": "...",
      "file_url": "...",
      "preview_url": "...",
      "sample_url": "...",
      "matoi_file_url": "...",
      "matoi_preview_url": "...",
      "matoi_sample_url": "...",
      "rating": "...",
      "score": 0,
      "source": "...",
      "image": "...",
      "tags": ["..."],
      "artists": ["..."],
      "characters": ["..."],
      "copyrights": ["..."],
      "uploader": "...",
      "link": "..."
    }
  ]
}
```

## Features

- Consistent, normalized JSON output across all supported booru providers (including `artists`, `characters`, `copyrights`, `uploader`, and flat `tags`).
- Dual REST and GraphQL interfaces sharing the same cache and responses (`/posts`, `/post/{id}`, `query_completion`, and GraphQL `posts` / `post` / `completion`).
- Built-in media proxy (`/api/{provider}/media`) to bypass upstream hotlink blocks and CORS issues.
- Tag autocomplete (`query_completion`) powered by official endpoints or [eiyuu](https://www.npmjs.com/package/eiyuu)-style scraping.
- Result shuffling via `?shuffle=1` or `?random=true` across all providers.
- Persistent Redis caching with configurable TTL.
- Optional API key authentication (`?api_key=` or `Authorization: Bearer`) on `/api/*` routes.
- Optional upstream proxy (`HTTP` / `HTTPS` / `SOCKS5` / `SOCKS5H`) and FlareSolverr bypass.
- Interactive Swagger docs at `/swagger` and GraphiQL playground at `/graphql`.

## Supported providers

| #   | Provider       | Base endpoint        | Credentials  | Query Completion |
| --- | -------------- | -------------------- | ------------ | ---------------- |
| 1   | `danbooru`     | `danbooru.donmai.us` | **Required** | `tags.json`      |
| 2   | `derpibooru`   | `derpibooru.org`     | **Required** | `tags.json`      |
| 3   | `e621`         | `e621.net`           | **Required** | `tags.json`      |
| 4   | `e926`         | `e926.net`           | **Required** | `tags.json`      |
| 5   | `furbooru`     | `furbooru.org`       | **Required** | `tags.json`      |
| 6   | `gelbooru`     | `gelbooru.com`       | **Required** | Eiyuu scrape     |
| 7   | `hypnohub`     | `hypnohub.net`       | Optional     | Eiyuu scrape     |
| 8   | `konachan_com` | `konachan.com`       | Optional     | Eiyuu scrape     |
| 9   | `konachan_net` | `konachan.net`       | Optional     | Eiyuu scrape     |
| 10  | `realbooru`    | `realbooru.com`      | Optional     | Eiyuu scrape     |
| 11  | `rule34`       | `rule34.xxx`         | Optional     | Autocomplete API |
| 12  | `safebooru`    | `safebooru.org`      | Optional     | Eiyuu scrape     |
| 13  | `tbib`         | `tbib.org`           | Optional     | Eiyuu scrape     |
| 14  | `xbooru`       | `xbooru.com`         | Optional     | Eiyuu scrape     |
| 15  | `yandere`      | `yande.re`           | Optional     | Eiyuu scrape     |

## Prerequisites

<table>
  <td><b>NOTE:</b> Rust 1.98.0 or higher / or simply just use Docker or Podman</td>
</table>

To handle requests, you also need [Redis](https://redis.io/) for persistent caching (`MATOI_REDIS_URL` is verified on startup):

- You can use `docker pull ghcr.io/sinkaroid/matoi-redis:latest` for full control.
- For small usage or testing, you can get a free instance from [redis.io/try-free](https://redis.io/try-free/).

## Installation

Rename [`.env.schema`](./.env.schema) to `.env` and fill the values with your own:

```env
# Enable or disable the GraphQL endpoint (/api/graphql). Set to true to enable.
MATOI_GRAPHQL=true

# Bind address (default 0.0.0.0; set 127.0.0.1 for local-only development).
MATOI_HOST=0.0.0.0

# The port on which the matoi server will run.
MATOI_PORT=3000

# Connection string for the Redis cache server (e.g., redis://user:pass@host:port).
# Required at startup (fails fast if unreachable).
MATOI_REDIS_URL=

# Cache expiration time (Time to Live) in minutes for cache entries.
MATOI_REDIS_EXPIRE_CACHE=5

# The base URL used by the media proxy to build absolute URLs. Leave empty to auto-detect from the request.
MATOI_RESOLVER_URL=

# Custom User-Agent header sent to upstream imageboard APIs to identify this application.
MATOI_USER_AGENT="yourCustomApp/version Rust/1.98.0"

# Enable or disable request logging in the console.
MATOI_ENABLE_LOGS=true

# Global API Key required to access protected Matoi endpoints (passed via ?api_key= or Authorization: Bearer).
MATOI_API_KEY=matoi

# The maximum number of posts returned per page across all provider REST endpoints (except Realbooru).
MATOI_POST_REST_RETURN_LIMIT=100

# FlareSolverr URL used to bypass Cloudflare protection for blocked providers
# https://github.com/sinkaroid/matoi/pkgs/container/matoi-flaresolverr
# Set to http://localhost:8191/v1 if running locally, or your VPS URL.
MATOI_FLARESOLVERR_URL=

# Optional TLS bypass for upstream boorus with invalid/expired certificates (default false).
MATOI_INSECURE_TLS=false

# Optional upstream proxy URL (supports http://, https://, socks5://, socks5h://).
# Loopback and MATOI_FLARESOLVERR_URL host automatically bypass the proxy.
# PROXY_URL=http://user:pass@proxy.example.com:45050
# Optional: route /api/*/media through PROXY_URL first (default false = direct-first with proxy fallback).
# PROXY_MEDIA=false
# UPSTREAM_CONNECT_TIMEOUT_SECS=10
# UPSTREAM_TIMEOUT_SECS=30

# Optional Linux glibc heap trimming (offloaded to spawn_blocking every 60s; default false).
# Recommended only as opt-in deploy-time tuning in tight-RSS containers:
# MALLOC_TRIM=false
# MALLOC_ARENA_MAX=2
# MALLOC_MMAP_THRESHOLD_=131072
# TOKIO_WORKER_THREADS=2

# ==========================================
# Provider API Keys & Authentication
# ==========================================

# Rule34 user ID for authentication (optional, increases rate limits).
RULE34_API_ID=SOME_NICE_ID
# Rule34 API key for authentication (optional, increases rate limits).
RULE34_API_KEY=SOME_NICE_KEY_XXX

# Danbooru username/login for authentication.
DANBOORU_API_ID=SOME_NICE_ID
# Danbooru API key. Required to access certain content and bypass strict limits.
DANBOORU_API_KEY=SOME_NICE_KEY_XXX

# Gelbooru user ID for authentication.
GELBOORU_API_ID=SOME_NICE_ID
# Gelbooru API key to increase rate limits.
GELBOORU_API_KEY=SOME_NICE_KEY_XXX

# E621 username for authentication.
E621_API_ID=SOME_NICE_ID
# E621 API key. E621 strictly limits unauthenticated requests.
E621_API_KEY=SOME_NICE_KEY_XXX

# E926 username for authentication.
E926_API_ID=SOME_NICE_ID
# E926 API key. E926 strictly limits unauthenticated requests.
E926_API_KEY=SOME_NICE_KEY_XXX

# Furbooru API key for authentication and bypassing limits.
FURBOORU_API_KEY=SOME_NICE_KEY_XXX

# Derpibooru API key for authentication and bypassing limits.
DERPIBOORU_API_KEY=SOME_NICE_KEY_XXX
```

### Docker

```bash
docker run -d \
  --name=matoi \
  --restart unless-stopped \
  -p 3000:3000 \
  --env-file .env \
  ghcr.io/sinkaroid/matoi:latest
```

> [!IMPORTANT]
> Optional low-memory tuning flags (`TOKIO_WORKER_THREADS`, `MALLOC_ARENA_MAX`, `MALLOC_MMAP_THRESHOLD_`, `MALLOC_TRIM`) are omitted by default so Tokio and glibc keep native defaults (see [`.env.schema`](./.env.schema)).

#### Redis (Docker or Podman)

```bash
docker run -d \
  --name=matoi-redis \
  --restart unless-stopped \
  -p 6379:6379 \
  ghcr.io/sinkaroid/matoi-redis:latest
```

Connect using the default password configured in [`services/redis/`](./services/redis):

```env
MATOI_REDIS_URL=redis://default:matoi@localhost:6379
```

### Manual

```sh
## clone
git clone https://github.com/sinkaroid/matoi.git
cd matoi

## dev
cargo dev

## prod
cargo prod
```

### Configuration

See [`.env.schema`](./.env.schema) for every available environment variable, including provider credentials (`DANBOORU_API_ID`/`KEY`, `GELBOORU_API_ID`/`KEY`, `RULE34_API_ID`/`KEY`, `E621_API_ID`/`KEY`, `E926_API_ID`/`KEY`, `FURBOORU_API_KEY`, `DERPIBOORU_API_KEY`) and upstream timeout settings.

## API reference

Interactive OpenAPI docs are available at `/swagger` (and hosted at https://sinkaroid.github.io/matoi).

- `/` — status & runtime info
- `/ping` — health check
- `/swagger` — Swagger UI (`docs/swagger.json`)
- `/graphql` — GraphiQL playground (when `MATOI_GRAPHQL=true`)

### Query completion

> [!IMPORTANT]
>
> Providers without a native tag completion API use an Eiyuu-style web scraping approach, ported from [@sinkaroid/eiyuu](https://npmjs.com/package/eiyuu). Returns live tag autocomplete suggestions matching a partial `tags` prefix across any of the supported providers. Results are always fetched live (never cached) so suggestions stay fresh — returns `400` if `tags` is empty/missing and `404` when no matches exist.

```
GET /api/{provider}/query_completion?tags=jeanne
```

Example response (`200 OK`):

```json
{
  "success": true,
  "tags": ["jeanne_d'arc_(fate)", "jeanne_(fate)", "jeanne_(fate/apocrypha)"]
}
```

### Posts

```
GET /api/{provider}/posts?tags=&limit=&page=&shuffle=0
```

| Param     | Type   | Default | Description                   |
| --------- | ------ | ------- | ----------------------------- |
| `tags`    | string | `""`    | Space-separated tag query     |
| `limit`   | int    | `100`   | Results per page              |
| `page`    | int    | `1`     | Page number                   |
| `shuffle` | int    | `0`     | Set to `1` to randomize order |

Example:

```
http://localhost:3000/api/danbooru/posts?api_key=matoi&tags=yuri&limit=10&page=1
```

### Single post

Fetches a single post by numeric ID with categorized tag fields (`artists`, `characters`, `copyrights`) and `uploader`. Cached in Redis under `{provider}:post:{id}`.

```
GET /api/{provider}/post/{id}
```

| Param | Type | Required | Description |
| --- | --- | --- | --- |
| `id` | int | Yes | Positive numeric post ID (`400` if invalid/non-positive) |

Example:

```
http://localhost:3000/api/rule34/post/18495197?api_key=matoi
```

**Success (`200 OK`):**

```json
{
  "success": true,
  "provider": "rule34",
  "post": {
    "id": 18495197,
    "tags": ["..."],
    "artists": ["valenthania"],
    "characters": ["aether_(genshin_impact)", "tsaritsa_(genshin_impact)"],
    "copyrights": ["genshin_impact", "hoyoverse", "mihoyo"],
    "uploader": "bot",
    "...": "..."
  }
}
```

**Not found (`404 Not Found`):**

```json
{
  "success": false,
  "provider": "rule34",
  "post": null
}
```

> [!NOTE]
> Categorized tags (`artists`, `characters`, `copyrights`) and `uploader` populate automatically in `/posts` where the upstream provides them with zero extra requests:
> - **Danbooru**: `tag_string_artist`, `tag_string_character`, `tag_string_copyright` (`uploader: ""` because upstream post JSON only exposes numeric `uploader_id`).
> - **Moebooru (`yandere`, `konachan_com`, `konachan_net`)**: `api_version=2&include_tags=1` returns both tag categories and `author` (`uploader`) in one request.
> - **Philomena (`derpibooru`, `furbooru`)**: extracts `artist:` tags into `artists` plus `uploader` (null-tolerant).
> - **Gelbooru / Rule34 / XML Booru / E621 / E926 / Realbooru**: `/posts` keeps flat `tags` fast (`owner` -> `uploader` on Gelbooru/Rule34; `uploader_name` -> `uploader` on E621/E926), while `/api/{provider}/post/{id}` resolves full categories via detail HTML (with FlareSolverr fallback on WAF-guarded hosts, `e6xx` HTML `data-category`, or bounded Redis-cached DAPI `s=tag` lookup for Rule34/Gelbooru).

### Media proxy

Streams images and video from upstream CDNs with hotlink bypass (`Referer` headers) and `Range` support (`206 Partial Content`). Pass `&download=1` for `Content-Disposition: attachment`. Media routes are public so `matoi_*_url` links work directly in browsers and `<img>` tags without passing an API key.

```
GET /api/{provider}/media?url=&download=1
```

### GraphQL

GraphQL is enabled when `MATOI_GRAPHQL=true`:

1. **GraphiQL Playground**: open `http://localhost:3000/graphql` in your browser.
2. **Query endpoint**: send `POST` requests to `http://localhost:3000/api/graphql` with `Authorization: Bearer <MATOI_API_KEY>`.

```bash
curl -X POST http://localhost:3000/api/graphql \
  -H "Authorization: Bearer matoi" \
  -H "Content-Type: application/json" \
  -d "{\"query\": \"{ danbooru { posts(tags: \\\"yuri\\\", limit: 5) { id file_url matoi_file_url rating tags } completion(tags: \\\"yuri\\\") } }\"}"
```

```graphql
query {
  danbooru {
    posts(tags: "yuri", limit: 5) {
      id
      file_url
      matoi_file_url
      rating
      tags
      artists
      characters
      copyrights
      uploader
    }
    post(id: 12707421) {
      id
      artists
      characters
      copyrights
      uploader
    }
    completion(tags: "yuri")
  }
}
```

See [`docs/graphql.md`](./docs/graphql.md) for cURL, Node.js, Bun, Rust, and Dart examples.

### Response format

**Success (`200 OK`):**

```json
{
  "success": true,
  "provider": "danbooru",
  "count": 100,
  "posts": [
    { ... }
  ]
}
```

**No results (`404 Not Found`):**

```json
{
  "success": false,
  "provider": "danbooru",
  "count": 0,
  "posts": []
}
```

### Error handling

| Status | Meaning                                                |
| ------ | ------------------------------------------------------ |
| `200`  | Success                                                |
| `400`  | Invalid parameters (e.g. non-positive `id`, empty `tags`) |
| `401`  | Invalid or missing API key                             |
| `404`  | No results found (`posts: []` or `post: null`)         |
| `502`  | Upstream provider error or unreachable endpoint        |

## Authentication

Pass your `MATOI_API_KEY` on `/api/*` routes (except `/api/{provider}/media`) via query string or header:

```
GET /api/danbooru/posts?api_key=YOUR_KEY&tags=yuri
```

```
Authorization: Bearer YOUR_KEY
```

> [!IMPORTANT]
>
> Matoi uses Redis (required on startup) to cache post responses for `MATOI_REDIS_EXPIRE_CACHE` minutes (default `5`). Query completion is never cached so tag suggestions stay fresh, and upstream `Retry-After` rate-limit headers are passed through as-is.

## Proxy & FlareSolverr

> [!TIP]
> Upstream boorus or media CDNs may rate-limit or block datacenter/ISP IPs. `PROXY_URL` is **optional** — omit it for direct connections, or set it to route all upstream booru API calls, HTML scrapes, streaming media proxy requests, and the `GET /` exit-IP check through an HTTP/HTTPS or SOCKS5 proxy without a host-wide VPN.

- **Protocol-agnostic single URL**: Supports `http://`, `https://`, `socks5://`, and `socks5h://` (`socks5h://` resolves target hostnames on the proxy side, useful when local DNS blocks upstream domains).
- **Adaptive fallback to direct HTTP**: If `PROXY_URL` goes unreachable, times out, or returns `407` at runtime, API/scrape requests automatically fall back to direct HTTP with a 60s cooldown (avoiding repeated timeouts while down) and resume proxy routing once it recovers.
- **Direct-first media streaming**: `/api/*/media` connects directly (`Server -> CDN`) by default for lowest mobile image latency and zero proxy bandwidth waste, falling back to `PROXY_URL` only if direct CDN access fails (`403`/`451`/`503` or connection error). Set `PROXY_MEDIA=true` to route media proxy-first.
- **Sidecar isolation**: Loopback addresses (`localhost`, `127.0.0.1`, `::1`) and the configured `MATOI_FLARESOLVERR_URL` host automatically bypass `PROXY_URL` so local/container FlareSolverr instances stay reachable.
- **Credential masking**: Startup logs mask embedded passwords (`http://***:***@proxy.example.com:45050`), and invalid proxy schemes/URLs fail fast at startup.

```env
PROXY_URL=http://user:pass@proxy.example.com:45050
PROXY_MEDIA=false
MATOI_FLARESOLVERR_URL=http://localhost:8191/v1
```

## Tests

Shortcuts are defined in [`.cargo/config.toml`](./.cargo/config.toml) (`cargo lint`, `cargo fmt-check`, `cargo docs-gen`, `cargo test --locked`, `cargo test-matoi`).

## Pronunciation

[`ja_JP`](https://www.localeplanet.com/java/ja-JP/index.html) • **/ma·to·i/** — **纏** (_matoi_) **"to gather"**, **"to collect"**, or **"to bring together into one"**. The visual theme is inspired by Senketsu (Scissor Blade) & Ryūko Matoi from Kill la Kill.

## Legal

This tool can be freely copied, modified, altered, distributed without any attribution whatsoever. However, if you feel
like this tool deserves an attribution, mention it. It won't hurt anybody.

> Licence: WTF.

## Microservices

Microservices and subprojects is part of a broader ecosystem of specialized services, each focused on a specific platform or content source while sharing a common design philosophy maintained by [ScathachGrip](https://github.com/ScathachGrip)

- **sinkaroid/matoi — Unified REST and GraphQL gateway for booru-based imageboards.**
- [sinkaroid/jandapress](https://github.com/sinkaroid/jandapress) — Unified REST and GraphQL API for nhentai and other doujinshi
- [sinkaroid/lustpress](https://github.com/sinkaroid/lustpress) — Unified REST and GraphQL API for PornHub and other R18 platforms
- [sinkaroid/pixivHono](https://github.com/sinkaroid/pixivHono) — Unified REST and GraphQL API for Pixiv

Each service is developed independently, enabling modular deployments, isolated maintenance, and platform-specific optimizations while remaining interoperable within the ecosystem.
