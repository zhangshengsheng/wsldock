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

/** 把后端错误转成可读文案：后端 message 是概览，真正原因在 detail 里 */
export function errorText(e: unknown): string {
  const err = e as AppError
  if (err?.detail) return `${err.message || '调用失败'}（${err.detail}）`
  return err?.message || String(e)
}

/**
 * 带重试的调用。
 * 用于"引擎刚启动/容器运行时短暂不可用"这类瞬时失败：dockerd 冷启动要十几秒，
 * 用户此时点开列表会立刻失败，重试几次即可恢复，不必让用户手点重试。
 */
export async function callRetry<T>(
  cmd: string,
  args: Record<string, unknown> = {},
  times = 3,
  delay = 1200
): Promise<T> {
  let last: unknown
  for (let i = 0; i < times; i++) {
    try {
      return await call<T>(cmd, args)
    } catch (e) {
      last = e
      if (i < times - 1) await new Promise((r) => setTimeout(r, delay))
    }
  }
  throw last
}
