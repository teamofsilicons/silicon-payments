# The server, as it runs in a pod: one program for ARM Linux, nothing else (deploy/pods/README.md).
# Debian 13 in both: a program built on 13 does not start on 12.
FROM rust:1-trixie AS build
WORKDIR /src
COPY . .
# The two caches only make the next build on the same machine faster. Nothing of them is in the image.
RUN --mount=type=cache,id=silicon-payments-cargo,target=/usr/local/cargo/registry \
    --mount=type=cache,id=silicon-payments-target,target=/src/target \
    cargo build --release --locked -p silicon-payments-server --bin payments-api && install -D target/release/payments-api /out/server

FROM gcr.io/distroless/cc-debian13:nonroot
COPY --from=build /out/server /server
# A pod that forgets this setting must never open /v1/dev/*. The program itself defaults to production too.
ENV PAYMENTS_ENVIRONMENT=production
EXPOSE 8080
ENTRYPOINT ["/server"]
