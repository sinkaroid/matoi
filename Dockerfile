FROM rust:1.98-slim-bookworm AS builder

WORKDIR /app

# Pre-compile dependencies for layer caching
COPY Cargo.toml Cargo.lock ./
RUN mkdir -p src && echo "fn main() {}" > src/main.rs && cargo build --release --locked --bin matoi

# Copy real source and build stripped release binary
RUN rm -rf src
COPY src ./src
RUN cargo build --release --locked --bin matoi

FROM debian:bookworm-slim AS runner

WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    libssl3 \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/matoi ./matoi
COPY docs ./docs

EXPOSE 3000

ENTRYPOINT ["./matoi"]
