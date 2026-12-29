# Dev/test image only. The real app is built natively on macOS.
FROM rust:slim-trixie
RUN apt-get update && apt-get install -y --no-install-recommends \
      pkg-config g++ make cmake libfreetype-dev libfontconfig-dev \
      libxkbcommon-x11-0 libxkbcommon-dev libx11-6 libx11-xcb1 libxcursor1 libxi6 libxrandr2 libxcb1 \
      mesa-vulkan-drivers xvfb xdotool xclip openbox imagemagick procps \
      git openssh-client openssh-server fish tcsh zsh vim-tiny fonts-dejavu-core fonts-noto-color-emoji \
    && rm -rf /var/lib/apt/lists/*
RUN rustup component add clippy rustfmt && rustup target add aarch64-apple-darwin
RUN useradd -m -u 1000 -s /bin/zsh dev && mkdir -p /target /cargo && chown dev /target /cargo
USER dev
# A Mac has a UTF-8 locale, and zsh does not print \u escapes without one.
ENV LANG=C.UTF-8
ENV CARGO_TARGET_DIR=/target CARGO_HOME=/cargo CARGO_BUILD_JOBS=2 PATH=/usr/local/cargo/bin:/usr/bin:/bin
WORKDIR /app
