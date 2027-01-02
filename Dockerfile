FROM rust:1.99-slim-bookworm AS client-source
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
ARG TARGETARCH
ENV CARGO_NET_RETRY=5

FROM client-source AS source
COPY web/index.html web/
COPY web/dist/ web/dist/
RUN test -s web/dist/index.html && test -s web/dist/sw.js && test -s web/dist/assets/*.wasm

FROM source AS server
RUN --mount=type=cache,id=vibe-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=vibe-target-${TARGETARCH},target=/build/target,sharing=locked \
    touch web/dist/index.html crates/vibe-server/build.rs && \
    cargo build --locked --release -p vibe-server && \
    install -Dm755 target/release/vibe-server /out/vibe-server && \
    /out/vibe-server --version

FROM client-source AS client
RUN --mount=type=cache,id=vibe-registry,target=/usr/local/cargo/registry \
    --mount=type=cache,id=vibe-target-${TARGETARCH},target=/build/target,sharing=locked \
    cargo build --locked --release -p vibe-client && \
    install -Dm755 target/release/vibe-client /out/vibe-client && \
    /out/vibe-client --version

FROM scratch AS server-binary
COPY --from=server /out/vibe-server /

FROM scratch AS client-binary
COPY --from=client /out/vibe-client /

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

# 只从目标架构的 Debian 提取运行文件，保留部署文档中使用的 GNU tar。
FROM debian:bookworm-slim AS runtime-files
COPY --from=server /etc/ssl/certs/ca-certificates.crt /rootfs/etc/ssl/certs/ca-certificates.crt
COPY --from=server /usr/share/doc/ca-certificates/copyright /rootfs/usr/share/doc/ca-certificates/copyright
RUN --mount=type=bind,from=server,source=/out,target=/out \
    --mount=type=bind,from=server,source=/var/lib/dpkg/status,target=/tmp/builder/status <<'EOF'
set -eu
install -d -o 10001 -g 10001 -m 0700 /rootfs/data
install -d -m 1777 /rootfs/tmp
printf 'vibe:x:10001:10001::/data:/sbin/nologin\n' > /rootfs/etc/passwd
printf 'vibe:x:10001:\n' > /rootfs/etc/group
cp -L --parents /etc/nsswitch.conf /usr/bin/tar /rootfs/

# ldd 的动态加载器路径没有 =>，且 amd64 和 arm64 的路径不同。
ldd /out/vibe-server > /tmp/ldd
ldd /usr/bin/tar >> /tmp/ldd
awk '/=> not found/ {exit 1} $1 ~ /^\// {print $1} $3 ~ /^\// {print $3}' /tmp/ldd > /tmp/libs
# Debian 合并 /usr 后，包数据库可能把同一库登记在 /lib 或 /usr/lib。
set -- /bin/tar
while read -r lib; do
    cp -L --parents "$lib" /rootfs/
    set -- "$@" "*/${lib##*/}"
done < /tmp/libs

dpkg-query -S "$@" > /tmp/owners
packages=$(cut -d: -f1 /tmp/owners | sort -u)
for package in $packages; do
    cp -L --parents "/usr/share/doc/$package/copyright" /rootfs/
done
cp -a /usr/share/common-licenses /rootfs/usr/share/
format='${Package} ${Version} (${source:Package} ${source:Version})\n'
dpkg-query -W -f="$format" $packages > /rootfs/usr/share/doc/runtime-packages
dpkg-query --admindir=/tmp/builder -W -f="$format" ca-certificates >> /rootfs/usr/share/doc/runtime-packages
EOF

# 保留完整的 Debian 运行环境供本地排查和对照。
FROM debian:bookworm-slim AS runtime-debian
COPY --from=server /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/ca-certificates.crt
COPY --from=server /out/vibe-server /usr/local/bin/vibe-server
RUN install -d -o 10001 -g 10001 -m 0700 /data
USER 10001:10001
ENV VIBE_DOCKER=1 VIBE_ORIGIN=http://127.0.0.1:8787
EXPOSE 8787
ENTRYPOINT ["/usr/local/bin/vibe-server"]
CMD ["--listen", "0.0.0.0:8787", "--data-dir", "/data"]

FROM scratch AS runtime
COPY --from=runtime-files /rootfs/ /
COPY --from=server /out/vibe-server /usr/local/bin/vibe-server
USER 10001:10001
ENV VIBE_DOCKER=1 VIBE_ORIGIN=http://127.0.0.1:8787
EXPOSE 8787
ENTRYPOINT ["/usr/local/bin/vibe-server"]
CMD ["--listen", "0.0.0.0:8787", "--data-dir", "/data"]
