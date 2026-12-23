# Built from both repositories, side by side, the same way a contributor clones them and
# the same way CI builds. The build context is the directory that holds them both.
FROM rust:1.90-slim AS build
WORKDIR /src
COPY provaneo-receipt ./provaneo-receipt
COPY provaneo-recorder ./provaneo-recorder
WORKDIR /src/provaneo-recorder
RUN cargo build --release --locked -p recorder

# Distroless, because a recorder that sits beside somebody's agent should carry no shell
# and no package manager into their estate.
FROM gcr.io/distroless/cc-debian12
COPY --from=build /src/provaneo-recorder/target/release/provaneo-recorder /usr/local/bin/provaneo-recorder
# No default command and no default configuration: the fail mode and the overflow policy
# are the operator's to state, and an image that chose them would be choosing for them.
ENTRYPOINT ["/usr/local/bin/provaneo-recorder"]
