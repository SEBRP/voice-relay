FROM rust:1.93-alpine AS builder

RUN apk add --no-cache musl-dev git ca-certificates

WORKDIR /build
COPY protocol/ protocol/
COPY daemon/ daemon/

# Set up git credentials and compile a release binary
RUN --mount=type=secret,id=git_token \
    git config --global credential.helper store && \
    echo "https://x-access-token:$(cat /run/secrets/git_token)@github.com" > ~/.git-credentials && \
    cd daemon && \
    CARGO_NET_GIT_FETCH_WITH_CLI=true cargo build --release && \
    rm ~/.git-credentials

FROM alpine:3.21

COPY --from=builder /build/daemon/target/release/daemon /usr/local/bin/daemon

EXPOSE 4000/udp

ENTRYPOINT ["daemon"]
CMD ["4000"]
