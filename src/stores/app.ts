import { defineStore } from 'pinia'
import { ref, computed } from 'vue'
import { call, tryCall } from '@/services/tauri'
import type { HealthReport, Distro, Task } from '@/types'
import { listen } from '@tauri-apps/api/event'

export const useAppStore = defineStore('app', () => {
  const distro = ref('')
  const user = ref('')
  const apiOnline = ref(false)
  const health = ref<HealthReport | null>(null)
  const engineInfo = ref<Record<string, unknown> | null>(null)
  const distros = ref<Distro[]>([])
  const dark = ref(false)
  const loading = ref(false)
  const lastError = ref('')
  const tasks = ref<Task[]>([])

  // 代理设置（本地持久化）
  const prefixTemplate = ref<string>(localStorage.getItem('wsldock_prefix') || '')

  const engineStatusText = computed(() =>
    apiOnline.value ? '已连接' : (loading.value ? '连接中' : '未连接')
  )

  async function refreshHealth() {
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
  }

  async function refreshDistros() {
    distros.value = await tryCall<Distro[]>('wsl_list_distros') || []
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
  }

  return {
    distro, user, apiOnline, health, engineInfo, distros, dark, loading, lastError, tasks,
    prefixTemplate, engineStatusText,
    refreshHealth, refreshDistros, init, setDistro, savePrefix,
    addTask, appendTaskLog, finishTask, setupEventListeners
  }
})
