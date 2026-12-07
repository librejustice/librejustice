FROM rust:1.98.1-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends clang libclang-dev cmake pkg-config curl protobuf-compiler libssl-dev python3-yaml && rm -rf /var/lib/apt/lists/*
WORKDIR /work
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY .cargo .cargo
COPY packages packages
COPY apps apps
COPY overlay/locales overlay/locales
ENV CC=clang CXX=clang++ CARGO_PROFILE_DEV_DEBUG=0 CARGO_BUILD_JOBS=4 JL_OVERLAY=1
RUN cargo build --locked -p lj-ingest -p lj-server

FROM python:3.12-slim-trixie
RUN pip install --no-cache-dir jsonschema==4.25.1 PyYAML==6.0.3
COPY --from=build /work/target/debug/lj-ingest /work/target/debug/lj-server /usr/local/bin/
WORKDIR /repo
COPY overlay overlay
