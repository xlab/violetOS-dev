FROM --platform=$BUILDPLATFORM golang:1.27.5-alpine3.25 AS build
ARG TARGETOS=linux
ARG TARGETARCH=amd64
WORKDIR /src
COPY go.mod go.sum ./
RUN go mod download
COPY *.go ./
RUN CGO_ENABLED=0 GOOS=$TARGETOS GOARCH=$TARGETARCH go build -trimpath -ldflags="-s -w" -o /tunnel .
RUN echo 'nameserver 1.1.1.1' > /resolv.conf

FROM scratch
COPY --from=build /tunnel /tunnel
# For a runtime that does not put its own here.
COPY --from=build /resolv.conf /etc/resolv.conf
USER 65534:65534
# The smallest Cloudflare container has 256 MiB, and the kernel's socket buffers need their part.
ENV GOMEMLIMIT=128MiB
EXPOSE 8080
ENTRYPOINT ["/tunnel"]
