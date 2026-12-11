# Building from source

Linux x86-64, Rust, Tauri CLI 2, WebKitGTK 4.1 development
libraries, Clang, OpenSSL and OpenCL development headers
are required.

Build the engine:

    cd engine
    OPENCL_INCLUDE=/usr/include \
    OPENCL_LIB=/usr/lib/x86_64-linux-gnu \
    CARGO_PROFILE_RELEASE_DEBUG=0 \
    cargo build --release --locked --bin quantum-btc

    cd ..
    mkdir -p src-tauri/bin
    install -m 755 engine/target/release/quantum-btc \
      src-tauri/bin/quantum-btc-x86_64-unknown-linux-gnu

Build the desktop application:

    cargo tauri build --bundles deb,appimage

A compatible AMD OpenCL driver and readable CPU/GPU
temperature sensors are required for mining.
Tested with Mesa Rusticl on AMD Radeon Renoir.
