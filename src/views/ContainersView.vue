<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick, watch } from 'vue'
import { listen } from '@tauri-apps/api/event'
import { useRoute } from 'vue-router'
import { call, tryCall, callRetry, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import AppIcon from '@/components/AppIcon.vue'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import RunContainerDialog from '@/components/RunContainerDialog.vue'
import type { RunPrefill } from '@/components/RunContainerDialog.vue'
import type { Container, ContainerDetail, TopInfo } from '@/types'
import { save as saveDialog, open as openDialog } from '@tauri-apps/plugin-dialog'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'

const store = useAppStore()
const route = useRoute()
const all = ref<Container[]>([])
const query = ref('')
const statusFilter = ref('all')
const selected = ref<Set<string>>(new Set())
const loading = ref(false)
const error = ref('')
const removeTarget = ref<Container[]>([])
const killTarget = ref<Container | null>(null)
const busy = ref(false)

// 端口列：默认只展示前几个，超出折叠为 +N，点击展开
const PORT_PREVIEW = 3
const portsExpanded = ref<Set<string>>(new Set())
function portList(c: Container): string[] {
  return c.ports ? c.ports.split(',').map(s => s.trim()).filter(Boolean) : []
}
function togglePorts(id: string) {
  const s = new Set(portsExpanded.value)
  if (s.has(id)) s.delete(id); else s.add(id)
  portsExpanded.value = s
}

// 行内操作子菜单（Teleport 到 body 固定定位，避免被表格 overflow 裁剪）
const menuFor = ref('')
const menuPos = ref({ x: 0, y: 0 })
function toggleMenu(id: string, evt: Event) {
  if (menuFor.value === id) { closeMenu(); return }
  const btn = (evt.currentTarget as HTMLElement).getBoundingClientRect()
  const menuW = 150, menuH = 330
  let x = Math.min(btn.right - menuW, window.innerWidth - menuW - 8)
  if (x < 8) x = 8
  let y = btn.bottom + 4
  if (y + menuH > window.innerHeight) y = Math.max(8, btn.top - menuH - 4)
  menuPos.value = { x, y }
  menuFor.value = id
}
function closeMenu() { menuFor.value = '' }
function onDocClick(e: MouseEvent) {
  if (!(e.target as HTMLElement).closest('.action-menu, .menu-pop')) closeMenu()
}
onMounted(() => document.addEventListener('click', onDocClick))
onUnmounted(() => document.removeEventListener('click', onDocClick))

// ==================== 资源监控（参考 lazydocker/Arcane：列表实时 CPU/内存） ====================
interface StatsSnap {
  cpu_percent: number
  mem_used: number
  mem_limit: number
  mem_percent: number
  net_rx: number
  net_tx: number
  block_r: number
  block_w: number
}
const statsOn = ref(true)
const stats = ref<Record<string, StatsSnap>>({})
let statsTimer: number | undefined

function fmtBytes(n: number): string {
  if (!n) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB', 'TB']
  let i = 0
  let v = n
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++ }
  return `${v.toFixed(v >= 100 || i === 0 ? 0 : 1)} ${u[i]}`
}

async function pollStats() {
  if (!statsOn.value || !store.apiOnline || loading.value) return
  const running = all.value.filter(c => c.state === 'running')
  const results: Record<string, StatsSnap> = {}
  await Promise.all(running.map(async c => {
    try {
      const s = await call<StatsSnap>('docker_container_stats', { id: c.id })
      results[c.id] = s
    } catch { /* 容器刚好退出等情况，忽略本轮 */ }
  }))
  stats.value = results
}

onMounted(() => {
  statsTimer = window.setInterval(pollStats, 3000)
})
onUnmounted(() => {
  if (statsTimer) window.clearInterval(statsTimer)
})
watch(all, () => { if (statsOn.value) pollStats() })

// ==================== 提交为镜像（docker commit） ====================
const commitOpen = ref(false)
const commitTarget = ref<Container | null>(null)
const commitRepo = ref('')
const commitTag = ref('latest')
const commitMsg = ref('')
const commitBusy = ref(false)
const commitErr = ref('')

function openCommit(c: Container) {
  closeMenu()
  commitTarget.value = c
  // 从镜像名推导默认仓库名（去掉 tag），并保证命名合法
  const base = c.image.split(':')[0].split('/').pop() || 'image'
  commitRepo.value = `${base}-${c.name}`.replace(/[^a-zA-Z0-9_.-]+/g, '-').toLowerCase()
  commitTag.value = 'latest'
  commitMsg.value = ''
  commitErr.value = ''
  commitOpen.value = true
}

async function doCommit() {
  if (!commitTarget.value || !commitRepo.value.trim() || commitBusy.value) return
  commitBusy.value = true; commitErr.value = ''
  try {
    await call('docker_commit_container', {
      id: commitTarget.value.id,
      repo: commitRepo.value.trim(),
      tag: commitTag.value.trim() || 'latest',
      author: null,
      message: commitMsg.value.trim() || null,
    })
    commitOpen.value = false
    toast(`已提交为镜像 ${commitRepo.value.trim()}:${commitTag.value.trim() || 'latest'}`)
  } catch (e) { commitErr.value = errorText(e) }
  finally { commitBusy.value = false }
}

// ==================== 详情弹窗：基本信息 / 进程 / 日志 / 终端 / 文件 ====================
const detailOpen = ref(false)
const detailTab = ref<'info' | 'top' | 'logs' | 'exec' | 'files'>('info')
const detail = ref<ContainerDetail | null>(null)
const detailLoading = ref(false)
const detailErr = ref('')

const topInfo = ref<TopInfo | null>(null)
const topLoading = ref(false)
const topErr = ref('')

const logs = ref('')
const logLoading = ref(false)
const logTail = ref(300)
// 日志增强（借鉴 Dozzle：搜索 / 导出 / 自动滚动开关）
const logQuery = ref('')
const logAutoScroll = ref(true)
const logLines = computed(() => logs.value.split('\n').filter(l => l.length > 0 || logs.value !== ''))
const filteredLogText = computed(() => {
  if (!logQuery.value.trim()) return logs.value
  try {
    const re = new RegExp(logQuery.value, 'i')
    return logs.value.split('\n').filter(l => re.test(l)).join('\n')
  } catch {
    const q = logQuery.value.toLowerCase()
    return logs.value.split('\n').filter(l => l.toLowerCase().includes(q)).join('\n')
  }
})
const logMatchCount = computed(() => {
  if (!logQuery.value.trim()) return -1
  return filteredLogText.value ? filteredLogText.value.split('\n').length : 0
})

async function exportLogs() {
  if (!detail.value) return
  const path = await saveDialog({
    title: '导出容器日志',
    defaultPath: `${detail.value.name}.log`,
    filters: [{ name: '日志文件', extensions: ['log', 'txt'] }],
  })
  if (!path) return
  try {
    const res = await call<{ path: string; bytes: number }>('docker_export_logs', { id: detail.value.id, tail: logTail.value, path })
    toast(`日志已导出到 ${res.path}（${(res.bytes / 1024).toFixed(1)} KB）`)
  } catch (e) { toast(errorText(e), 'err') }
}

function scrollToLogEnd() {
  if (!logAutoScroll.value) return
  nextTick(() => { if (logEl.value) logEl.value.scrollTop = logEl.value.scrollHeight })
}

