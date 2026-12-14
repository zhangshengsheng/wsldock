<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import { call, tryCall } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import VersionCard from '@/components/VersionCard.vue'
import MigrationView from '@/views/MigrationView.vue'
import type { Distro } from '@/types'

const route = useRoute()
const router = useRouter()
const tab = ref(route.query.tab === 'migration' ? 'migration' : 'overview')
watch(() => route.query.tab, (v) => { tab.value = v === 'migration' ? 'migration' : 'overview' })
function setTab(t: 'overview' | 'migration') {
  tab.value = t
  router.replace({ name: 'system', query: { tab: t } })
}

const store = useAppStore()
const distros = ref<Distro[]>([])
const wslStatus = ref<any>(null)
const diag = ref<any>(null)
const busy = ref(false)
// 日志持久化在全局 store：切换页面不会丢失
const log = computed({
  get: () => store.opLog,
  set: (v: string) => { store.opLog = v },
})
const confirmEngine = ref('')
const confirmReinstall = ref(false)
const reinstallTarget = ref('')

async function load() {
  busy.value = true
  try {
    distros.value = await call<Distro[]>('wsl_list_distros')
    wslStatus.value = await call<any>('wsl_get_status')
    await store.refreshHealth()
  } catch (e) { log.value = (e as Error).message }
  finally { busy.value = false }
}

async function engine(action: string) {
  confirmEngine.value = ''
  log.value = `▶ ${action} 引擎...`
  try {
    const r = await call<any>('engine_control', { action })
    log.value += `\n${r.output}`
    await store.refreshHealth()
  } catch (e) { log.value += `\n✗ ${(e as Error).message}` }
}

// ==================== Docker Desktop 引擎连接 ====================
const ddDetecting = ref(false)
const dd = ref<any>(null)
const connecting = ref(false)

async function detectDockerDesktop() {
  ddDetecting.value = true
  try { dd.value = await call<any>('docker_desktop_detect') }
  catch (e) { store.toast((e as Error).message, 'err') }
  finally { ddDetecting.value = false }
}

const ddRunning = computed(() => dd.value && (dd.value.pipe_exists || dd.value.dd_process))
const ddTcpOpen = computed(() => dd.value?.tcp_reachable)
const connectedToDD = computed(() => dd.value?.current_endpoint && dd.value.current_endpoint !== 'http://127.0.0.1:2375')

async function connectEndpoint(endpoint: string) {
  connecting.value = true
  try {
    const r = await call<any>('engine_set_endpoint', { endpoint })
    store.toast(`已连接引擎 ${r.version}（${endpoint}）`)
    dd.value = await call<any>('docker_desktop_detect')
    await store.refreshHealth()
  } catch (e) {
    store.toast((e as Error).message, 'err')
  } finally { connecting.value = false }
}

async function doDiagnostics() {
  busy.value = true
  try { diag.value = await call<any>('diagnostics_run') }
  catch (e) { log.value = (e as Error).message }
  finally { busy.value = false }
}

async function copyDiag() {
  if (diag.value) await navigator.clipboard.writeText(JSON.stringify(diag.value, null, 2))
}

async function selectDistro(name: string) {
  await store.setDistro(name)
  await load()
}

async function doReinstall() {
  confirmReinstall.value = false
  log.value = `▶ 重新安装 WSL 发行版 ${reinstallTarget.value}...`
  const taskId = store.addTask(`重装 WSL 发行版 ${reinstallTarget.value}`)
  try {
    const r = await call<any>('wsl_reinstall', { distro: reinstallTarget.value, location: null, taskId })
    log.value += `\n${r.output}`
    await load()
  } catch (e) { log.value += `\n✗ ${(e as Error).message}` }
}

