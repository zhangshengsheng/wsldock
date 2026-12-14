<script setup lang="ts">
import { onMounted, onUnmounted, ref, computed, watch } from 'vue'
import { useRouter, useRoute } from 'vue-router'
import { useAppStore } from '@/stores/app'
import { call, errorText } from '@/services/tauri'
import TaskDrawer from '@/components/TaskDrawer.vue'
import AppIcon from '@/components/AppIcon.vue'
import CommandPalette from '@/components/CommandPalette.vue'
import UpdateDialog from '@/components/UpdateDialog.vue'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import {
  updateState, updateDismissed, loadCurrentVersion, scheduleStartupCheck, checkUpdate,
} from '@/services/updater'

const router = useRouter()
const route = useRoute()
const store = useAppStore()

// 导航分组：工作台 / 编排 / 应用 / 资源 / 系统
const navGroups = [
  { label: '工作台', icon: 'workspace', items: ['dashboard', 'containers', 'images', 'logs'] },
  { label: '编排', icon: 'compose', items: ['compose'] },
  { label: '应用', icon: 'package', items: ['store'] },
  { label: '资源', icon: 'networks', items: ['resources'] },
  { label: '系统', icon: 'system', items: ['system', 'settings'] },
]

const pageTitle = computed(() => (route.meta.title as string) || 'wsldock')
const pageSub = computed(() => {
  const metaSub = route.meta.sub as string | undefined
  const engine = store.apiOnline
    ? `${store.distro || 'WSL'} · Docker ${store.health?.docker_version || '—'}`
    : '引擎未连接'
  return metaSub || engine
})

const palette = ref<InstanceType<typeof CommandPalette> | null>(null)
const updateOpen = ref(false)

// ==================== 主题切换 ====================
const themeOpen = ref(false)
const themeOptions = [
  { value: 'dark', label: '深色', desc: '沉稳专业', icon: 'moon' },
  { value: 'light', label: '明亮', desc: '清爽通透', icon: 'sun' },
  { value: 'system', label: '跟随系统', desc: '自动适配', icon: 'monitor' },
  { value: 'sepia', label: '护眼', desc: '暖色纸张', icon: 'leaf' },
  { value: 'nord', label: '极光', desc: '冷蓝灰调', icon: 'cloud' },
] as const
const themeIcon = computed(() =>
  themeOptions.find(o => o.value === store.themeMode)?.icon || 'moon'
)

/** 把生效主题同步到 DOM：data-theme 驱动配色，.dark 兼容既有逻辑 */
function applyTheme(theme: string) {
  const root = document.documentElement
  root.dataset.theme = theme
  root.classList.toggle('dark', theme === 'dark' || theme === 'nord')
}

function chooseTheme(mode: typeof themeOptions[number]['value']) {
  store.setThemeMode(mode)
  themeOpen.value = false
}

function onDocClickForTheme(e: MouseEvent) {
  if (!(e.target as HTMLElement).closest('.theme-area')) themeOpen.value = false
}

// 顶栏更新入口：有可用更新 / 下载中 / 待重启时才显示
const showUpdateChip = computed(() =>
  ['available', 'downloading', 'ready'].includes(updateState.phase)
  && updateState.version !== updateDismissed.version
)
const updateChipText = computed(() => {
  if (updateState.phase === 'downloading') return `更新中 ${updateState.progress}%`
  if (updateState.phase === 'ready') return '重启以更新'
  return `可更新 v${updateState.version}`
})

// 通知面板
const notifOpen = ref(false)
function toggleNotif() {
  notifOpen.value = !notifOpen.value
  if (notifOpen.value) store.markEventsRead()
}
function onDocClickForNotif(e: MouseEvent) {
  if (!(e.target as HTMLElement).closest('.notif-area')) notifOpen.value = false
}
onMounted(() => {
  document.addEventListener('click', onDocClickForNotif)
  document.addEventListener('click', onDocClickForTheme)
})
let healthTimer: ReturnType<typeof setInterval> | null = null

onUnmounted(() => {
  document.removeEventListener('click', onDocClickForNotif)
  document.removeEventListener('click', onDocClickForTheme)
  if (healthTimer) clearInterval(healthTimer)
  store.cleanupEventListeners()
  unTrayNav?.()
  unTrayCheck?.()
  unTrayMaint?.()
})

