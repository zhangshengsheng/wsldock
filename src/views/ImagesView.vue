<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { call, callRetry, errorText, AppError } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import RunContainerDialog from '@/components/RunContainerDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import { useRouter, useRoute } from 'vue-router'
import type { ImageInfo, ImageDetail } from '@/types'
import { save as saveDialog, open as openDialog } from '@tauri-apps/plugin-dialog'

const store = useAppStore()
const router = useRouter()
const route = useRoute()
const images = ref<ImageInfo[]>([])
const query = ref('')
const loading = ref(false)
const error = ref('')
const pullName = ref('')
const pulling = ref(false)
const pullLog = ref<string[]>([])
const previewName = ref('')
const removeTarget = ref<ImageInfo | null>(null)
const runTarget = ref<ImageInfo | null>(null)
const busy = ref(false)

// 镜像详情
const detailOpen = ref(false)
const detail = ref<ImageDetail | null>(null)
const detailLoading = ref(false)
const detailErr = ref('')

async function showDetail(i: ImageInfo) {
  detailOpen.value = true
  detail.value = null
  detailErr.value = ''
  detailLoading.value = true
  try { detail.value = await call<ImageDetail>('docker_inspect_image', { name: i.name || i.id }) }
  catch (e) { detailErr.value = errorText(e) }
  finally { detailLoading.value = false }
}

function fmtSize(n: number) {
  if (n >= 1073741824) return (n / 1073741824).toFixed(2) + ' GB'
  if (n >= 1048576) return (n / 1048576).toFixed(1) + ' MB'
  return (n / 1024).toFixed(0) + ' KB'
}

function fmtTime(ts: number) {
  return ts ? new Date(ts * 1000).toLocaleString() : '—'
}

/** 根据镜像默认配置生成的 docker run 参考命令 */
const detailRunCmd = computed(() => {
  const d = detail.value
  if (!d) return ''
  const parts = ['docker run -d']
  if (d.exposed_ports.length) {
    for (const p of d.exposed_ports) {
      const port = p.split('/')[0]
      parts.push(`-p ${port}:${p}`)
    }
  }
  for (const v of d.volumes) parts.push(`-v <宿主路径>:${v}`)
  if (d.working_dir) parts.push(`-w ${d.working_dir}`)
  parts.push(d.tags[0] || '<镜像ID>')
  if (d.entrypoint.length) parts.push(d.entrypoint.join(' '))
  if (d.cmd.length) parts.push(d.cmd.join(' '))
  return parts.join(' ')
})

async function exportImage(i: ImageInfo) {
  const safeName = (i.name || i.id).replace(/[^a-zA-Z0-9_.-]+/g, '_')
  const path = await saveDialog({
    title: '导出镜像',
    defaultPath: `${safeName}.tar`,
    filters: [{ name: 'tar 归档', extensions: ['tar'] }],
  })
  if (!path) return
  busy.value = true
  try {
    const res = await call<{ path: string; bytes: number }>('docker_export_image', { name: i.name || i.id, path })
    store.toast(`镜像已导出到 ${res.path}（${(res.bytes / 1048576).toFixed(1)} MB）`)
  } catch (e) { store.toast(errorText(e), 'err') }
  finally { busy.value = false }
}

const filtered = computed(() => {
  const q = query.value.toLowerCase()
  return images.value.filter(i => !q || i.name.toLowerCase().includes(q) || i.id.includes(q))
})

// ==================== 导入镜像（docker load） ====================
const importing = ref(false)

async function importImage() {
  const path = await openDialog({
    title: '选择要导入的镜像 tar',
    multiple: false,
    filters: [{ name: 'tar 归档', extensions: ['tar', 'tar.gz', 'tgz'] }],
  })
  if (!path || Array.isArray(path)) return
  importing.value = true
  pullLog.value = [`⬆ 导入 ${path.split(/[\\/]/).pop()}...`]
  try {
    const r = await call<{ output: string }>('docker_load_image', { path })
    pullLog.value = [...pullLog.value, r.output, '✓ 导入完成']
    await load()
  } catch (e) {
    pullLog.value = [...pullLog.value, `✗ ${errorText(e)}`]
  } finally { importing.value = false }
}

