import { invoke } from '@tauri-apps/api/core'

/** 后端错误结构（与 Rust ApiError 对应） */
export interface ApiErrorPayload {
  code?: string
  message?: string
  detail?: string
  retryable?: boolean
}

/** 带后端错误详情的 Error 类型 */
export class AppError extends Error {
  code?: string
  detail?: string
  retryable?: boolean
  constructor(message: string, code?: string, detail?: string, retryable?: boolean) {
    super(message)
    this.name = 'AppError'
    this.code = code
    this.detail = detail
    this.retryable = retryable
  }
}

/**
 * 调用 Tauri 命令。
 *
 * 后端命令统一返回 `Result<T, ApiError>`：成功时 invoke 直接得到 T，
 * 失败时 Promise 被 reject，reject 值就是 ApiError 对象。
 */
export async function call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
  try {
    return await invoke<T>(cmd, args)
  } catch (raw) {
    if (raw instanceof AppError) throw raw
    if (typeof raw === 'string') throw new AppError(raw)
    const e = (raw || {}) as ApiErrorPayload
    throw new AppError(e.message || '调用失败', e.code, e.detail, e.retryable)
  }
}

/** 安全调用：返回 null 而不抛异常 */
export async function tryCall<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T | null> {
  try {
    return await call<T>(cmd, args)
  } catch {
    return null
  }
}
