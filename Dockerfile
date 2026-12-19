FROM rust:1-bookworm AS build
WORKDIR /build
COPY Cargo.toml Cargo.lock ./
COPY src ./src
COPY static ./static
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN groupadd --gid 10001 poker && useradd --uid 10001 --gid poker --no-create-home poker \
    && install -d -o poker -g poker /data
COPY --from=build /build/target/release/poker-clock /usr/local/bin/poker-clock
WORKDIR /data
USER 10001:10001
EXPOSE 3000
ENTRYPOINT ["/usr/local/bin/poker-clock"]
