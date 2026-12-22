# The tools that build the phone's image, the phone's shell, TinyARM and the
# page: one image for every build job. It holds no VioletOS source.
#
#   scripts/builder-image.sh --ensure
#
# arm64 only: the phone's kernel, programs and Python are cross-built with
# tools that run on arm64. Its tag is a hash of this folder, so nothing here
# may change by itself: every version is pinned, every download has a checksum,
# and the Ubuntu packages come from the archive as it was on one day.

FROM scratch AS downloads
ADD --checksum=sha256:9e8d11661d4ae3bd57702a3832781e23ad151dde5798e16a5ccd503f65234ff8 \
    https://ziglang.org/download/0.17.0/zig-aarch64-linux-0.17.0.tar.xz /zig.tar.xz
ADD --checksum=sha256:a1546d5646eb184437918d6635ca6b762a0e889eac09cef720ee7a1ed3fe7795 \
    https://ziglang.org/download/0.17.1/zig-aarch64-linux-0.17.1.tar.xz /zig-tools.tar.xz
ADD --checksum=sha256:47740c479c839dec174bfffccda8207540211c4d33031759fa168472f2fa6420 \
    https://nodejs.org/dist/v26.15.1/node-v26.15.1-linux-arm64.tar.xz /node.tar.xz
ADD --checksum=sha256:eb57341b8b54fddaeededb15dbb77cc30a11750cecca301bfda02478fdff3a00 \
    https://registry.npmjs.org/pnpm/-/pnpm-12.11.2.tgz /pnpm.tgz
ADD --checksum=sha256:c9b5d1a2a254f4593a6fbd878bbbbc81dce4fb36b1c850cc8f31031dbb08ffdb \
    https://registry.npmjs.org/@pnpm/exe.linux-arm64/-/exe.linux-arm64-12.11.2.tgz /pnpm-exe.tgz
ADD --checksum=sha256:6646f0fca41f88090aef3ebbfc2b93a80b33c329f16f8a140302809eea0ebbdb \
    https://go.dev/dl/go1.27.5.linux-arm64.tar.gz /go.tar.gz
ADD --checksum=sha256:62688ed6e38d7331725d3d7d6029811188350be85d74f07f6edf22929a8a9125 --chmod=755 \
    https://static.rust-lang.org/rustup/archive/1.29.4/aarch64-unknown-linux-gnu/rustup-init /rustup-init

# The archives VioletOS's build downloads and checks itself (kernel/sel4/build.py,
# tools/build_python.py), under the names it looks for. One it does not know, or
# whose checksum changed there, it downloads as always. musl is from Buildroot's
# mirror: its own server often does not answer.
FROM scratch AS archives
ADD --checksum=sha256:cda7844ba516ba8920ba1f24ec8ab98302f0527007c1ec0cfe294aa46443b0fe \
    https://codeload.github.com/seL4/seL4/tar.gz/refs/tags/17.0.0 /sel4/downloads/seL4-17.0.0.tar.gz
ADD --checksum=sha256:8f1486962f093f28a2f79f01c1fd82f144ef640ceabe555536d43362212ceb7c \
    https://codeload.github.com/dgibson/dtc/tar.gz/refs/tags/v1.7.2 /sel4/downloads/dtc-1.7.2.tar.gz
ADD --checksum=sha256:6705bba1714961b41a728dfc5debbe348d2966c117649392f8c8139efc83ff14 \
    https://bearssl.org/bearssl-0.6.tar.gz /sel4/downloads/bearssl-0.6.tar.gz
ADD --checksum=sha256:a9a118bbe84d8764da0ea0d28b3ab3fae8477fc7e4085d90102b8596fc7c75e4 \
    https://sources.buildroot.net/musl/musl-1.2.5.tar.gz /downloads/musl-1.2.5.tar.gz
ADD --checksum=sha256:710c3e75dac8b2f258d9cd0f76e5c4c2e9175fac9e249c98901552f7cf33b7dd \
    https://www.python.org/ftp/python/3.12.16/Python-3.12.16.tgz /downloads/Python-3.12.16.tgz
ADD --checksum=sha256:9a93b2b7dfdac77ceba5a558a580e74667dd6fede4585b91eefb60f03b72df23 \
    https://zlib.net/fossils/zlib-1.3.1.tar.gz /downloads/zlib-1.3.1.tar.gz

FROM ubuntu:24.04@sha256:541f4bc68ba6724c7bbf055e3f8e9fd1be134f690a5521a22e7904249ed82f09
SHELL ["/bin/bash", "-euo", "pipefail", "-c"]