// 托盘菜单：快速打开页面 / 检查更新 / 维护操作
let unTrayNav: (() => void) | null = null
let unTrayCheck: (() => void) | null = null
let unTrayMaint: (() => void) | null = null

const maint = ref<'' | 'docker' | 'wsl'>('')
const maintBusy = ref(false)

async function runMaintenance() {
  if (!maint.value || maintBusy.value) return
  const kind = maint.value
  maintBusy.value = true
  maint.value = ''
  store.toast(kind === 'wsl' ? '正在重启 WSL…' : '正在重启 Docker 引擎…', 'info')
  try {
    if (kind === 'wsl') await call('wsl_restart')
    else await call('engine_control', { action: 'restart' })
    store.toast(kind === 'wsl' ? 'WSL 已重启，正在重新连接' : 'Docker 引擎已重启')
    await store.refreshHealth()
  } catch (e) {
    store.toast(errorText(e), 'err')
  } finally {
    maintBusy.value = false
  }
}

async function trayCheckUpdate() {
  await checkUpdate()
  const phase = updateState.phase
  if (phase === 'available' || phase === 'downloading' || phase === 'ready') updateOpen.value = true
  else if (phase === 'uptodate') store.toast('已是最新版本')
  else if (phase === 'error') store.toast(`检查更新失败：${updateState.error || '网络异常'}`, 'err')
}

function fmtEventTime(ts: number) {
  const d = new Date(ts)
  return `${String(d.getHours()).padStart(2, '0')}:${String(d.getMinutes()).padStart(2, '0')}:${String(d.getSeconds()).padStart(2, '0')}`
}
const actionText: Record<string, string> = {
  die: '退出', exited: '退出', start: '启动', stop: '停止', restart: '重启',
  kill: '被终止', pause: '暂停', unpause: '恢复', create: '创建', destroy: '删除',
  rename: '重命名', update: '更新', oom: '内存溢出 (OOM)',
}

watch(() => store.apiOnline, (online) => { if (online) store.startEvents() })

onMounted(async () => {
  await loadCurrentVersion()
  try {
    await store.setupEventListeners()
  } catch (e) {
    console.warn('[wsldock] 事件监听不可用，任务日志将不会实时刷新', e)
  }
  try {
    const { listen } = await import('@tauri-apps/api/event')
    unTrayNav = await listen<string>('tray:navigate', (e) => {
      if (e.payload) router.push({ name: e.payload })
    })
    unTrayCheck = await listen('tray:check-update', () => { void trayCheckUpdate() })
    unTrayMaint = await listen<string>('tray:maintenance', (e) => {
      maint.value = e.payload === 'wsl' ? 'wsl' : 'docker'
    })
  } catch (e) {
    console.warn('[wsldock] 托盘事件监听不可用', e)
  }
  await store.init()
  if (store.prefixTemplate) {
    try { await call('proxy_set_prefix', { template: store.prefixTemplate }) } catch {}
  }
  healthTimer = setInterval(() => { if (!store.loading) store.refreshHealth() }, 15000)
  scheduleStartupCheck()
})

watch(() => store.effectiveTheme, (theme) => applyTheme(theme), { immediate: true })

function goto(name: string) { router.push({ name }) }
function isActive(name: string) { return route.name === name }
function metaOf(name: string) { return router.getRoutes().find(r => r.name === name)?.meta || {} }
</script>

