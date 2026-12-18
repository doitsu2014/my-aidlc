# syntax=docker/dockerfile:1
# dtech-aidlc in one image: dtech-aidlc (CLI), dtech-aidlc-mcp and dtech-aidlc-web (dashboard).
# Build from the repo root:  docker build -f deploy/Dockerfile -t dtech-aidlc .
# The site steps mirror the `site` job in .github/workflows/ci.yml; keep the pins in step with it.

FROM rust:1.100-bookworm AS build
ARG TARGETARCH
ENV LEPTOS_TAILWIND_VERSION=v4.3.5
RUN rustup target add wasm32-unknown-unknown
# No prebuilt 0.3.13 binary is published. Its LTO link ran out of memory in a 12 GB Docker VM.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    CARGO_PROFILE_RELEASE_LTO=off CARGO_PROFILE_RELEASE_CODEGEN_UNITS=16 CARGO_BUILD_JOBS=2 \
    cargo install cargo-leptos --locked --version 0.3.13

# cargo-leptos uses a tool found on PATH before it downloads one: fetch the three site tools
# here and check them against pinned SHA-256 sums first (same releases as CI).
RUN set -eu; \
    case "$TARGETARCH" in \
      amd64) tw=tailwindcss-linux-x64; tw_sha=e47695cee3f0d90623a91f3939b08bdee610eb5ad99340adff9d4145b284d6cc; \
             wb=wasm-bindgen-0.2.130-x86_64-unknown-linux-musl; wb_sha=9687f3bb551b9f66f37ed32a40d7913a00f7962db653054e56857bc306c3227f; \
             bn=binaryen-version_123-x86_64-linux; bn_sha=e959f2170af4c20c552e9de3a0253704d6a9d2766e8fdb88e4d6ac4bae9388fe ;; \
      arm64) tw=tailwindcss-linux-arm64; tw_sha=ffcd0d21dbd7c605dc12743ff0c0b47debc963c86b399674084c1c8f2c96ecad; \
             wb=wasm-bindgen-0.2.130-aarch64-unknown-linux-musl; wb_sha=99ffc93ce80081b91632e2b539b782821a8f3439ab0fddc645287462b2f55d3d; \
             bn=binaryen-version_123-aarch64-linux; bn_sha=4b6bd61ba6cd3b18c993b4657d93426c782f9b91b74be0d38018cd8be1319376 ;; \
      *) echo "unsupported TARGETARCH: $TARGETARCH" >&2; exit 1 ;; \
    esac; \
    cd /tmp; \
    curl -fsSLo tailwindcss "https://github.com/tailwindlabs/tailwindcss/releases/download/$LEPTOS_TAILWIND_VERSION/$tw"; \
    curl -fsSLo wb.tar.gz "https://github.com/wasm-bindgen/wasm-bindgen/releases/download/0.2.130/$wb.tar.gz"; \
    curl -fsSLo bn.tar.gz "https://github.com/WebAssembly/binaryen/releases/download/version_123/$bn.tar.gz"; \
    printf '%s  %s\n' "$tw_sha" tailwindcss "$wb_sha" wb.tar.gz "$bn_sha" bn.tar.gz | sha256sum -c -; \
    install -m 755 tailwindcss /usr/local/bin/; \
    tar -xzf wb.tar.gz && install -m 755 "$wb/wasm-bindgen" /usr/local/bin/; \
    tar -xzf bn.tar.gz -C /opt; \
    rm -rf /tmp/*
ENV PATH=/opt/binaryen-version_123/bin:$PATH

WORKDIR /src
COPY . .
# The site (wasm + css) first, then the server, whose build.rs embeds target/site/pkg.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo leptos build --release \
 && cargo install --path crates/web --locked --root /out \
 && cargo install --path crates/cli --locked --root /out

FROM debian:bookworm-slim
# git: worktrees and intents; procps: ps, pgrep, kill for the runner; socat: see entrypoint.sh.
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git procps socat \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --create-home --uid 10001 aidlc \
 && mkdir /data && chown aidlc /data
COPY --from=build /out/bin/ /usr/local/bin/
COPY --chmod=755 deploy/entrypoint.sh /usr/local/bin/entrypoint.sh
ENV DTECH_AIDLC_HOME=/data
USER aidlc
WORKDIR /home/aidlc
VOLUME /data
EXPOSE 7421
ENTRYPOINT ["entrypoint.sh"]
