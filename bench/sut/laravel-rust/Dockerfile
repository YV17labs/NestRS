# syntax=docker/dockerfile:1.7

ARG RUST_VERSION=1.100

FROM rust:${RUST_VERSION}-slim-trixie AS builder
WORKDIR /app
COPY Cargo.toml Cargo.lock build.rs ./
COPY database database
COPY src src
RUN cargo build --release --locked

FROM gcr.io/distroless/cc-debian13:nonroot AS runtime
WORKDIR /app
COPY --from=builder /app/target/release/sut-laravel-rust /usr/local/bin/app
COPY public public
COPY resources/views resources/views
COPY --chown=nonroot:nonroot storage storage
# `DATABASE_URL` and `APP_KEY` come from the run: no image holds a key. `APP_URL` does too, where the image
# is reached at another host: in production the framework answers 400 to a host that URL does not name.
ENV APP_ENV=production APP_DEBUG=false APP_URL=http://127.0.0.1:3120 SERVER_HOST=0.0.0.0 SERVER_PORT=3120
EXPOSE 3120
USER nonroot:nonroot
ENTRYPOINT ["/usr/local/bin/app"]