<template>
  <div class="layout">
    <aside class="sidebar">
      <div class="brand">
        <span class="brand-mark"><AppIcon name="logo" :size="18" :stroke="1.8" /></span>
        <div>
          <div class="brand-name">wsldock</div>
          <div class="brand-sub">WSL2 · DOCKER</div>
        </div>
      </div>

      <div class="engine-pill">
        <span :class="['dot', store.apiOnline ? 'dot-ok' : store.loading ? 'dot-idle' : 'dot-err']" />
        <div style="min-width:0">
          <div class="pill-title truncate">{{ store.engineStatusText }}</div>
          <div class="pill-sub truncate">{{ store.distro || '未选择发行版' }}</div>
        </div>
      </div>

      <div class="nav-scroll">
        <template v-for="group in navGroups" :key="group.label">
          <div class="nav-group">
            <span>{{ group.label }}</span>
          </div>
          <a
            v-for="name in group.items" :key="name"
            class="nav-item" :class="{ active: isActive(name) }"
            @click="goto(name)"
          >
            <span class="icon"><AppIcon :name="(metaOf(name).icon as string) || name" :size="16" /></span>
            <span class="truncate">{{ metaOf(name).title }}</span>
          </a>
        </template>
      </div>

      <div class="sidebar-footer">
        <div class="row" style="gap:6px">
          <button class="btn btn-ghost btn-sm" style="flex:1; justify-content:flex-start" @click="store.refreshHealth()" :disabled="store.loading">
            <span v-if="store.loading" class="spinner" />
            <AppIcon v-else name="refresh" :size="14" />
            {{ store.loading ? '连接中' : '刷新状态' }}
          </button>
          <div class="theme-area">
            <button
              class="btn btn-ghost btn-icon btn-sm"
              title="外观主题"
              @click.stop="themeOpen = !themeOpen"
            >
              <AppIcon :name="themeIcon" :size="14" />
            </button>
            <div v-if="themeOpen" class="theme-menu">
              <div class="theme-menu-head">外观主题</div>
              <button
                v-for="o in themeOptions" :key="o.value"
                class="theme-menu-item"
                :class="{ active: store.themeMode === o.value }"
                @click.stop="chooseTheme(o.value)"
              >
                <AppIcon :name="o.icon" :size="14" />
                <span class="theme-menu-label">{{ o.label }}</span>
                <span class="theme-menu-desc">{{ o.desc }}</span>
                <AppIcon v-if="store.themeMode === o.value" name="check" :size="13" />
              </button>
            </div>
          </div>
        </div>
        <div class="row small muted" style="margin-top:8px; padding:0 4px">
          <span class="mono">v{{ updateState.current || '1.0.0' }}</span>
          <div class="spacer" />
          <span class="tag">Tauri 2</span>
        </div>
      </div>
    </aside>

    <div class="main">
      <header class="topbar">
        <div class="topbar-title">
          <span class="topbar-icon"><AppIcon :name="(route.meta.icon as string) || 'dashboard'" :size="16" /></span>
          <div style="min-width:0">
            <div class="t-title truncate">{{ pageTitle }}</div>
            <div class="t-sub truncate">{{ pageSub }}</div>
          </div>
        </div>
        <div class="spacer" />

        <button
          v-if="showUpdateChip"
          class="update-chip"
          :class="{ busy: updateState.phase === 'downloading' }"
          @click="updateOpen = true"
        >
          <span class="update-dot" />
          {{ updateChipText }}
        </button>

        <button class="btn btn-sm" title="全局搜索（Ctrl+K）" @click="palette?.open()">
          <AppIcon name="search" :size="14" />
          <span class="cp-hint">Ctrl K</span>
        </button>

        <div class="notif-area" style="position:relative">
          <button class="btn btn-sm btn-icon" title="Docker 事件通知" @click.stop="toggleNotif">
            <AppIcon name="bell" :size="15" />
            <span v-if="store.unreadEvents" class="notif-badge">{{ store.unreadEvents > 99 ? '99+' : store.unreadEvents }}</span>
          </button>
          <div v-if="notifOpen" class="notif-panel">
            <div class="panel-head" style="padding:10px 12px">
              <strong class="small" style="font-weight:600">Docker 事件</strong>
              <div class="spacer" />
              <button class="btn btn-sm btn-ghost" @click="store.clearEvents()">清空</button>
            </div>
            <div class="notif-list">
              <div v-if="!store.events.length" class="small muted" style="padding:24px; text-align:center">暂无事件</div>
              <div v-for="(ev, i) in store.events" :key="i" class="notif-item">
                <span class="small mono muted">{{ fmtEventTime(ev.time) }}</span>
                <span :class="['badge', 'small', ['die','exited','kill','oom','destroy'].includes(ev.action) ? 'badge-err' : 'badge-ok']">{{ actionText[ev.action] || ev.action }}</span>
                <span class="small truncate" style="min-width:0">{{ ev.actor || ev.attrs.name || ev.type }}</span>
              </div>
            </div>
          </div>
        </div>

        <span :class="['badge', store.apiOnline ? 'badge-ok' : 'badge-err']">
          <span :class="['dot', store.apiOnline ? 'dot-ok' : 'dot-err']" />
          {{ store.engineStatusText }}
        </span>
      </header>

      <main class="content">
        <router-view v-slot="{ Component }">
          <component :is="Component" />
        </router-view>
      </main>
    </div>

    <TaskDrawer />
    <CommandPalette ref="palette" />
    <UpdateDialog v-model:open="updateOpen" />
    <ConfirmDialog
      :open="!!maint"
      :title="maint === 'wsl' ? '重启 WSL' : '重启 Docker 引擎'"
      :message="maint === 'wsl'
        ? '将执行 wsl --shutdown，终止机器上所有 WSL 发行版，再重新启动所选发行版与 Docker 引擎。\n\n运行中的容器会中断，其他发行版里的任务也会被终止。'
        : '将重启发行版内的 Docker 守护进程，运行中的容器会短暂中断，完成后自动尝试重连。'"
      confirm-text="确认重启" danger
      @confirm="runMaintenance" @cancel="maint = ''"
    />

    <div class="toast-area">
      <div v-for="t in store.toasts" :key="t.id" :class="['toast', `toast-${t.type}`]" @click="store.dismissToast(t.id)">
        <span class="toast-dot" />
        <span>{{ t.text }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
/* 主题快捷菜单（从侧栏底部向上弹出） */
.theme-area { position: relative; }
.theme-menu {
  position: absolute;
  bottom: calc(100% + 8px);
  right: 0;
  width: 210px;
  padding: 6px;
  display: flex;
  flex-direction: column;
  gap: 2px;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius);
  box-shadow: var(--shadow-lg);
  z-index: 80;
}
.theme-menu-head {
  padding: 6px 8px;
  font-size: 11px;
  color: var(--muted);
  font-weight: 600;
  letter-spacing: .04em;
}
.theme-menu-item {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  height: 30px;
  padding: 0 8px;
  background: transparent;
  border: none;
  border-radius: 6px;
  cursor: pointer;
  color: var(--text-2);
  font-size: 12px;
  text-align: left;
}
.theme-menu-item:hover { background: var(--panel-2); color: var(--text); }
.theme-menu-item.active { background: var(--accent-soft); color: var(--accent-2); }
.theme-menu-label { font-weight: 500; white-space: nowrap; }
.theme-menu-desc { margin-left: auto; font-size: 10px; color: var(--faint); }