onMounted(load)
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div><div class="page-title">系统与诊断</div><div class="page-sub">WSL 发行版、Docker Engine 与数据迁移</div></div>
      <div class="page-actions">
        <div class="seg">
          <button class="seg-item" :class="{ active: tab === 'overview' }" @click="setTab('overview')">
            <AppIcon name="system" :size="13" /> 环境与引擎
          </button>
          <button class="seg-item" :class="{ active: tab === 'migration' }" @click="setTab('migration')">
            <AppIcon name="migration" :size="13" /> 迁移与重装
          </button>
        </div>
        <button v-if="tab === 'overview'" class="btn" @click="load" :disabled="busy">
          <span v-if="busy" class="spinner" />
          <AppIcon v-else name="refresh" :size="14" /> 刷新
        </button>
      </div>
    </div>

    <MigrationView v-if="tab === 'migration'" />

    <template v-else>

    <div class="grid-2" style="margin-top:0">
      <!-- WSL 状态 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="workspace" :size="15" />
          <h3>WSL 环境</h3>
          <div class="spacer" />
          <span :class="['badge', wslStatus?.installed ? 'badge-ok' : 'badge-err']">{{ wslStatus?.installed ? '已安装' : '未安装' }}</span>
        </div>
        <div class="panel-body">
          <div v-if="wslStatus?.version" class="small mono muted" style="white-space:pre-wrap; margin-bottom:8px">{{ wslStatus.version }}</div>
          <div v-if="wslStatus?.install_path" class="small mono muted" style="margin-bottom:8px">安装路径: {{ wslStatus.install_path }}</div>
          <div class="section-title" style="margin-bottom:4px">已安装发行版</div>
          <div v-for="d in distros" :key="d.name" class="row small" style="padding:8px 0; border-top:1px solid var(--border)">
            <span :class="['dot', d.state === 'Running' ? 'dot-ok' : 'dot-idle']" />
            <strong>{{ d.name }}</strong>
            <span v-if="d.is_default" class="badge badge-info">默认</span>
            <div class="spacer"/>
            <span class="muted">{{ d.state }} · WSL{{ d.wsl_version }}</span>
            <button v-if="store.distro !== d.name" class="btn btn-sm" @click="selectDistro(d.name)">设为目标</button>
            <button class="btn btn-sm" @click="reinstallTarget=d.name; confirmReinstall=true">重装</button>
            <div v-if="d.install_path" class="small mono muted" style="flex-basis:100%; font-size:11px; padding-left:19px">{{ d.install_path }}</div>
          </div>
          <div v-if="!distros.length" class="small muted">暂无发行版</div>
          <div class="row" style="margin-top:12px">
            <button class="btn btn-sm" @click="doDiagnostics"><AppIcon name="file" :size="13" /> 生成诊断报告</button>
            <button v-if="diag" class="btn btn-sm" @click="copyDiag"><AppIcon name="copy" :size="13" /> 复制报告</button>
          </div>
        </div>
      </div>

      <!-- 引擎控制 -->
      <div class="panel">
        <div class="panel-head">
          <AppIcon name="containers" :size="15" />
          <h3>Docker Engine</h3>
          <div class="spacer" />
          <span :class="['badge', store.apiOnline ? 'badge-ok' : 'badge-err']">{{ store.engineStatusText }}</span>
        </div>
        <div class="panel-body">
          <div class="kv-row"><span class="kv-key">目标发行版</span><span class="kv-val">{{ store.distro || '未选择' }}</span></div>
          <div class="kv-row">
            <span class="kv-key">API 端点</span>
            <span class="kv-val mono small">{{ dd?.current_endpoint || 'http://127.0.0.1:2375' }}</span>
          </div>
          <div class="kv-row"><span class="kv-key">引擎版本</span><span class="kv-val mono">{{ store.health?.docker_version || '—' }}</span></div>
          <div v-if="connectedToDD" class="badge badge-ok" style="margin-top:8px">已连接 Docker Desktop 引擎</div>
          <div class="row" style="margin-top:14px; flex-wrap:wrap">
            <button class="btn btn-sm" @click="confirmEngine='start'"><AppIcon name="play" :size="13" /> 启动</button>
            <button class="btn btn-sm" @click="confirmEngine='stop'"><AppIcon name="stop" :size="13" /> 停止</button>
            <button class="btn btn-sm" @click="confirmEngine='restart'"><AppIcon name="restart" :size="13" /> 重启</button>
            <button class="btn btn-sm" @click="engine('configure')">配置 TCP 端点</button>
            <button class="btn btn-sm" @click="detectDockerDesktop" :disabled="ddDetecting">
              {{ ddDetecting ? '检测中…' : '检测 Docker Desktop' }}
            </button>
            <button v-if="store.opLog" class="btn btn-sm" @click="store.clearOpLog()">清空日志</button>
          </div>

        <!-- Docker Desktop 引擎连接 -->
        <div v-if="dd" class="panel" style="margin-top:14px; border:1px solid var(--border); border-radius:8px; padding:12px 14px">
          <div class="row" style="flex-wrap:wrap; gap:8px">
            <strong style="font-size:13px">Docker Desktop 引擎</strong>
            <span :class="['badge', ddRunning ? 'badge-ok' : '']">{{ ddRunning ? '检测到 Docker Desktop 在运行' : '未检测到 Docker Desktop' }}</span>
            <span v-if="ddRunning" :class="['badge', ddTcpOpen ? 'badge-ok' : 'badge-warn']">
              {{ ddTcpOpen ? 'TCP 2375 已暴露' : 'TCP 2375 未暴露' }}
            </span>
          </div>

          <div v-if="ddTcpOpen" class="small" style="margin-top:10px; line-height:1.7">
            TCP 端点可达，直接连接即可管理 Docker Desktop 中的容器与镜像：
            <div class="row" style="margin-top:8px; gap:8px; flex-wrap:wrap">
              <button class="btn btn-sm btn-primary" :disabled="connecting" @click="connectEndpoint('http://127.0.0.1:2375')">
                {{ connecting ? '重连中...' : '连接 / 重新检测此端点' }}
              </button>
            </div>
            <div class="small" style="margin-top:6px; opacity:.75">
              两个引擎共用 127.0.0.1:2375：Docker Desktop 运行时此端点归它，退出 Docker Desktop 后自动恢复为 WSL 引擎。连接 Docker Desktop 期间，「启动/停止引擎」等 WSL 操作不适用。
            </div>
          </div>

          <div v-else-if="ddRunning" class="small" style="margin-top:10px; line-height:1.8">
            Docker Desktop 默认不开放 TCP 端点。请在其设置中开启：
            <ol style="margin:6px 0 0 18px">
              <li>打开 Docker Desktop → <strong>Settings</strong></li>
              <li><strong>General</strong> 页 → 勾选 <strong>"Expose daemon on tcp://localhost:2375 without TLS"</strong></li>
              <li>点击 <strong>Apply &amp; restart</strong>，然后回到这里点「检测 Docker Desktop」</li>
            </ol>
          </div>

          <div v-else class="small" style="margin-top:10px">
            未检测到 Docker Desktop。如已安装，请先启动 Docker Desktop，再点「检测」。
          </div>
        </div>
        <div v-if="log" class="log-viewer" style="margin-top:14px; max-height:220px">{{ log }}</div>
        <div v-if="diag" class="log-viewer" style="margin-top:12px; max-height:180px">{{ JSON.stringify(diag, null, 2) }}</div>
      </div>
    </div>
    </div>

    <VersionCard style="margin-top:14px" />

    <ConfirmDialog
      :open="!!confirmEngine"
      title="确认引擎操作"
      :message="`确定要 ${confirmEngine} Docker 引擎吗？\n\n停止/重启会影响该发行版内的所有容器。`"
      :confirm-text="`确认 ${confirmEngine}`"
      @confirm="engine(confirmEngine)" @cancel="confirmEngine=''"
    />
    <ConfirmDialog
      :open="confirmReinstall"
      title="⚠ 确认重新安装 WSL 发行版"
      :message="`即将注销并重新安装发行版「${reinstallTarget}」，该发行版内的全部数据、软件和配置将被永久删除。\n\n此操作不可撤销。建议先在「迁移与重装」页面导出备份。`"
      confirm-text="确认重装" danger
      require-phrase="REINSTALL WSL"
      @confirm="doReinstall" @cancel="confirmReinstall=false"
    />
    </template>
  </div>
</template>