// ==================== 打标签 / 推送 ====================
const pushOpen = ref(false)
const pushSource = ref('')
const pushRepo = ref('')
const pushTag = ref('latest')
const pushUser = ref('')
const pushPass = ref('')
const pushBusy = ref(false)
const pushErr = ref('')

function openPush(i: ImageInfo) {
  const base = (i.name || '').includes(':') ? i.name.split(':')[0] : i.name
  pushSource.value = i.name || i.id
  pushRepo.value = base
  pushTag.value = 'latest'
  pushUser.value = ''
  pushPass.value = ''
  pushErr.value = ''
  pushOpen.value = true
}

async function doPush() {
  if (!pushRepo.value.trim() || pushBusy.value) return
  pushBusy.value = true; pushErr.value = ''
  pullLog.value = [`⬆ 打标签 ${pushRepo.value.trim()}:${pushTag.value.trim() || 'latest'}...`]
  try {
    await call('docker_tag_image', { source: pushSource.value, repo: pushRepo.value.trim(), tag: pushTag.value.trim() || 'latest' })
    pullLog.value = [...pullLog.value, '✓ 标签完成，开始推送...']
    const taskId = store.addTask(`推送镜像 ${pushRepo.value.trim()}`)
    await call('docker_push_image', {
      repo: pushRepo.value.trim(),
      tag: pushTag.value.trim() || 'latest',
      username: pushUser.value.trim() || null,
      password: pushPass.value.trim() || null,
      taskId,
    })
    pullLog.value = [...pullLog.value, '✓ 推送完成']
    pushOpen.value = false
    await load()
  } catch (e) {
    pullLog.value = [...pullLog.value, `✗ ${errorText(e)}`]
    pushErr.value = errorText(e)
  } finally { pushBusy.value = false; pushPass.value = '' }
}

// ==================== 构建镜像（docker build） ====================
const buildOpen = ref(false)
const buildDir = ref('')
const buildDockerfile = ref('Dockerfile')
const buildRepo = ref('')
const buildTag = ref('latest')
const buildBusy = ref(false)
const buildErr = ref('')

async function openBuild() {
  const dir = await openDialog({ title: '选择构建上下文目录（含 Dockerfile）', directory: true, multiple: false })
  if (!dir || Array.isArray(dir)) return
  buildDir.value = dir
  buildErr.value = ''
  buildOpen.value = true
}

async function doBuild() {
  if (!buildDir.value || !buildRepo.value.trim() || buildBusy.value) return
  buildBusy.value = true; buildErr.value = ''
  pullLog.value = [`🔨 构建 ${buildRepo.value.trim()}:${buildTag.value.trim() || 'latest'}（上下文 ${buildDir.value}）...`]
  try {
    const taskId = store.addTask(`构建镜像 ${buildRepo.value.trim()}`)
    await call('docker_build_image', {
      contextDir: buildDir.value,
      dockerfile: buildDockerfile.value.trim() || 'Dockerfile',
      repo: buildRepo.value.trim(),
      tag: buildTag.value.trim() || 'latest',
      taskId,
    })
    pullLog.value = [...pullLog.value, '✓ 构建完成']
    buildOpen.value = false
    await load()
  } catch (e) {
    pullLog.value = [...pullLog.value, `✗ ${errorText(e)}`]
    buildErr.value = errorText(e)
  } finally { buildBusy.value = false }
}

async function load() {
  loading.value = true; error.value = ''
  try { images.value = await callRetry<ImageInfo[]>('docker_list_images') }
  catch (e) {
    error.value = errorText(e) + (store.apiOnline ? '' : ' · 引擎未连接，请先在「设置」中启动引擎')
  }
  finally { loading.value = false }
}

