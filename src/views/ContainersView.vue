<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { call, tryCall, callRetry, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import type { Container } from '@/types'

const store = useAppStore()
const all = ref<Container[]>([])
const query = ref('')
const statusFilter = ref('all')
const selected = ref<Set<string>>(new Set())
const loading = ref(false)
const error = ref('')
const detail = ref<Container | null>(null)
const logOpen = ref(false)
const logs = ref('')
const logLoading = ref(false)
const removeTarget = ref<Container[]>([])
const notice = ref('')

// 容器内部连接（exec）
const execOpen = ref(false)
const execTarget = ref<Container | null>(null)
const execCmd = ref('')
const execUser = ref('')
const execOut = ref('')
const execHistory = ref<Array<{ cmd: string; out: string; ok: boolean }>>([])
const execBusy = ref(false)
const execErr = ref('')

function showExec(c: Container) {
  execTarget.value = c; execOpen.value = true
  execErr.value = ''
  if (!execCmd.value) execCmd.value = 'uname -a && cat /etc/os-release | head -2'
}
function closeExec() { execOpen.value = false }

async function runExec() {
  if (!execTarget.value || !execCmd.value.trim() || execBusy.value) return
  execBusy.value = true; execErr.value = ''
  const cmdline = execCmd.value.trim()
  try {
    // 统一走 shell：sh -c '<cmd>'，alpine/debian 等都自带 sh
    const out = await call<string>('docker_exec_container', {
      id: execTarget.value.id,
      cmd: ['sh', '-c', cmdline],
      workdir: null,
      user: execUser.value.trim() || null,
    })
    execHistory.value.push({ cmd: cmdline, out, ok: true })
    execOut.value = execHistory.value.map(h => `$ ${h.cmd}\n${h.out || '(无输出)'}`).join('\n\n')
  } catch (e) {
    const msg = errorText(e)
    execErr.value = msg
    execHistory.value.push({ cmd: cmdline, out: msg, ok: false })
    execOut.value = execHistory.value.map(h => `$ ${h.cmd}\n${h.out || '(无输出)'}`).join('\n\n')
  } finally { execBusy.value = false }
}

function clearExec() { execHistory.value = []; execOut.value = ''; execErr.value = '' }

function copyExec() { navigator.clipboard.writeText(execOut.value) }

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

async function load() {
  loading.value = true; error.value = ''
  try { all.value = await callRetry<Container[]>('docker_list_containers', { all: true }) }
  catch (e) {
    error.value = errorText(e) + (store.apiOnline ? '' : ' · 引擎未连接，请先在「设置」中启动引擎')
  }
  finally { loading.value = false }
}

async function act(c: Container, action: string) {
  notice.value = ''
  try {
    await call(`docker_${action}_container`, { id: c.id })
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

async function doRemove() {
  try {
    for (const c of removeTarget.value) await call('docker_remove_container', { id: c.id, force: c.state === 'running' })
    notice.value = `已删除 ${removeTarget.value.length} 个容器`
    removeTarget.value = []; selected.value.clear()
    await load()
  } catch (e) { error.value = errorText(e) }
}

async function showLogs(c: Container) {
  detail.value = c; logOpen.value = true; logLoading.value = true
  try { logs.value = await call<string>('docker_get_logs', { id: c.id, tail: 300, timestamps: false }) }
  catch (e) { logs.value = `获取失败: ${(e as Error).message}` }
  finally { logLoading.value = false }
}

function toggleSelect(id: string, e: Event) {
  const checked = (e.target as HTMLInputElement).checked
  const s = new Set(selected.value)
  checked ? s.add(id) : s.delete(id)
  selected.value = s
}

function copyLogs() {
  navigator.clipboard.writeText(logs.value)
}

// 引擎上线后自动补拉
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
          <th style="width:32px"></th><th>状态</th><th>名称</th><th>镜像</th><th>端口</th><th>操作</th>
        </tr></thead>
        <tbody>
          <tr v-for="c in filtered" :key="c.id">
            <td><input type="checkbox" :checked="selected.has(c.id)" @change="toggleSelect(c.id, $event)" /></td>
            <td><span :class="['badge', c.state === 'running' ? 'badge-ok' : 'badge-warn']">{{ c.state }}</span></td>
            <td>
              <strong>{{ c.name }}</strong>
              <div class="small muted mono">{{ c.id.slice(0,12) }}</div>
              <span v-if="c.compose_project" class="badge badge-info small">compose: {{ c.compose_project }}</span>
            </td>
            <td class="small">{{ c.image }}</td>
            <td class="mono small">{{ c.ports || '—' }}</td>
            <td>
              <div class="actions">
                <button v-if="c.state === 'running'" class="btn btn-sm" @click="act(c,'stop')">⏹ 停止</button>
                <button v-else class="btn btn-sm" @click="act(c,'start')">▶ 启动</button>
                <button class="btn btn-sm" @click="act(c,'restart')">↻ 重启</button>
                <button v-if="c.state === 'running'" class="btn btn-sm" @click="showExec(c)">⌨ 终端</button>
                <button class="btn btn-sm" @click="showLogs(c)">📄 日志</button>
                <button class="btn btn-sm btn-danger" @click="removeTarget=[c]">🗑</button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- 日志弹窗 -->
    <div v-if="logOpen" class="overlay" @click.self="logOpen=false">
      <div class="modal" style="width:min(820px,92vw)">
        <div class="row"><h3>{{ detail?.name }} · 日志</h3><div class="spacer"/>
          <button class="btn btn-sm" @click="showLogs(detail!)">🔄 刷新</button>
          <button class="btn btn-sm" @click="copyLogs">复制</button>
          <button class="btn btn-sm" @click="logOpen=false">关闭</button>
        </div>
        <div v-if="logLoading" class="row" style="margin:16px 0"><span class="spinner"/> 加载日志...</div>
        <div v-else class="log-viewer" style="margin-top:14px; max-height:60vh">{{ logs }}</div>
      </div>
    </div>

    <!-- 终端弹窗（exec 非交互式） -->
    <div v-if="execOpen" class="overlay" @click.self="closeExec">
      <div class="modal" style="width:min(760px,92vw)">
        <div class="row"><h3>⌨ {{ execTarget?.name }} · 容器终端</h3><div class="spacer"/>
          <button class="btn btn-sm" @click="clearExec">清空</button>
          <button class="btn btn-sm" @click="copyExec" :disabled="!execOut">复制</button>
          <button class="btn btn-sm" @click="closeExec">关闭</button>
        </div>
        <div class="small muted" style="margin-top:6px">
          非交互式 exec：每次在容器内执行一条命令并返回输出。镜像里必须有 <code>sh</code>（alpine/debian/ubuntu 均有）。
        </div>

        <div class="row" style="margin-top:12px; flex-wrap:wrap">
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
        </div>

        <div v-if="execErr" class="error-panel" style="margin-top:10px">{{ execErr }}</div>
        <pre v-if="execOut" class="log-viewer" style="margin-top:12px; max-height:46vh; white-space:pre-wrap">{{ execOut }}</pre>
        <div v-else class="empty" style="padding:26px"><div class="small muted">输入命令后按回车或点「执行」</div></div>
      </div>
    </div>

    <ConfirmDialog
      :open="removeTarget.length>0"
      title="确认删除容器"
      :message="`即将删除 ${removeTarget.length} 个容器：\n${removeTarget.map(c=>c.name+' ('+c.id.slice(0,12)+')').join('\n')}\n\n运行中的容器将使用 force 删除。此操作不可撤销。`"
      confirm-text="确认删除" danger
      @confirm="doRemove" @cancel="removeTarget=[]"
    />
  </div>
</template>