# LLVM 19 is the major version of the Android NDK r28 that VioletOS uses on a Mac.
# libclang-rt-19-dev has the compiler-rt builtins its musl programs link with.
# The first two calls have no certificates to check the server with; apt checks
# the archive's signature either way.
RUN export DEBIAN_FRONTEND=noninteractive; \
    sed -i 's|http://ports.ubuntu.com/ubuntu-ports/|https://snapshot.ubuntu.com/ubuntu/20261221T000000Z/|' \
      /etc/apt/sources.list.d/ubuntu.sources; \
    apt-get -qq -o Acquire::https::Verify-Peer=false update; \
    apt-get -qq -o Acquire::https::Verify-Peer=false install -y --no-install-recommends ca-certificates; \
    apt-get -qq install -y --no-install-recommends \
      clang-19 libclang-rt-19-dev lld-19 llvm-19 gcc libc6-dev \
      cmake device-tree-compiler libxml2-utils make ninja-build patch pkgconf \
      python3 python3-venv \
      brotli curl git jq openssh-client openssl rsync unzip xz-utils zstd; \
    rm -rf /var/lib/apt/lists/*

# 1.91.1 builds the system and the apps, 1.98.0 the Ladybird browser and the phone's shell.
ENV RUSTUP_HOME=/opt/rustup RUSTUP_TOOLCHAIN=1.98.0
RUN --mount=type=bind,from=downloads,target=/dl \
    export CARGO_HOME=/opt/cargo; \
    /dl/rustup-init -y -q --no-modify-path --profile minimal \
      --default-toolchain 1.98.0 --target aarch64-unknown-linux-musl; \
    /opt/cargo/bin/rustup toolchain install 1.91.1 --profile minimal \
      --target aarch64-unknown-none --target aarch64-unknown-linux-musl

RUN --mount=type=bind,from=downloads,target=/dl \
    mkdir -p /opt/zig-0.17.0 /opt/zig-0.17.1 /opt/node /opt/pnpm; \
    tar -xf /dl/zig.tar.xz -C /opt/zig-0.17.0 --strip-components=1; \
    tar -xf /dl/zig-tools.tar.xz -C /opt/zig-0.17.1 --strip-components=1; \
    tar -xf /dl/go.tar.gz -C /opt; \
    tar -xf /dl/node.tar.xz -C /opt/node --strip-components=1; \
    tar -xf /dl/pnpm.tgz -C /opt/pnpm --strip-components=1; \
    tar -xf /dl/pnpm-exe.tgz -C /opt/pnpm --strip-components=1 package/pnpm; \
    ln -s /opt/pnpm/pnpm /opt/node/bin/pnpm

# For the job that puts the site online.
COPY wrangler /opt/wrangler/
RUN export PATH="/opt/node/bin:$PATH" HOME=/tmp/home; \
    cd /opt/wrangler; \
    pnpm install --frozen-lockfile --prod --package-import-method=copy; \
    ln -s /opt/wrangler/node_modules/.bin/wrangler /opt/node/bin/wrangler; \
    rm -rf /tmp/home

# The kernel build's Python packages, which `make setup` would install.
COPY requirements.txt requirements-sel4.txt /opt/violetos/
RUN python3 -m venv /opt/violetos/venv; \
    pip() { /opt/violetos/venv/bin/pip --disable-pip-version-check --no-cache-dir "$@"; }; \
    pip install -q --require-hashes -r <(echo setuptools==80.10.2 \
      --hash=sha256:95b30ddfb717250edb492926c92b5221f7ef3fbcc2b07579bcd4a27da21d0173); \
    pip install -q --require-hashes --no-build-isolation -r /opt/violetos/requirements.txt

RUN --mount=type=bind,from=archives,target=/dl cp -r /dl /opt/violetos/archives; chmod -R a+rX /opt/violetos/archives
# Where a build keeps its files. A new volume takes over the mode, so any user can write there.
RUN install -d -m 1777 /work

ENV PATH=/opt/cargo/bin:/usr/lib/llvm-19/bin:/opt/zig-0.17.0:/opt/node/bin:/opt/go/bin:/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin

# The versions, for a log. A tool that does not start stops the build here.
RUN clang --version | head -1; ld.lld --version; cmake --version | head -1; dtc --version; ninja --version; \
    rustup toolchain list; python3 --version; go version; zig version; node --version; pnpm --version; wrangler --version; \
    test -f /usr/lib/llvm-19/lib/clang/19/lib/linux/libclang_rt.builtins-aarch64.a; \
    /opt/violetos/venv/bin/python -c 'import jinja2, jsonschema, lxml, ply, pyfdt, yaml, zopfli'
