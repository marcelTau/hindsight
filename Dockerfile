FROM node:22.23.4-bookworm-slim@sha256:5ec23b7c622b00547753bc6ffd78085dd868a68aeb41c8e0a1418f033e13d96d AS ui
WORKDIR /app/frontend
COPY frontend/.node-version frontend/package.json frontend/package-lock.json ./
RUN test "$(node --version)" = "v$(cat .node-version)" \
    && test "$(npm --version)" = 10.9.9 \
    && npm ci --ignore-scripts
COPY frontend/index.html frontend/tsconfig.json frontend/vite.config.ts ./
COPY frontend/src/ src/
RUN npm run build

FROM rust:1.96.0-bookworm@sha256:5e2214abe154fe26e39f64488952e5c991eeed1d6d6da7cc8381ae83927f0cfc AS server
WORKDIR /app/backend
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/migrations/ migrations/
COPY backend/src/ src/
RUN rustc --version | grep '^rustc 1\.96\.0 ' \
    && cargo --version | grep '^cargo 1\.96\.0 ' \
    && cargo build --locked --release

FROM debian:bookworm-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
ENV HOME=/data
RUN install -d -m 0700 -o 10001 -g 10001 /data
COPY --from=server /app/backend/target/release/hindsight /usr/local/bin/hindsight
# The server resolves dist relative to its build-time Cargo manifest.
COPY --from=ui /app/frontend/dist/ /app/frontend/dist/
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/hindsight", "--container"]
