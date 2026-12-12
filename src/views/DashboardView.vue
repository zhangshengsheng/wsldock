<script setup lang="ts">
import { ref, onMounted, computed, watch } from 'vue'
import { useRouter } from 'vue-router'
import { useAppStore } from '@/stores/app'
import { call, tryCall, errorText } from '@/services/tauri'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import type { EngineInfo, Container, ImageInfo } from '@/types'

const router = useRouter()
const store = useAppStore()
const info = ref<EngineInfo | null>(null)
const containers = ref<Container[]>([])
const images = ref<ImageInfo[]>([])
const networks = ref<unknown[]>([])
const volumes = ref<unknown[]>([])
const loadingStats = ref(false)

interface DfSummary {
  images: number; images_size: number
  containers: number
  volumes: number; volumes_size: number
  active_containers: number
}
const df = ref<DfSummary | null>(null)
const pruneBusy = ref('')
const pruneErr = ref('')
const pruneTarget = ref<{ kind: string; label: string; warn: string } | null>(null)
const pruneNotice = ref('')

const runningCount = computed(() => containers.value.filter(c => c.state === 'running').length)
const stoppedCount = computed(() => containers.value.filter(c => c.state !== 'running').length)

async function load() {
  loadingStats.value = true
  if (store.apiOnline) {
    info.value = await tryCall<EngineInfo>('docker_get_info')
    containers.value = await tryCall<Container[]>('docker_list_containers', { all: true }) || []
    images.value = await tryCall<ImageInfo[]>('docker_list_images') || []
    networks.value = await tryCall<unknown[]>('docker_list_networks') || []
    volumes.value = await tryCall<unknown[]>('docker_list_volumes') || []
    df.value = await tryCall<DfSummary>('docker_system_df')
  }
  loadingStats.value = false
}

const pruneOptions = [
  { kind: 'images', label: '未使用镜像', warn: '删除所有未被任何容器引用的镜像（含悬空镜像）。已停止容器引用的镜像不受影响。' },
  { kind: 'containers', label: '已停止容器', warn: '删除所有已停止的容器，容器内未保存到镜像/卷的数据将丢失。' },
  { kind: 'volumes', label: '未使用数据卷', warn: '删除所有未被任何容器引用的数据卷，卷内数据将永久丢失！请务必确认。' },
  { kind: 'networks', label: '未使用网络', warn: '删除所有未被任何容器使用的自定义网络（内置 bridge/host/none 不受影响）。' },
]

async function doPrune() {
  if (!pruneTarget.value || pruneBusy.value) return
  const kind = pruneTarget.value.kind
  pruneBusy.value = kind; pruneErr.value = ''; pruneTarget.value = null
  try {
    const r = await call<{ deleted: number; reclaimed: number }>('docker_prune', { kind })
    pruneNotice.value = `已清理 ${r.deleted} 个${pruneOptions.find(o => o.kind === kind)?.label || '资源'}，释放 ${fmtSize(r.reclaimed)}`
    await load()
  } catch (e) { pruneErr.value = errorText(e) }
  finally { pruneBusy.value = '' }
}

watch(() => store.apiOnline, (online) => { if (online) load() })
watch(() => store.health, () => { if (store.apiOnline && !info.value) load() })
onMounted(async () => {
  if (store.apiOnline) await load()
})

function fmtSize(n: number) {
  if (!n) return '0 B'
  const u = ['B','KB','MB','GB','TB']
  let s = n, i = 0
  while (s >= 1024 && i < u.length - 1) { s /= 1024; i++ }
  return `${s.toFixed(1)} ${u[i]}`
}

