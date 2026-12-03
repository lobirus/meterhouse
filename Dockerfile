FROM node:24-alpine AS web
WORKDIR /web
COPY web/package*.json ./
RUN npm ci --no-audit --no-fund
COPY web .
RUN npm run build

FROM rust:1.86-bookworm AS build
WORKDIR /src
COPY . .
COPY --from=web /web/dist web/dist
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update -qq && apt-get install -y -qq --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/meterhouse /usr/local/bin/meterhouse
ENV METERHOUSE_CONFIG=/config/meterhouse.toml METERHOUSE_LISTEN=0.0.0.0:4100
USER nobody
EXPOSE 4100
HEALTHCHECK --interval=10s --start-period=20s CMD curl -sf http://127.0.0.1:4100/healthz
CMD ["meterhouse", "serve"]
