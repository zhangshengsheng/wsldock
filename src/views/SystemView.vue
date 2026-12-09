<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { call, tryCall } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import VersionCard from '@/components/VersionCard.vue'
import type { Distro } from '@/types'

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
  try {
    const r = await call<any>('wsl_reinstall', { distro: reinstallTarget.value, location: null })
    log.value += `\n${r.output}`
    await load()
  } catch (e) { log.value += `\n✗ ${(e as Error).message}` }
}

onMounted(load)
</script>

<template>
  <div>
    <div class="row"><div><div class="page-title">系统</div><div class="page-sub">WSL 发行版、Docker Engine 与诊断</div></div>
      <div class="spacer"/><button class="btn btn-sm" @click="load" :disabled="busy">🔄 刷新</button></div>

    <div class="grid-2" style="margin-top:16px">
      <!-- WSL 状态 -->
      <div class="card">
        <div class="card-title">WSL 环境</div>
        <div class="small" style="line-height:1.8">
          <div>WSL 状态：<span :class="['badge', wslStatus?.installed ? 'badge-ok' : 'badge-err']">{{ wslStatus?.installed ? '已安装' : '未安装' }}</span></div>
          <div v-if="wslStatus?.version" class="mono muted" style="white-space:pre-wrap">{{ wslStatus.version }}</div>
        </div>
        <div class="card-title" style="margin-top:16px">已安装发行版</div>
        <div v-for="d in distros" :key="d.name" class="row small" style="padding:8px 0; border-top:1px solid var(--border)">
          <span :class="['dot', d.state === 'Running' ? 'dot-ok' : 'dot-err']" />
          <strong>{{ d.name }}</strong>
          <span v-if="d.is_default" class="badge badge-info">默认</span>
          <div class="spacer"/>
          <span class="muted">{{ d.state }} · WSL{{ d.wsl_version }}</span>
          <button v-if="store.distro !== d.name" class="btn btn-sm" @click="selectDistro(d.name)">设为目标</button>
          <button class="btn btn-sm" @click="reinstallTarget=d.name; confirmReinstall=true">♻ 重装</button>
        </div>
        <div v-if="!distros.length" class="muted small">暂无发行版</div>
        <div class="row" style="margin-top:12px">
          <button class="btn btn-sm" @click="doDiagnostics">📋 生成诊断报告</button>
          <button v-if="diag" class="btn btn-sm" @click="copyDiag">复制报告</button>
        </div>
      </div>

      <!-- 引擎控制 -->
      <div class="card">
        <div class="card-title">Docker Engine</div>
        <div class="small" style="line-height:1.8">
          <div>目标发行版：<strong>{{ store.distro || '未选择' }}</strong></div>
          <div>API 端点：<code class="mono">http://127.0.0.1:2375</code></div>
          <div>连接状态：<span :class="['badge', store.apiOnline ? 'badge-ok' : 'badge-err']">{{ store.engineStatusText }}</span></div>
          <div v-if="store.health?.docker_version">版本：{{ store.health.docker_version }}</div>
        </div>
        <div class="row" style="margin-top:16px; flex-wrap:wrap">
          <button class="btn btn-sm" @click="confirmEngine='start'"><AppIcon name="play" :size="13" /> 启动</button>
          <button class="btn btn-sm" @click="confirmEngine='stop'"><AppIcon name="stop" :size="13" /> 停止</button>
          <button class="btn btn-sm" @click="confirmEngine='restart'">↻ 重启</button>
          <button class="btn btn-sm" @click="engine('configure')">🔧 配置 TCP 端点</button>
          <button v-if="store.opLog" class="btn btn-sm" @click="store.clearOpLog()">清空日志</button>
        </div>
        <div v-if="log" class="log-viewer" style="margin-top:14px; max-height:220px">{{ log }}</div>
        <div v-if="diag" class="log-viewer" style="margin-top:12px; max-height:180px">{{ JSON.stringify(diag, null, 2) }}</div>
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
  </div>
</template>