// 终端（交互式，PTY 双向流，xterm.js 渲染 ANSI/TUI）
const termUser = ref('')
const termShell = ref('/bin/sh')
const termConnected = ref(false)
const termBusy = ref(false)
const termSessionId = ref('')
const termHost = ref<HTMLElement | null>(null)

let term: Terminal | null = null
let fitAddon: FitAddon | null = null
let termObserver: ResizeObserver | null = null

// 日志（实时跟随）
const logFollowing = ref(false)
const logEl = ref<HTMLElement | null>(null)

// 详情页实时图表
const chartCpu = ref<number[]>([])
const chartMem = ref<number[]>([])
const lastStats = ref<StatsSnap | null>(null)
let chartTimer: number | undefined

let unlistenTerm: (() => void) | null = null
let unlistenLog: (() => void) | null = null

function fmtTime(ts: number) {
  return ts ? new Date(ts * 1000).toLocaleString() : '—'
}

async function openDetail(c: Container, tab: 'info' | 'top' | 'logs' | 'exec' = 'info') {
  closeMenu()
  // 关掉上一个容器的终端/日志会话
  await closeDetailStreams()
  detailOpen.value = true
  detailTab.value = tab
  detailErr.value = ''
  detailLoading.value = true
  detail.value = null
  chartCpu.value = []; chartMem.value = []; lastStats.value = null
  try {
    detail.value = await callRetry<ContainerDetail>('docker_inspect_container', { id: c.id })
  } catch (e) { detailErr.value = errorText(e) }
  finally { detailLoading.value = false }
  if (tab === 'top') loadTop()
  if (tab === 'logs') loadLogs()
  if (tab === 'exec') startTerminal()
  if (tab === 'info' && detail.value?.state === 'running') pollDetailStats()
  if (!chartTimer) chartTimer = window.setInterval(pollDetailStats, 2000)
}

async function loadTop() {
  if (!detail.value) return
  topLoading.value = true; topErr.value = ''
  try { topInfo.value = await call<TopInfo>('docker_container_top', { id: detail.value.id }) }
  catch (e) { topErr.value = errorText(e); topInfo.value = null }
  finally { topLoading.value = false }
}

async function loadLogs() {
  if (!detail.value) return
  if (logFollowing.value) await toggleFollow() // 换行数时先停掉跟随
  logLoading.value = true
  try { logs.value = await call<string>('docker_get_logs', { id: detail.value.id, tail: logTail.value, timestamps: false }) }
  catch (e) { logs.value = `获取失败: ${errorText(e)}` }
  finally { logLoading.value = false }
}

function switchTab(tab: 'info' | 'top' | 'logs' | 'exec' | 'files') {
  if (tab === 'files') loadFs()
  detailTab.value = tab
  if (tab === 'top') loadTop()
  if (tab === 'logs') loadLogs()
  if (tab === 'exec') {
    if (!termConnected.value && !termBusy.value && detail.value?.state === 'running') startTerminal()
    else nextTick(() => { ensureTerminal(); resizeTerminal() })
  }
}

// ==================== 交互式终端 ====================
const TERM_THEME = {
  background: '#07090d',
  foreground: '#d8e4ff',
  cursor: '#6084ff',
  cursorAccent: '#07090d',
  selectionBackground: 'rgba(96,132,255,.3)',
  black: '#1b2030', red: '#ff6b6b', green: '#3ddc97', yellow: '#f5b455',
  blue: '#6084ff', magenta: '#a78bfa', cyan: '#4dd0e1', white: '#d8e4ff',
  brightBlack: '#5b6478', brightRed: '#ff8a8a', brightGreen: '#6ef0b8',
  brightYellow: '#ffd08a', brightBlue: '#8aa4ff', brightMagenta: '#c4b5fd',
  brightCyan: '#7fe3ef', brightWhite: '#ffffff',
}

/** 懒创建 xterm 实例（ANSI 颜色、光标、DSR 应答都由 xterm 处理） */
function ensureTerminal() {
  if (term || !termHost.value) return
  const t = new Terminal({
    cursorBlink: true,
    cursorStyle: 'bar',
    fontSize: 12.5,
    fontFamily: '"Cascadia Mono", "JetBrains Mono", Consolas, monospace',
    lineHeight: 1.32,
    scrollback: 5000,
    theme: TERM_THEME,
  })
  const f = new FitAddon()
  t.loadAddon(f)
  t.open(termHost.value)
  t.onData((d) => { void sendTerm(d) })
  term = t
  fitAddon = f
  resizeTerminal()
  t.write('\x1b[38;5;243m点击「连接终端」在容器内开启交互式 shell。\x1b[0m\r\n')
  termObserver = new ResizeObserver(() => resizeTerminal())
  termObserver.observe(termHost.value)
}

function resizeTerminal() {
  if (!term || !fitAddon || !termHost.value) return
  try { fitAddon.fit() } catch { /* 面板不可见时忽略 */ }
  if (termConnected.value && termSessionId.value) {
    void call('docker_terminal_resize', {
      sessionId: termSessionId.value,
      width: term.cols,
      height: term.rows,
    }).catch(() => {})
  }
}

function disposeTerminal() {
  termObserver?.disconnect()
  termObserver = null
  term?.dispose()
  term = null
  fitAddon = null
}

async function startTerminal() {
  if (!detail.value) return
  // 关闭旧会话
  if (termSessionId.value) await call('docker_terminal_close', { sessionId: termSessionId.value }).catch(() => {})
  const sid = detail.value.id
  termSessionId.value = sid
  termBusy.value = true
  await nextTick()
  ensureTerminal()
  term?.reset()
  try {
    await call('docker_terminal_open', {
      sessionId: sid,
      containerId: sid,
      shell: termShell.value.trim() || '/bin/sh',
      workdir: null,
      user: termUser.value.trim() || null,
    })
    termConnected.value = true
    term?.write(
      '\x1b[38;5;110m● 已连接交互终端\x1b[0m  '
      + '\x1b[38;5;243mCtrl+D 或输入 exit 退出会话\x1b[0m\r\n\r\n',
    )
    resizeTerminal()
    term?.focus()
  } catch (e) {
    term?.write(`\x1b[31m✗ ${errorText(e)}\x1b[0m\r\n`)
    termConnected.value = false
  } finally { termBusy.value = false }
}

function clearTerminal() {
  term?.clear()
}

async function sendTerm(data: string) {
  if (!termSessionId.value || !termConnected.value) return
  try {
    await call('docker_terminal_input', { sessionId: termSessionId.value, data })
  } catch (e) {
    term?.write(`\r\n\x1b[31m✗ ${errorText(e)}\x1b[0m\r\n`)
    termConnected.value = false
  }
}

async function stopTerminal() {
  if (termSessionId.value) {
    await call('docker_terminal_close', { sessionId: termSessionId.value }).catch(() => {})
    termConnected.value = false
    term?.write('\r\n\x1b[38;5;243m[会话已断开]\x1b[0m\r\n')
  }
}

// ==================== 日志实时跟随 ====================
async function toggleFollow() {
  if (!detail.value) return
  if (logFollowing.value) {
    await call('docker_logs_follow_stop', { id: detail.value.id }).catch(() => {})
    logFollowing.value = false
    return
  }
  logs.value = ''
  try {
    await call('docker_logs_follow', { id: detail.value.id, tail: logTail.value, timestamps: false })
    logFollowing.value = true
  } catch (e) { error.value = errorText(e) }
}

