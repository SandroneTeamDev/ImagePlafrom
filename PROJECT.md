# ImagePlafrom — 项目完整文档

> 下一代通用 Android 固件处理工具：GSI 制作、镜像处理、OTA 解析、DSU 镜像准备。
>
> 版本：`core 0.1.0` · Android `Alpha-α` · 许可证 GPL-3.0-or-later

---

## 目录

1. [项目定位](#1-项目定位)
2. [整体架构](#2-整体架构)
3. [Core 核心层（Rust）](#3-core-核心层rust)
4. [JNI 绑定层](#4-jni-绑定层)
5. [Android 应用层](#5-android-应用层)
6. [构建指南](#6-构建指南)
7. [测试](#7-测试)
8. [使用流程](#8-使用流程)
9. [参考与设计原则](#9-参考与设计原则)

---

## 1. 项目定位

ImagePlafrom 是一个**纯 Rust 内核 + 多平台适配层**的 Android 固件工具集。核心设计目标：

- **零外部工具**：Core 不调用任何命令行程序（无 `mkfs.erofs`、`simg2img`、`brotli` 等外部二进制），全部用纯 Rust 实现或纯 Rust crate。
- **平台无关**：Core 只做"读写字节 / 状态计算"，涉及操作系统权限、binder、设备交互的逻辑留在平台层。
- **可测试**：所有 Core 能力都有端到端测试镜像往返验证。
- **TIK 风格工作流**：解包看文件、打包看目录，同一项目两种视角（参考 TIK / DNA 工程菜单的交互范式）。

能力总览：

| 领域 | 能力 |
|------|------|
| 格式检测 | 19 种魔数识别（ext4/erofs/f2fs/sparse/boot/dtb/vbmeta/zip/压缩格式等） |
| Android sparse | 展开（unsparse）、打包（sparsePack） |
| OTA payload | 全量提取 + 增量提取（SOURCE_COPY / BSDIFF / BROTLI_BSDIFF） |
| dat / br | sdat2img、img2sdat、brotli 压缩/解压、一步打包 |
| super.img | LP 元数据解析、动态分区列表与解包 |
| 文件系统读取 | ext4 / F2FS / EROFS（含压缩）只读提取，保留 SELinux label |
| 文件系统写入 | ext4（fstool）、EROFS（rust-fs-erofs，支持 lz4hc 压缩）、F2FS |
| GSI / DSU | gzip 原始大小读取、镜像对齐检查 |

---

## 2. 整体架构

```
┌──────────────────────────────────────────────┐
│  平台适配层 (Platform Adapters)              │
│  Android (Kotlin + Compose) · CLI · (未来)   │
│  职责：UI、权限、设备集成、文件选择           │
└──────────────────┬───────────────────────────┘
                   │ JNI (C ABI) / 未来 IPC
┌──────────────────▼───────────────────────────┐
│  bindings/cabi — JNI 绑定                    │
│  libimageplafrom_jni.so (ARM64 + x86_64)     │
│  panic 捕获、类型桥接                        │
└──────────────────┬───────────────────────────┘
                   │ Rust API
┌──────────────────▼───────────────────────────┐
│  core/ — 纯 Rust 核心 (零外部工具)           │
│  image · dat · fs · superimg · dsu · gsi     │
└──────────────────────────────────────────────┘
```

三层职责：

- **core/**：纯计算与字节处理，无平台依赖、无进程调用、确定性输出。
- **bindings/cabi/**：把 Rust API 暴露为 JNI 函数，捕获 panic 避免跨 FFI 崩溃。
- **android/**：Compose UI，实现工作区、解包/打包弹窗、实时日志。

---

## 3. Core 核心层（Rust）

路径：`core/`，crate 名 `imageplafrom_core`，版本 0.1.0。

### 3.1 模块总表

| 模块 | 文件 | 职责 |
|------|------|------|
| `error` | `src/error.rs` | 统一错误类型 `CoreError`、`ErrorCode`、路径上下文 |
| `image::detect` | `src/image/detect.rs` | 19 种格式魔数检测、gzip ISIZE |
| `image::sparse` | `src/image/sparse.rs` | Android sparse 展开/打包 |
| `image::payload` | `src/image/payload.rs` | OTA payload manifest 解析、全量/增量分区提取 |
| `image::proto` | `src/image/proto.rs` | protobuf wire format 解析（varint / bytes / messages） |
| `image::bsdiff` | `src/image/bsdiff.rs` | BSDIFF40 / BSDF2 patch 应用（bspatch） |
| `dat::transfer` | `src/dat/transfer.rs` | transfer.list 解析、sdat2img、brotli 解压、一步解包 |
| `dat::pack` | `src/dat/pack.rs` | img2sdat、brotli 压缩、一步打包(img→dat→br) |
| `fs::ext4` | `src/fs/ext4.rs` | ext4 只读提取（inode / xattr / SELinux label） |
| `fs::f2fs` | `src/fs/f2fs.rs` | F2FS 只读提取 |
| `fs::erofs` | `src/fs/erofs.rs` | EROFS 只读提取（含压缩数据） |
| `fs::writer` | `src/fs/writer.rs` | 通用镜像构建入口（按 fs_type 分派） |
| `fs::f2fs_writer` | `src/fs/f2fs_writer.rs` | F2FS 镜像写入（简化布局） |
| `fs::erofs_writer` | `src/fs/erofs_writer.rs` | EROFS lz4hc 压缩写入（rust-fs-erofs） |
| `superimg::lp` | `src/superimg/lp.rs` | LP 元数据解析、动态分区 |
| `dsu::image` | `src/dsu/image.rs` | gzip 原始大小、镜像对齐检查 |
| `contract` | `src/contract/mod.rs` | 任务状态机、进度事件、日志级别、能力列表 |

### 3.2 格式检测（detect）

基于魔数与偏移识别，**19 种格式**：

- 文件系统：ext4（`0x53EF`@1080）、erofs（`E2 E1 F5 E0`@1024）、f2fs（`10 20 F5 F2`@1024）、sparse（`3A FF 26 ED`）、super（gDla 标记）
- 启动相关：boot（`ANDROID!`）、vendor_boot（`VNDRBOOT`）、dtb、dtbo、vbmeta
- 压缩/归档：gzip、xz、zstd、bzip2、lz4、zip、ozip、7z
- OTA：payload（`CrAU`）

核心函数：
```rust
pub fn detect_format(path: &Path) -> Result<ImageFormat>;
pub fn detect_from_bytes(data: &[u8]) -> ImageFormat;
pub fn gzip_isize(path: &Path) -> Result<u32>;
```

### 3.3 OTA payload（全量 + 增量）

支持两种提取：

- `extract_partition()` — 全量 OTA：REPLACE / REPLACE_XZ / REPLACE_BZ / ZSTD / ZERO / DISCARD
- `extract_partition_diff()` — 增量 OTA：额外支持 SOURCE_COPY / SOURCE_BSDIFF / BROTLI_BSDIFF（需旧镜像作为源）

增量操作的 bspatch 实现支持 BSDIFF40 和 BSDF2 两种 patch 格式，压缩算法支持 none / bzip2 / brotli。

### 3.4 dat / br

```rust
// 解包
sdat2img(transfer, dat, output)        // dat → raw img
decompress_br(br, output)              // br → dat
unpack_br_to_img(br, transfer, output) // 一步：br → img

// 打包
img2sdat(img, transfer, dat)           // img → dat
compress_br(dat, br, quality)          // dat → br
pack_img_to_br(img, transfer, dat, br, quality) // 一步：img → dat → br
```

### 3.5 文件系统写入

- **ext4**：`build_image(..., FsType::Ext4, block_size, size_mb)` — 基于 fstool。
- **EROFS**：`build_erofs_with_compression(src, out, block_size, algo, level)` — 基于 rust-fs-erofs，`algo` 支持 `none` / `lz4hc`，level 1-12（对应 `mkfs.erofs -zlz4hc,LEVEL`）。
- **F2FS**：`build_image(..., FsType::F2fs, ...)`。

> 注意：ext4/f2fs 格式化需要约 30% 元数据开销，打包大小必须留足余量（Android 层 `calcSizeMb` 已处理）。

### 3.6 Features

```toml
default        = []
writer         = ["dep:fstool"]                        # ext2/3/4 写入
writer-erofs   = ["dep:erofs-builder", "dep:tokio"]    # EROFS 基础写入
writer-erofs-compress = ["dep:rust-fs-erofs"]          # EROFS lz4hc 压缩写入
writer-all     = ["writer", "writer-erofs", "writer-erofs-compress"]
```

依赖原则：全部纯 Rust crate，无 C 库绑定、无外部进程调用。

---

## 4. JNI 绑定层

路径：`bindings/cabi/`，产物 `libimageplafrom_jni.so`（ARM64 + x86_64）。

设计要点：

- 所有 JNI 函数用 `catch(default, ...)` 包裹，Rust panic 转成默认值返回，避免跨 FFI 边界导致 App 闪退。
- `get_str()` 安全读取 JString，`err_to_jstring()` 输出错误字符串。

暴露的 JNI 函数（约 30 个），按类别：

| 类别 | 函数 |
|------|------|
| 版本/能力 | `coreVersion`, `banner`, `supportedFormats`, `detectFormat`, `detectFormatBytes` |
| sparse | `isSparse`, `unsparse`, `sparsePack`, `checkAlignment` |
| payload | `listPartitions`, `extractPartition`, `extractPartitionDiff` |
| super | `listSuperPartitions`, `unpackSuper` |
| dat/br | `unpackDatBr`, `sdat2img`, `decompressBr`, `compressBr`, `packImgToDat`, `packImgToBr` |
| 文件系统 | `extractExt4`, `extractErofs`, `extractF2fs`, `buildFsImage`, `buildErofsCompressed`, `autoSize`, `gzipOriginalSize` |

Cargo feature：`erofs-compress`（默认开启）控制 `buildErofsCompressed` 是否编入。

---

## 5. Android 应用层

路径：`android/`，包名 `SandroneDevTeam.ImagePlafrom`，`compileSdk 34` / `minSdk 24`，Compose UI。

### 5.1 源码文件

| 文件 | 职责 |
|------|------|
| `Core.kt` | JNI 声明 + Logged 包装（每次调用记录到 `callLog`） |
| `Workspace.kt` | 工作区管理、项目 CRUD、文件分类扫描、Project 数据类 |
| `TikLogic.kt` | TIK 风格解包/打包逻辑：文件识别、解包到目录、打包元数据(config) |
| `UriResolver.kt` | Android URI → 真实路径转换 |
| `MainActivity.kt` | 全部 Compose UI |

### 5.2 工作区模型

- 根目录：`/sdcard/ImagePlafrom/`
- 每个项目：`Project-<名称>/`，含 `config/`（打包元数据）、`output/`（产物）
- 解包时把"目录名 → 文件系统类型"写入 `config/<name>_fs_config`，打包时据此识别分区目录。

### 5.3 UI 结构

- **工作区首页**：项目列表（显示文件数、大小、修改时间）、搜索、排序（名称/时间/大小）、多选批量删除、新建项目、空状态引导。
- **项目页**：解包 / 打包 / 调试日志三大入口。
- **解包弹窗**：分解 img / br / dat / payload / super，多选文件 + 格式标签 + 删除源文件选项。
- **打包弹窗**：合成 img-dat-br，多选目录 + 文件系统覆盖 + 输出格式(img/dat/br) + 块大小 + 大小模式 + br 等级 + erofs 压缩。
- **实时日志面板**：所有处理界面底部，500ms 自动刷新、可折叠、复制。

---

## 6. 构建指南

### 6.1 Core

```bash
cd core
cargo build --features writer-all
cargo test --features writer-all
```

### 6.2 JNI 动态库

需要 `cargo-ndk` 和 `ANDROID_NDK_HOME`：

```bash
cd bindings/cabi
cargo ndk -t arm64-v8a build --release
cargo ndk -t x86_64 build --release
# 复制到 android/app/src/main/jniLibs/<abi>/
```

### 6.3 Android APK

```bash
cd android
export JAVA_HOME=/path/to/jdk21
./gradlew assembleDebug
# 产物复制到 out/apk/
```

> `out/` 和构建产物均在 `.gitignore` 中，不纳入版本控制。

---

## 7. 测试

Core 有 10 个测试文件、35+ 项端到端测试：

| 测试文件 | 覆盖 |
|----------|------|
| `dat_e2e.rs` | img↔dat↔br 往返、transfer.list、一步打包 |
| `sparse_e2e.rs` / `sparse_pack_e2e.rs` | sparse 展开/打包 |
| `payload` 相关（integration.rs） | payload 解析与分区提取 |
| `incremental_ota_e2e.rs` | SOURCE_COPY / BSDIFF 增量操作 |
| `ext4_e2e.rs` / `writer_e2e.rs` | ext4 构建与往返 |
| `f2fs_writer_e2e.rs` | F2FS 写入 |
| `super_e2e.rs` | super.img LP 元数据 |
| `pack_verify.rs` | 打包校验 |

全部通过：`cargo test --features writer-all`。

---

## 8. 使用流程

典型工作流（TIK 风格）：

```
1. 新建项目（或把文件放入 /sdcard/ImagePlafrom/Project-<名称>/）
2. 解包：
   项目 → 解包 → 分解 img/br/dat/payload/super
   → 弹窗多选文件（自动识别格式标签）→ 确定
   → 解包到同名目录，自动记录 fs 类型到 config/
3. 打包：
   项目 → 打包 → 合成 img-dat-br
   → 弹窗多选分区目录 → 选文件系统/格式/块大小/压缩
   → 确定 → 产物在 output/
4. 全过程底部实时日志可观测
```

---

## 9. 参考与设计原则

### 9.1 参考项目

`reference/` 目录收录了用于研究的项目（TIK、DNA/MIO-KITCHEN、payload-dumper、mysticgsi、DSU-Sideloader-Plus、Updater-KMP 等）。这些作为 **git submodule** 纳入版本控制——只记录各仓库的 commit hash（gitlink），不复制实际源码内容。克隆后可用 `git submodule update --init --recursive` 拉取。

关键借鉴：

- **TIK**：解包/打包的项目隔离模型、按魔数识别文件类型、`config` 记录分区 fs 类型。
- **DNA 工程菜单**：分解/合成菜单的分类、多选弹窗交互、打包参数项。
- **payload-dumper**：OTA payload 操作码与 BSDF2 patch 格式。

### 9.2 设计原则

1. Core 零外部工具、零平台依赖。
2. 需要系统调用的逻辑放平台层，纯字节计算放 core。
3. 所有 JNI 调用捕获 panic，绝不跨 FFI 传播。
4. 关键处理有端到端测试，镜像往返验证。
5. UI 交互对齐参考工具的手感（功能驱动 + 多选弹窗 + 实时反馈）。
