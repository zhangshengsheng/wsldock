<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, watch } from 'vue'
import { call, tryCall, callRetry, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import RunContainerDialog from '@/components/RunContainerDialog.vue'
import type { RunPrefill } from '@/components/RunContainerDialog.vue'
import type { Container, ContainerDetail, TopInfo } from '@/types'
import { save as saveDialog } from '@tauri-apps/plugin-dialog'

const store = useAppStore()
const all = ref<Container[]>([])
const query = ref('')
const statusFilter = ref('all')
const selected = ref<Set<string>>(new Set())
const loading = ref(false)
const error = ref('')
const removeTarget = ref<Container[]>([])
const killTarget = ref<Container | null>(null)
const notice = ref('')
const busy = ref(false)

// 行内操作子菜单
const menuFor = ref('')
function toggleMenu(id: string) {
  menuFor.value = menuFor.value === id ? '' : id
}
function closeMenu() { menuFor.value = '' }
function onDocClick(e: MouseEvent) {
  if (!(e.target as HTMLElement).closest('.action-menu')) closeMenu()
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
    notice.value = `✓ 已提交为镜像 ${commitRepo.value.trim()}:${commitTag.value.trim() || 'latest'}`
  } catch (e) { commitErr.value = errorText(e) }
  finally { commitBusy.value = false }
}

// ==================== 详情弹窗：基本信息 / 进程 / 日志 / 终端 ====================
const detailOpen = ref(false)
const detailTab = ref<'info' | 'top' | 'logs' | 'exec'>('info')
const detail = ref<ContainerDetail | null>(null)
const detailLoading = ref(false)
const detailErr = ref('')

const topInfo = ref<TopInfo | null>(null)
const topLoading = ref(false)
const topErr = ref('')

const logs = ref('')
const logLoading = ref(false)
const logTail = ref(300)

// 终端（exec）
const execCmd = ref('')
const execUser = ref('')
const execOut = ref('')
const execHistory = ref<Array<{ cmd: string; out: string }>>([])
const execBusy = ref(false)
const execErr = ref('')

function fmtTime(ts: number) {
  return ts ? new Date(ts * 1000).toLocaleString() : '—'
}

async function openDetail(c: Container, tab: 'info' | 'top' | 'logs' | 'exec' = 'info') {
  closeMenu()
  detailOpen.value = true
  detailTab.value = tab
  detailErr.value = ''
  detailLoading.value = true
  detail.value = null
  try {
    detail.value = await callRetry<ContainerDetail>('docker_inspect_container', { id: c.id })
  } catch (e) { detailErr.value = errorText(e) }
  finally { detailLoading.value = false }
  if (tab === 'top') loadTop()
  if (tab === 'logs') loadLogs()
  if (tab === 'exec' && !execCmd.value) execCmd.value = 'uname -a && cat /etc/os-release | head -2'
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
  logLoading.value = true
  try { logs.value = await call<string>('docker_get_logs', { id: detail.value.id, tail: logTail.value, timestamps: false }) }
  catch (e) { logs.value = `获取失败: ${errorText(e)}` }
  finally { logLoading.value = false }
}

function switchTab(tab: 'info' | 'top' | 'logs' | 'exec') {
  detailTab.value = tab
  if (tab === 'top') loadTop()
  if (tab === 'logs') loadLogs()
  if (tab === 'exec' && !execCmd.value) execCmd.value = 'uname -a && cat /etc/os-release | head -2'
}

async function runExec() {
  if (!detail.value || !execCmd.value.trim() || execBusy.value) return
  execBusy.value = true; execErr.value = ''
  const cmdline = execCmd.value.trim()
  try {
    const out = await call<string>('docker_exec_container', {
      id: detail.value.id,
      cmd: ['sh', '-c', cmdline],
      workdir: null,
      user: execUser.value.trim() || null,
    })
    execHistory.value.push({ cmd: cmdline, out })
    execOut.value = execHistory.value.map(h => `$ ${h.cmd}\n${h.out || '(无输出)'}`).join('\n\n')
  } catch (e) {
    execErr.value = errorText(e)
    execHistory.value.push({ cmd: cmdline, out: execErr.value })
    execOut.value = execHistory.value.map(h => `$ ${h.cmd}\n${h.out || '(无输出)'}`).join('\n\n')
  } finally { execBusy.value = false }
}
function clearExec() { execHistory.value = []; execOut.value = ''; execErr.value = '' }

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

function toast(msg: string) {
  notice.value = msg
  setTimeout(() => { if (notice.value === msg) notice.value = '' }, 6000)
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
    toast(`容器「${c.name}」已${action === 'start' ? '启动' : action === 'stop' ? '停止' : '重启'}`)
    await load()
    if (detailOpen.value && detail.value?.id === c.id) await refreshDetail()
  } catch (e) { error.value = errorText(e) }
}

async function doKill() {
  if (!killTarget.value) return
  try {
    await call('docker_kill_container', { id: killTarget.value.id })
    toast(`容器「${killTarget.value.name}」已强制关闭 (SIGKILL)`)
    await load()
  } catch (e) { error.value = errorText(e) }
  finally { killTarget.value = null }
}

