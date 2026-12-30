# Multi-stage build (ADR-0034 / Todo 11): distroless, non-root runtime.
# Pinned toolchain image matches rust-toolchain.toml (1.89).
FROM rust:1.89-bookworm AS builder
WORKDIR /src
# Dependency layer (cache-friendly)
COPY Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml clippy.toml deny.toml ./
COPY crates ./crates
COPY schemas ./schemas
COPY integrations ./integrations
RUN cargo build --release --locked -p openfox-cli

FROM gcr.io/distroless/cc-debian12:nonroot
WORKDIR /work
COPY --from=builder /src/target/release/openfox /usr/local/bin/openfox
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/openfox"]
CMD ["--help"]
