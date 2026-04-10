FROM rust:1.93-alpine AS builder

RUN apk add --no-cache musl-dev git ca-certificates

WORKDIR /build
COPY protocol/ protocol/
COPY daemon/ daemon/

# Set up git credentials and compile a release binary
RUN --mount=type=secret,id=git_token \
    echo "machine github.com login x-access-token password $(cat /run/secrets/git_token)" > ~/.netrc && \
    chmod 600 ~/.netrc && \
    cd daemon && \
    CARGO_NET_GIT_FETCH_WITH_CLI=true cargo build --release && \
    rm ~/.netrc

FROM alpine:3.21

COPY --from=builder /build/daemon/target/release/voice-relay-daemon /usr/local/bin/daemon

RUN mkdir -p /var/voice-relay/logs

EXPOSE 4000/udp
VOLUME ["/var/voice-relay/logs"]

ENTRYPOINT ["daemon"]
CMD ["--config", "/app/config.toml"]