async function doRemove() {
  try {
    for (const c of removeTarget.value) await call('docker_remove_container', { id: c.id, force: c.state === 'running' })
    const n = removeTarget.value.length
    toast(`已删除 ${n} 个容器`)
    removeTarget.value = []
    selected.value.clear()
    await load()
  } catch (e) { error.value = errorText(e) }
}

async function batchAct(action: string) {
  const ids = [...selected.value]
  if (!ids.length) return
  if (action === 'remove') { removeTarget.value = all.value.filter(c => selected.value.has(c.id)); return }
  try {
    for (const id of ids) {
      const c = all.value.find(x => x.id === id)!
      await call(`docker_${c.state === 'running' ? 'stop' : 'start'}_container`, { id })
    }
    selected.value.clear()
    await load()
  } catch (e) { error.value = errorText(e) }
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
  } catch (e) { error.value = errorText(e) }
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

watch(() => store.apiOnline, (online) => { if (online && !all.value.length) load() })
onMounted(load)
</script>

<template>
  <div>
    <div class="row">
      <div><div class="page-title">容器</div><div class="page-sub">管理 Docker Engine 中的容器</div></div>
      <div class="spacer" />
      <button class="btn btn-sm" @click="load" :disabled="loading">🔄 刷新</button>
    </div>

    <div v-if="error" class="error-panel" style="margin-top:12px">{{ error }} <button class="btn btn-sm" @click="load">重试</button></div>
    <div v-if="notice" class="badge badge-ok" style="margin-top:12px">{{ notice }}</div>

    <!-- 工具条 -->
    <div class="card" style="margin-top:14px; padding:12px">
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

    <div v-if="loading" class="row" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <div v-else-if="!store.apiOnline" class="empty"><div class="empty-icon">🔌</div>引擎未连接，无法管理容器</div>
    <div v-else-if="isEmpty" class="empty"><div class="empty-icon">▣</div>暂无容器<div class="small">创建或拉取镜像后运行容器即可在此管理</div></div>
    <div v-else-if="noResult" class="empty"><div class="empty-icon">🔍</div>没有匹配的容器<div class="small">尝试调整搜索词或状态筛选</div></div>
    <div v-else class="card" style="margin-top:14px; overflow-x:auto">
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
            <td class="mono small">{{ c.ports || '—' }}</td>
            <td class="mono small">
              <template v-if="statsOn && c.state === 'running' && stats[c.id]">
                <div>CPU {{ stats[c.id].cpu_percent.toFixed(1) }}%</div>
                <div class="muted">内存 {{ fmtBytes(stats[c.id].mem_used) }} · {{ stats[c.id].mem_percent.toFixed(0) }}%</div>
              </template>
              <span v-else class="muted">—</span>
            </td>
            <td>
              <div class="actions" style="position:relative">
                <button v-if="c.state === 'running'" class="btn btn-sm" @click="act(c,'stop')">⏹ 停止</button>
                <button v-else class="btn btn-sm" @click="act(c,'start')">▶ 启动</button>
                <button v-if="c.state === 'running'" class="btn btn-sm" @click="openDetail(c, 'exec')">⌨ 终端</button>
                <button class="btn btn-sm" @click="openDetail(c, 'logs')">📄 日志</button>
                <div class="action-menu">
                  <button class="btn btn-sm" @click.stop="toggleMenu(c.id)">⋯</button>
                  <div v-if="menuFor === c.id" class="menu-pop">
                    <button class="menu-item" @click="openDetail(c)">📋 详情</button>
                    <button class="menu-item" @click="act(c,'restart')">↻ 重启</button>
                    <button class="menu-item" @click="openCloneRun(c)">⧉ 克隆</button>
                    <button class="menu-item" @click="openEdit(c)">✎ 编辑</button>
                    <button class="menu-item" @click="exportContainer(c)">⇩ 导出</button>
                    <button class="menu-item" @click="openCommit(c)">📦 提交为镜像</button>
                    <button class="menu-item menu-danger" @click="closeMenu(); killTarget=c">⏻ 强制关闭</button>
                    <button class="menu-item menu-danger" @click="closeMenu(); removeTarget=[c]">🗑 删除</button>
                  </div>
                </div>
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
            <button v-if="detail.state === 'running'" class="btn btn-sm" @click="act({ id: detail.id, name: detail.name, image:'', state:'running', status:'', ports:'', created:0, compose_project:null } as Container,'stop')">⏹ 停止</button>
            <button v-else class="btn btn-sm" @click="act({ id: detail.id, name: detail.name, image:'', state:'stopped', status:'', ports:'', created:0, compose_project:null } as Container,'start')">▶ 启动</button>
            <button class="btn btn-sm" @click="refreshDetail">🔄 刷新</button>
          </template>
          <button class="btn btn-sm" @click="detailOpen=false">关闭</button>
        </div>

        <!-- Tab 栏 -->
        <div class="tab-bar">
          <button :class="['tab', detailTab==='info' && 'tab-active']" @click="switchTab('info')">基本信息</button>
          <button :class="['tab', detailTab==='top' && 'tab-active']" @click="switchTab('top')">进程</button>
          <button :class="['tab', detailTab==='logs' && 'tab-active']" @click="switchTab('logs')">日志</button>
          <button :class="['tab', detailTab==='exec' && 'tab-active']" @click="switchTab('exec')">终端</button>
        </div>

        <div v-if="detailLoading" class="row" style="margin:20px 0"><span class="spinner"/> 加载详情...</div>
        <div v-else-if="detailErr" class="error-panel" style="margin-top:12px">{{ detailErr }} <button class="btn btn-sm" @click="refreshDetail">重试</button></div>

        <!-- 基本信息 -->
        <div v-else-if="detail && detailTab==='info'" class="detail-body">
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
            <button class="btn btn-sm" @click="loadLogs">🔄 刷新</button>
            <button class="btn btn-sm" @click="copyDetailLogs" :disabled="!logs">复制</button>
          </div>
          <div v-if="logLoading" class="row" style="margin:16px 0"><span class="spinner"/> 加载日志...</div>
          <pre v-else class="log-viewer" style="max-height:52vh">{{ logs || '(暂无日志)' }}</pre>
        </div>

        <!-- 终端 -->
        <div v-else-if="detailTab==='exec'" class="detail-body">
          <div class="small muted" style="margin-bottom:10px">
            非交互式 exec：每次在容器内执行一条命令并返回输出。镜像里必须有 <code>sh</code>（alpine/debian/ubuntu 均有）。
          </div>
          <div class="row" style="flex-wrap:wrap">
            <input
              v-model="execCmd"
              class="input mono"
              style="flex:1; min-width:260px"
              placeholder="输入命令，如 ls -la / 或 df -h"
              @keydown.enter="runExec"
            />
            <input v-model="execUser" class="input" style="width:120px" placeholder="用户（可选）" />
            <button class="btn btn-primary" @click="runExec" :disabled="execBusy || !execCmd.trim()">
              <span v-if="execBusy" class="spinner" /> 执行
            </button>
            <button class="btn btn-sm" @click="clearExec">清空</button>
          </div>
          <div v-if="execErr" class="error-panel" style="margin-top:10px">{{ execErr }}</div>
          <pre v-if="execOut" class="log-viewer" style="margin-top:12px; max-height:44vh; white-space:pre-wrap">{{ execOut }}</pre>
          <div v-else class="empty" style="padding:26px"><div class="small muted">输入命令后按回车或点「执行」</div></div>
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
      :open="removeTarget.length>0"
      title="确认删除容器"
      :message="`即将删除 ${removeTarget.length} 个容器：\n${removeTarget.map(c=>c.name+' ('+c.id.slice(0,12)+')').join('\n')}\n\n运行中的容器将使用 force 删除。此操作不可撤销。`"
      confirm-text="确认删除" danger
      @confirm="doRemove" @cancel="removeTarget=[]"
    />
    <!-- 提交为镜像弹窗 -->
    <div v-if="commitOpen" class="overlay" @click.self="commitOpen=false">
      <div class="modal" style="width:min(480px,92vw)">
        <h3>📦 提交容器为镜像</h3>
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

  </div>
