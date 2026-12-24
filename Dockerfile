FROM rust:1.100.1-trixie@sha256:d8efef4176c256ac3b3a94cb964ce570e37906df5a818b4e8a0993a886b5932f AS builder
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY crates/ crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --locked --release -p chatd && \
    install -m 0755 target/release/chatd /usr/local/bin/chatd

FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
LABEL org.opencontainers.image.source="https://github.com/yiming564/chat" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.title="chatd" \
      org.opencontainers.image.description="Single-domain relay for the experimental chat encrypted messenger"
COPY --from=builder /etc/ssl/certs/ca-certificates.crt /etc/ssl/certs/
COPY --from=builder /usr/local/bin/chatd /usr/local/bin/chatd
COPY LICENSE /usr/share/doc/chatd/LICENSE
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/chatd"]
CMD ["serve"]
