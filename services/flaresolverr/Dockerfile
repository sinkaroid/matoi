# Stage 1: Build the hyper-lightweight Rust memory API
FROM rust:1.98-alpine AS builder
RUN apk add --no-cache musl-dev gcc
WORKDIR /app
COPY memapi/ .
# Compile as a fully static musl binary for portability inside FlareSolverr
RUN RUSTFLAGS="-C target-feature=+crt-static" cargo build --release --locked

# Stage 2: FlareSolverr
FROM ghcr.io/flaresolverr/flaresolverr:latest

# Copy the compiled Rust binary
COPY --from=builder /app/target/release/memapi /app/memapi

# Environment variables to optimize for Matoi
ENV LOG_LEVEL=info
ENV LOG_HTML=false
ENV HEADLESS=true

# Expose standard FlareSolverr port and our new Memory API port
EXPOSE 8191 8192

CMD ["sh", "-c", "/app/memapi & exec /usr/local/bin/python -u /app/flaresolverr.py"]
