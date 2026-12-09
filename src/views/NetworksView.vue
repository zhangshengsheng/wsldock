<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { callRetry, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'

const store = useAppStore()
const items = ref<any[]>([])
const loading = ref(false)
const error = ref('')
async function load() {
  loading.value = true; error.value = ''
  try { items.value = await callRetry<any[]>('docker_list_networks') }
  catch (e) { error.value = errorText(e) }
  finally { loading.value = false }
}
onMounted(load)
</script>

<template>
  <div>
    <div class="row"><div><div class="page-title">网络</div><div class="page-sub">Docker 网络概览</div></div>
      <div class="spacer"/><button class="btn btn-sm" @click="load" :disabled="loading">🔄 刷新</button></div>
    <div v-if="error" class="error-panel" style="margin-top:12px">{{ error }} <button class="btn btn-sm" @click="load">重试</button></div>
    <div v-if="loading" class="row" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <div v-else-if="!items.length" class="empty"><div class="empty-icon">◎</div>暂无网络</div>
    <div v-else class="card" style="margin-top:14px; overflow-x:auto">
      <table class="table"><thead><tr><th>名称</th><th>ID</th><th>Driver</th><th>Scope</th></tr></thead>
        <tbody><tr v-for="n in items" :key="n.id"><td><strong>{{ n.name }}</strong></td><td class="mono small">{{ n.id.slice(0,12) }}</td><td>{{ n.driver }}</td><td>{{ n.scope }}</td></tr></tbody>
      </table>
    </div>
    <div class="small muted" style="margin-top:12px">创建/删除网络、连接容器等能力规划于 V0.3 后续版本</div>
  </div>
</template>
