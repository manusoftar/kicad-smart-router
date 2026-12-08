FROM ubuntu:24.04

ARG DEBIAN_FRONTEND=noninteractive
ARG USERNAME=ubuntu

ENV LANG=C.UTF-8 \
    LC_ALL=C.UTF-8 \
    RUSTUP_HOME=/usr/local/rustup \
    CARGO_HOME=/usr/local/cargo \
    PATH=/usr/local/cargo/bin:$PATH

# Compiladores nativos, Python 3 y utilidades de desarrollo
RUN apt-get update && apt-get install -y --no-install-recommends \
        build-essential \
        clang \
        lld \
        cmake \
        ninja-build \
        pkg-config \
        gdb \
        libssl-dev \
        python3 \
        python3-pip \
        python3-venv \
        python3-dev \
        git \
        curl \
        ca-certificates \
        gnupg \
        sudo \
        openssh-client \
        less \
        vim \
        jq \
        unzip \
        zip \
        locales \
    && rm -rf /var/lib/apt/lists/*

# Usuario no-root (Ubuntu 24.04 ya trae "ubuntu" con UID 1000) con sudo sin contraseña
RUN echo "$USERNAME ALL=(root) NOPASSWD:ALL" > /etc/sudoers.d/$USERNAME \
    && chmod 0440 /etc/sudoers.d/$USERNAME

# Rust stable (instalación global, escribible por el usuario)
RUN curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y \
        --default-toolchain stable --profile default \
        -c rust-src -c rust-analyzer \
    && chown -R $USERNAME:$USERNAME $RUSTUP_HOME $CARGO_HOME

USER $USERNAME
WORKDIR /workspaces/Kicad_smart_router