// ==================== 详情页资源图表 ====================
async function pollDetailStats() {
  if (!detailOpen.value || !detail.value || detail.value.state !== 'running') return
  try {
    const s = await call<StatsSnap>('docker_container_stats', { id: detail.value.id })
    lastStats.value = s
    chartCpu.value.push(s.cpu_percent)
    chartMem.value.push(s.mem_percent)
    if (chartCpu.value.length > 60) chartCpu.value.shift()
    if (chartMem.value.length > 60) chartMem.value.shift()
  } catch { /* 容器退出等，忽略 */ }
}

function sparkPath(data: number[], max: number): string {
  if (data.length < 2) return ''
  const w = 100, h = 30
  const step = w / (data.length - 1)
  return data
    .map((v, i) => {
      const y = h - Math.min(Math.max(v / max, 0), 1) * (h - 1) - 0.5
      return `${i === 0 ? 'M' : 'L'}${(i * step).toFixed(1)},${y.toFixed(1)}`
    })
    .join(' ')
}

async function closeDetailStreams() {
  if (chartTimer) { window.clearInterval(chartTimer); chartTimer = undefined }
  if (logFollowing.value && detail.value) {
    await call('docker_logs_follow_stop', { id: detail.value.id }).catch(() => {})
    logFollowing.value = false
  }
  if (termSessionId.value) {
    await call('docker_terminal_close', { sessionId: termSessionId.value }).catch(() => {})
    termConnected.value = false
    termSessionId.value = ''
  }
  disposeTerminal()
}

function closeDetail() {
  detailOpen.value = false
  closeDetailStreams()
}

// 事件订阅（终端输出 / 日志流）
onMounted(async () => {
  try {
    unlistenTerm = await listen<{ id: string; data: string }>('term:out', (ev) => {
      if (!detailOpen.value || !detail.value || ev.payload.id !== detail.value.id) return
      // xterm 负责解析 ANSI 转义、颜色与光标控制
      term?.write(ev.payload.data)
    })
    unlistenLog = await listen<{ id: string; chunk: string; closed?: boolean }>('log:stream', (ev) => {
      if (!detailOpen.value || !detail.value || ev.payload.id !== detail.value.id) return
      if (ev.payload.closed) { logFollowing.value = false; return }
      logs.value += ev.payload.chunk
      scrollToLogEnd()
    })
  } catch (e) { console.warn('[wsldock] 流事件监听不可用', e) }
})
onUnmounted(async () => {
  unlistenTerm?.(); unlistenLog?.()
  await closeDetailStreams()
})

function copyDetailLogs() { navigator.clipboard.writeText(logs.value) }

// ==================== 列表 / 启停 / 删除 ====================
const filtered = computed(() => {
  const q = query.value.toLowerCase()
  return all.value.filter(c => {
    const statusOk = statusFilter.value === 'all' ||
      (statusFilter.value === 'running' && c.state === 'running') ||
      (statusFilter.value === 'stopped' && c.state !== 'running')
    const qOk = !q || c.name.toLowerCase().includes(q) || c.image.toLowerCase().includes(q) || c.id.includes(q)
    return statusOk && qOk
  })
})

const isEmpty = computed(() => !loading.value && all.value.length === 0)
const noResult = computed(() => !loading.value && all.value.length > 0 && filtered.value.length === 0)

function toast(msg: string, type: 'ok' | 'err' | 'info' = 'ok') {
  store.toast(msg, type)
}

async function load() {
  loading.value = true; error.value = ''
  try { all.value = await callRetry<Container[]>('docker_list_containers', { all: true }) }
  catch (e) {
    error.value = errorText(e) + (store.apiOnline ? '' : ' · 引擎未连接，请先在「设置」中启动引擎')
  }
  finally { loading.value = false }
}

async function act(c: Container, action: string) {
  closeMenu()
  try {
    await call(`docker_${action}_container`, { id: c.id })
    const text: Record<string, string> = { start: '已启动', stop: '已停止', restart: '已重启', pause: '已暂停', unpause: '已恢复' }
    toast(`容器「${c.name}」${text[action] || '操作完成'}`)
    await load()
    if (detailOpen.value && detail.value?.id === c.id) await refreshDetail()
  } catch (e) { toast(errorText(e), 'err') }
}

// ==================== 重命名 ====================
const renameOpen = ref(false)
const renameTarget = ref<Container | null>(null)
const renameName = ref('')
const renameErr = ref('')

function openRename(c: Container) {
  closeMenu()
  renameTarget.value = c
  renameName.value = c.name
  renameErr.value = ''
  renameOpen.value = true
}

async function doRename() {
  if (!renameTarget.value || !renameName.value.trim() || renameName.value.trim() === renameTarget.value.name) {
    renameOpen.value = false
    return
  }
  try {
    await call('docker_rename_container', { id: renameTarget.value.id, newName: renameName.value.trim() })
    toast(`已重命名为「${renameName.value.trim()}」`)
    renameOpen.value = false
    await load()
  } catch (e) { renameErr.value = errorText(e) }
}

async function doKill() {
  if (!killTarget.value) return
  try {
    await call('docker_kill_container', { id: killTarget.value.id })
    toast(`容器「${killTarget.value.name}」已强制关闭 (SIGKILL)`)
    await load()
  } catch (e) { toast(errorText(e), 'err') }
  finally { killTarget.value = null }
}

async function doRemove() {
  try {
    // restarting（重启循环）与 paused 状态普通删除会被引擎拒绝，必须带 force
    for (const c of removeTarget.value) await call('docker_remove_container', { id: c.id, force: ['running', 'restarting', 'paused'].includes(c.state) })
    const n = removeTarget.value.length
    toast(`已删除 ${n} 个容器`)
    removeTarget.value = []
    selected.value.clear()
    await load()
  } catch (e) { toast(errorText(e), 'err') }
}

async function batchAct(action: string) {
  const ids = [...selected.value]
  if (!ids.length) return
  if (action === 'remove') { removeTarget.value = all.value.filter(c => selected.value.has(c.id)); return }
  try {
    let started = 0, stopped = 0
    for (const id of ids) {
      const c = all.value.find(x => x.id === id)!
      await call(`docker_${c.state === 'running' ? 'stop' : 'start'}_container`, { id })
      c.state === 'running' ? stopped++ : started++
    }
    toast(`批量操作完成：启动 ${started} / 停止 ${stopped}`)
    selected.value.clear()
    await load()
  } catch (e) { toast(errorText(e), 'err') }
}

function toggleSelect(id: string, e: Event) {
  const checked = (e.target as HTMLInputElement).checked
  const s = new Set(selected.value)
  checked ? s.add(id) : s.delete(id)
  selected.value = s
}

// ==================== 编辑 / 克隆运行对话框（预填） ====================
const runOpen = ref(false)
const runImage = ref('')
const runPrefill = ref<RunPrefill | null>(null)
const runEditTarget = ref<{ id: string; name: string; running: boolean } | null>(null)