</template>

<style scoped>
.action-menu { position: relative; display: inline-block; }
.menu-pop {
  position: absolute;
  right: 0;
  top: calc(100% + 4px);
  z-index: 30;
  min-width: 130px;
  background: var(--bg-1, #fff);
  border: 1px solid var(--border);
  border-radius: 8px;
  box-shadow: 0 8px 24px rgba(0,0,0,.15);
  padding: 4px;
  display: flex;
  flex-direction: column;
}
.menu-item {
  text-align: left;
  background: none;
  border: none;
  padding: 8px 12px;
  border-radius: 6px;
  font-size: 13px;
  cursor: pointer;
  color: var(--text-1, #333);
  white-space: nowrap;
}
.menu-item:hover { background: rgba(127,127,127,.12); }
.menu-danger { color: var(--danger, #d64545); }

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
  padding: 8px 16px;
  font-size: 13px;
  cursor: pointer;
  color: var(--text-2);
}
.tab-active { color: var(--primary, #2563eb); border-bottom-color: var(--primary, #2563eb); font-weight: 600; }

.detail-body { overflow-y: auto; padding: 4px 2px 16px; }
.info-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 10px 24px; margin-top: 12px; }
.info-item { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.info-label { font-size: 11px; color: var(--text-2); opacity: .75; }
.section-head {
  display: flex; align-items: center;
  font-size: 12px; font-weight: 600; color: var(--text-2);
  margin: 16px 0 8px; padding-bottom: 6px;
  border-bottom: 1px solid var(--border);
}
.mount-list { display: flex; flex-direction: column; gap: 6px; }
.mount-item { display: flex; align-items: center; gap: 8px; }
</style>
