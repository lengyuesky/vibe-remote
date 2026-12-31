FROM rust:1.99-slim-bookworm AS source
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
COPY web/index.html web/
COPY web/dist/ web/dist/
RUN test -s web/dist/index.html && test -s web/dist/sw.js && test -s web/dist/assets/*.wasm
ARG TARGETARCH
ENV CARGO_NET_RETRY=5

FROM source AS server
RUN --mount=type=cache,id=vibe-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=vibe-target-${TARGETARCH},target=/build/target,sharing=locked \
    touch web/dist/index.html crates/vibe-server/build.rs && \
    cargo build --locked --release -p vibe-server && \
    install -Dm755 target/release/vibe-server /out/vibe-server && \
    /out/vibe-server --version

FROM source AS client
RUN --mount=type=cache,id=vibe-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=vibe-target-${TARGETARCH},target=/build/target,sharing=locked \
    cargo build --locked --release -p vibe-client && \
    install -Dm755 target/release/vibe-client /out/vibe-client && \
    /out/vibe-client --version

FROM scratch AS binaries
COPY --from=server /out/vibe-server /
COPY --from=client /out/vibe-client /

FROM rust:1.99-slim-bookworm AS mingw
RUN sed -i 's|http://deb.debian.org|https://deb.debian.org|g' /etc/apt/sources.list.d/debian.sources && \
    apt-get -o Acquire::Retries=3 update && \
    apt-get -o Acquire::Retries=3 install -y --no-install-recommends gcc-mingw-w64-x86-64-posix && \
    rm -rf /var/lib/apt/lists/* && \
    rustup target add x86_64-pc-windows-gnu
WORKDIR /build
COPY --from=source /build/ ./
RUN --mount=type=cache,id=vibe-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=vibe-target-mingw,target=/build/target,sharing=locked \
    touch web/dist/index.html crates/vibe-server/build.rs && \
    cargo build --locked --release --target x86_64-pc-windows-gnu -p vibe-server -p vibe-client && \
    cd target/x86_64-pc-windows-gnu/release && \
    mkdir -p /out && cp vibe-server.exe vibe-client.exe /out/

FROM scratch AS windows-binaries
COPY --from=mingw /out/ /

FROM debian:bookworm-slim AS runtime
COPY --from=server /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=server /out/vibe-server /usr/local/bin/vibe-server
RUN install -d -o 10001 -g 10001 -m 0700 /data
USER 10001:10001
ENV VIBE_DOCKER=1 VIBE_ORIGIN=http://127.0.0.1:8787
EXPOSE 8787
ENTRYPOINT ["/usr/local/bin/vibe-server"]
CMD ["--listen", "0.0.0.0:8787", "--data-dir", "/data"]
