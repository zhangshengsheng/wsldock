<script setup lang="ts">
import { ref, computed, onMounted, onUnmounted, nextTick } from 'vue'
import { listen, type UnlistenFn } from '@tauri-apps/api/event'
import { call, callRetry, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import AppIcon from '@/components/AppIcon.vue'
import type { Container } from '@/types'

/**
 * 日志中心（借鉴 Dozzle 多容器分屏）：每列独立跟随一个容器的实时日志，
 * 支持暂停/恢复、过滤、自动滚动，横向并排对比。
 */

interface Column {
  id: string
  name: string
  logs: string
  following: boolean
  query: string
  autoScroll: boolean
}

const store = useAppStore()
const running = ref<Container[]>([])
const loading = ref(false)
const err = ref('')
const cols = ref<Column[]>([])
const addId = ref('')
const bodies = ref<Record<string, HTMLElement | null>>({})
let unlisten: UnlistenFn | null = null

const addable = computed(() => running.value.filter(c => !cols.value.some(col => col.id === c.id)))

async function loadRunning() {
  loading.value = true
  err.value = ''
  try { running.value = await callRetry<Container[]>('docker_list_containers', { all: false }) }
  catch (e) { err.value = errorText(e) }
  finally { loading.value = false }
}

function scrollBottom(col: Column) {
  if (!col.autoScroll) return
  nextTick(() => {
    const el = bodies.value[col.id]
    if (el) el.scrollTop = el.scrollHeight
  })
}

async function startFollow(col: Column) {
  try {
    await call('docker_logs_follow', { id: col.id, tail: 500, timestamps: false })
    col.following = true
  } catch (e) {
    col.logs += `\n[跟随失败] ${errorText(e)}`
  }
}

async function addCol(id: string) {
  if (!id || cols.value.some(c => c.id === id)) return
  const c = running.value.find(x => x.id === id)
  const col: Column = { id, name: c?.name || id, logs: '', following: false, query: '', autoScroll: true }
  cols.value.push(col)
  addId.value = ''
  scrollBottom(col)
  await startFollow(col)
}

async function toggleCol(col: Column) {
  if (col.following) {
    await call('docker_logs_follow_stop', { id: col.id }).catch(() => {})
    col.following = false
  } else {
    col.logs = ''
    await startFollow(col)
  }
}

async function removeCol(col: Column) {
  if (col.following) await call('docker_logs_follow_stop', { id: col.id }).catch(() => {})
  cols.value = cols.value.filter(c => c.id !== col.id)
}

function filteredText(col: Column): string {
  if (!col.query.trim()) return col.logs
  try {
    const re = new RegExp(col.query, 'i')
    return col.logs.split('\n').filter(l => re.test(l)).join('\n')
  } catch {
    const q = col.query.toLowerCase()
    return col.logs.split('\n').filter(l => l.toLowerCase().includes(q)).join('\n')
  }
}

function bodyRef(el: unknown, id: string) {
  bodies.value[id] = (el as HTMLElement) || null
}

onMounted(async () => {
  await loadRunning()
  unlisten = await listen<{ id: string; chunk: string; closed?: boolean }>('log:stream', (ev) => {
    const col = cols.value.find(c => c.id === ev.payload.id)
    if (!col) return
    if (ev.payload.closed) { col.following = false; return }
    col.logs += ev.payload.chunk
    // 防止长跑容器内存无限增长：超过 1MB 截断保留后半段
    if (col.logs.length > 1024 * 1024) col.logs = col.logs.slice(-512 * 1024)
    scrollBottom(col)
  })
})

onUnmounted(() => {
  for (const c of cols.value) {
    if (c.following) call('docker_logs_follow_stop', { id: c.id }).catch(() => {})
  }
  unlisten?.()
})
</script>

<template>
  <div style="display:flex; flex-direction:column; height:100%">
    <div class="page-head">
      <div><div class="page-title">日志中心</div><div class="page-sub">多容器实时日志并排跟随</div></div>
      <div class="page-actions">
        <select v-model="addId" class="select" style="width:240px" @change="addCol(addId)">
          <option value="" disabled>添加容器日志列…</option>
          <option v-for="c in addable" :key="c.id" :value="c.id">{{ c.name }}（{{ c.status }}）</option>
        </select>
        <button class="btn" @click="loadRunning" :disabled="loading">
          <span v-if="loading" class="spinner" />
          <AppIcon v-else name="refresh" :size="14" /> 刷新列表
        </button>
      </div>
    </div>

    <div v-if="err" class="error-panel">{{ err }} <button class="btn btn-sm" @click="loadRunning">重试</button></div>
    <div v-else-if="!store.apiOnline" class="empty">
      <div class="empty-icon"><AppIcon name="containers" :size="24" /></div>
      <div class="empty-title">引擎未连接</div>
      <div class="empty-desc">启动 Docker 引擎后即可查看实时日志</div>
    </div>
    <div v-else-if="!running.length && !cols.length" class="empty">
      <div class="empty-icon"><AppIcon name="containers" :size="24" /></div>
      <div class="empty-title">没有运行中的容器</div>
      <div class="empty-desc">启动容器后，可在右上角添加日志列</div>
    </div>
    <div v-else-if="!cols.length" class="empty">
      <div class="empty-icon"><AppIcon name="file" :size="24" /></div>
      <div class="empty-title">还没有日志列</div>
      <div class="empty-desc">从右上角下拉选择容器开始实时查看日志</div>
    </div>

    <!-- 分屏列 -->
    <div v-else class="log-cols">
      <div v-for="col in cols" :key="col.id" class="log-col panel">
        <div class="row log-col-head" style="padding:10px 12px; border-bottom:1px solid var(--border)">
          <span :class="['badge', 'small', col.following ? 'badge-ok' : 'badge-neutral']">{{ col.following ? '实时' : '已暂停' }}</span>
          <strong class="small truncate" :title="col.name">{{ col.name }}</strong>
          <div class="spacer" />
          <button class="btn btn-sm btn-icon" :title="col.following ? '暂停' : '恢复'" @click="toggleCol(col)">
            <AppIcon :name="col.following ? 'pause' : 'play'" :size="12" />
          </button>
          <button class="btn btn-sm btn-icon btn-danger" title="关闭此列" @click="removeCol(col)"><AppIcon name="close" :size="12" /></button>
        </div>
        <div style="padding:8px 12px 0">
          <input v-model="col.query" class="input" placeholder="过滤（支持正则）" />
        </div>
        <pre
          :ref="(el) => bodyRef(el, col.id)"
          class="log-viewer log-col-body"
        >{{ filteredText(col) || '(暂无日志)' }}</pre>
        <label class="small row muted" style="gap:6px; user-select:none; padding:6px 12px 10px">
          <input v-model="col.autoScroll" type="checkbox" /> 自动滚动
        </label>
      </div>
    </div>
  </div>
</template>

<style scoped>
.log-cols {
  display: flex;
  gap: 12px;
  align-items: stretch;
  flex: 1;
  min-height: 0;
  margin-top: 14px;
  overflow-x: auto;
  padding-bottom: 8px;
}
.log-col {
  display: flex;
  flex-direction: column;
  flex: 1 1 0;
  min-width: 320px;
  padding: 0;
}
.log-col-head { flex-wrap: nowrap; }
.log-col-head strong {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
.log-col-body {
  flex: 1;
  min-height: 280px;
  max-height: calc(100vh - 330px);
  overflow-y: auto;
  margin: 10px 12px 0;
}
</style>