async function openEdit(c: Container) {
  closeMenu()
  try {
    const d = await call<ContainerDetail>('docker_inspect_container', { id: c.id })
    runImage.value = d.image
    runPrefill.value = {
      name: d.name,
      cmdText: d.command.join(' '),
      envs: d.env.map(e => { const i = e.indexOf('='); return { key: e.slice(0, i), value: e.slice(i + 1) } }),
      binds: d.mounts
        .filter(m => m.destination && m.destination !== '/')
        .map(m => ({ host: m.source, container: m.destination, ro: !m.rw })),
      ports: d.port_spec.map(p => ({ host: p.host, container: p.container })),
      restart_policy: d.restart_policy,
      working_dir: d.working_dir,
      network: d.network_mode,
      auto_remove: d.auto_remove,
      privileged: d.privileged,
      tty: d.tty,
      gpus: d.gpu,
    }
    runEditTarget.value = { id: d.id, name: d.name, running: d.state === 'running' }
    runOpen.value = true
  } catch (e) { error.value = errorText(e) }
}

async function openCloneRun(c: Container) {
  closeMenu()
  try {
    const d = await call<ContainerDetail>('docker_inspect_container', { id: c.id })
    runImage.value = d.image
    runPrefill.value = {
      name: `${d.name}-clone`.replace(/[^a-zA-Z0-9_.-]+/g, '-'),
      cmdText: d.command.join(' '),
      envs: d.env.map(e => { const i = e.indexOf('='); return { key: e.slice(0, i), value: e.slice(i + 1) } }),
      binds: d.mounts
        .filter(m => m.destination && m.destination !== '/')
        .map(m => ({ host: m.source, container: m.destination, ro: !m.rw })),
      ports: d.port_spec.map(p => ({ host: p.host, container: p.container })),
      restart_policy: d.restart_policy,
      working_dir: d.working_dir,
      network: d.network_mode,
      auto_remove: d.auto_remove,
      privileged: d.privileged,
      tty: d.tty,
      gpus: d.gpu,
    }
    runEditTarget.value = null
    runOpen.value = true
  } catch (e) { error.value = errorText(e) }
}

function onRunDone(name: string) {
  toast(`容器「${name}」已保存`)
  load()
}

// ==================== 导出（tar） ====================
async function exportContainer(c: Container) {
  closeMenu()
  const path = await saveDialog({
    title: '导出容器文件系统',
    defaultPath: `${c.name}.tar`,
    filters: [{ name: 'tar 归档', extensions: ['tar'] }],
  })
  if (!path) return
  busy.value = true
  try {
    const res = await call<{ path: string; bytes: number }>('docker_export_container', { id: c.id, path })
    toast(`容器已导出到 ${res.path}（${(res.bytes / 1048576).toFixed(1)} MB）`)
  } catch (e) { toast(errorText(e), 'err') }
  finally { busy.value = false }
}

async function refreshDetail() {
  if (!detail.value) return
  detailLoading.value = true
  try { detail.value = await call<ContainerDetail>('docker_inspect_container', { id: detail.value.id }) }
  catch (e) { detailErr.value = errorText(e) }
  finally { detailLoading.value = false }
  if (detailTab.value === 'top') loadTop()
  if (detailTab.value === 'logs') loadLogs()
}

// ==================== 容器内文件浏览（参考 Portainer：exec ls + archive API） ====================
interface FsEntry { name: string; is_dir: boolean; size: number; mode: string; mtime: string }
const fsPath = ref('/')
const fsEntries = ref<FsEntry[]>([])
const fsLoading = ref(false)
const fsErr = ref('')
const fsBusy = ref(false)
const fsDeleteTarget = ref<FsEntry | null>(null)

function fsJoin(name: string) {
  const base = fsPath.value.replace(/\/+$/, '')
  return `${base}/${name}`
}

async function loadFs(path?: string) {
  if (!detail.value) return
  if (path !== undefined) fsPath.value = path
  fsLoading.value = true
  fsErr.value = ''
  try {
    const r = await call<{ path: string; entries: FsEntry[] }>('docker_fs_list', { id: detail.value.id, path: fsPath.value })
    fsEntries.value = r.entries
  } catch (e) {
    fsErr.value = errorText(e)
    fsEntries.value = []
  } finally { fsLoading.value = false }
}

/** 面包屑分段 */
const fsCrumbs = computed(() => {
  const parts = fsPath.value.split('/').filter(Boolean)
  return [{ name: '/', path: '/' }].concat(parts.map((p, i) => ({
    name: p,
    path: '/' + parts.slice(0, i + 1).join('/'),
  })))
})

async function downloadFile(f: FsEntry) {
  if (!detail.value) return
  const path = await saveDialog({ title: '保存文件', defaultPath: f.name })
  if (!path) return
  fsBusy.value = true
  try {
    const r = await call<{ dest: string; bytes: number }>('docker_fs_download', { id: detail.value.id, path: fsJoin(f.name), dest: path })
    toast(`已下载 ${f.name}（${(r.bytes / 1024).toFixed(1)} KB）`)
  } catch (e) { toast(errorText(e), 'err') }
  finally { fsBusy.value = false }
}

async function uploadFile() {
  if (!detail.value) return
  const src = await openDialog({ title: '选择要上传的文件', multiple: false })
  if (!src || Array.isArray(src)) return
  fsBusy.value = true
  try {
    const r = await call<{ bytes: number }>('docker_fs_upload', { id: detail.value.id, dir: fsPath.value, src })
    toast(`已上传到 ${fsPath.value}（${(r.bytes / 1024).toFixed(1)} KB）`)
    await loadFs()
  } catch (e) { toast(errorText(e), 'err') }
  finally { fsBusy.value = false }
}

async function doFsDelete() {
  if (!detail.value || !fsDeleteTarget.value) return
  const f = fsDeleteTarget.value
  fsDeleteTarget.value = null
  fsBusy.value = true
  try {
    await call('docker_fs_delete', { id: detail.value.id, path: fsJoin(f.name) })
    toast(`已删除 ${f.name}`)
    await loadFs()
  } catch (e) { toast(errorText(e), 'err') }
  finally { fsBusy.value = false }
}

function fmtFsSize(n: number) {
  if (n >= 1073741824) return (n / 1073741824).toFixed(2) + ' GB'
  if (n >= 1048576) return (n / 1048576).toFixed(1) + ' MB'
  if (n >= 1024) return (n / 1024).toFixed(1) + ' KB'
  return n + ' B'
}

watch(() => store.apiOnline, (online) => { if (online && !all.value.length) load() })
onMounted(async () => {
  await load()
  // 命令面板跳转：?focus=<容器id> 自动打开详情
  const focus = route.query.focus as string | undefined
  if (focus) {
    const c = all.value.find(x => x.id === focus || x.id.startsWith(focus) || x.name === focus)
    if (c) openDetail(c)
  }
})
</script>

