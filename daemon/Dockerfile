FROM rust:1.93-alpine AS builder

RUN apk add --no-cache musl-dev openssh-client git

WORKDIR /build
COPY protocol/ protocol/
COPY daemon/ daemon/

# Set up SSH for private repos
RUN --mount=type=secret,id=ssh_key \
    mkdir -p ~/.ssh && \
    ssh-keyscan -H github.com >> ~/.ssh/known_hosts && \
    cp /run/secrets/ssh_key ~/.ssh/id_rsa && \
    chmod 600 ~/.ssh/id_rsa && \
    git config --global url."git@github.com:".insteadOf "https://github.com/" && \
    git config --global url.ssh://git@github.com/.insteadOf https://github.com/

RUN --mount=type=secret,id=ssh_key \
    cd daemon && \
    CARGO_NET_GIT_FETCH_WITH_CLI=true \
    cargo build --release

FROM alpine:3.21

COPY --from=builder /build/daemon/target/release/daemon /usr/local/bin/daemon

EXPOSE 4000/udp

ENTRYPOINT ["daemon"]
CMD ["4000"]
