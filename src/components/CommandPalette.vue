<script setup lang="ts">
/**
 * 全局命令面板（Ctrl+K）——借鉴 Arcane quick search。
 * 三类结果：页面导航 / 容器 / 镜像。回车跳转，Esc 关闭。
 */
import { ref, computed, nextTick, onMounted, onUnmounted, watch } from 'vue'
import { useRouter } from 'vue-router'
import { call, tryCall } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import AppIcon from '@/components/AppIcon.vue'
import type { Container, ImageInfo } from '@/types'

const router = useRouter()
const store = useAppStore()

const open = ref(false)
const query = ref('')
const activeIdx = ref(0)
const inputEl = ref<HTMLInputElement | null>(null)

// 懒加载的资源缓存
const containers = ref<Container[]>([])
const images = ref<ImageInfo[]>([])
let loaded = false

async function ensureData() {
  if (loaded || !store.apiOnline) return
  loaded = true
  containers.value = (await tryCall<Container[]>('docker_list_containers', { all: true })) || []
  images.value = (await tryCall<ImageInfo[]>('docker_list_images')) || []
}

interface Item {
  key: string
  group: '页面' | '容器' | '镜像'
  icon: string
  title: string
  sub?: string
  badge?: string
  action: () => void
}

const pages: Item[] = (router.options.routes as unknown as { name?: string; meta?: { title?: string; icon?: string } }[])
  .filter(r => r.name && r.meta?.title)
  .map(r => ({
    key: `page:${r.name}`,
    group: '页面' as const,
    icon: r.meta?.icon || 'dashboard',
    title: r.meta?.title || '',
    action: () => router.push({ name: r.name }),
  }))

const results = computed<Item[]>(() => {
  const q = query.value.trim().toLowerCase()
  if (!q) {
    // 默认展示页面导航
    return pages
  }
  const match = (s: string) => s.toLowerCase().includes(q)
  const pageHits = pages.filter(p => match(p.title)).map(p => p)
  const cHits: Item[] = containers.value
    .filter(c => match(c.name) || match(c.image) || c.id.includes(q))
    .slice(0, 8)
    .map(c => ({
      key: `c:${c.id}`,
      group: '容器' as const,
      icon: 'containers',
      title: c.name,
      sub: `${c.id.slice(0, 12)} · ${c.image}`,
      badge: c.state,
      action: () => router.push({ name: 'containers', query: { focus: c.id } }),
    }))
  const iHits: Item[] = images.value
    .filter(i => match(i.name || '') || match(i.id || ''))
    .slice(0, 8)
    .map(i => ({
      key: `i:${i.id}`,
      group: '镜像' as const,
      icon: 'images',
      title: (i.name || '').split(':')[0],
      sub: i.name || '',
      badge: i.size_text,
      action: () => router.push({ name: 'images', query: { focus: i.id } }),
    }))
  return [...pageHits, ...cHits, ...iHits]
})

watch(results, () => { activeIdx.value = 0 })

function doOpen() {
  open.value = true
  query.value = ''
  activeIdx.value = 0
  void ensureData()
  void nextTick(() => inputEl.value?.focus())
}

function doClose() { open.value = false }

function pick(item?: Item) {
  const it = item || results.value[activeIdx.value]
  if (!it) return
  it.action()
  doClose()
}

function onKey(e: KeyboardEvent) {
  if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
    e.preventDefault()
    open.value ? doClose() : doOpen()
    return
  }
  if (!open.value) return
  if (e.key === 'Escape') { e.preventDefault(); doClose() }
  else if (e.key === 'ArrowDown') { e.preventDefault(); activeIdx.value = Math.min(activeIdx.value + 1, results.value.length - 1) }
  else if (e.key === 'ArrowUp') { e.preventDefault(); activeIdx.value = Math.max(activeIdx.value - 1, 0) }
  else if (e.key === 'Enter') { e.preventDefault(); pick() }
}

onMounted(() => window.addEventListener('keydown', onKey))
onUnmounted(() => window.removeEventListener('keydown', onKey))

defineExpose({ open: doOpen })
</script>

<template>
  <Teleport to="body">
    <div v-if="open" class="cp-overlay" @click.self="doClose">
      <div class="cp-panel">
        <div class="cp-input-row">
          <AppIcon name="search" :size="16" />
          <input
            ref="inputEl"
            v-model="query"
            class="cp-input"
            placeholder="搜索页面、容器、镜像…"
            @keydown.enter.prevent="pick()"
          />
          <span class="cp-esc">Esc</span>
        </div>
        <div class="cp-list">
          <div v-if="!results.length" class="cp-empty">没有匹配结果</div>
          <template v-else>
            <div
              v-for="(item, i) in results"
              :key="item.key"
              :class="['cp-item', i === activeIdx && 'cp-active']"
              @mouseenter="activeIdx = i"
              @click="pick(item)"
            >
              <span class="cp-icon"><AppIcon :name="item.icon" :size="16" /></span>
              <span class="cp-title">{{ item.title }}</span>
              <span v-if="item.badge" :class="['badge', 'small', item.badge === 'running' ? 'badge-ok' : 'badge-warn']">{{ item.badge }}</span>
              <span v-if="item.sub" class="cp-sub mono">{{ item.sub }}</span>
            </div>
          </template>
        </div>
        <div class="cp-foot">
          <span><kbd>↑</kbd><kbd>↓</kbd> 选择</span>
          <span><kbd>Enter</kbd> 打开</span>
          <span><kbd>Esc</kbd> 关闭</span>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.cp-overlay {
  position: fixed;
  inset: 0;
  background: rgba(4, 6, 10, .55);
  backdrop-filter: blur(4px);
  z-index: 200;
  display: flex;
  justify-content: center;
  align-items: flex-start;
  padding-top: 12vh;
}
.cp-panel {
  width: min(560px, 92vw);
  background: var(--panel);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius-lg);
  box-shadow: var(--shadow-lg);
  overflow: hidden;
  display: flex;
  flex-direction: column;
  max-height: 60vh;
}
.cp-input-row {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 12px 14px;
  border-bottom: 1px solid var(--border);
  color: var(--muted);
}
.cp-input {
  flex: 1;
  border: none;
  outline: none;
  background: none;
  font-size: 14px;
  color: var(--text);
}
.cp-esc {
  font-size: 10px;
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  padding: 2px 5px;
  color: var(--muted);
}
.cp-list { overflow-y: auto; padding: 6px; }
.cp-empty { padding: 26px; text-align: center; color: var(--muted); font-size: 13px; }
.cp-item {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 9px 12px;
  border-radius: var(--radius-sm);
  cursor: pointer;
  font-size: 13px;
  min-width: 0;
  color: var(--text-2);
}
.cp-active { background: var(--panel-3); color: var(--text); }
.cp-icon { color: var(--muted); flex: none; display: flex; }
.cp-title { font-weight: 550; white-space: nowrap; }
.cp-sub {
  margin-left: auto;
  font-size: 11px;
  color: var(--muted);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  max-width: 45%;
}
.cp-foot {
  display: flex;
  gap: 14px;
  padding: 8px 14px;
  border-top: 1px solid var(--border);
  font-size: 11px;
  color: var(--muted);
}
.cp-foot kbd {
  border: 1px solid var(--border-strong);
  border-radius: 4px;
  padding: 1px 4px;
  margin-right: 3px;
  font-size: 10px;
  background: var(--panel-2);
}
</style>
