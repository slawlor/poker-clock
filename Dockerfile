# Base images are pinned by multi-arch index digest (the tag is
# for readers; the digest decides what is pulled). The build image
# matches the pinned Rust toolchain in Cargo.toml/ci.yml; bump the
# tag and digest together when the toolchain pin moves.
FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
COPY ui/dist ./ui/dist
# docs/ is embedded into the binary for the built-in /help manual.
COPY docs/*.md ./docs/
COPY docs/screenshots/*.png ./docs/screenshots/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --release --locked \
    && cp target/release/poker-clock /poker-clock

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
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