async function pull() {
  if (!pullName.value.trim()) return
  pulling.value = true; pullLog.value = [`⬇ 拉取 ${pullName.value}...`]
  try {
    const lines = await call<string[]>('docker_pull_image', { image: pullName.value.trim() })
    pullLog.value = [...pullLog.value, ...lines, '✓ 拉取完成']
    pullName.value = ''
    await load()
  } catch (e) {
    const err = e as AppError
    pullLog.value = [...pullLog.value, `✗ ${err.message}`, err.detail || '']
  } finally { pulling.value = false }
}

async function preview() {
  if (!pullName.value.trim()) return
  try {
    const result = await call<string>('proxy_preview', { image: pullName.value.trim(), template: store.prefixTemplate })
    previewName.value = result
  } catch { previewName.value = pullName.value }
}

function onRunDone(name: string) {
  store.toast(`容器「${name}」已创建`)
  router.push({ name: 'containers' })
}

async function doRemove() {
  if (!removeTarget.value) return
  try {
    await call('docker_remove_image', { id: removeTarget.value.id, force: true })
    store.toast(`镜像 ${removeTarget.value.name} 已删除`)
    await load()
  } catch (e) { store.toast(errorText(e), 'err') }
  finally { removeTarget.value = null }
}

// ==================== 镜像更新检测（借鉴 Arcane：digest 对比 + 版本号比较 + 一键更新重建容器） ====================
import type { Container } from '@/types'
interface UpdateState {
  status: 'checking' | 'done' | 'error'
  hasUpdate?: boolean
  /** none=最新 / same_tag=同标签 digest 已更新 / newer_version=有更高版本 tag */
  kind?: 'none' | 'same_tag' | 'newer_version'
  newerTag?: string
  remoteDigest?: string
  remoteUpdated?: string
  msg?: string
}
const updateState = ref<Record<string, UpdateState>>({})
const updating = ref<Record<string, boolean>>({})
const checkingAll = ref(false)
const checkProgress = ref({ done: 0, total: 0 })

async function checkUpdate(i: ImageInfo) {
  updateState.value[i.id] = { status: 'checking' }
  try {
    const r = await call<{
      has_update: boolean
      update_kind: 'none' | 'same_tag' | 'newer_version'
      newer_tag?: string | null
      remote_digest_short?: string
      remote_last_updated?: string
    }>('docker_check_update', { image: i.name })
    updateState.value[i.id] = {
      status: 'done',
      hasUpdate: r.has_update,
      kind: r.update_kind,
      newerTag: r.newer_tag || undefined,
      remoteDigest: r.remote_digest_short,
      remoteUpdated: r.remote_last_updated,
    }
  } catch (e) {
    updateState.value[i.id] = { status: 'error', msg: errorText(e) }
  }
}

async function checkAllUpdates() {
  checkingAll.value = true
  checkProgress.value = { done: 0, total: images.value.length }
  const queue = [...images.value]
  let updated = 0
  const CONCURRENCY = 3
  const worker = async () => {
    while (queue.length) {
      const i = queue.shift()!
      await checkUpdate(i)
      checkProgress.value.done++
      if (updateState.value[i.id]?.hasUpdate) updated++
    }
  }
  await Promise.all(Array.from({ length: Math.min(CONCURRENCY, queue.length) }, worker))
  checkingAll.value = false
  if (updated) {
    store.toast(`检查完成：${updated} 个镜像有新版本可用（行内点「更新」升级）`, 'info')
  } else {
    store.toast('检查完成：所有镜像均为最新')
  }
}

function updateBadge(s: UpdateState): { text: string; cls: string; title: string } {
  if (s.status === 'checking') return { text: '检测中…', cls: 'badge-info', title: '' }
  if (s.status === 'error') return { text: '检测失败', cls: 'badge-err', title: s.msg || '' }
  if (s.hasUpdate) {
    return s.kind === 'newer_version' && s.newerTag
      ? { text: `新版本 ${s.newerTag} 可用`, cls: 'badge-warn', title: `点击「更新」拉取 ${s.newerTag} 并重建容器` }
      : { text: '有新版本', cls: 'badge-warn', title: `远程 digest: ${s.remoteDigest || ''}` }
  }
  return { text: '已是最新', cls: 'badge-ok', title: s.remoteDigest ? `远程 digest: ${s.remoteDigest}` : '' }
}

