import { reactive } from 'vue'
import { check, type Update } from '@tauri-apps/plugin-updater'
import { relaunch } from '@tauri-apps/plugin-process'
import { getVersion } from '@tauri-apps/api/app'

export type UpdatePhase = 'idle' | 'checking' | 'uptodate' | 'available' | 'downloading' | 'ready' | 'error'

const AUTO_CHECK_KEY = 'wsldock_auto_update'

/** 全局更新状态：启动检查、手动检查、下载进度共用同一份 */
export const updateState = reactive({
  phase: 'idle' as UpdatePhase,
  current: '',
  version: '',
  notes: '',
  date: '',
  error: '',
  downloaded: 0,
  total: 0,
  progress: 0,
  lastChecked: 0,
})

let pending: Update | null = null
/** 用户点了"稍后"，本次会话不再用顶栏角标打扰 */
export const updateDismissed = reactive({ version: '' })
let autoCheckTimer: ReturnType<typeof setTimeout> | null = null

export function autoCheckEnabled(): boolean {
  return localStorage.getItem(AUTO_CHECK_KEY) !== '0'
}

export function setAutoCheck(on: boolean) {
  localStorage.setItem(AUTO_CHECK_KEY, on ? '1' : '0')
}

export async function loadCurrentVersion() {
  try {
    updateState.current = await getVersion()
  } catch {
    updateState.current = ''
  }
}

/** 检查更新。silent=true 时失败不打扰用户（离线/开发模式） */
export async function checkUpdate(silent = false) {
  if (['checking', 'downloading', 'ready'].includes(updateState.phase)) return
  updateState.phase = 'checking'
  updateState.error = ''
  try {
    const update = await check()
    updateState.lastChecked = Date.now()
    if (!update) {
      pending = null
      updateState.phase = 'uptodate'
      return
    }
    pending = update
    updateState.version = update.version
    updateState.notes = update.body || ''
    updateState.date = update.date || ''
    updateState.downloaded = 0
    updateState.total = 0
    updateState.progress = 0
    updateDismissed.version = ''
    updateState.phase = 'available'
  } catch (e) {
    updateState.phase = 'error'
    updateState.error = e instanceof Error ? e.message : String(e)
    if (!silent) console.warn('[wsldock] 检查更新失败', e)
  }
}

/** 下载并在后台完成安装，安装完成后由用户确认重启 */
export async function downloadAndInstall() {
  if (!pending || updateState.phase === 'downloading') return
  updateState.phase = 'downloading'
  updateState.error = ''
  updateState.progress = 0
  updateState.downloaded = 0
  updateState.total = 0
  try {
    await pending.download((event) => {
      if (event.event === 'Started') {
        updateState.total = event.data.contentLength || 0
      } else if (event.event === 'Progress') {
        updateState.downloaded += event.data.chunkLength
        updateState.progress = updateState.total
          ? Math.min(99, Math.round((updateState.downloaded / updateState.total) * 100))
          : 0
      } else if (event.event === 'Finished') {
        updateState.progress = 100
      }
    })
    await pending.install()
    updateState.phase = 'ready'
  } catch (e) {
    updateState.phase = 'error'
    updateState.error = e instanceof Error ? e.message : String(e)
  }
}

export async function restartApp() {
  try {
    await relaunch()
  } catch (e) {
    updateState.error = e instanceof Error ? e.message : String(e)
    updateState.phase = 'error'
  }
}

/** 应用启动后静默检查一次（默认开启，可关闭） */
export function scheduleStartupCheck(delay = 3000) {
  if (autoCheckTimer) clearTimeout(autoCheckTimer)
  if (!autoCheckEnabled()) return
  autoCheckTimer = setTimeout(() => {
    void checkUpdate(true)
  }, delay)
}

export function dismissUpdate() {
  updateDismissed.version = updateState.version
}
