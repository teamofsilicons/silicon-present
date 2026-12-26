# The backend of Silicon Present as one small ARM image: only the server program, no shell, not an administrator.
# Build it from the root of the repository. .dockerignore lets in only what the program is made of.
FROM rust:1-bookworm AS build
WORKDIR /src
ENV CARGO_PROFILE_RELEASE_STRIP=debuginfo
COPY . .
RUN cargo build --release --locked -p present-service --bin present-service && install -D target/release/present-service /out/server

FROM gcr.io/distroless/cc-debian12:nonroot
COPY --from=build /out/server /server
ENV PRESENT_BIND=0.0.0.0:8080
EXPOSE 8080
ENTRYPOINT ["/server"]