async function updateImage(i: ImageInfo) {
  updating.value[i.id] = true
  try {
    // 有更高版本 tag 时升级到新 tag；否则拉取同名 tag 的最新 digest
    const st = updateState.value[i.id]
    const repo = i.name.includes(':') ? i.name.slice(0, i.name.lastIndexOf(':')) : i.name
    const target = st?.kind === 'newer_version' && st.newerTag ? `${repo}:${st.newerTag}` : i.name
    pullLog.value = [`⬇ 拉取 ${target}...`]
    await call<string[]>('docker_pull_image', { image: target })
    // 重建使用该镜像的容器，让新版本生效（升级 tag 时容器镜像同步替换）
    const cs = await call<Container[]>('docker_list_containers', { all: true })
    const targets = cs.filter(c => c.image === i.name)
    let rebuilt = 0
    for (const c of targets) {
      try {
        await call('docker_recreate_container', { id: c.id, image: target !== i.name ? target : null })
        rebuilt++
      } catch (e) { store.toast(`重建容器「${c.name}」失败：${errorText(e)}`, 'err') }
    }
    await load()
    // 更新后自动复查一次，刷新 digest 状态
    const fresh = images.value.find(x => x.name === target)
    if (fresh) {
      await checkUpdate(fresh)
    } else {
      updateState.value[i.id] = { status: 'done', hasUpdate: false, kind: 'none', msg: '已更新' }
    }
    store.toast(`镜像已更新到 ${target}${targets.length ? `；已重建容器 ${rebuilt}/${targets.length} 个` : '（无使用中的容器）'}`)
  } catch (e) { store.toast(errorText(e), 'err') }
  finally { updating.value[i.id] = false }
}

// ==================== Trivy 漏洞扫描（参考 Arcane：aquasec/trivy 容器扫描） ====================
interface Vuln {
  VulnerabilityID: string
  PkgName: string
  InstalledVersion: string
  FixedVersion: string
  Severity: string
  Title?: string
  Target?: string
}
interface ScanResult { image: string; total: number; counts: Record<string, number>; vulns: Vuln[]; exit_code: number }
const scanOpen = ref(false)
const scanBusy = ref(false)
const scanTarget = ref('')
const scanResult = ref<ScanResult | null>(null)
const scanErr = ref('')

async function openScan(i: ImageInfo) {
  scanTarget.value = i.name || i.id
  scanOpen.value = true
  scanErr.value = ''
  scanResult.value = null
  scanBusy.value = true
  try { scanResult.value = await call<ScanResult>('docker_scan_image', { image: scanTarget.value }) }
  catch (e) { scanErr.value = errorText(e) }
  finally { scanBusy.value = false }
}

const SEV_BADGE: Record<string, string> = { CRITICAL: 'badge-err', HIGH: 'badge-warn', MEDIUM: 'badge-info', LOW: 'badge-ok', UNKNOWN: '', MISCONFIG: 'badge-info' }
const scanCounts = computed(() => {
  const c = scanResult.value?.counts || {}
  return ['CRITICAL', 'HIGH', 'MEDIUM', 'LOW', 'UNKNOWN', 'MISCONFIG'].filter(k => c[k]).map(k => [k, c[k]] as const)
})

// 引擎上线后自动补拉，避免用户看到错误面板后还得手动重试
watch(() => store.apiOnline, (online) => { if (online && !images.value.length) load() })
onMounted(async () => {
  await load()
  // 命令面板跳转：?focus=<镜像id> 自动打开详情
  const focus = route.query.focus as string | undefined
  if (focus) {
    const img = images.value.find(x => x.id === focus || x.id.startsWith(focus) || x.name === focus)
    if (img) showDetail(img)
  }
})
</script>