<template>
  <div>
    <div class="page-head">
      <div><div class="page-title">容器</div><div class="page-sub">管理 Docker Engine 中的容器</div></div>
      <div class="page-actions">
        <button class="btn" @click="load" :disabled="loading"><AppIcon name="refresh" :size="14" /> 刷新</button>
      </div>
    </div>

    <div v-if="error" class="error-panel">{{ error }} <button class="btn btn-sm" @click="load">重试</button></div>

    <!-- 工具条 -->
    <div class="toolbar">
      <div class="row" style="flex-wrap:wrap">
        <input v-model="query" class="input" style="max-width:280px" placeholder="搜索名称 / 镜像 / ID" />
        <select v-model="statusFilter" class="select" style="max-width:140px">
          <option value="all">全部状态</option><option value="running">运行中</option><option value="stopped">已停止</option>
        </select>
        <label class="small row" style="gap:6px; user-select:none"><input v-model="statsOn" type="checkbox" /> 实时监控</label>
        <button v-if="selected.size" class="btn btn-sm" @click="batchAct('start')">批量启动</button>
        <button v-if="selected.size" class="btn btn-sm" @click="batchAct('stop')">批量停止</button>
        <button v-if="selected.size" class="btn btn-sm btn-danger" @click="batchAct('remove')">批量删除 ({{ selected.size }})</button>
        <div class="spacer" />
        <span class="small muted">共 {{ filtered.length }} 个容器</span>
      </div>
    </div>

    <div v-if="loading" class="row muted" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <div v-else-if="!store.apiOnline" class="empty">
      <div class="empty-icon"><AppIcon name="containers" :size="24" /></div>
      <div class="empty-title">引擎未连接</div>
      <div class="empty-desc">请先在「系统」页启动 Docker 引擎</div>
    </div>
    <div v-else-if="isEmpty" class="empty">
      <div class="empty-icon"><AppIcon name="containers" :size="24" /></div>
      <div class="empty-title">暂无容器</div>
      <div class="empty-desc">从镜像页运行容器，或使用应用模板一键部署</div>
    </div>
    <div v-else-if="noResult" class="empty">
      <div class="empty-icon"><AppIcon name="search" :size="24" /></div>
      <div class="empty-title">没有匹配的容器</div>
      <div class="empty-desc">尝试调整搜索词或状态筛选</div>
    </div>
    <div v-else class="table-wrap">
      <table class="table">
        <thead><tr>
          <th style="width:32px"></th><th>状态</th><th>名称</th><th>镜像</th><th>端口</th><th style="width:170px">资源</th><th style="width:290px">操作</th>
        </tr></thead>
        <tbody>
          <tr v-for="c in filtered" :key="c.id">
            <td><input type="checkbox" :checked="selected.has(c.id)" @change="toggleSelect(c.id, $event)" /></td>
            <td><span :class="['badge', c.state === 'running' ? 'badge-ok' : 'badge-warn']">{{ c.state }}</span></td>
            <td>
              <a class="link" @click="openDetail(c)"><strong>{{ c.name }}</strong></a>
              <div class="small muted mono">{{ c.id.slice(0,12) }}</div>
              <span v-if="c.compose_project" class="badge badge-info small">compose: {{ c.compose_project }}</span>
            </td>
            <td class="small">{{ c.image }}</td>
            <td class="mono small">
              <template v-if="portList(c).length">
                <div class="ports-cell" :class="{ expanded: portsExpanded.has(c.id) }">
                  <span
                    v-for="(p, i) in (portsExpanded.has(c.id) ? portList(c) : portList(c).slice(0, PORT_PREVIEW))"
                    :key="p + i" class="port-chip">{{ p }}</span>
                  <button
                    v-if="portList(c).length > PORT_PREVIEW"
                    class="port-toggle"
                    @click.stop="togglePorts(c.id)">{{ portsExpanded.has(c.id) ? '收起' : `+${portList(c).length - PORT_PREVIEW}` }}</button>
                </div>
              </template>
              <span v-else>—</span>
            </td>
            <td class="mono small">
              <template v-if="statsOn && c.state === 'running' && stats[c.id]">
                <div>CPU {{ stats[c.id].cpu_percent.toFixed(1) }}%</div>
                <div class="muted">内存 {{ fmtBytes(stats[c.id].mem_used) }} · {{ stats[c.id].mem_percent.toFixed(0) }}%</div>
              </template>
              <span v-else class="muted">—</span>
            </td>
            <td>
              <div class="actions" style="position:relative">
                <button v-if="c.state === 'running'" class="btn btn-sm" @click="act(c,'stop')"><AppIcon name="stop" :size="13" /> 停止</button>
                <button v-else class="btn btn-sm" @click="act(c,'start')"><AppIcon name="play" :size="13" /> 启动</button>
                <button v-if="c.state === 'running'" class="btn btn-sm" @click="openDetail(c, 'exec')"><AppIcon name="terminal" :size="13" /> 终端</button>
                <button class="btn btn-sm" @click="openDetail(c, 'logs')"><AppIcon name="file" :size="13" /> 日志</button>
                <div class="action-menu">
                  <button class="btn btn-sm" @click.stop="toggleMenu(c.id, $event)"><AppIcon name="more" :size="13" /></button>
                </div>
                <!-- 菜单 Teleport 到 body，避免被表格 overflow 裁剪遮挡 -->
                <Teleport to="body">
                  <div v-if="menuFor === c.id" class="menu-pop" :style="{ left: menuPos.x + 'px', top: menuPos.y + 'px' }">
                    <button class="menu-item" @click="openDetail(c)"><AppIcon name="file" :size="13" /> 详情</button>
                    <button class="menu-item" @click="act(c,'restart')"><AppIcon name="restart" :size="13" /> 重启</button>
                    <button v-if="c.state === 'running'" class="menu-item" @click="act(c,'pause')"><AppIcon name="pause" :size="13" /> 暂停</button>
                    <button v-if="c.state === 'paused'" class="menu-item" @click="act(c,'unpause')"><AppIcon name="play" :size="13" /> 恢复</button>
                    <button class="menu-item" @click="openRename(c)"><AppIcon name="edit" :size="13" /> 重命名</button>
                    <button class="menu-item" @click="openCloneRun(c)"><AppIcon name="clone" :size="13" /> 克隆</button>
                    <button class="menu-item" @click="openEdit(c)"><AppIcon name="edit" :size="13" /> 编辑</button>
                    <button class="menu-item" @click="exportContainer(c)"><AppIcon name="export" :size="13" /> 导出</button>
                    <button class="menu-item" @click="openCommit(c)"><AppIcon name="box" :size="13" /> 提交为镜像</button>
                    <button class="menu-item menu-danger" @click="closeMenu(); killTarget=c"><AppIcon name="kill" :size="13" /> 强制关闭</button>
                    <button class="menu-item menu-danger" @click="closeMenu(); removeTarget=[c]"><AppIcon name="trash" :size="13" /> 删除</button>
                  </div>
                </Teleport>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- ==================== 容器详情弹窗 ==================== -->
    <div v-if="detailOpen" class="overlay" @click.self="detailOpen=false">
      <div class="modal" style="width:min(880px,94vw); max-height:92vh; display:flex; flex-direction:column">
        <div class="row">
          <h3>{{ detail?.name || '容器详情' }}</h3>
          <span v-if="detail" :class="['badge', detail.state === 'running' ? 'badge-ok' : 'badge-warn']">{{ detail.state }}</span>
          <div class="spacer" />
          <template v-if="detail">
            <button v-if="detail.state === 'running'" class="btn btn-sm" @click="act({ id: detail.id, name: detail.name, image:'', state:'running', status:'', ports:'', created:0, compose_project:null } as Container,'stop')"><AppIcon name="stop" :size="13" /> 停止</button>
            <button v-else class="btn btn-sm" @click="act({ id: detail.id, name: detail.name, image:'', state:'stopped', status:'', ports:'', created:0, compose_project:null } as Container,'start')"><AppIcon name="play" :size="13" /> 启动</button>
            <button class="btn btn-sm" @click="refreshDetail"><AppIcon name="refresh" :size="13" /> 刷新</button>
          </template>
          <button class="btn btn-sm" @click="closeDetail()">关闭</button>
        </div>

        <!-- Tab 栏 -->
        <div class="tab-bar">
          <button :class="['tab', detailTab==='info' && 'tab-active']" @click="switchTab('info')">基本信息</button>
          <button :class="['tab', detailTab==='top' && 'tab-active']" @click="switchTab('top')">进程</button>
          <button :class="['tab', detailTab==='logs' && 'tab-active']" @click="switchTab('logs')">日志</button>
          <button :class="['tab', detailTab==='exec' && 'tab-active']" @click="switchTab('exec')">终端</button>
          <button :class="['tab', detailTab==='files' && 'tab-active']" @click="switchTab('files')">文件</button>
        </div>

        <div v-if="detailLoading" class="row" style="margin:20px 0"><span class="spinner"/> 加载详情...</div>
        <div v-else-if="detailErr" class="error-panel" style="margin-top:12px">{{ detailErr }} <button class="btn btn-sm" @click="refreshDetail">重试</button></div>

        <!-- 基本信息 -->
        <div v-else-if="detail && detailTab==='info'" class="detail-body">
          <!-- 实时资源曲线 -->
          <div v-if="detail.state === 'running'" class="chart-row">
            <div class="chart-box">
              <div class="chart-head">
                <span>CPU 使用率</span>
                <strong class="mono">{{ lastStats ? lastStats.cpu_percent.toFixed(1) + '%' : '…' }}</strong>
              </div>
              <svg viewBox="0 0 100 30" preserveAspectRatio="none" class="spark">
                <polyline :points="sparkPath(chartCpu, 100)" fill="none" stroke="var(--primary, #2563eb)" stroke-width="1.6" vector-effect="non-scaling-stroke" />
              </svg>
            </div>
            <div class="chart-box">
              <div class="chart-head">
                <span>内存占比</span>
                <strong class="mono">{{ lastStats ? `${fmtBytes(lastStats.mem_used)} / ${fmtBytes(lastStats.mem_limit)}` : '…' }}</strong>
              </div>
              <svg viewBox="0 0 100 30" preserveAspectRatio="none" class="spark">
                <polyline :points="sparkPath(chartMem, 100)" fill="none" stroke="#10b981" stroke-width="1.6" vector-effect="non-scaling-stroke" />
              </svg>
            </div>
          </div>
          <div v-else class="small muted" style="margin-top:12px">容器未运行，无实时监控数据</div>

          <div class="info-grid">
            <div class="info-item"><span class="info-label">容器 ID</span><span class="mono">{{ detail.id.slice(0, 25) }}</span></div>
            <div class="info-item"><span class="info-label">状态</span><span>{{ detail.status || detail.state }}</span></div>
            <div class="info-item"><span class="info-label">镜像</span><span>{{ detail.image }}</span></div>
            <div class="info-item"><span class="info-label">创建时间</span><span>{{ fmtTime(detail.created) }}</span></div>
            <div class="info-item"><span class="info-label">启动命令</span><span class="mono">{{ detail.entrypoint.join(' ') }} {{ detail.command.join(' ') }}</span></div>
            <div class="info-item"><span class="info-label">重启策略</span><span>{{ detail.restart_policy }}</span></div>
            <div class="info-item">
              <span class="info-label">特殊选项</span>
              <span class="row" style="gap:6px; flex-wrap:wrap">
                <span v-if="detail.privileged" class="badge badge-warn">特权模式</span>
                <span v-if="detail.gpu" class="badge badge-info">GPU</span>
                <span v-if="detail.auto_remove" class="badge badge-info">自动删除</span>
                <span v-if="detail.tty" class="badge badge-info">TTY</span>
                <span v-if="!detail.privileged && !detail.gpu && !detail.auto_remove && !detail.tty" class="muted small">无</span>
              </span>
            </div>
            <div class="info-item"><span class="info-label">网络模式</span><span>{{ detail.network_mode }}</span></div>
          </div>

          <div class="section-head"><span>网络 IP</span></div>
          <table v-if="detail.networks.length" class="table" style="margin:0">
            <thead><tr><th>网络</th><th>IP</th><th>网关</th><th>MAC</th></tr></thead>
            <tbody>
              <tr v-for="n in detail.networks" :key="n.name">
                <td>{{ n.name }}</td><td class="mono">{{ n.ip || '—' }}</td>
                <td class="mono">{{ n.gateway || '—' }}</td><td class="mono small">{{ n.mac || '—' }}</td>
              </tr>
            </tbody>
          </table>
          <div v-else class="small muted">无网络</div>

          <div class="section-head"><span>端口映射</span></div>
          <div v-if="detail.ports.length" class="row" style="gap:8px; flex-wrap:wrap">
            <span v-for="p in detail.ports" :key="p.container + p.host_port" class="badge badge-info mono">
              {{ p.host_ip === '::' || p.host_ip === '0.0.0.0' ? '' : p.host_ip + ':' }}{{ p.host_port }} → {{ p.container }}
            </span>
          </div>
          <div v-else class="small muted">无端口映射</div>

          <div class="section-head"><span>挂载 ({{ detail.mounts.length }})</span></div>
          <div v-if="detail.mounts.length" class="mount-list">
            <div v-for="(m, i) in detail.mounts" :key="i" class="mount-item">
              <span class="badge small" :class="m.kind === 'volume' ? 'badge-info' : 'badge-ok'">{{ m.kind }}</span>
              <span class="mono small">{{ m.source }} → {{ m.destination }} <span v-if="!m.rw" class="muted">(只读)</span></span>
            </div>
          </div>
          <div v-else class="small muted">无挂载</div>

          <div class="section-head"><span>环境变量 ({{ detail.env.length }})</span></div>
          <pre v-if="detail.env.length" class="log-viewer" style="max-height:140px">{{ detail.env.join('\n') }}</pre>
          <div v-else class="small muted">无</div>

          <div v-if="Object.keys(detail.labels).length">
            <div class="section-head"><span>标签</span></div>
            <div class="row" style="gap:8px; flex-wrap:wrap">
              <span v-for="(v, k) in detail.labels" :key="k" class="badge small mono">{{ k }}={{ v }}</span>
            </div>
          </div>
        </div>

        <!-- 进程 -->
        <div v-else-if="detailTab==='top'" class="detail-body">
          <div v-if="detail && detail.state !== 'running'" class="empty" style="padding:30px"><div class="small muted">容器未运行，无法查看进程</div></div>
          <template v-else>
            <div v-if="topLoading" class="row" style="margin:16px 0"><span class="spinner"/> 加载进程...</div>
            <div v-else-if="topErr" class="error-panel">{{ topErr }} <button class="btn btn-sm" @click="loadTop">重试</button></div>
            <div v-else-if="topInfo">
              <table class="table">
                <thead><tr><th v-for="t in topInfo.titles" :key="t">{{ t }}</th></tr></thead>
                <tbody>
                  <tr v-for="(row, i) in topInfo.processes" :key="i">
                    <td v-for="(cell, j) in row" :key="j" class="mono small">{{ cell }}</td>
                  </tr>
                </tbody>
              </table>
              <div v-if="!topInfo.processes.length" class="small muted">容器内无进程</div>
            </div>
          </template>
        </div>

        <!-- 日志 -->
        <div v-else-if="detailTab==='logs'" class="detail-body">
          <div class="row" style="margin-bottom:10px; flex-wrap:wrap">
            <select v-model="logTail" class="select" style="max-width:120px" @change="loadLogs">
              <option :value="100">最近 100 行</option>
              <option :value="300">最近 300 行</option>
              <option :value="1000">最近 1000 行</option>
              <option :value="100000">全部</option>
            </select>
            <button :class="['btn', 'btn-sm', logFollowing ? 'btn-primary' : '']" @click="toggleFollow">
              <AppIcon :name="logFollowing ? 'stop' : 'play'" :size="13" /> {{ logFollowing ? '停止跟随' : '实时跟随' }}
            </button>
            <span v-if="logFollowing" class="badge badge-ok small">● 实时</span>
            <button class="btn btn-sm" @click="loadLogs" :disabled="logFollowing"><AppIcon name="refresh" :size="13" /> 刷新</button>
            <input v-model="logQuery" class="input" style="max-width:200px" placeholder="过滤日志（支持正则）" />
            <span v-if="logMatchCount >= 0" class="badge badge-info small">{{ logMatchCount }} 行匹配</span>
            <div class="spacer" />
            <label class="small row" style="gap:6px; user-select:none"><input v-model="logAutoScroll" type="checkbox" /> 自动滚动</label>
            <button class="btn btn-sm" @click="copyDetailLogs" :disabled="!logs"><AppIcon name="copy" :size="13" /> 复制</button>
            <button class="btn btn-sm" @click="exportLogs" :disabled="!detail"><AppIcon name="download" :size="13" /> 导出</button>
          </div>
          <div v-if="logLoading" class="row" style="margin:16px 0"><span class="spinner"/> 加载日志...</div>
          <pre v-else ref="logEl" class="log-viewer" style="max-height:52vh">{{ filteredLogText || (logQuery ? '(无匹配行)' : '(暂无日志)') }}</pre>
          <div class="small muted" style="margin-top:6px">共 {{ logLines.length }} 行{{ logQuery ? ` · 过滤后 ${logMatchCount} 行` : '' }}</div>
        </div>

        <!-- 终端（交互式 PTY） -->
        <div v-else-if="detailTab==='exec'" class="detail-body">
          <div v-if="detail && detail.state !== 'running'" class="empty" style="padding:30px"><div class="small muted">容器未运行，无法打开终端</div></div>
          <template v-else>
            <div class="row" style="margin-bottom:10px; flex-wrap:wrap">
              <input v-model="termShell" class="input mono" style="width:150px" placeholder="shell（/bin/sh）" :disabled="termConnected" />
              <input v-model="termUser" class="input" style="width:130px" placeholder="用户（可选）" :disabled="termConnected" />
              <button v-if="!termConnected" class="btn btn-primary" @click="startTerminal" :disabled="termBusy">
                <span v-if="termBusy" class="spinner" /> 连接终端
              </button>
              <template v-else>
                <span class="badge badge-ok small">● 已连接</span>
                <button class="btn btn-sm" @click="stopTerminal">断开</button>
                <button class="btn btn-sm" @click="startTerminal" :disabled="termBusy">重连</button>
              </template>
              <div class="spacer" />
              <button class="btn btn-sm" @click="sendTerm('\u0003')" :disabled="!termConnected" title="发送 Ctrl+C">
                <AppIcon name="stop" :size="13" /> Ctrl+C
              </button>
              <button class="btn btn-sm" @click="clearTerminal" :disabled="!termConnected">清屏</button>
            </div>
            <div class="small muted" style="margin-top:8px">
              支持 ANSI 颜色与 TUI 程序（top / vi 等）· 直接键入命令，Ctrl+C 中断，exit 退出
            </div>
          </template>
        </div>

        <!-- 文件浏览（exec ls + archive API，参考 Portainer） -->
        <div v-else-if="detailTab==='files'" class="detail-body">
          <div class="row" style="margin-bottom:10px; flex-wrap:wrap">
            <div class="row" style="gap:2px; flex-wrap:wrap">
              <template v-for="(c, i) in fsCrumbs" :key="c.path">
                <span v-if="i" class="muted small">/</span>
                <a class="link small" @click="loadFs(c.path)">{{ c.name }}</a>
              </template>
            </div>
            <input
              :value="fsPath"
              class="input mono"
              style="max-width:280px"
              placeholder="输入绝对路径回车跳转"
              @keydown.enter="loadFs(($event.target as HTMLInputElement).value)"
            />
            <div class="spacer" />
            <button class="btn btn-sm" @click="uploadFile" :disabled="fsBusy"><AppIcon name="export" :size="13" /> 上传</button>
            <button class="btn btn-sm" @click="loadFs()" :disabled="fsLoading"><AppIcon name="refresh" :size="13" /> 刷新</button>
          </div>
          <div v-if="fsLoading" class="row" style="margin:16px 0"><span class="spinner"/> 读取目录...</div>
          <div v-else-if="fsErr" class="error-panel">{{ fsErr }}</div>
          <div v-else-if="!fsEntries.length" class="empty" style="padding:26px"><div class="small muted">目录为空</div></div>
          <div v-else class="card" style="padding:0; max-height:48vh; overflow-y:auto">
            <table class="table">
              <thead><tr><th style="width:44px"></th><th>名称</th><th style="width:110px">大小</th><th style="width:150px">修改时间</th><th style="width:110px">权限</th><th style="width:150px">操作</th></tr></thead>
              <tbody>
                <tr v-for="f in fsEntries" :key="f.name">
                  <td><AppIcon :name="f.is_dir ? 'workspace' : 'file'" :size="14" /></td>
                  <td>
                    <a v-if="f.is_dir" class="link" @click="loadFs(fsJoin(f.name))">{{ f.name }}</a>
                    <span v-else class="mono small">{{ f.name }}</span>
                  </td>
                  <td class="small muted">{{ f.is_dir ? '—' : fmtFsSize(f.size) }}</td>
                  <td class="small muted">{{ f.mtime }}</td>
                  <td class="mono small muted">{{ f.mode }}</td>
                  <td>
                    <div class="row" style="gap:6px">
                      <button v-if="!f.is_dir" class="btn btn-sm" @click="downloadFile(f)" :disabled="fsBusy"><AppIcon name="download" :size="12" /> 下载</button>
                      <button class="btn btn-sm btn-danger" @click="fsDeleteTarget=f" :disabled="fsBusy"><AppIcon name="trash" :size="12" /> 删除</button>
                    </div>
                  </td>
                </tr>
              </tbody>
            </table>
          </div>
          <div class="small muted" style="margin-top:8px">通过 exec ls 读取目录；下载/上传走 Docker archive API。无 shell 的容器（如 scratch 镜像）无法浏览</div>
        </div>

        <!-- 常驻终端容器：切换标签不销毁 xterm，保留滚动历史 -->
        <div
          v-show="detailTab === 'exec' && detail?.state === 'running'"
          class="terminal-pane"
        >
          <div ref="termHost" class="xterm-host" />
        </div>
      </div>
    </div>

    <!-- 编辑/克隆配置对话框（预填） -->
    <RunContainerDialog
      :open="runOpen"
      :image="runImage"
      :initial="runPrefill"
      :edit-target="runEditTarget"
      @close="runOpen = false"
      @done="onRunDone"
    />

    <ConfirmDialog
      :open="killTarget !== null"
      title="确认强制关闭"
      :message="`即将向容器「${killTarget?.name}」发送 SIGKILL。\n进程不会执行优雅退出，可能丢失未保存的数据。确定继续吗？`"
      confirm-text="强制关闭" danger
      @confirm="doKill" @cancel="killTarget=null"
    />
    <ConfirmDialog
      :open="fsDeleteTarget !== null"
      title="确认删除容器内文件"
      :message="`即将删除容器「${detail?.name}」内的 ${fsDeleteTarget?.is_dir ? '目录' : '文件'}「${fsDeleteTarget?.name}」。\n目录删除为递归删除（rm -rf），此操作不可撤销。`"
      confirm-text="确认删除" danger
      @confirm="doFsDelete" @cancel="fsDeleteTarget=null"
    />
    <ConfirmDialog
      :open="removeTarget.length>0"
      title="确认删除容器"
      :message="`即将删除 ${removeTarget.length} 个容器：\n${removeTarget.map(c=>c.name+' ('+c.id.slice(0,12)+')').join('\n')}\n\n运行中的容器将使用 force 删除。此操作不可撤销。`"
      confirm-text="确认删除" danger
      @confirm="doRemove" @cancel="removeTarget=[]"
    />
    <!-- 提交为镜像弹窗 -->
    <div v-if="commitOpen" class="overlay" @click.self="commitOpen=false">
      <div class="modal" style="width:min(480px,92vw)">
        <h3><AppIcon name="box" :size="17" style="display:inline; vertical-align:-3px" /> 提交容器为镜像</h3>
        <div class="small muted" style="margin-top:-6px; margin-bottom:14px">
          把「{{ commitTarget?.name }}」当前文件系统保存为镜像（docker commit），运行中的容器也可以提交
        </div>
        <div class="field">
          <label>仓库名</label>
          <input v-model="commitRepo" class="input mono" placeholder="my-image" @keyup.enter="doCommit" />
        </div>
        <div class="field">
          <label>标签</label>
          <input v-model="commitTag" class="input mono" placeholder="latest" @keyup.enter="doCommit" />
        </div>
        <div class="field">
          <label>备注（可选）</label>
          <input v-model="commitMsg" class="input" placeholder="提交说明" @keyup.enter="doCommit" />
        </div>
        <div v-if="commitErr" class="error-panel" style="margin-top:12px">{{ commitErr }}</div>
        <div class="modal-actions">
          <button class="btn" @click="commitOpen=false">取消</button>
          <button class="btn btn-primary" :disabled="commitBusy || !commitRepo.trim()" @click="doCommit">
            <span v-if="commitBusy" class="spinner" /> 提交
          </button>
        </div>
      </div>
    </div>

    <!-- 重命名弹窗 -->
    <div v-if="renameOpen" class="overlay" @click.self="renameOpen=false">
      <div class="modal" style="width:min(440px,92vw)">
        <h3><AppIcon name="edit" :size="16" style="display:inline; vertical-align:-3px" /> 重命名容器</h3>
        <div class="field" style="margin-top:12px">
          <label>新名称</label>
          <input v-model="renameName" class="input mono" @keyup.enter="doRename" />
        </div>
        <div v-if="renameErr" class="error-panel" style="margin-top:12px">{{ renameErr }}</div>
        <div class="modal-actions">
          <button class="btn" @click="renameOpen=false">取消</button>
          <button class="btn btn-primary" :disabled="!renameName.trim()" @click="doRename">重命名</button>
        </div>
      </div>
    </div>

  </div>
