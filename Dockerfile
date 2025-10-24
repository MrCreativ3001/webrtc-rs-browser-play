FROM debian:bookworm-slim

WORKDIR /app

# Copy server binary
COPY ./binary/server /app/server

# Copy the sample files
COPY ./samples /app/samples

# Copy static js files
COPY ./static /app/static

EXPOSE 8000 40000-40100/udp

ENTRYPOINT [ "/app/server" ]