# ImagePlafrom

A next-generation universal Android firmware handling tool — GSI production, image processing, image testing (DSU).

📖 **完整项目文档：[PROJECT.md](PROJECT.md)** · 架构细节：[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)

## Architecture

- **`core/`** — Pure Rust core, zero external CLI tools:
  - Format detection (magic-based: ext4/erofs/f2fs/sparse/boot/dtb/vbmeta/zip/... 19 formats)
  - Android sparse pack/unpack
  - OTA payload extraction (full + incremental: SOURCE_COPY / BSDIFF / BROTLI_BSDIFF)
  - `.dat` / `.br` pack/unpack (sdat2img, img2sdat, brotli)
  - super.img (LP metadata) extraction
  - Filesystem extractors with SELinux labels: ext4 / F2FS / EROFS (incl. compressed)
  - Filesystem writers: ext4 (fstool), EROFS with **lz4hc compression** (rust-fs-erofs)
  - See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md)
- **`bindings/cabi/`** — JNI C ABI bindings (`libimageplafrom_jni.so`, ARM64 + x86_64).
- **`android/`** — Android platform adapter (Kotlin + Compose), TIK-style workspace UI:
  - Workspace with projects; unpack/pack menus with multi-select dialogs and live logs
  - Production `.so` files bundled in `app/src/main/jniLibs/`

Platform adapters consume the Rust core via C ABI (JNI / P-Invoke) or IPC; UI and OS-level integration stay in each platform's native language.

## Build

Core (with all writers):
```bash
cd core && cargo test --features writer-all
```

JNI shared libraries (requires cargo-ndk + ANDROID_NDK_HOME):
```bash
cd bindings/cabi
cargo ndk -t arm64-v8a build --release
cargo ndk -t x86_64 build --release
# copy target/*/release/libimageplafrom_jni.so into android/app/src/main/jniLibs/<abi>/
```

Android APK:
```bash
cd android && ./gradlew assembleDebug
```

## Notes

- `reference/` contains reference projects as **git submodules** (gitlinks only, no source copied). Clone with `git submodule update --init --recursive`.
- `out/` (build outputs) is intentionally **not version-controlled** (see `.gitignore`).