<template>
  <div>
    <div class="page-head">
      <div><div class="page-title">镜像</div><div class="page-sub">拉取、构建与管理本地镜像</div></div>
      <div class="page-actions">
        <button class="btn" @click="importImage" :disabled="importing"><AppIcon name="download" :size="13" /> 导入</button>
        <button class="btn" @click="openBuild" :disabled="busy"><AppIcon name="box" :size="13" /> 构建</button>
        <button class="btn" @click="checkAllUpdates" :disabled="checkingAll || loading || !images.length">
          <span v-if="checkingAll" class="spinner" /> <AppIcon v-else name="refresh" :size="13" />
          {{ checkingAll ? `检查中 ${checkProgress.done}/${checkProgress.total}` : '检查更新' }}
        </button>
        <button class="btn" @click="load" :disabled="loading"><AppIcon name="refresh" :size="13" /> 刷新</button>
      </div>
    </div>

    <div v-if="store.prefixTemplate && store.prefixTemplate !== '{image}'" class="badge badge-info" style="align-self:flex-start">
      镜像前缀代理已启用：<code class="mono">{{ store.prefixTemplate }}</code>
    </div>

    <!-- 拉取区 -->
    <div class="panel">
      <div class="panel-head">
        <AppIcon name="download" :size="15" />
        <h3>拉取镜像</h3>
        <div class="spacer" />
        <span class="small muted">支持 nginx:latest、ghcr.io 等完整地址</span>
      </div>
      <div class="panel-body">
        <div class="row" style="flex-wrap:wrap">
          <input v-model="pullName" class="input mono" style="max-width:420px" placeholder="nginx:latest" @keyup.enter="pull" @blur="preview" />
          <button class="btn btn-primary" @click="pull" :disabled="pulling || !pullName.trim()">
            <AppIcon name="download" :size="13" /> 拉取
          </button>
          <span v-if="previewName && previewName !== pullName" class="small muted">实际: <code class="mono">{{ previewName }}</code></span>
        </div>
        <div v-if="pulling" class="row muted" style="margin-top:10px"><span class="spinner"/> 拉取中…</div>
        <div v-if="pullLog.length" class="log-viewer" style="margin-top:12px; max-height:200px">{{ pullLog.join('\n') }}</div>
        <div class="small muted" style="margin-top:10px">国内拉取困难可在「设置 → 镜像代理」配置加速前缀或 registry-mirrors</div>
      </div>
    </div>

    <div v-if="error" class="error-panel">{{ error }} <button class="btn btn-sm" @click="load">重试</button></div>

    <div class="toolbar">
      <div class="search-box">
        <AppIcon name="search" :size="14" />
        <input v-model="query" class="input" style="width:260px" placeholder="搜索镜像名称 / ID" />
      </div>
      <div class="spacer"/>
      <span class="small muted">共 {{ filtered.length }} 个镜像</span>
    </div>

    <div v-if="loading" class="row muted" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <div v-else-if="!store.apiOnline" class="empty">
      <div class="empty-icon"><AppIcon name="images" :size="24" /></div>
      <div class="empty-title">引擎未连接</div>
      <div class="empty-desc">请先在「系统」页启动 Docker 引擎</div>
    </div>
    <div v-else-if="images.length === 0" class="empty">
      <div class="empty-icon"><AppIcon name="images" :size="24" /></div>
      <div class="empty-title">暂无本地镜像</div>
      <div class="empty-desc">在上方输入镜像名拉取，或到应用商店部署</div>
    </div>
    <div v-else-if="filtered.length === 0" class="empty">
      <div class="empty-icon"><AppIcon name="search" :size="24" /></div>
      <div class="empty-title">没有匹配的镜像</div>
    </div>
    <div v-else class="table-wrap">
      <table class="table">
        <thead><tr><th>Repository:Tag</th><th>Image ID</th><th>大小</th><th>创建时间</th><th>容器</th><th>操作</th></tr></thead>
        <tbody>
          <tr v-for="i in filtered" :key="i.id">
            <td>
              <strong>{{ i.name }}</strong>
              <div v-if="updateState[i.id]" style="margin-top:3px">
                <span
                  class="badge small"
                  :class="updateBadge(updateState[i.id]).cls"
                  :title="updateBadge(updateState[i.id]).title"
                >{{ updateBadge(updateState[i.id]).text }}</span>
              </div>
            </td>
            <td class="mono small">{{ i.id }}</td>
            <td class="small">{{ i.size_text }}</td>
            <td class="small muted">{{ new Date(i.created*1000).toLocaleDateString() }}</td>
            <td>{{ i.containers }}</td>
            <td>
              <div class="row" style="gap:6px">
                <button class="btn btn-sm btn-primary" @click="runTarget=i"><AppIcon name="play" :size="12" /> 运行</button>
                <button v-if="updateState[i.id]?.hasUpdate" class="btn btn-sm btn-primary" @click="updateImage(i)" :disabled="updating[i.id]">
                  <span v-if="updating[i.id]" class="spinner" /> <AppIcon v-else name="download" :size="12" />
                  {{ updateState[i.id]?.newerTag ? `升级 ${updateState[i.id].newerTag}` : '更新' }}
                </button>
                <button v-else class="btn btn-sm" @click="checkUpdate(i)" :disabled="updateState[i.id]?.status === 'checking'">
                  <AppIcon name="search" :size="12" /> 检查
                </button>
                <button class="btn btn-sm" @click="showDetail(i)"><AppIcon name="file" :size="12" /> 详情</button>
                <button class="btn btn-sm" @click="openScan(i)" :disabled="scanBusy"><AppIcon name="search" :size="12" /> 扫描</button>
                <button class="btn btn-sm" @click="openPush(i)"><AppIcon name="export" :size="12" /> 推送</button>
                <button class="btn btn-sm" @click="exportImage(i)" :disabled="busy"><AppIcon name="export" :size="12" /> 导出</button>
                <button class="btn btn-sm btn-danger" @click="removeTarget=i"><AppIcon name="trash" :size="12" /> 删除</button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <RunContainerDialog
      :open="!!runTarget"
      :image="runTarget?.name || ''"
      @close="runTarget = null"
      @done="onRunDone"
    />

    <!-- 镜像详情弹窗 -->
    <div v-if="detailOpen" class="overlay" @click.self="detailOpen=false">
      <div class="modal" style="width:min(760px,94vw); max-height:90vh; overflow-y:auto">
        <div class="row">
          <h3>镜像详情</h3>
          <div class="spacer" />
          <button class="btn btn-sm" @click="detailOpen=false">关闭</button>
        </div>
        <div v-if="detailLoading" class="row" style="margin:20px 0"><span class="spinner"/> 加载详情...</div>
        <div v-else-if="detailErr" class="error-panel" style="margin-top:12px">{{ detailErr }}</div>
        <template v-else-if="detail">
          <div class="img-info-grid">
            <div class="info-item"><span class="info-label">镜像 ID</span><span class="mono">{{ detail.id.replace('sha256:', '').slice(0, 25) }}</span></div>
            <div class="info-item"><span class="info-label">标签</span><span class="mono small">{{ detail.tags.join(', ') || '(无标签)' }}</span></div>
            <div class="info-item"><span class="info-label">大小</span><span>{{ fmtSize(detail.size) }}</span></div>
            <div class="info-item"><span class="info-label">构建时间</span><span>{{ fmtTime(detail.created) }}</span></div>
            <div class="info-item"><span class="info-label">架构 / 系统</span><span class="mono">{{ detail.architecture }} / {{ detail.os }}</span></div>
            <div class="info-item"><span class="info-label">工作目录</span><span class="mono">{{ detail.working_dir || '—' }}</span></div>
          </div>

          <div class="img-section">默认启动命令 (Cmd)</div>
          <pre class="log-viewer" style="max-height:80px">{{ detail.cmd.join(' ') || '(无)' }}</pre>

          <div class="img-section">入口点 (Entrypoint)</div>
          <pre class="log-viewer" style="max-height:80px">{{ detail.entrypoint.join(' ') || '(无)' }}</pre>

          <div class="img-section">暴露端口</div>
          <div v-if="detail.exposed_ports.length" class="row" style="gap:8px; flex-wrap:wrap">
            <span v-for="p in detail.exposed_ports" :key="p" class="badge badge-info mono">{{ p }}</span>
          </div>
          <div v-else class="small muted">无</div>

          <div class="img-section">数据卷</div>
          <div v-if="detail.volumes.length" class="row" style="gap:8px; flex-wrap:wrap">
            <span v-for="v in detail.volumes" :key="v" class="badge badge-info mono">{{ v }}</span>
          </div>
          <div v-else class="small muted">无</div>

          <div class="img-section">环境变量 ({{ detail.env.length }})</div>
          <pre class="log-viewer" style="max-height:120px">{{ detail.env.join('\n') || '(无)' }}</pre>

          <div class="img-section">运行参考命令</div>
          <pre class="run-cmd mono">{{ detailRunCmd }}</pre>
          <div class="small muted" style="margin-top:6px">
            「运行」按钮可图形化配置端口 / 环境变量 / 挂载 / 重启策略 / 特权模式 / 显卡等，并实时预览等价命令
          </div>
        </template>
      </div>
    </div>

    <!-- 推送镜像弹窗 -->
    <div v-if="pushOpen" class="overlay" @click.self="pushOpen=false">
      <div class="modal" style="width:min(480px,92vw)">
        <h3>打标签并推送镜像</h3>
        <div class="small muted" style="margin-top:-6px; margin-bottom:14px">先给「{{ pushSource }}」打新标签，再推送到目标 registry</div>
        <div class="field">
          <label>目标仓库（含 registry 前缀）</label>
          <input v-model="pushRepo" class="input mono" placeholder="registry.example.com/my/image" />
        </div>
        <div class="field">
          <label>标签</label>
          <input v-model="pushTag" class="input mono" placeholder="latest" />
        </div>
        <div class="row" style="gap:12px">
          <div class="field" style="flex:1">
            <label>用户名（可选）</label>
            <input v-model="pushUser" class="input" autocomplete="off" />
          </div>
          <div class="field" style="flex:1">
            <label>密码 / Token（可选）</label>
            <input v-model="pushPass" class="input" type="password" autocomplete="new-password" />
          </div>
        </div>
        <div v-if="pushErr" class="error-panel" style="margin-top:12px">{{ pushErr }}</div>
        <div class="modal-actions">
          <button class="btn" @click="pushOpen=false">取消</button>
          <button class="btn btn-primary" :disabled="pushBusy || !pushRepo.trim()" @click="doPush">
            <span v-if="pushBusy" class="spinner" /> 打标签并推送
          </button>
        </div>
      </div>
    </div>

    <!-- 构建镜像弹窗 -->
    <div v-if="buildOpen" class="overlay" @click.self="buildOpen=false">
      <div class="modal" style="width:min(500px,92vw)">
        <h3>构建镜像</h3>
        <div class="small muted" style="margin-top:-6px; margin-bottom:14px">构建上下文目录：<code class="mono">{{ buildDir }}</code></div>
        <div class="field">
          <label>Dockerfile 名（相对上下文目录）</label>
          <input v-model="buildDockerfile" class="input mono" placeholder="Dockerfile" />
        </div>
        <div class="field">
          <label>镜像仓库</label>
          <input v-model="buildRepo" class="input mono" placeholder="my-app 或 registry.example.com/my/app" />
        </div>
        <div class="field">
          <label>标签</label>
          <input v-model="buildTag" class="input mono" placeholder="latest" @keyup.enter="doBuild" />
        </div>
        <div v-if="buildErr" class="error-panel" style="margin-top:12px">{{ buildErr }}</div>
        <div class="modal-actions">
          <button class="btn" @click="buildOpen=false">取消</button>
          <button class="btn btn-primary" :disabled="buildBusy || !buildRepo.trim()" @click="doBuild">
            <span v-if="buildBusy" class="spinner" /> 开始构建
          </button>
        </div>
      </div>
    </div>

    <!-- Trivy 漏洞扫描弹窗 -->
    <div v-if="scanOpen" class="overlay" @click.self="scanOpen=false">
      <div class="modal" style="width:min(820px,94vw); max-height:90vh; overflow-y:auto">
        <div class="row">
          <h3>漏洞扫描（Trivy）</h3>
          <div class="spacer" />
          <button class="btn btn-sm" @click="scanOpen=false">关闭</button>
        </div>
        <div class="small muted mono" style="margin-top:-6px">{{ scanTarget }}</div>

        <div v-if="scanBusy" class="card" style="margin-top:14px">
          <div class="row muted"><span class="spinner" /> 扫描中…首次扫描需拉取 trivy 镜像并下载漏洞库，可能耗时数分钟</div>
        </div>
        <div v-else-if="scanErr" class="error-panel" style="margin-top:14px">{{ scanErr }}</div>
        <template v-else-if="scanResult">
          <div class="row" style="gap:8px; margin-top:14px; flex-wrap:wrap">
            <span class="badge" :class="scanResult.total ? 'badge-warn' : 'badge-ok'">
              {{ scanResult.total ? `共 ${scanResult.total} 个漏洞` : '未发现已知漏洞' }}
            </span>
            <span v-for="[sev, n] in scanCounts" :key="sev" class="badge small" :class="SEV_BADGE[sev] || ''">
              {{ sev }}: {{ n }}
            </span>
          </div>
          <div v-if="scanResult.vulns.length" class="table-wrap" style="margin-top:12px; max-height:46vh">
            <table class="table">
              <thead><tr><th>漏洞 ID</th><th>级别</th><th>软件包</th><th>当前 → 修复</th><th>说明</th></tr></thead>
              <tbody>
                <tr v-for="v in scanResult.vulns" :key="v.VulnerabilityID + v.PkgName">
                  <td class="mono small">{{ v.VulnerabilityID }}</td>
                  <td><span class="badge small" :class="SEV_BADGE[v.Severity] || ''">{{ v.Severity }}</span></td>
                  <td class="mono small">{{ v.PkgName }}</td>
                  <td class="mono small">{{ v.InstalledVersion }} → {{ v.FixedVersion || '—' }}</td>
                  <td class="small muted">{{ v.Title || '' }}</td>
                </tr>
              </tbody>
            </table>
          </div>
          <div class="small muted" style="margin-top:8px">明细最多显示 200 条；修复建议：拉取更新后的镜像并重建容器（镜像行的「更新」按钮）</div>
        </template>
      </div>
    </div>

    <ConfirmDialog
      :open="!!removeTarget"
      title="确认删除镜像"
      :message="`即将删除镜像「${removeTarget?.name}」(${removeTarget?.id})。\n如被容器使用，请先停止并删除相关容器。此操作不可撤销。`"
      confirm-text="确认删除" danger
      @confirm="doRemove" @cancel="removeTarget=null"
    />
  </div>
</template>

<style scoped>
.img-info-grid { display: grid; grid-template-columns: 1fr 1fr; gap: 10px 24px; margin-top: 8px; }
.info-item { display: flex; flex-direction: column; gap: 2px; min-width: 0; }
.info-label { font-size: 11px; color: var(--text-2); opacity: .75; }
.img-section {
  display: flex; align-items: center;
  font-size: 12px; font-weight: 600; color: var(--text-2);
  margin: 16px 0 8px; padding-bottom: 6px;
  border-bottom: 1px solid var(--border);
}
.run-cmd {
  background: var(--bg-2, rgba(127,127,127,.08));
  border: 1px solid var(--border);
  border-radius: 6px;
  padding: 10px 12px;
  font-size: 12px;
  line-height: 1.6;
  white-space: pre-wrap;
  word-break: break-all;
  margin: 0;
}
</style>
