FROM rust:1-slim-bookworm AS build
WORKDIR /app
RUN apt-get update && apt-get install -y --no-install-recommends git && rm -rf /var/lib/apt/lists/*
COPY . .
RUN cargo build --release --locked

FROM debian:bookworm-slim
WORKDIR /app
RUN useradd --system --no-create-home app
COPY --from=build /app/target/release/{{ name }} /usr/local/bin/{{ name }}
COPY config.toml .
USER app
ENV APP_ENV=production HOST=0.0.0.0 PORT=3000
EXPOSE 3000
CMD ["{{ name }}", "server"]
