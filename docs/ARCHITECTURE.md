# ImagePlafrom 架构设计

## 总体分层

```
┌─────────────────────────────────────────────┐
│  平台对接层 (Platform Adapters)             │
│  Android/Kotlin (miuix UI) · Windows/.NET ·│
│  Linux (.NET/TUI) · CLI                     │
│  职责：UI、平台权限、系统集成、设备交互      │
└──────────────────┬──────────────────────────┘
                   │ C ABI (JNI/P-Invoke) 或 IPC (JSON-RPC)
┌──────────────────▼──────────────────────────┐
│  核心层 core/ (Pure Rust)                   │
│  职责：GSI 生产 · 镜像处理 · DSU 镜像准备    │
│  特性：无平台依赖、零外部工具、可测试、确定性│
└─────────────────────────────────────────────┘
```

**边界原则**：需要"调用操作系统"的逻辑放平台层；只做"读写字节/状态计算"的放 core。
例如 DSU 的 binder/权限调用在 Android 平台层，而 gzip 读大小、sparse 展开在 core。

## core 模块结构（已实现 v0.1.0）

| 模块 | 文件 | 职责 |
|------|------|------|
| `error` | `error.rs` | 统一错误 `CoreError` + 错误码 `ErrorCode`（平台层映射） |
| `contract` | `contract/mod.rs` | 任务 API (`TaskManager`) + 事件流 (`ProgressEvent`) + 能力探测 |
| `image::detect` | `image/detect.rs` | magic 格式探测 + gzip ISIZE |
| `image::sparse` | `image/sparse.rs` | Android sparse 解包（RAW/FILL/DONTCARE/CRC32 chunk） |
| `image::proto` | `image/proto.rs` | 最小 protobuf wire-format 解析（零 protoc 依赖） |
| `image::payload` | `image/payload.rs` | OTA payload.bin 解析 + 分区提取（REPLACE/XZ/BZ/ZSTD/ZERO） |
| `dat::transfer` | `dat/transfer.rs` | sdat2img：transfer.list + new.dat → img；brotli 解压 |
| `dat::pack` | `dat/pack.rs` | img2sdat：img → transfer.list + new.dat；brotli 压缩 |
| `superimg::lp` | `superimg/lp.rs` | super.img / LP metadata 解析 + 动态分区提取（SHA256 校验） |
| `fs::ext4` | `fs/ext4.rs` | ext2/3/4 只读解包（extent 树 / 目录 / 符号链接 / SELinux xattr） |
| `fs::f2fs` | `fs/f2fs.rs` | F2FS 只读解包（checkpoint / NAT / 地址映射 / LZ4/ZSTD 压缩簇） |
| `fs::erofs` | `fs/erofs.rs` | EROFS 只读解包（自研，flat_plain/inline / SELinux xattr） |
| `dsu::image` | `dsu/image.rs` | DSU 镜像辅助（gzip 原始大小、512 对齐校验） |
| `gsi` | `gsi/mod.rs` | GSI 管线阶段枚举（骨架，待填充） |

## 已实现能力

- ✅ 格式探测：sparse / payload / gzip / ext4 / erofs / raw
- ✅ sparse 展开：RAW / FILL / DONTCARE / CRC32 全部 chunk 类型，流式处理
- ✅ payload manifest 解析：CrAU 头 + protobuf（手写解析器，无外部工具）
- ✅ 分区提取：REPLACE / REPLACE_XZ / REPLACE_BZ / ZSTD / ZERO / DISCARD，sha256 校验
- ✅ 增量 OTA（BSDIFF 类）明确拒绝并提示
- ✅ gzip ISIZE 读原始大小（DSU 关键技巧）、512 对齐校验
- ✅ **`.dat` / `.br` 解打包**：`sdat2img`（transfer.list 解析 + new.dat 还原）、`img2sdat`（全-new 打包）、brotli 压缩/解压；往返测试通过
- ✅ **super.img 解包**：LP metadata（geometry + SHA256 校验 + 分区/extent 表）解析，动态分区提取，自动处理 sparse super
- ✅ **ext4 解包**：superblock / inode / extent 树 / 传统间接块 / 目录 / 符号链接 / inline_data / SELinux label，逐文件容错
- ✅ **F2FS 解包**：superblock / checkpoint / NAT / inode / 三层地址映射 / inline data / LZ4+ZSTD 压缩簇 / SELinux xattr
- ✅ **EROFS 解包**：自研（不用 extract.erofs），flat_plain/flat_inline 布局 / 目录 / SELinux xattr
- ✅ **sparse 打包**：`sparse_file`（raw → sparse，DONTCARE/FILL/RAW 贪心分块），往返测试通过
- ✅ 任务化 API + 事件流契约

