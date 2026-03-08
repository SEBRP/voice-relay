FROM rust:1.93-alpine AS builder

RUN apk add --no-cache musl-dev

WORKDIR /build
COPY protocol/ protocol/
COPY daemon/ daemon/

RUN cd daemon && cargo build --release

FROM alpine:3.21

COPY --from=builder /build/daemon/target/release/daemon /usr/local/bin/daemon

EXPOSE 4000/udp

ENTRYPOINT ["daemon"]
CMD ["4000"]
