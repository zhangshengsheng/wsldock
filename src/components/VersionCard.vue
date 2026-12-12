<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { call, AppError } from '@/services/tauri'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import type { VersionsReport, ComponentVersion } from '@/types'

const report = ref<VersionsReport | null>(null)
const loading = ref(false)
const busy = ref(false)
const log = ref('')
const confirmTarget = ref('')

async function load() {
  loading.value = true
  try {
    report.value = await call<VersionsReport>('versions_check')
  } catch (e) {
    log.value = (e as AppError).message
  } finally {
    loading.value = false
  }
}

async function doUpdate() {
  const target = confirmTarget.value
  confirmTarget.value = ''
  if (!target) return
  busy.value = true
  log.value = target === 'docker' ? '▶ 升级 Docker Engine（apt）...' : '▶ 升级 WSL 内核（wsl --update）...'
  try {
    const r = await call<any>(target === 'docker' ? 'versions_update_docker' : 'versions_update_wsl')
    log.value += `\n${r.output}`
    if (r.versions) report.value = r.versions
    if (!r.success) log.value += '\n✗ 更新命令执行失败，请查看上方输出'
  } catch (e) {
    const err = e as AppError
    log.value += `\n✗ ${err.message}\n${err.detail || ''}`
  } finally {
    busy.value = false
  }
}

function status(v: ComponentVersion | undefined) {
  if (!v) return { text: '检查中', cls: 'badge-info' }
  if (v.check_error) return { text: '无法检查', cls: 'badge-warn' }
  if (v.update_available === true) return { text: '有待更新', cls: 'badge-warn' }
  if (v.update_available === false) return { text: '已是最新', cls: 'badge-ok' }
  return { text: '未知', cls: 'badge-info' }
}

const dockerStatus = () => status(report.value?.docker)
const wslStatus = () => status(report.value?.wsl)

onMounted(load)
defineExpose({ load })
</script>

<template>
  <div class="card">
    <div class="row">
      <div>
        <div class="card-title">版本与更新</div>
        <div class="small muted">Docker 以发行版 apt 源为准；WSL 以 GitHub Releases 为准</div>
      </div>
      <div class="spacer" />
      <button class="btn btn-sm" :disabled="loading || busy" @click="load">
        <span v-if="loading" class="spinner" />
        <AppIcon v-else name="refresh" :size="13" />
        {{ loading ? '检查中…' : '重新检查' }}
      </button>
    </div>

    <div v-if="loading && !report" class="small muted" style="padding:20px 0">正在检查版本...</div>

    <template v-if="report">
      <div class="row small" style="padding:12px 0; border-top:1px solid var(--border); align-items:flex-start">
        <div style="min-width:120px"><strong>Docker Engine</strong></div>
        <div style="flex:1; line-height:1.9">
          <div>当前：<code class="mono">{{ report.docker.installed || '—' }}</code></div>
          <div>最新：<code class="mono">{{ report.docker.latest || '无法获取' }}</code></div>
          <div class="muted">来源：{{ report.docker.source }}</div>
          <div v-if="report.docker.check_error" class="badge badge-warn">{{ report.docker.check_error }}</div>
        </div>
        <span :class="['badge', dockerStatus().cls]">{{ dockerStatus().text }}</span>
        <button
          class="btn btn-sm"
          :disabled="busy || report.docker.update_available !== true"
          @click="confirmTarget='docker'"
        >更新</button>
      </div>

      <div class="row small" style="padding:12px 0; border-top:1px solid var(--border); align-items:flex-start">
        <div style="min-width:120px"><strong>WSL</strong></div>
        <div style="flex:1; line-height:1.9">
          <div>当前：<code class="mono">{{ report.wsl.installed || '—' }}</code></div>
          <div>最新：<code class="mono">{{ report.wsl.latest || '无法获取' }}</code></div>
          <div class="muted">来源：{{ report.wsl.source }}</div>
          <div v-if="report.wsl.check_error" class="badge badge-warn">{{ report.wsl.check_error }}</div>
        </div>
        <span :class="['badge', wslStatus().cls]">{{ wslStatus().text }}</span>
        <button
          class="btn btn-sm"
          :disabled="busy || report.wsl.update_available !== true"
          @click="confirmTarget='wsl'"
        >更新</button>
      </div>

      <div class="small muted" style="border-top:1px solid var(--border); padding-top:10px">
        检查时间：{{ report.checked_at }}
        <span v-if="report.any_check_failed"> · 部分项目检查失败，状态未做猜测</span>
      </div>
    </template>

    <div v-if="log" class="log-viewer" style="margin-top:12px; max-height:200px">{{ log }}</div>

    <ConfirmDialog
      :open="confirmTarget==='docker'"
      title="确认升级 Docker Engine"
      :message="'将通过 apt 升级 Docker 并重启 dockerd。\n\n升级期间该发行版内的容器会短暂中断，正在运行的服务可能不可用。\n\n建议先确认重要容器已保存状态。'"
      confirm-text="确认升级 Docker"
      danger
      require-phrase="UPDATE DOCKER"
      @confirm="doUpdate" @cancel="confirmTarget=''"
    />
    <ConfirmDialog
      :open="confirmTarget==='wsl'"
      title="确认升级 WSL"
      :message="'将执行 wsl --update 升级 WSL 内核。\n\n升级完成后需要执行 wsl --shutdown 才会完全生效，本应用不会自动关闭正在运行的发行版，请自行安排时机。'"
      confirm-text="确认升级 WSL"
      danger
      require-phrase="UPDATE WSL"
      @confirm="doUpdate" @cancel="confirmTarget=''"
    />
  </div>
</template>
