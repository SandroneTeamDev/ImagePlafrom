//! 统一错误模型
//!
//! 所有 core 错误都归到 `CoreError`，平台层（Kotlin/.NET）可据此做错误码映射与本地化文案。

use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("IO 错误: {0}")]
    Io(#[from] std::io::Error),

    #[error("格式错误: {0}")]
    Format(String),

    #[error("不支持的操作: {0}")]
    Unsupported(String),

    #[error("校验失败: {0}")]
    Checksum(String),

    #[error("压缩/解压失败: {0}")]
    Compression(String),

    #[error("路径错误: {0}")]
    Path(String),

    #[error("外部工具缺失: {0}（core 纯 Rust 实现应尽量避免依赖外部工具）")]
    MissingTool(String),

    #[error("用户取消")]
    Cancelled,

    #[error("任务错误: {0}")]
    Task(String),
}

impl CoreError {
    pub fn format(msg: impl Into<String>) -> Self {
        CoreError::Format(msg.into())
    }
    pub fn unsupported(msg: impl Into<String>) -> Self {
        CoreError::Unsupported(msg.into())
    }
    pub fn checksum(msg: impl Into<String>) -> Self {
        CoreError::Checksum(msg.into())
    }
    pub fn compression(msg: impl Into<String>) -> Self {
        CoreError::Compression(msg.into())
    }
}

pub type Result<T> = std::result::Result<T, CoreError>;

/// 结构化错误码（供平台层映射）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum ErrorCode {
    Io = 1,
    Format = 2,
    Unsupported = 3,
    Checksum = 4,
    Compression = 5,
    Path = 6,
    MissingTool = 7,
    Cancelled = 8,
    Task = 9,
}

impl From<&CoreError> for ErrorCode {
    fn from(e: &CoreError) -> Self {
        match e {
            CoreError::Io(_) => ErrorCode::Io,
            CoreError::Format(_) => ErrorCode::Format,
            CoreError::Unsupported(_) => ErrorCode::Unsupported,
            CoreError::Checksum(_) => ErrorCode::Checksum,
            CoreError::Compression(_) => ErrorCode::Compression,
            CoreError::Path(_) => ErrorCode::Path,
            CoreError::MissingTool(_) => ErrorCode::MissingTool,
            CoreError::Cancelled => ErrorCode::Cancelled,
            CoreError::Task(_) => ErrorCode::Task,
        }
    }
}

/// 带路径上下文的错误辅助
pub fn path_context(path: &PathBuf, e: std::io::Error) -> CoreError {
    CoreError::Io(std::io::Error::new(
        e.kind(),
        format!("{}: {}", path.display(), e),
    ))
}