</template>

<style scoped>
.action-menu { position: relative; display: inline-block; }

/* 端口列：折叠显示，避免端口多的容器撑开表格 */
.ports-cell {
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 2px;
  max-width: 220px;
}
.ports-cell.expanded { max-width: 320px; }
.port-chip { white-space: nowrap; }
.port-toggle {
  background: none;
  border: 1px solid var(--border);
  border-radius: 999px;
  padding: 0 6px;
  font-size: 11px;
  line-height: 16px;
  color: var(--primary, #2563eb);
  cursor: pointer;
  white-space: nowrap;
}
.port-toggle:hover { background: rgba(127,127,127,.12); }
.menu-pop {
  position: fixed;
  z-index: 1000;
  min-width: 168px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius);
  box-shadow: var(--shadow-lg);
  padding: 4px;
  display: flex;
  flex-direction: column;
}
.menu-item {
  text-align: left;
  background: none;
  border: none;
  padding: 7px 10px;
  border-radius: 6px;
  font-size: 12.5px;
  cursor: pointer;
  color: var(--text-2);
  white-space: nowrap;
  display: flex;
  align-items: center;
  gap: 8px;
}
.menu-item:hover { background: var(--panel-3); color: var(--text); }
.menu-danger { color: var(--danger); }
.menu-danger:hover { background: var(--danger-soft); color: var(--danger); }

