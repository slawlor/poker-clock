# Base images are pinned by multi-arch index digest (the tag is
# for readers; the digest decides what is pulled). The build image
# matches the pinned Rust toolchain in Cargo.toml/ci.yml; bump the
# tag and digest together when the toolchain pin moves.
FROM rust:1.99.1-bookworm@sha256:e6f2cff35d0f309acf8433b4f05878ed77092602c5065cc81801177da0bb3a9c AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
# docs/ is embedded into the binary for the built-in /help manual.
COPY docs ./docs
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --release --locked \
    && cp target/release/poker-clock /poker-clock

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
RUN groupadd --gid 10001 poker && useradd --uid 10001 --gid poker --no-create-home poker \
    && install -d -o poker -g poker /data
COPY --from=build /poker-clock /usr/local/bin/poker-clock
WORKDIR /data
USER 10001:10001
EXPOSE 3000 3001
# The binary checks its own /health endpoint: no curl/wget needed
# in the slim image. If you change the port (PORT env / --port /
# config), the healthcheck subcommand derives the same port from
# the same settings.
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD ["/usr/local/bin/poker-clock", "healthcheck"]
ENTRYPOINT ["/usr/local/bin/poker-clock"]
