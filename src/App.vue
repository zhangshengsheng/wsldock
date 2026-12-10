<script setup lang="ts">
import { onMounted, onUnmounted, ref, computed, watch } from 'vue'
import { useRouter, useRoute } from 'vue-router'
import { getVersion } from '@tauri-apps/api/app'
import { useAppStore } from '@/stores/app'
import { call } from '@/services/tauri'
import TaskDrawer from '@/components/TaskDrawer.vue'
import AppIcon from '@/components/AppIcon.vue'
import CommandPalette from '@/components/CommandPalette.vue'

const appVersion = ref('')

const router = useRouter()
const route = useRoute()
const store = useAppStore()

const navGroups = [
  { label: '工作区', icon: 'workspace', items: ['dashboard', 'containers', 'logs', 'compose', 'images', 'templates', 'networks', 'volumes'] },
  { label: '系统', icon: 'system', items: ['system', 'migration', 'settings'] },
]

const pageTitle = computed(() => (route.meta.title as string) || 'wsldock')

// 命令面板（Ctrl+K）
const palette = ref<InstanceType<typeof CommandPalette> | null>(null)

// 通知面板
const notifOpen = ref(false)
function toggleNotif() {
  notifOpen.value = !notifOpen.value
  if (notifOpen.value) store.markEventsRead()
}

function onDocClickForNotif(e: MouseEvent) {
  if (!(e.target as HTMLElement).closest('.notif-area')) notifOpen.value = false
}
onMounted(() => document.addEventListener('click', onDocClickForNotif))
onUnmounted(() => document.removeEventListener('click', onDocClickForNotif))

