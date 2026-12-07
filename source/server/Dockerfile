FROM rust:1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
# The workspace patches egui_glow with this copy (see Cargo.toml), so Cargo needs it even to build the server.
COPY vendor ./vendor
COPY proto ./proto
COPY server ./server
# Only the server and the shared types are compiled; the app is in the workspace just so the versions agree.
RUN cargo build --release -p channelboard-server

FROM debian:bookworm-slim
RUN useradd --system --create-home --uid 10001 channelboard && mkdir /data && chown channelboard /data
COPY --from=build /src/target/release/channelboard-server /usr/local/bin/channelboard-server
USER channelboard
ENV CHANNELBOARD_DB=/data/channelboard.db
VOLUME /data
EXPOSE 8787
CMD ["channelboard-server"]
