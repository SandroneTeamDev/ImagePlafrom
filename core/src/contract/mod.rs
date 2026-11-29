//! 对外 API 契约
//!
//! 平台层（Kotlin / .NET / CLI）通过这一层与 core 交互。
//! 设计目标：任务化 + 事件流 + 能力探测，便于任何语言绑定。

use crate::error::Result;
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// 任务状态
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskStatus {
    Created,
    Running,
    Succeeded,
    Failed(String),
    Cancelled,
}

/// 进度事件（平台层订阅后更新 UI）
#[derive(Debug, Clone)]
pub enum ProgressEvent {
    Started { task_id: u64 },
    Progress { task_id: u64, percent: u8, message: String },
    Log { task_id: u64, level: LogLevel, message: String },
    Completed { task_id: u64, artifacts: Vec<String> },
    Failed { task_id: u64, error: String },
    Cancelled { task_id: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Trace,
    Debug,
    Info,
    Warn,
    Error,
}

/// 事件监听器 trait：平台层实现它来接收事件
pub trait EventListener: Send + Sync {
    fn on_event(&self, event: ProgressEvent);
}

/// 任务配置（键值对，避免复杂跨语言类型）
pub type TaskConfig = HashMap<String, String>;

/// 任务管理器：core 对外暴露的统一入口
pub struct TaskManager {
    next_id: AtomicU64,
    tasks: Arc<Mutex<HashMap<u64, TaskStatus>>>,
    listeners: Arc<Mutex<Vec<Box<dyn EventListener>>>>,
}

impl Default for TaskManager {
    fn default() -> Self {
        Self::new()
    }
}

impl TaskManager {
    pub fn new() -> Self {
        TaskManager {
            next_id: AtomicU64::new(1),
            tasks: Arc::new(Mutex::new(HashMap::new())),
            listeners: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// 注册事件监听器
    pub fn add_listener(&self, listener: Box<dyn EventListener>) {
        self.listeners.lock().unwrap().push(listener);
    }

    fn emit(&self, event: ProgressEvent) {
        for l in self.listeners.lock().unwrap().iter() {
            l.on_event(event.clone());
        }
    }

    /// 创建任务
    pub fn create_task(&self, _kind: &str, config: TaskConfig) -> Result<u64> {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        self.tasks.lock().unwrap().insert(id, TaskStatus::Created);
        self.emit(ProgressEvent::Log {
            task_id: id,
            level: LogLevel::Debug,
            message: format!("任务已创建，配置项 {} 个", config.len()),
        });
        Ok(id)
    }

    /// 查询任务状态
    pub fn get_status(&self, id: u64) -> Option<TaskStatus> {
        self.tasks.lock().unwrap().get(&id).cloned()
    }

    /// 标记任务完成（供具体任务实现调用）
    pub fn complete(&self, id: u64, artifacts: Vec<String>) {
        self.tasks
            .lock()
            .unwrap()
            .insert(id, TaskStatus::Succeeded);
        self.emit(ProgressEvent::Completed { task_id: id, artifacts });
    }

    /// 标记任务失败
    pub fn fail(&self, id: u64, error: String) {
        self.tasks
            .lock()
            .unwrap()
            .insert(id, TaskStatus::Failed(error.clone()));
        self.emit(ProgressEvent::Failed { task_id: id, error });
    }

    /// 取消任务
    pub fn cancel(&self, id: u64) {
        self.tasks.lock().unwrap().insert(id, TaskStatus::Cancelled);
        self.emit(ProgressEvent::Cancelled { task_id: id });
    }

    /// 报告进度
    pub fn report_progress(&self, id: u64, percent: u8, message: impl Into<String>) {
        self.emit(ProgressEvent::Progress {
            task_id: id,
            percent,
            message: message.into(),
        });
    }
}

/// 能力探测：core 支持的镜像格式与功能
pub fn supported_formats() -> &'static [&'static str] {
    &[
        "android-sparse", "ota-payload", "gzip-image", "ext4-image", "erofs-image",
        "f2fs-image", "super-image", "boot-image", "vendor-boot-image", "dtb-image",
        "dtbo-image", "vbmeta-image", "ota-dat-br", "zip-archive", "ozip-image",
        "xz-image", "zstd-image", "bzip2-image", "lz4-image",
    ]
}

/// core 版本信息
pub fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