function fmtEventTime(ts: number) {
  const d = new Date(ts)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}:${String(d.getSeconds()).padStart(2, '0')}`
}
const actionText: Record<string, string> = {
  die: '退出', exited: '退出', start: '启动', stop: '停止', restart: '重启',
  kill: '被终止', pause: '暂停', unpause: '恢复', create: '创建', destroy: '删除',
  rename: '重命名', update: '更新', oom: '内存溢出 (OOM)',
}

// 引擎上线后启动事件流
watch(() => store.apiOnline, (online) => { if (online) store.startEvents() })

onMounted(async () => {
  document.documentElement.classList.toggle('dark', store.dark)
  getVersion().then(v => { appVersion.value = v }).catch(() => {})
  // 事件监听失败不应阻断后续状态加载
  try {
    await store.setupEventListeners()
  } catch (e) {
    console.warn('[wsldock] 事件监听不可用，任务日志将不会实时刷新', e)
  }
  await store.init()
  // 恢复代理前缀设置
  if (store.prefixTemplate) {
    try { await call('proxy_set_prefix', { template: store.prefixTemplate }) } catch {}
  }
  // 定时刷新状态
  setInterval(() => { if (!store.loading) store.refreshHealth() }, 15000)
})

watch(() => store.dark, (v) => document.documentElement.classList.toggle('dark', v))

function goto(name: string) { router.push({ name }) }
function isActive(name: string) { return route.name === name }
function metaOf(name: string) { return router.getRoutes().find(r => r.name === name)?.meta || {} }
</script>

<template>
  <div class="layout">
    <aside class="sidebar">
      <div class="brand">
        <span class="brand-mark"><AppIcon name="logo" :size="22" :stroke="1.7" /></span>
        <div>
          <div class="brand-name">wsldock</div>
          <div class="brand-sub">WSL2 DOCKER</div>
        </div>
      </div>

      <div class="engine-pill">
        <span :class="['dot', store.apiOnline ? 'dot-ok' : 'dot-err']" />
        <div style="min-width:0">
          <div class="pill-title">{{ store.engineStatusText }}</div>
          <div class="pill-sub">{{ store.distro || '未选择发行版' }}</div>
        </div>
      </div>

      <div class="nav-scroll">
        <template v-for="group in navGroups" :key="group.label">
          <div class="nav-group">
            <AppIcon :name="group.icon" :size="13" :stroke="1.9" />
            <span>{{ group.label }}</span>
          </div>
          <a v-for="name in group.items" :key="name" class="nav-item" :class="{ active: isActive(name) }" @click="goto(name)">
            <span class="icon"><AppIcon :name="(metaOf(name).icon as string) || name" :size="17" /></span>
            <span>{{ metaOf(name).title }}</span>
          </a>
        </template>
      </div>

      <div class="sidebar-footer">
        <div class="row" style="gap:8px">
          <button class="btn" style="flex:1; justify-content:center" @click="store.refreshHealth()" :disabled="store.loading">
            <span v-if="store.loading" class="spinner" />
            <AppIcon v-else name="refresh" :size="15" /> 刷新状态
          </button>
          <button class="btn" :title="store.dark ? '切换到浅色' : '切换到深色'" @click="store.dark = !store.dark" style="justify-content:center">
            <AppIcon :name="store.dark ? 'sun' : 'moon'" :size="15" />
          </button>
        </div>
        <div class="small muted" style="margin-top:8px; text-align:center">{{ appVersion ? `v${appVersion}` : '' }} · Tauri 2</div>
      </div>
    </aside>

    <div class="main">
      <header class="topbar">
        <div class="topbar-title">
          <span class="topbar-icon"><AppIcon :name="(route.meta.icon as string) || 'dashboard'" :size="19" /></span>
          <div>
            <div style="font-weight:650; letter-spacing:-.01em">{{ pageTitle }}</div>
            <div class="small muted">{{ store.distro || '未选择发行版' }} · Docker Engine</div>
          </div>
        </div>
        <div class="spacer" />
        <!-- 通知中心 -->
        <div class="notif-area" style="position:relative">
          <button class="btn btn-sm" title="Docker 事件通知" @click.stop="toggleNotif">
            <AppIcon name="bell" :size="15" />
            <span v-if="store.unreadEvents" class="notif-badge">{{ store.unreadEvents > 99 ? '99+' : store.unreadEvents }}</span>
          </button>
          <div v-if="notifOpen" class="notif-panel">
            <div class="row" style="padding:10px 12px; border-bottom:1px solid var(--border)">
              <strong class="small">Docker 事件</strong>
              <div class="spacer" />
              <button class="btn btn-sm" @click="store.clearEvents()">清空</button>
            </div>
            <div class="notif-list">
              <div v-if="!store.events.length" class="small muted" style="padding:20px; text-align:center">暂无事件</div>
              <div v-for="(ev, i) in store.events" :key="i" class="notif-item">
                <span class="small mono muted">{{ fmtEventTime(ev.time) }}</span>
                <span :class="['badge', 'small', ['die','exited','kill','oom','destroy'].includes(ev.action) ? 'badge-err' : 'badge-ok']">{{ actionText[ev.action] || ev.action }}</span>
                <span class="small" style="min-width:0; overflow:hidden; text-overflow:ellipsis; white-space:nowrap">{{ ev.actor || ev.attrs.name || ev.type }}</span>
              </div>
            </div>
          </div>
        </div>
        <span :class="['badge', store.apiOnline ? 'badge-ok' : 'badge-err']">
          <span :class="['dot', store.apiOnline ? 'dot-ok' : 'dot-err']" />
          {{ store.engineStatusText }}
        </span>
        <span v-if="store.health?.docker_version" class="small muted mono">{{ store.health.docker_version }}</span>
        <button class="btn btn-sm" @click="store.refreshHealth()"><AppIcon name="refresh" :size="14" /> 刷新</button>
        <button class="btn btn-sm" title="全局搜索（Ctrl+K）" @click="palette?.open()">
          <AppIcon name="search" :size="14" /> <span class="cp-hint">Ctrl K</span>
        </button>
        <CommandPalette ref="palette" />
      </header>

      <main class="content">
        <router-view v-slot="{ Component }">
          <component :is="Component" />
        </router-view>
      </main>
    </div>

    <TaskDrawer />

    <!-- 全局 Toast（借鉴 Arcane：统一操作反馈，右下角浮现） -->
    <div class="toast-area">
      <div v-for="t in store.toasts" :key="t.id" :class="['toast', `toast-${t.type}`]" @click="store.dismissToast(t.id)">
        <span class="toast-dot" />
        <span>{{ t.text }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.notif-badge {
  background: var(--danger, #d64545);
  color: #fff;
  border-radius: 999px;
  font-size: 10px;
  padding: 1px 6px;
  margin-left: 4px;
  font-weight: 600;
}
.notif-panel {
  position: absolute;
  right: 0;
  top: calc(100% + 8px);
  width: 340px;
  max-height: 420px;
  display: flex;
  flex-direction: column;
  background: var(--bg-1, #fff);
  border: 1px solid var(--border);
  border-radius: 10px;
  box-shadow: 0 10px 30px rgba(0,0,0,.18);
  z-index: 60;
}
.notif-list { overflow-y: auto; }
.notif-item {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 8px 12px;
  border-bottom: 1px solid var(--border);
}
.notif-item:last-child { border-bottom: none; }

.cp-hint {
  font-size: 10px;
  border: 1px solid var(--border);
  border-radius: 4px;
  padding: 1px 4px;
  color: var(--text-2);
}

.toast-area {
  position: fixed;
  right: 16px;
  bottom: 16px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  z-index: 300;
  pointer-events: none;
}
.toast {
  pointer-events: auto;
  display: flex;
  align-items: center;
  gap: 10px;
  max-width: 380px;
  padding: 10px 14px;
  border-radius: 10px;
  background: var(--bg-1, #fff);
  border: 1px solid var(--border);
  box-shadow: 0 8px 24px rgba(0,0,0,.18);
  font-size: 13px;
  cursor: pointer;
  animation: toast-in .18s ease-out;
}
@keyframes toast-in {
  from { opacity: 0; transform: translateY(8px); }
  to { opacity: 1; transform: translateY(0); }
}
.toast-dot { width: 8px; height: 8px; border-radius: 50%; flex: none; }
.toast-ok .toast-dot { background: #22c55e; }
.toast-err .toast-dot { background: #ef4444; }
.toast-info .toast-dot { background: #3b82f6; }
</style>
