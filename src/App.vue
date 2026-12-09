<script setup lang="ts">
import { onMounted, ref, computed, watch } from 'vue'
import { useRouter, useRoute } from 'vue-router'
import { getVersion } from '@tauri-apps/api/app'
import { useAppStore } from '@/stores/app'
import { call } from '@/services/tauri'
import TaskDrawer from '@/components/TaskDrawer.vue'
import AppIcon from '@/components/AppIcon.vue'

const appVersion = ref('')

const router = useRouter()
const route = useRoute()
const store = useAppStore()

const navGroups = [
  { label: '工作区', icon: 'workspace', items: ['dashboard', 'containers', 'compose', 'images', 'networks', 'volumes'] },
  { label: '系统', icon: 'system', items: ['system', 'migration', 'settings'] },
]

const pageTitle = computed(() => (route.meta.title as string) || 'wsldock')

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
          <button class="btn" :title="store.dark ? '切换到浅色' : '切换到深色'" @click="store.dark = !store.dark">
            {{ store.dark ? '☀' : '🌙' }}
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
        <span :class="['badge', store.apiOnline ? 'badge-ok' : 'badge-err']">
          <span :class="['dot', store.apiOnline ? 'dot-ok' : 'dot-err']" />
          {{ store.engineStatusText }}
        </span>
        <span v-if="store.health?.docker_version" class="small muted mono">{{ store.health.docker_version }}</span>
        <button class="btn btn-sm" @click="store.refreshHealth()"><AppIcon name="refresh" :size="14" /> 刷新</button>
      </header>

      <main class="content">
        <router-view v-slot="{ Component }">
          <component :is="Component" />
        </router-view>
      </main>
    </div>

    <TaskDrawer />
  </div>
</template>
