//! 统一 API 错误结构
//!
//! Tauri 2 要求带引用参数（如 `State<'_, T>`）的 async 命令必须返回标准
//! `Result<T, E>`，因此统一使用 `ApiResponse<T> = Result<T, ApiError>`。
//! 前端 invoke 在 Err 时会 reject，由 services/tauri.ts 的 call() 统一转成 AppError。

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retryable: Option<bool>,
}

impl ApiError {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.to_string(),
            message: message.into(),
            detail: None,
            retryable: None,
        }
    }
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
    pub fn retryable(mut self, r: bool) -> Self {
        self.retryable = Some(r);
        self
    }
}

pub type ApiResponse<T> = Result<T, ApiError>;

pub fn ok<T: Serialize>(data: T) -> ApiResponse<T> {
    Ok(data)
}

pub fn err<T: Serialize>(e: ApiError) -> ApiResponse<T> {
    Err(e)
}
