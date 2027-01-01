# Multi-stage production build for FamDoc Rust backend (`backend-rs/`)
# Pure Rustls + zero OpenSSL dependency -> ~35-50 MB slim runtime image.
# Build from repository root: `docker build -f backend-rs/Dockerfile .`

FROM rust:1-slim-bookworm AS builder

WORKDIR /app

# Build tools needed only for bundled libsqlite3-sys C source
RUN apt-get update && apt-get install -y --no-install-recommends \
    gcc \
    libc6-dev \
    && rm -rf /var/lib/apt/lists/*

COPY backend-rs/Cargo.toml backend-rs/Cargo.lock ./

# Pre-compile dependencies in a cached Docker layer so source-only edits rebuild quickly
RUN mkdir -p src \
    && echo "pub fn _stub() {}" > src/lib.rs \
    && echo "fn main() {}" > src/main.rs \
    && cargo build --release --locked \
    && rm -rf src target/release/famdoc-backend target/release/deps/*famdoc_backend* target/release/.fingerprint/famdoc-backend-*

COPY backend-rs/src ./src

RUN touch src/lib.rs src/main.rs && cargo build --release --locked

FROM debian:bookworm-slim AS runner

WORKDIR /app

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    && rm -rf /var/lib/apt/lists/*

COPY --from=builder /app/target/release/famdoc-backend /usr/local/bin/famdoc-backend

# Verify port binding: Railway injects PORT (e.g. 8080); default 8000 for local Docker
ENV HOST=0.0.0.0
ENV PORT=8000
EXPOSE 8000

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
  CMD curl -f http://localhost:${PORT}/api/health || exit 1

CMD ["famdoc-backend"]
