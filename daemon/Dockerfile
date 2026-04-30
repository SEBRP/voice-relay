FROM rust:1.94.1-alpine AS builder

RUN apk add --no-cache musl-dev git ca-certificates pkgconf

WORKDIR /build

# 1) Copy proto + manifests (changes rarely)
COPY protocol/ protocol/
COPY daemon/Cargo.toml daemon/Cargo.lock* daemon/

# 2) Dummy source to pre-build dependencies (cached layer)
RUN mkdir daemon/src && echo "fn main() {}" > daemon/src/main.rs

WORKDIR /build/daemon

RUN --mount=type=secret,id=git_token \
    --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/daemon/target \
    echo "machine github.com login x-access-token password $(cat /run/secrets/git_token)" > ~/.netrc && \
    chmod 600 ~/.netrc && \
    CARGO_NET_GIT_FETCH_WITH_CLI=true cargo build --release && \
    rm ~/.netrc

# 3) Copy real source and rebuild (only this layer invalidates on code changes)
COPY daemon/src/ src/
RUN touch src/main.rs

RUN --mount=type=secret,id=git_token \
    --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/daemon/target \
    echo "machine github.com login x-access-token password $(cat /run/secrets/git_token)" > ~/.netrc && \
    chmod 600 ~/.netrc && \
    CARGO_NET_GIT_FETCH_WITH_CLI=true cargo build --release && \
    rm ~/.netrc && \
    cp target/release/voice-relay-daemon /tmp/daemon && \
    strip /tmp/daemon

FROM alpine:3.21

RUN addgroup -S appuser && adduser -S -H -s /sbin/nologin -G appuser appuser

COPY --from=builder /tmp/daemon /usr/local/bin/daemon

RUN mkdir -p /var/voice-relay/logs /app && \
    chown -R appuser:appuser /var/voice-relay /app

COPY daemon/config.toml /app/config.toml

USER appuser

EXPOSE 4000/udp
VOLUME ["/var/voice-relay/logs"]

ENTRYPOINT ["daemon"]
CMD ["--config", "/app/config.toml"]
