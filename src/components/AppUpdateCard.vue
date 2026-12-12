<script setup lang="ts">
import { ref, computed } from 'vue'
import AppIcon from '@/components/AppIcon.vue'
import {
  updateState, checkUpdate, downloadAndInstall, restartApp,
  autoCheckEnabled, setAutoCheck, loadCurrentVersion,
} from '@/services/updater'

const auto = ref(autoCheckEnabled())
function toggleAuto() {
  auto.value = !auto.value
  setAutoCheck(auto.value)
}

const busy = computed(() => ['checking', 'downloading'].includes(updateState.phase))
const statusText = computed(() => {
  switch (updateState.phase) {
    case 'checking': return '正在检查…'
    case 'available': return `发现新版本 v${updateState.version}`
    case 'downloading': return `正在下载 ${updateState.progress}%`
    case 'ready': return '已下载并安装，重启后生效'
    case 'uptodate': return '已是最新版本'
    case 'error': return '检查失败'
    default: return '尚未检查'
  }
})
const statusClass = computed(() => {
  switch (updateState.phase) {
    case 'available': return 'badge-info'
    case 'ready':
    case 'uptodate': return 'badge-ok'
    case 'error': return 'badge-err'
    default: return 'badge-neutral'
  }
})

if (!updateState.current) void loadCurrentVersion()
</script>

<template>
  <div class="panel">
    <div class="panel-head">
      <AppIcon name="download" :size="15" />
      <h3>wsldock 应用更新</h3>
      <div class="spacer" />
      <span :class="['badge', statusClass]">{{ statusText }}</span>
    </div>
    <div class="panel-body">
      <div class="row" style="flex-wrap:wrap; gap:16px">
        <div>
          <div class="small muted">当前版本</div>
          <div class="mono" style="font-size:15px; font-weight:600; margin-top:2px">v{{ updateState.current || '—' }}</div>
        </div>
        <div v-if="updateState.lastChecked">
          <div class="small muted">上次检查</div>
          <div class="small mono" style="margin-top:4px">{{ new Date(updateState.lastChecked).toLocaleString() }}</div>
        </div>
        <div class="spacer" />
        <label class="row small muted" style="gap:6px; cursor:pointer; user-select:none">
          <input type="checkbox" :checked="auto" @change="toggleAuto" />
          启动时自动检查更新
        </label>
      </div>

      <div v-if="updateState.phase === 'downloading'" class="progress" style="margin-top:14px">
        <div class="progress-bar" :style="{ width: `${updateState.progress}%` }" />
      </div>

      <div v-if="updateState.notes && ['available', 'ready'].includes(updateState.phase)" class="upd-notes">{{ updateState.notes }}</div>
      <div v-if="updateState.error" class="error-panel" style="margin-top:12px">{{ updateState.error }}</div>

      <div class="row" style="margin-top:14px; flex-wrap:wrap">
        <button class="btn" :disabled="busy" @click="checkUpdate(false)">
          <span v-if="updateState.phase === 'checking'" class="spinner" />
          <AppIcon v-else name="refresh" :size="13" />
          检查更新
        </button>
        <button v-if="updateState.phase === 'available'" class="btn btn-primary" @click="downloadAndInstall">
          <AppIcon name="download" :size="13" /> 下载并安装 v{{ updateState.version }}
        </button>
        <button v-if="updateState.phase === 'ready'" class="btn btn-primary" @click="restartApp">
          <AppIcon name="restart" :size="13" /> 立即重启生效
        </button>
        <span class="small muted">更新来自 GitHub Releases，安装包经过签名校验</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.upd-notes {
  margin-top: 12px;
  font-size: 12.5px;
  line-height: 1.7;
  color: var(--text-2);
  background: var(--panel-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  padding: 12px 14px;
  max-height: 200px;
  overflow-y: auto;
  white-space: pre-wrap;
}
</style>