const checks = computed(() => {
  const h = store.health
  if (!h) return []
  return [
    { label: 'WSL 发行版', ok: h.distro_installed },
    { label: 'Docker 已安装', ok: h.docker_installed },
    { label: '引擎运行中', ok: h.engine_running },
    { label: 'docker 组权限', ok: h.user_in_group },
    { label: 'TCP 端点就绪', ok: h.tcp_ready },
    { label: 'API 可连接', ok: h.api_online },
  ]
})
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div>
        <div class="page-title">总览</div>
        <div class="page-sub">WSL2 与 Docker Engine 的实时状态</div>
      </div>
      <div class="page-actions">
        <button class="btn" :disabled="loadingStats" @click="load">
          <span v-if="loadingStats" class="spinner" />
          <AppIcon v-else name="refresh" :size="14" /> 刷新数据
        </button>
      </div>
    </div>

    <div v-if="store.loading" class="row muted" style="padding:4px 0"><span class="spinner" /> 正在检测环境…</div>
    <div v-else-if="store.lastError" class="error-panel">{{ store.lastError }}</div>

    <!-- 引擎状态横幅 -->
    <div class="hero-card">
      <span :class="['hero-dot', store.apiOnline ? 'ok' : 'off']" />
      <div style="min-width:0">
        <div class="hero-title">{{ store.apiOnline ? 'Docker Engine 运行正常' : 'Docker Engine 未连接' }}</div>
        <div class="hero-sub">
          {{ store.apiOnline
            ? `${store.distro} · Engine ${info?.server_version || '—'} · API ${info?.api_version || '—'}`
            : '前往「系统」启动引擎，或在「设置」中检查连接方式' }}
        </div>
      </div>
      <div class="spacer" />
      <div class="row" style="gap:6px">
        <span class="tag mono">{{ store.health?.docker_version || 'docker —' }}</span>
        <button v-if="!store.apiOnline" class="btn btn-primary btn-sm" @click="router.push({ name: 'system' })">
          前往系统页
        </button>
      </div>
    </div>

    <!-- 资源概览 -->
    <div class="stats">
      <div class="card stat-card">
        <div class="stat-icon i-green"><AppIcon name="play" :size="17" /></div>
        <div class="stat-body">
          <div class="stat-num">{{ runningCount }}</div>
          <div class="stat-cap">运行中容器</div>
        </div>
      </div>
      <div class="card stat-card">
        <div class="stat-icon i-amber"><AppIcon name="pause" :size="17" /></div>
        <div class="stat-body">
          <div class="stat-num">{{ stoppedCount }}</div>
          <div class="stat-cap">已停止容器</div>
        </div>
      </div>
      <div class="card stat-card">
        <div class="stat-icon i-blue"><AppIcon name="images" :size="17" /></div>
        <div class="stat-body">
          <div class="stat-num">{{ images.length }}</div>
          <div class="stat-cap">本地镜像</div>
        </div>
      </div>
      <div class="card stat-card">
        <div class="stat-icon i-violet"><AppIcon name="networks" :size="17" /></div>
        <div class="stat-body">
          <div class="stat-num">{{ networks.length }}<span class="muted" style="font-size:14px"> / {{ volumes.length }}</span></div>
          <div class="stat-cap">网络 / 数据卷</div>
        </div>
      </div>
    </div>

    <div class="grid-2">
      <!-- 磁盘占用 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="volumes" :size="15" />
          <h3>磁盘占用</h3>
          <div class="spacer" />
          <span v-if="df" class="small muted mono">共 {{ fmtSize(df.images_size + df.volumes_size) }}</span>
        </div>
        <div class="panel-body">
          <div v-if="df" class="row" style="flex-wrap:wrap; gap:18px">
            <div class="kv-row" style="min-width:150px; flex:1">
              <span class="kv-key">镜像</span>
              <span class="kv-val mono">{{ df.images }} 个 · {{ fmtSize(df.images_size) }}</span>
            </div>
            <div class="kv-row" style="min-width:150px; flex:1">
              <span class="kv-key">数据卷</span>
              <span class="kv-val mono">{{ df.volumes }} 个 · {{ fmtSize(df.volumes_size) }}</span>
            </div>
            <div class="kv-row" style="min-width:150px; flex:1">
              <span class="kv-key">容器</span>
              <span class="kv-val mono">{{ df.active_containers }} 运行 / {{ df.containers }} 总计</span>
            </div>
          </div>
          <div v-else class="empty" style="padding:26px">
            <div class="empty-desc">引擎离线，暂无磁盘数据</div>
          </div>

          <div class="section-title" style="margin:16px 0 8px">一键清理</div>
          <div class="row" style="flex-wrap:wrap; gap:6px">
            <button
              v-for="o in pruneOptions" :key="o.kind"
              class="btn btn-sm" :disabled="pruneBusy === o.kind"
              @click="pruneTarget = o"
            >
              <span v-if="pruneBusy === o.kind" class="spinner" />
              <AppIcon v-else name="broom" :size="13" />
              {{ o.label }}
            </button>
          </div>
          <div v-if="pruneNotice" class="badge badge-ok" style="margin-top:12px">{{ pruneNotice }}</div>
          <div v-if="pruneErr" class="error-panel" style="margin-top:12px">{{ pruneErr }}</div>
        </div>
      </div>

      <!-- 环境体检 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="system" :size="15" />
          <h3>环境体检</h3>
          <div class="spacer" />
          <span class="small muted">{{ checks.filter(c => c.ok).length }}/{{ checks.length }} 项通过</span>
        </div>
        <div class="panel-body">
          <div v-if="checks.length" class="check-grid">
            <div v-for="item in checks" :key="item.label" class="check-item">
              <span :class="['check-mark', item.ok ? 'ok' : 'no']">{{ item.ok ? '✓' : '✗' }}</span>
              <span class="truncate">{{ item.label }}</span>
            </div>
          </div>
          <div v-else class="empty" style="padding:26px"><div class="empty-desc">正在检测…</div></div>
        </div>
      </div>
    </div>

    <div class="grid-2">
      <!-- Engine 详情 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="containers" :size="15" />
          <h3>Engine 详情</h3>
        </div>
        <div class="panel-body">
          <div v-if="info">
            <div v-for="row in [
              ['Server 版本', info.server_version], ['API 版本', info.api_version],
              ['操作系统', info.operating_system], ['内核版本', info.kernel_version],
              ['CPU', `${info.ncpu} 核`], ['内存', fmtSize(info.mem_total)],
              ['存储驱动', info.driver],
            ]" :key="row[0]" class="kv-row">
              <span class="kv-key">{{ row[0] }}</span>
              <span class="kv-val mono">{{ row[1] }}</span>
            </div>
          </div>
          <div v-else class="empty" style="padding:26px"><div class="empty-desc">引擎离线，暂无数据</div></div>
        </div>
      </div>

      <!-- 网络与存储 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="networks" :size="15" />
          <h3>网络与数据卷</h3>
          <div class="spacer" />
          <button class="btn btn-sm btn-ghost" @click="router.push({ name: 'resources' })">管理</button>
        </div>
        <div class="panel-body" style="display:flex; flex-direction:column; gap:16px">
          <div>
            <div class="section-title" style="margin-bottom:6px">网络（{{ networks.length }}）</div>
            <div v-for="(n, i) in (networks as any[]).slice(0, 5)" :key="i" class="kv-row" style="padding:5px 0">
              <span class="truncate">{{ n.name }}</span>
              <span class="kv-val muted mono small">{{ n.driver }}</span>
            </div>
            <div v-if="!networks.length" class="small muted">暂无网络</div>
          </div>
          <div>
            <div class="section-title" style="margin-bottom:6px">数据卷（{{ volumes.length }}）</div>
            <div v-for="(v, i) in (volumes as any[]).slice(0, 5)" :key="i" class="kv-row" style="padding:5px 0">
              <span class="truncate">{{ v.name }}</span>
              <span class="kv-val muted mono small">{{ v.driver }}</span>
            </div>
            <div v-if="!volumes.length" class="small muted">暂无数据卷</div>
          </div>
        </div>
      </div>
    </div>

    <ConfirmDialog
      :open="!!pruneTarget"
      title="确认清理资源"
      :message="pruneTarget?.warn || ''"
      confirm-text="确认清理"
      danger
      @confirm="doPrune"
      @cancel="pruneTarget=null"
    />
  </div>
</template>
