<script setup lang="ts">
import { ref, onMounted, computed, watch } from 'vue'
import { useRouter } from 'vue-router'
import { useAppStore } from '@/stores/app'
import { call, tryCall, errorText } from '@/services/tauri'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import type { EngineInfo, Container, ImageInfo } from '@/types'

const router = useRouter()
const store = useAppStore()
const info = ref<EngineInfo | null>(null)
const containers = ref<Container[]>([])
const images = ref<ImageInfo[]>([])
const networks = ref<unknown[]>([])
const volumes = ref<unknown[]>([])
const loadingStats = ref(false)

// 磁盘占用（system df）与一键清理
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
    pruneNotice.value = `✓ 已清理 ${r.deleted} 个${pruneOptions.find(o => o.kind === kind)?.label || '资源'}，释放 ${fmtSize(r.reclaimed)}`
    await load()
  } catch (e) { pruneErr.value = errorText(e) }
  finally { pruneBusy.value = '' }
}

// 引擎上线后自动补拉数据（挂载时可能还没连上，之后要靠监听恢复，否则详情永远是空的）
watch(() => store.apiOnline, (online) => { if (online) load() })
// 体检刷新后若详情仍为空（上次请求撞在引擎启动过程中），再补一次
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
</script>

<template>
  <div>
    <div class="page-title">总览</div>
    <div class="page-sub">WSL2 与 Docker Engine 的实时状态</div>

    <div v-if="store.loading" class="row" style="margin:16px 0"><span class="spinner" /> 检测中...</div>
    <div v-else-if="store.lastError" class="error-panel" style="margin-top:16px">{{ store.lastError }}</div>

    <!-- Engine 状态横幅 -->
    <div class="hero-card" style="margin-top:20px">
      <div class="row">
        <span :class="['hero-dot', store.apiOnline ? 'ok' : 'off']" />
        <div>
          <div class="hero-title">{{ store.apiOnline ? 'Docker Engine 运行正常' : 'Docker Engine 未连接' }}</div>
          <div class="hero-sub">
            {{ store.apiOnline
              ? `发行版 ${store.distro} · Engine ${info?.server_version || '—'} · API ${info?.api_version || '—'}`
              : '前往「系统」或「设置」启动引擎并检查连接' }}
          </div>
        </div>
        <div class="spacer" />
        <button class="btn btn-sm" @click="load" :disabled="loadingStats">
          <span v-if="loadingStats" class="spinner" />
          <span v-else>🔄</span> 刷新数据
        </button>
        <button v-if="!store.apiOnline" class="btn btn-primary btn-sm" @click="router.push('/settings')">前往设置</button>
      </div>
    </div>

    <!-- 资源概览 -->
    <div class="grid-4" style="margin-top:16px">
      <div class="card stat-card">
        <div class="stat-icon i-green">▶</div>
        <div class="stat-body">
          <div class="stat-num">{{ runningCount }}</div>
          <div class="stat-cap">运行中容器</div>
        </div>
      </div>
      <div class="card stat-card">
        <div class="stat-icon i-amber">⏸</div>
        <div class="stat-body">
          <div class="stat-num">{{ stoppedCount }}</div>
          <div class="stat-cap">已停止容器</div>
        </div>
      </div>
      <div class="card stat-card">
        <div class="stat-icon i-blue">▤</div>
        <div class="stat-body">
          <div class="stat-num">{{ images.length }}</div>
          <div class="stat-cap">镜像</div>
        </div>
      </div>
      <div class="card stat-card">
        <div class="stat-icon i-violet">◎</div>
        <div class="stat-body">
          <div class="stat-num">{{ networks.length }}<span class="muted" style="font-size:15px;font-weight:600"> / {{ volumes.length }}</span></div>
          <div class="stat-cap">网络 / 数据卷</div>
        </div>
      </div>
    </div>

    <!-- 磁盘占用与一键清理 -->
    <div class="card" style="margin-top:16px">
      <div class="row" style="margin-bottom:14px">
        <div class="card-title" style="margin-bottom:0">磁盘占用</div>
        <div class="spacer" />
        <span v-if="df" class="small muted">共占用 {{ fmtSize(df.images_size + df.volumes_size) }}</span>
      </div>
      <div v-if="df" class="grid-2">
        <div class="row" style="flex-wrap:wrap; gap:10px">
          <div class="kv-row" style="min-width:220px"><span class="kv-key">镜像</span><span class="kv-val mono">{{ df.images }} 个 · {{ fmtSize(df.images_size) }}</span></div>
          <div class="kv-row" style="min-width:220px"><span class="kv-key">数据卷</span><span class="kv-val mono">{{ df.volumes }} 个 · {{ fmtSize(df.volumes_size) }}</span></div>
          <div class="kv-row" style="min-width:220px"><span class="kv-key">容器</span><span class="kv-val mono">{{ df.active_containers }} 运行 / {{ df.containers }} 总计</span></div>
        </div>
        <div class="row" style="flex-wrap:wrap; gap:8px; align-items:flex-start">
          <button
            v-for="o in pruneOptions" :key="o.kind"
            class="btn btn-sm" :disabled="pruneBusy === o.kind"
            @click="pruneTarget = o"
          >
            <span v-if="pruneBusy === o.kind" class="spinner" /> 🧹 清理{{ o.label }}
          </button>
        </div>
      </div>
      <div v-else class="muted small">引擎离线，暂无磁盘数据</div>
      <div v-if="pruneNotice" class="badge badge-ok" style="margin-top:12px">{{ pruneNotice }}</div>
      <div v-if="pruneErr" class="error-panel" style="margin-top:12px">{{ pruneErr }}</div>
    </div>

    <!-- 环境体检 -->
    <div class="card" style="margin-top:16px">
      <div class="row" style="margin-bottom:14px">
        <div class="card-title" style="margin-bottom:0">环境体检</div>
        <div class="spacer" />
        <span class="small muted">共 6 项</span>
      </div>
      <div v-if="store.health" class="check-grid">
        <div v-for="item in [
          { label: 'WSL 发行版', ok: store.health.distro_installed },
          { label: 'Docker 已安装', ok: store.health.docker_installed },
          { label: '引擎运行中', ok: store.health.engine_running },
          { label: 'docker 组权限', ok: store.health.user_in_group },
          { label: 'TCP 端点就绪', ok: store.health.tcp_ready },
          { label: 'API 可连接', ok: store.health.api_online },
        ]" :key="item.label" class="check-item">
          <span :class="['check-mark', item.ok ? 'ok' : 'no']">{{ item.ok ? '✓' : '✗' }}</span>
          <span>{{ item.label }}</span>
        </div>
      </div>
      <div v-else class="muted small">正在检测...</div>
    </div>

    <!-- Engine 详情 -->
    <div class="grid-2" style="margin-top:16px">
      <div class="card">
        <div class="card-title">Engine 详情</div>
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
        <div v-else class="muted small">引擎离线，暂无数据</div>
      </div>
      <div class="card">
        <div class="card-title">网络与存储卷</div>
        <div class="small">
          <div class="muted" style="font-size:11px;text-transform:uppercase;letter-spacing:.06em;margin-bottom:6px">网络</div>
          <div v-for="(n, i) in (networks as any[])" :key="i" class="kv-row" style="padding:6px 0">
            <span>{{ n.name }}</span>
            <span class="kv-val muted mono">{{ n.driver }}</span>
          </div>
          <div v-if="!networks.length" class="muted small">（无）</div>
          <div class="muted" style="font-size:11px;text-transform:uppercase;letter-spacing:.06em;margin:14px 0 6px">存储卷</div>
          <div v-for="(v, i) in (volumes as any[])" :key="i" class="kv-row" style="padding:6px 0">
            <span>{{ v.name }}</span>
          </div>
          <div v-if="!volumes.length" class="muted small">（无）</div>
        </div>
      </div>
    </div>

    <!-- 清理确认 -->
    <ConfirmDialog
      :open="!!pruneTarget"
      title="⚠ 确认清理"
      :message="pruneTarget?.warn || ''"
      confirm-text="确认清理"
      danger
      @confirm="doPrune"
      @cancel="pruneTarget=null"
    />
  </div>
</template>
