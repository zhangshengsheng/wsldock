<script setup lang="ts">
import { ref, computed, onMounted, watch } from 'vue'
import { call, callRetry, errorText, AppError } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import RunContainerDialog from '@/components/RunContainerDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import { useRouter } from 'vue-router'
import type { ImageInfo } from '@/types'

const store = useAppStore()
const router = useRouter()
const images = ref<ImageInfo[]>([])
const query = ref('')
const loading = ref(false)
const error = ref('')
const pullName = ref('')
const pulling = ref(false)
const pullLog = ref<string[]>([])
const previewName = ref('')
const removeTarget = ref<ImageInfo | null>(null)
const runTarget = ref<ImageInfo | null>(null)
const notice = ref('')

const filtered = computed(() => {
  const q = query.value.toLowerCase()
  return images.value.filter(i => !q || i.name.toLowerCase().includes(q) || i.id.includes(q))
})

async function load() {
  loading.value = true; error.value = ''
  try { images.value = await callRetry<ImageInfo[]>('docker_list_images') }
  catch (e) {
    error.value = errorText(e) + (store.apiOnline ? '' : ' · 引擎未连接，请先在「设置」中启动引擎')
  }
  finally { loading.value = false }
}

async function pull() {
  if (!pullName.value.trim()) return
  pulling.value = true; pullLog.value = [`⬇ 拉取 ${pullName.value}...`]
  try {
    const lines = await call<string[]>('docker_pull_image', { image: pullName.value.trim() })
    pullLog.value = [...pullLog.value, ...lines, '✓ 拉取完成']
    pullName.value = ''
    await load()
  } catch (e) {
    const err = e as AppError
    pullLog.value = [...pullLog.value, `✗ ${err.message}`, err.detail || '']
  } finally { pulling.value = false }
}

async function preview() {
  if (!pullName.value.trim()) return
  try {
    const result = await call<string>('proxy_preview', { image: pullName.value.trim(), template: store.prefixTemplate })
    previewName.value = result
  } catch { previewName.value = pullName.value }
}

function onRunDone(name: string) {
  notice.value = `容器「${name}」已创建`
  setTimeout(() => { notice.value = '' }, 6000)
}

async function doRemove() {
  if (!removeTarget.value) return
  try {
    await call('docker_remove_image', { id: removeTarget.value.id, force: true })
    await load()
  } catch (e) { error.value = (e as Error).message }
  finally { removeTarget.value = null }
}

// 引擎上线后自动补拉，避免用户看到错误面板后还得手动重试
watch(() => store.apiOnline, (online) => { if (online && !images.value.length) load() })
onMounted(load)
</script>

<template>
  <div>
    <div class="row">
      <div><div class="page-title">镜像</div><div class="page-sub">拉取与管理本地镜像</div></div>
      <div class="spacer" />
      <button class="btn btn-sm" @click="load" :disabled="loading">🔄 刷新</button>
    </div>

    <div v-if="notice" class="badge badge-ok" style="margin-top:10px">
      ✓ {{ notice }}
      <a class="link" @click="router.push({ name: 'containers' })">查看容器 →</a>
    </div>

    <div v-if="store.prefixTemplate && store.prefixTemplate !== '{image}'" class="badge badge-info" style="margin-top:10px">
      ✓ 镜像前缀代理已启用：拉取时自动应用 <code class="mono">{{ store.prefixTemplate }}</code>
    </div>

    <!-- 拉取区 -->
    <div class="card" style="margin-top:14px">
      <div class="card-title">拉取镜像</div>
      <div class="row">
        <input v-model="pullName" class="input" style="max-width:420px" placeholder="例如 nginx:latest 或 ghcr.io/user/img:tag" @keyup.enter="pull" @blur="preview" />
        <button class="btn btn-primary" @click="pull" :disabled="pulling || !pullName.trim()">⬇ 拉取</button>
        <span v-if="previewName && previewName !== pullName" class="small muted">实际: <code class="mono">{{ previewName }}</code></span>
      </div>
      <div v-if="pulling" class="row" style="margin-top:10px"><span class="spinner"/> 拉取中...</div>
      <div v-if="pullLog.length" class="log-viewer" style="margin-top:12px; max-height:200px">{{ pullLog.join('\n') }}</div>
      <div class="small muted" style="margin-top:10px">国内拉取困难可在「设置 → 镜像代理」配置加速前缀或 registry-mirrors</div>
    </div>

    <div v-if="error" class="error-panel" style="margin-top:12px">{{ error }} <button class="btn btn-sm" @click="load">重试</button></div>

    <div class="card" style="margin-top:14px; padding:12px">
      <div class="row">
        <input v-model="query" class="input" style="max-width:280px" placeholder="搜索镜像名称 / ID" />
        <div class="spacer"/><span class="small muted">共 {{ filtered.length }} 个镜像</span>
      </div>
    </div>

    <div v-if="loading" class="row" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <div v-else-if="!store.apiOnline" class="empty"><div class="empty-icon">🔌</div>引擎未连接</div>
    <div v-else-if="images.length === 0" class="empty"><div class="empty-icon">▥</div>暂无本地镜像<div class="small">在上方输入镜像名拉取</div></div>
    <div v-else-if="filtered.length === 0" class="empty"><div class="empty-icon">🔍</div>没有匹配的镜像</div>
    <div v-else class="card" style="margin-top:14px; overflow-x:auto">
      <table class="table">
        <thead><tr><th>Repository:Tag</th><th>Image ID</th><th>大小</th><th>创建时间</th><th>容器</th><th>操作</th></tr></thead>
        <tbody>
          <tr v-for="i in filtered" :key="i.id">
            <td><strong>{{ i.name }}</strong></td>
            <td class="mono small">{{ i.id }}</td>
            <td class="small">{{ i.size_text }}</td>
            <td class="small muted">{{ new Date(i.created*1000).toLocaleDateString() }}</td>
            <td>{{ i.containers }}</td>
            <td>
              <div class="row" style="gap:6px">
                <button class="btn btn-sm btn-primary" @click="runTarget=i"><AppIcon name="play" :size="12" /> 运行</button>
                <button class="btn btn-sm btn-danger" @click="removeTarget=i"><AppIcon name="trash" :size="12" /> 删除</button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <RunContainerDialog
      :open="!!runTarget"
      :image="runTarget?.name || ''"
      @close="runTarget = null"
      @done="onRunDone"
    />

    <ConfirmDialog
      :open="!!removeTarget"
      title="确认删除镜像"
      :message="`即将删除镜像「${removeTarget?.name}」(${removeTarget?.id})。\n如被容器使用，请先停止并删除相关容器。此操作不可撤销。`"
      confirm-text="确认删除" danger
      @confirm="doRemove" @cancel="removeTarget=null"
    />
  </div>
</template>
