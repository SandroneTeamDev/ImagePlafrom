//! GSI 生产管线骨架
//!
//! 完整管线：探测 → 解包 → 文件系统解析 → 补丁 → 分区合并 → 打包/签名。
//! 当前阶段定义好阶段枚举与任务描述，后续逐步填充各阶段纯 Rust 实现。

/// GSI 管线阶段（供平台层展示进度）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GsiStage {
    Detect,
    Extract,
    Unpack,
    Patch,
    Prepare,
    Build,
    Sign,
    Done,
}

impl GsiStage {
    pub fn as_str(&self) -> &'static str {
        match self {
            GsiStage::Detect => "探测格式",
            GsiStage::Extract => "提取固件",
            GsiStage::Unpack => "解包分区",
            GsiStage::Patch => "应用补丁",
            GsiStage::Prepare => "准备文件系统",
            GsiStage::Build => "构建镜像",
            GsiStage::Sign => "AVB 签名",
            GsiStage::Done => "完成",
        }
    }
}

/// 管线阶段总数（进度百分比分母）
pub const STAGE_COUNT: u8 = GsiStage::Done as u8 + 1;
