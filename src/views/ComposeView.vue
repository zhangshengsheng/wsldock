<script setup lang="ts">
import { ref, computed, onMounted } from 'vue'
import { call } from '@/services/tauri'
import type { Container } from '@/types'

const containers = ref<Container[]>([])
const loading = ref(false)
const expanded = ref<Set<string>>(new Set())
const notice = ref('')

const projects = computed(() => {
  const map = new Map<string, Container[]>()
  for (const c of containers.value) {
    if (c.compose_project) {
      if (!map.has(c.compose_project)) map.set(c.compose_project, [])
      map.get(c.compose_project)!.push(c)
    }
  }
  return [...map.entries()].map(([name, cs]) => ({
    name,
    containers: cs,
    running: cs.filter(c => c.state === 'running').length,
  })).sort((a, b) => a.name.localeCompare(b.name))
})

const standalone = computed(() => containers.value.filter(c => !c.compose_project))

async function load() {
  loading.value = true
  try { containers.value = await call<Container[]>('docker_list_containers', { all: true }) }
  catch { containers.value = [] }
  finally { loading.value = false }
}

function toggle(name: string) {
  const s = new Set(expanded.value)
  s.has(name) ? s.delete(name) : s.add(name)
  expanded.value = s
}

onMounted(load)
</script>

<template>
  <div>
    <div class="row"><div><div class="page-title">Compose 项目</div><div class="page-sub">按 Compose label 自动分组</div></div>
      <div class="spacer"/><button class="btn btn-sm" @click="load" :disabled="loading">🔄 刷新</button></div>
    <div v-if="notice" class="badge badge-ok" style="margin-top:12px">{{ notice }}</div>
    <div v-if="loading" class="row" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <template v-else>
      <div v-if="!projects.length" class="empty"><div class="empty-icon">▤</div>未发现 Compose 项目<div class="small">使用 docker compose up 启动的项目会自动显示在这里</div></div>
      <div v-for="p in projects" :key="p.name" class="card" style="margin-top:14px">
        <div class="row">
          <strong style="font-size:15px">项目：{{ p.name }}</strong>
          <span :class="['badge', p.running === p.containers.length ? 'badge-ok' : 'badge-warn']">{{ p.running }}/{{ p.containers.length }} 运行</span>
          <div class="spacer"/>
          <button class="btn btn-sm" @click="toggle(p.name)">{{ expanded.has(p.name) ? '收起' : '展开' }} 服务</button>
        </div>
        <div v-if="expanded.has(p.name)" style="margin-top:12px">
          <div v-for="c in p.containers" :key="c.id" class="row small" style="padding:8px; border-top:1px solid var(--border)">
            <span :class="['badge', c.state === 'running' ? 'badge-ok' : 'badge-warn']">{{ c.state }}</span>
            <strong>{{ c.name }}</strong><span class="muted">{{ c.image }}</span>
            <div class="spacer"/><span class="mono muted">{{ c.id.slice(0,12) }}</span>
          </div>
        </div>
      </div>
      <div v-if="standalone.length" class="card" style="margin-top:14px">
        <div class="card-title">独立容器（非 Compose）</div>
        <div class="small muted">{{ standalone.length }} 个 · 前往「容器」页面管理</div>
      </div>
    </template>
    <div class="small muted" style="margin-top:12px">Compose up/down/logs 等直接操作规划于 V0.3 后续版本；当前自动按 com.docker.compose.project 标签分组。</div>
  </div>
</template>
