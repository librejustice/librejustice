FROM ubuntu:24.04
SHELL ["/bin/bash", "-euo", "pipefail", "-c"]
RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates curl git build-essential pkg-config libssl-dev clang cmake \
    python3 fontconfig brotli unzip xz-utils binaryen perl libclang-dev \
    && rm -rf /var/lib/apt/lists/*
ENV PATH=/root/.cargo/bin:/root/.local/bin:$PATH
RUN curl -fsSL https://sh.rustup.rs | sh -s -- -y --default-toolchain none
RUN curl -fsSL https://mise.run | MISE_VERSION=v2026.12.2 sh
RUN triple="$(uname -m)-unknown-linux-musl"; \
    curl -fsSL "https://github.com/leptos-rs/cargo-leptos/releases/download/v0.3.11/cargo-leptos-$triple.tar.gz" \
    | tar -xz --strip-components=1 -C /usr/local/bin --wildcards '*/cargo-leptos'
RUN triple="$(uname -m)-unknown-linux-musl"; \
    curl -fsSL "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.128/wasm-bindgen-0.2.128-$triple.tar.gz" \
    | tar -xz --strip-components=1 -C /usr/local/bin --wildcards '*/wasm-bindgen'
WORKDIR /src
