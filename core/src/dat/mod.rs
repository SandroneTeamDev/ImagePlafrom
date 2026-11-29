//! .dat / .br 镜像解包与打包
//!
//! 参考 TIK (ColdWindScholar) 的 sdat2img v1.3 / img2sdat 实现，纯 Rust 重写。
//!
//! Android OTA 的 `.new.dat` 是一种"块传输"格式：
//!   - `<name>.transfer.list`：文本，描述如何将 new.dat 的块写入目标镜像
//!   - `<name>.new.dat`：二进制块数据（无头，纯块拼接）
//!   - `<name>.new.dat.br`：上述 dat 的 brotli 压缩版
//!
//! transfer.list 格式：
//!   第 1 行：version (1~4)
//!   第 2 行：total blocks
//!   version>=2 时第 3/4 行：stash 数量、最大 stash 块数
//!   后续每行：`<cmd> <rangeset>`
//!     - rangeset: `N,b0,e0,b1,e1,...`（N 为区间对数，后跟 N 组 [begin,end) 块区间）
//!     - cmd: new / zero / erase（本实现关心 new 和 zero；erase 语义为留洞）

pub mod transfer;
pub mod pack;

pub use transfer::{sdat2img, decompress_br, unpack_br_to_img, parse_transfer_list, TransferList, TransferCommand};
pub use pack::{img2sdat, compress_br, pack_img_to_br};