.notif-badge {
  position: absolute;
  top: -5px;
  right: -5px;
  background: var(--danger);
  color: #fff;
  border-radius: 999px;
  font-size: 9px;
  line-height: 1;
  padding: 2px 4px;
  font-weight: 600;
  border: 2px solid var(--bg);
}
.notif-panel {
  position: absolute;
  right: 0;
  top: calc(100% + 8px);
  width: 340px;
  max-height: 420px;
  display: flex;
  flex-direction: column;
  background: var(--panel);
  border: 1px solid var(--border-strong);
  border-radius: var(--radius);
  box-shadow: var(--shadow-lg);
  z-index: 60;
  overflow: hidden;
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

.cp-hint { font-size: 10px; color: var(--faint); letter-spacing: .02em; }

.update-chip {
  display: inline-flex;
  align-items: center;
  gap: 7px;
  height: 28px;
  padding: 0 11px;
  border-radius: 99px;
  border: 1px solid var(--border-accent);
  background: var(--accent-soft);
  color: var(--accent-2);
  font-size: 12px;
  font-weight: 550;
  cursor: pointer;
  transition: background .15s ease, border-color .15s ease;
}
.update-chip:hover { background: color-mix(in srgb, var(--accent) 18%, transparent); }
.update-dot {
  width: 6px; height: 6px; border-radius: 50%;
  background: var(--accent-2);
  box-shadow: 0 0 0 3px color-mix(in srgb, var(--accent) 18%, transparent);
}
.update-chip.busy .update-dot { animation: blink 1s ease infinite; }
@keyframes blink { 50% { opacity: .3; } }

.toast-area {
  position: fixed;
  right: 18px;
  bottom: 18px;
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
  max-width: 400px;
  padding: 10px 14px;
  border-radius: var(--radius);
  background: var(--panel);
  border: 1px solid var(--border-strong);
  box-shadow: var(--shadow-lg);
  font-size: 12.5px;
  cursor: pointer;
  animation: toast-in .18s ease-out;
}
@keyframes toast-in {
  from { opacity: 0; transform: translateY(8px); }
  to { opacity: 1; transform: translateY(0); }
}
.toast-dot { width: 7px; height: 7px; border-radius: 50%; flex: none; }
.toast-ok .toast-dot { background: var(--success); }
.toast-err .toast-dot { background: var(--danger); }
.toast-info .toast-dot { background: var(--accent); }
</style>
