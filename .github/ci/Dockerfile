# Its sway is new enough for ext-data-control, which the window reads the clipboard with.
FROM ubuntu:26.04
LABEL battlecruiser-ci=

# The last line is what it takes to show a window: a compositor, a software Vulkan driver, and one
# of the fonts gpui falls back to. It panics when it finds none. wl-clipboard has the picture that is pasted.
RUN apt-get update -q && apt-get install -y -q --no-install-recommends \
    ca-certificates curl gcc git jq libc6-dev nodejs pkg-config \
    libfontconfig-dev libxkbcommon-x11-dev \
    fonts-dejavu-core libvulkan1 mesa-vulkan-drivers sway wl-clipboard wtype

ENV RUSTUP_HOME=/opt/rustup PATH=/opt/cargo/bin:$PATH
COPY rust-toolchain.toml /opt/
RUN export CARGO_HOME=/opt/cargo && cd /opt \
    && curl -fsSL https://sh.rustup.rs \
    | sh -s -- -y --quiet --no-modify-path --default-toolchain none \
    && rustup toolchain install

# /kept outlives the container. Without debug info it is half the size. Without VK_DRIVER_FILES the
# Vulkan loader maps every driver of the package into the window.
ENV CARGO_HOME=/kept/cargo CARGO_TARGET_DIR=/kept/target \
    CARGO_PROFILE_DEV_DEBUG=0 CARGO_TERM_COLOR=always \
    VK_DRIVER_FILES=/usr/share/vulkan/icd.d/lvp_icd.json

# The user of the image with the id 1000, which is that of the runner too.
USER ubuntu
