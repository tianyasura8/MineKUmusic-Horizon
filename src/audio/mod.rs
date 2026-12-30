//! 音频底层基础（阶段三 M2 提供解码探测；M3 在此扩展完整流式解码、均衡器 DSP 与 cpal 输出）。

pub mod probe;

pub use probe::{decodable, kind, registry_probe};