.tab-bar {
  display: flex;
  gap: 2px;
  border-bottom: 1px solid var(--border);
  margin-top: 12px;
}
.tab {
  background: none;
  border: none;
  border-bottom: 2px solid transparent;
  padding: 8px 14px;
  font-size: 13px;
  cursor: pointer;
  color: var(--muted);
}
.tab:hover { color: var(--text); }
.tab-active { color: var(--accent-2); border-bottom-color: var(--accent); font-weight: 600; }

.detail-body { overflow-y: auto; padding: 4px 2px 16px; }
.info-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 10px 24px; margin-top: 12px; }
.info-item { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.info-label { font-size: 11px; color: var(--text-2); opacity: .75; }
.section-head {
  display: flex; align-items: center; gap: 8px;
  font-size: 11.5px; font-weight: 600; color: var(--muted);
  margin: 18px 0 8px; padding-bottom: 6px;
  border-bottom: 1px solid var(--border);
  letter-spacing: .03em;
}
.mount-list { display: flex; flex-direction: column; gap: 6px; }
.mount-item { display: flex; align-items: center; gap: 8px; }

.terminal-pane { margin-top: 10px; }

.xterm-host {
  height: min(46vh, 420px);
  min-height: 260px;
  padding: 8px 10px;
  background: #07090d;
  border: 1px solid #191e29;
  border-radius: var(--radius-sm);
  overflow: hidden;
}
.xterm-host .xterm { height: 100%; }
.xterm-host .xterm-viewport { background: transparent !important; }

.chart-row { display: grid; grid-template-columns: 1fr 1fr; gap: 12px; margin-top: 12px; }
.chart-box {
  border: 1px solid var(--border);
  border-radius: 10px;
  padding: 10px 12px;
  min-width: 0;
}
.chart-head { display: flex; justify-content: space-between; align-items: baseline; font-size: 12px; color: var(--text-2); margin-bottom: 6px; }
.chart-head strong { color: var(--text-1); font-size: 13px; }
.spark { width: 100%; height: 44px; display: block; }
</style>
