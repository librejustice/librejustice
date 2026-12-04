FROM rhysd/actionlint:1.7.7 AS lint
FROM rust:1.98.1-slim AS rust
RUN rustup component add rustfmt

FROM python:3.12-slim

COPY --from=rust /usr/local/cargo/bin /usr/local/cargo/bin
COPY --from=rust /usr/local/rustup /usr/local/rustup
ENV PATH=/usr/local/cargo/bin:$PATH RUSTUP_HOME=/usr/local/rustup RUSTUP_TOOLCHAIN=1.98.1

COPY --from=lint /usr/local/bin/actionlint /usr/local/bin/actionlint
RUN apt-get update \
    && apt-get install -y --no-install-recommends git make \
    && rm -rf /var/lib/apt/lists/* \
    && pip install --no-cache-dir pytest==8.4.2 PyYAML==6.0.3 jsonschema==4.25.1 pypdf==7.2.0

ENV PYTHONDONTWRITEBYTECODE=1 UV_OFFLINE=1
