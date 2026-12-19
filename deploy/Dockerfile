# syntax=docker/dockerfile:1
FROM node:22.23.1-trixie-slim@sha256:e6d9a389d34ff9678438af985c9913fbd1eb6ed36e80fea56644f4b4f6dd70ba AS web
WORKDIR /web
COPY web/package.json web/pnpm-lock.yaml ./
RUN corepack enable && pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

FROM rust:1.94.1-slim-trixie@sha256:cf09adf8c3ebaba10779e5c23ff7fe4df4cccdab8a91f199b0c142c53fef3e1a AS build
RUN apt-get update && apt-get install -y --no-install-recommends g++ && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY . .
COPY --from=web /web/dist web/dist
ENV HIPPOCAMPUS_REQUIRE_WEB=1
RUN cargo build --release --locked \
 && ./target/release/hippocampus model fetch --dir /out/model \
 && cp target/release/hippocampus /out/hippocampus

FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN useradd --system --uid 10001 --user-group --no-create-home --shell /usr/sbin/nologin hippocampus \
 && install -d -o 10001 -g 10001 -m 0700 /data
COPY --from=build /out/hippocampus /usr/local/bin/hippocampus
COPY --from=build /out/model /opt/hippocampus/model
LABEL org.opencontainers.image.source="https://github.com/kaidewu/hippocampus" org.opencontainers.image.licenses="MIT"
USER 10001:10001
VOLUME /data
EXPOSE 7474
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/7474"]
ENTRYPOINT ["hippocampus"]
CMD ["serve", "--cloud", "--addr", "0.0.0.0:7474", "--data-dir", "/data", "--model-dir", "/opt/hippocampus/model"]
