# Multi-arch: the official rust and debian images publish linux/amd64 and
# linux/arm64. `docker buildx build --platform linux/amd64,linux/arm64` builds
# each platform from this file, natively or under QEMU. No arch-specific packages.

FROM rust:1-bookworm AS builder
RUN apt-get update \
    && apt-get install -y --no-install-recommends protobuf-compiler \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY data ./data
RUN cargo build --release --locked -p njt-gtfs-rt-enhanced

FROM debian:bookworm-slim
# Stamped by .github/workflows/release.yml with the released version and commit.
ARG OCI_VERSION=dev
ARG OCI_REVISION=unknown
LABEL org.opencontainers.image.title="NJT GTFS-RT Enhanced" \
      org.opencontainers.image.description="NJ TRANSIT rail and bus GTFS and GTFS-Realtime as plain GET URLs, with rail fares, platform stops, track assignments, and car crowding and consist" \
      org.opencontainers.image.source="https://github.com/TracksideTransport/NJT-GTFS-RT-Enhanced" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="$OCI_VERSION" \
      org.opencontainers.image.revision="$OCI_REVISION"
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --system --uid 65532 --home-dir /var/lib/njt-gtfs-rt-enhanced --create-home njt
COPY --from=builder /src/target/release/njt-gtfs-rt-enhanced /usr/local/bin/njt-gtfs-rt-enhanced
USER 65532:65532
EXPOSE 8080
# A published container port cannot reach 127.0.0.1 inside the container.
# Set NJT_PROXY_ACCESS_KEY before you publish this port; the binary default
# outside Docker remains 127.0.0.1.
ENV NJT_PROXY_BIND=0.0.0.0:8080
ENTRYPOINT ["njt-gtfs-rt-enhanced"]
