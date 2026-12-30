//! 后台工作线程回传给游戏主线程的事件消息。

use crate::config::store::LoadOutcome;

#[derive(Debug)]
pub enum WorkerEvent {
    ConfigLoaded(Box<LoadOutcome>),
    /// `Ok(true)` = 写入了新内容；`Ok(false)` = 内容未变化跳过写盘；`Err` = 错误描述。
    ConfigSaved(std::result::Result<bool, String>),
}
