FROM rust:1.98-slim-bookworm AS builder
WORKDIR /app
COPY memapi/ .
RUN cargo build --release --locked

FROM ghcr.io/flaresolverr/flaresolverr:latest

COPY --from=builder /app/target/release/memapi /app/memapi

ENV LOG_LEVEL=info
ENV LOG_HTML=false
ENV HEADLESS=true

EXPOSE 8191 8192

CMD ["sh", "-c", "/app/memapi & exec /usr/local/bin/python -u /app/flaresolverr.py"]
