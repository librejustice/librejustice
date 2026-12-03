FROM rust:1.98.1-trixie AS build
RUN apt-get update && apt-get install -y --no-install-recommends clang libclang-dev cmake pkg-config curl protobuf-compiler libssl-dev python3-yaml && rm -rf /var/lib/apt/lists/*
WORKDIR /work
COPY . .
ENV CC=clang CXX=clang++ CARGO_PROFILE_DEV_DEBUG=0
RUN cargo build --locked -p lj-ingest -p lj-server

FROM python:3.12-slim-trixie
RUN pip install --no-cache-dir jsonschema==4.25.1
COPY --from=build /work/target/debug/lj-ingest /work/target/debug/lj-server /usr/local/bin/
WORKDIR /repo
COPY overlay overlay
