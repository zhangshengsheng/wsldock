import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { call, tryCall } from '@/services/tauri'
import type { HealthReport, Distro, Task } from '@/types'
import { listen } from '@tauri-apps/api/event'

export type ToastType = 'ok' | 'err' | 'info'

export const useAppStore = defineStore('app', () => {
  const distro = ref('')
  const user = ref('')
  const apiOnline = ref(false)
  const health = ref<HealthReport | null>(null)
  const engineInfo = ref<Record<string, unknown> | null>(null)
  const distros = ref<Distro[]>([])
  // 深色为默认主题；用户手动切换后记住选择
  const dark = ref(localStorage.getItem('wsldock_theme') !== 'light')
  const loading = ref(false)
  const lastError = ref('')
  const tasks = ref<Task[]>([])

  // 代理设置（本地持久化）
  const prefixTemplate = ref<string>(localStorage.getItem('wsldock_prefix') || '')

  // 操作日志（全局保留：切换页面不丢失，安装/迁移/引擎操作共用）
  const opLog = ref('')
  function appendOpLog(text: string) {
    opLog.value = opLog.value ? `${opLog.value}\n${text}` : text
  }
  function clearOpLog() { opLog.value = '' }

  const engineStatusText = computed(() =>
    apiOnline.value ? '已连接' : (loading.value ? '连接中' : '未连接')
  )

  async function refreshHealth() {
    if (loading.value) return
    loading.value = true
    try {
      const h = await call<HealthReport>('health_check')
      health.value = h
      apiOnline.value = h.api_online
      lastError.value = ''
    } catch (e) {
      apiOnline.value = false
      lastError.value = (e as Error).message
    } finally {
      loading.value = false
    }
    scheduleRetry()
  }

  // 引擎未就绪时自动补测几次：WSL 冷启动后 dockerd 需要十几秒才 active，
  // 只靠 15 秒轮询会让用户长时间看到"未连接"。
  let retryTimer: ReturnType<typeof setTimeout> | null = null
  let retryCount = 0
  function scheduleRetry() {
    if (apiOnline.value) { retryCount = 0; return }
    if (retryCount >= 5) return
    retryCount++
    if (retryTimer) clearTimeout(retryTimer)
    retryTimer = setTimeout(() => { refreshHealth() }, 3000)
  }

  async function refreshDistros() {
    try {
      distros.value = (await call<Distro[]>('wsl_list_distros')) || []
    } catch (e) {
      // 单条命令失败不应让整个初始化崩掉，退回到状态接口再试一次
      console.warn('[wsldock] wsl_list_distros 失败，改用 wsl_get_status', e)
      const st = await tryCall<{ distros?: Distro[] }>('wsl_get_status')
      distros.value = st?.distros || []
    }
    if (!distro.value && distros.value.length) {
      distro.value = distros.value.find(d => d.is_default)?.name || distros.value[0].name
      await call('set_distro', { distro: distro.value })
    }
  }

  async function init() {
    await refreshDistros()
    await refreshHealth()
  }

  async function setDistro(name: string) {
    distro.value = name
    await call('set_distro', { distro: name })
    await refreshHealth()
  }

  async function savePrefix(t: string) {
    prefixTemplate.value = t
    localStorage.setItem('wsldock_prefix', t)
    await call('proxy_set_prefix', { template: t })
  }

  function addTask(title: string): string {
    const id = `${Date.now()}-${Math.random().toString(36).slice(2, 7)}`
    tasks.value.unshift({ id, title, status: 'running', logs: [], startedAt: Date.now() })
    return id
  }

  function appendTaskLog(line: string, taskName?: string) {
    const task = tasks.value.find(t => t.title.includes(taskName || '') && t.status === 'running')
      || tasks.value.find(t => t.status === 'running')
    if (task) task.logs.push(line)
  }

  function finishTask(id: string, ok: boolean, error?: string) {
    const task = tasks.value.find(t => t.id === id)
    if (task) {
      task.status = ok ? 'succeeded' : 'failed'
      task.finishedAt = Date.now()
      if (error) task.error = error
    }
  }

  async function setupEventListeners() {
    await listen<{ task: string; line: string }>('task:log', (e) => {
      appendTaskLog(e.payload.line, e.payload.task)
    })
    await listen<{ task: string; success: boolean }>('task:completed', (e) => {
      const task = tasks.value.find(t => t.status === 'running')
      if (task) finishTask(task.id, e.payload.success)
    })
    await listen<any>('docker:event', (e) => {
      pushEvent(e.payload)
    })
  }

  // ==================== 通知中心（Docker 事件流） ====================
  const events = ref<DockerEvent[]>([])
  const unreadEvents = ref(0)

  interface DockerEvent {
    time: number
    type: string
    action: string
    actor: string
    attrs: Record<string, string>
  }

  /** 值得展示的通知事件（过滤拉取/构建等高频噪音） */
  const NOTIFY_ACTIONS = new Set([
    'die', 'exited', 'start', 'stop', 'restart', 'kill', 'pause', 'unpause',
    'create', 'destroy', 'rename', 'update', 'oom',
  ])

  function pushEvent(raw: any) {
    const action = String(raw?.Action || raw?.action || '')
    const type = String(raw?.Type || raw?.type || '')
    if (!NOTIFY_ACTIONS.has(action)) return
    const ev: DockerEvent = {
      time: (raw?.timeNano ? Number(raw.timeNano) / 1e6 : raw?.time ? Number(raw.time) * 1000 : Date.now()),
      type,
      action,
      actor: String(raw?.Actor?.Attributes?.name || raw?.Actor?.ID || '').slice(0, 40),
      attrs: raw?.Actor?.Attributes || {},
    }
    events.value.unshift(ev)
    if (events.value.length > 100) events.value.pop()
    unreadEvents.value++
  }

  function markEventsRead() { unreadEvents.value = 0 }
  function clearEvents() { events.value = []; unreadEvents.value = 0 }

  // ==================== 全局 Toast（借鉴 Arcane/Dozzle：统一操作反馈） ====================
  interface Toast { id: number; text: string; type: ToastType }
  const toasts = ref<Toast[]>([])
  let toastSeq = 0

  function toast(text: string, type: ToastType = 'ok') {
    const id = ++toastSeq
    toasts.value.push({ id, text, type })
    if (toasts.value.length > 5) toasts.value.shift()
    setTimeout(() => { toasts.value = toasts.value.filter(t => t.id !== id) }, 5000)
  }
  function dismissToast(id: number) { toasts.value = toasts.value.filter(t => t.id !== id) }

  /** 启动后端事件流（全局一次） */
  async function startEvents() {
    try { await call('docker_events_start') } catch { /* 引擎未在线时后端线程自行退出，健康检查恢复后可再调 */ }
  }

  return {
    distro, user, apiOnline, health, engineInfo, distros, dark, loading, lastError, tasks,
    prefixTemplate, engineStatusText, opLog,
    events, unreadEvents,
    refreshHealth, refreshDistros, init, setDistro, savePrefix,
    appendOpLog, clearOpLog,
    addTask, appendTaskLog, finishTask, setupEventListeners,
    markEventsRead, clearEvents, startEvents,
    toasts, toast, dismissToast,
  }
})