**打包策略**：解包输出默认 raw 镜像；如需 sparse 用 `sparse_file` 独立转换（用户确认的工作流）。

**文件系统 writer（目录 → img）**：
- ✅ ext2/3/4：`build_ext_image`（可选 feature `writer`，基于 fstool 纯 Rust），目录→ext4→目录 往返测试通过
- ✅ EROFS：`build_erofs_image`（可选 feature `writer-erofs`，基于 erofs-builder 纯 Rust），含目录/符号链接/小文件内联，往返测试通过
- ✅ F2FS：`build_f2fs_image`（自研 mkfs.f2fs 纯 Rust 实现，`fs/f2fs_writer.rs`），目录→f2fs→目录 往返测试通过

F2FS writer 基于 f2fs-tools 的磁盘布局（superblock/checkpoint/NAT/SIT/SSA/node/dentry）用纯 Rust 重写，不调用 mkfs.f2fs。

F2FS reader 采用惰性地址生成（按需生成 need 个地址，nid=0 的空节点直接返回零而不递归展开 1018³），使解包性能提升约 6700 倍（38s → 0.01s）。修复了 reader 中多处偏移常量错误（NODE_FOOTER_OFFSET 4085→4072、INODE_ADDR_OFFSET 1602→360、NAT entry 索引、data_block 绝对地址语义等），使 reader 与真实 f2fs 布局一致。

启用方式：`cargo test --features writer-all`（ext4 + erofs 全开；F2FS writer 默认可用）。

## 构建与测试

```bash
cd core
cargo build      # 编译
cargo test       # 单元测试 + 端到端测试（7 项全通过）
```

cargo 镜像配置在 `~/.cargo/config.toml`（rsproxy），Rust 工具链通过清华镜像 rustup 安装。

## 铁律：彻底摒弃 Python 式脚本化

> Core **绝不允许**像 Python 脚本那样"调用零散的外部工具"来完成工作。
> 所有功能必须在进程内用纯 Rust 代码/crate 实现。

具体约束（已审计通过）：
- ❌ 不使用 `std::process::Command` / shell / 任何外部可执行文件
- ❌ 不依赖 `-sys` 系列 C 库绑定（无 xz2/bzip2/zstd 这类 C 包装）
- ❌ 不使用 protoc/prost 等外部构建工具（protobuf 手写解析）
- ✅ 压缩全部纯 Rust crate：`lzma-rs`（XZ）、`bzip2-rs`、`ruzstd`（ZSTD）、`brotli`
- ✅ 哈希 `sha2`、错误 `thiserror`，均为纯 Rust
- ✅ `tempfile` 仅为 dev-dependency（测试用），不进生产二进制

审计命令：
```bash
grep -rn "Command::new\|std::process" src/     # 必须为空
cargo tree | grep -iE "\-sys"                   # 生产依赖必须无 -sys
```

## 依赖策略

- 压缩（纯 Rust）：lzma-rs / bzip2-rs / ruzstd / brotli / lz4_flex
- 哈希：sha2；错误：thiserror
- protobuf：手写 wire-format 解析器（零 protoc）
- 生产依赖树无 `*::sys` C 绑定，无外部进程调用

## 平台对接层对接方式

### Android（Kotlin + miuix）
- **已实现**：`bindings/cabi`（JNI，jni crate）→ `libimageplafrom_jni.so`（ARM64 + x86_64，cargo-ndk 编译）
- Kotlin 侧 `Core.kt` 声明 native 方法，`Workspace.kt` 实现 TIK 式项目工作区（`/sdcard/ImagePlafrom/Project-<名称>/`）
- UI：项目列表 → 项目页自动分类文件（IMG/BR/DAT/Payload/Super），IMG 自动探测文件系统解包；打包界面支持文件系统选择、大小(自动/指定)、输出格式(img/sparse/dat/br)、br 压缩等级
- 包名 `SandroneDevTeam.ImagePlafrom`，版本 `Alpha-α`
- DSU 系统交互（binder/权限）留在 Kotlin 层（待实现）

### Windows（.NET）
- P/Invoke 调用 C ABI，或 stdio JSON-RPC IPC
- 事件流映射为 .NET event / IObservable

## 后续路线

1. 填充 GSI 管线：文件系统解包（ext4/erofs 纯 Rust 驱动）→ 补丁 → 合并 → 打包
2. C ABI / IPC 绑定层（`bindings/`）
3. Android 平台层接入（当前 `android/` 的 miuix UI 已就绪，只待 Core 接通）
4. 桌面端（Windows .NET / Linux）
