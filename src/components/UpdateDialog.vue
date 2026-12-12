<script setup lang="ts">
import { computed } from 'vue'
import AppIcon from '@/components/AppIcon.vue'
import {
  updateState, updateDismissed, downloadAndInstall, restartApp, dismissUpdate,
} from '@/services/updater'

const open = defineModel<boolean>('open', { default: false })

const isDownloading = computed(() => updateState.phase === 'downloading')

function close() { open.value = false }
function later() {
  dismissUpdate()
  close()
}
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="overlay" @click.self="close">
      <div class="modal upd">
        <div class="upd-head">
          <div class="upd-icon"><AppIcon name="download" :size="18" /></div>
          <div style="min-width:0">
            <div class="upd-title">
              {{ updateState.phase === 'ready' ? '更新已准备就绪' : '发现新版本' }}
            </div>
            <div class="upd-sub mono">
              v{{ updateState.version || '—' }}
              <span v-if="updateState.current" class="muted">· 当前 v{{ updateState.current }}</span>
            </div>
          </div>
          <div class="spacer" />
          <button class="btn btn-ghost btn-icon" title="关闭" @click="close">
            <AppIcon name="close" :size="15" />
          </button>
        </div>

        <div v-if="updateState.notes" class="upd-notes">{{ updateState.notes }}</div>
        <div v-else class="upd-notes muted">该版本没有提供更新说明。</div>

        <div v-if="isDownloading" class="upd-progress">
          <div class="row small">
            <span>正在下载更新包…</span>
            <div class="spacer" />
            <span class="mono muted">{{ updateState.progress }}%</span>
          </div>
          <div class="progress" style="margin-top:8px">
            <div class="progress-bar" :style="{ width: `${updateState.progress}%` }" />
          </div>
        </div>

        <div v-if="updateState.phase === 'ready'" class="upd-ready">
          <AppIcon name="refresh" :size="15" />
          新版本已安装，重启应用后生效。
        </div>

        <div v-if="updateState.error" class="error-panel" style="margin-top:12px">{{ updateState.error }}</div>

        <div class="modal-actions">
          <button class="btn" :disabled="isDownloading" @click="later">
            {{ updateState.phase === 'ready' ? '稍后重启' : '稍后提醒' }}
          </button>
          <button
            v-if="updateState.phase === 'available'"
            class="btn btn-primary"
            @click="downloadAndInstall"
          >下载并安装</button>
          <button v-else-if="isDownloading" class="btn btn-primary" disabled>
            <span class="spinner" /> 下载中 {{ updateState.progress }}%
          </button>
          <button v-else-if="updateState.phase === 'ready'" class="btn btn-primary" @click="restartApp">
            立即重启
          </button>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.upd { width: min(520px, 92vw); }
.upd-head { display: flex; align-items: center; gap: 12px; margin-bottom: 16px; }
.upd-icon {
  width: 36px; height: 36px; border-radius: 10px;
  display: grid; place-items: center;
  background: var(--accent-soft);
  color: var(--accent-2);
  border: 1px solid var(--border-accent);
  flex-shrink: 0;
}
.upd-title { font-size: 14.5px; font-weight: 600; letter-spacing: -.01em; }
.upd-sub { font-size: 12px; color: var(--muted); margin-top: 2px; }
.upd-notes {
  font-size: 12.5px;
  line-height: 1.7;
  color: var(--text-2);
  background: var(--panel-2);
  border: 1px solid var(--border);
  border-radius: var(--radius-sm);
  padding: 12px 14px;
  max-height: 240px;
  overflow-y: auto;
  white-space: pre-wrap;
}
.upd-progress { margin-top: 14px; }
.upd-ready {
  display: flex; align-items: center; gap: 8px;
  margin-top: 14px;
  font-size: 12.5px;
  color: var(--success);
  background: var(--success-soft);
  border: 1px solid rgba(61, 220, 151, .2);
  border-radius: var(--radius-sm);
  padding: 10px 12px;
}
</style>
