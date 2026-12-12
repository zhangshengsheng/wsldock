<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { callRetry, call, errorText } from '@/services/tauri'
import ConfirmDialog from '@/components/ConfirmDialog.vue'
import AppIcon from '@/components/AppIcon.vue'

const items = ref<any[]>([])
const loading = ref(false)
const error = ref('')
const notice = ref('')
const removeTarget = ref<any | null>(null)

// 创建卷
const createOpen = ref(false)
const createName = ref('')
const createBusy = ref(false)
const createErr = ref('')

async function load() {
  loading.value = true; error.value = ''
  try { items.value = await callRetry<any[]>('docker_list_volumes') }
  catch (e) { error.value = errorText(e) }
  finally { loading.value = false }
}

async function doCreate() {
  if (!createName.value.trim() || createBusy.value) return
  createBusy.value = true; createErr.value = ''
  try {
    await call('docker_create_volume', { name: createName.value.trim() })
    notice.value = `已创建数据卷「${createName.value.trim()}」`
    createOpen.value = false
    await load()
  } catch (e) { createErr.value = errorText(e) }
  finally { createBusy.value = false }
}

async function doRemove() {
  if (!removeTarget.value) return
  try {
    await call('docker_remove_volume', { name: removeTarget.value.name })
    notice.value = `已删除数据卷「${removeTarget.value.name}」`
    await load()
  } catch (e) { error.value = errorText(e) }
  finally { removeTarget.value = null }
}

onMounted(load)
</script>

<template>
  <div>
    <div class="toolbar">
      <AppIcon name="volumes" :size="15" style="color: var(--muted)" />
      <span class="small muted">共 {{ items.length }} 个数据卷</span>
      <div class="spacer" />
      <button class="btn btn-primary" @click="createOpen=true"><AppIcon name="play" :size="13" /> 创建数据卷</button>
      <button class="btn btn-icon" title="刷新" @click="load" :disabled="loading">
        <span v-if="loading" class="spinner" />
        <AppIcon v-else name="refresh" :size="14" />
      </button>
    </div>

    <div v-if="error" class="error-panel" style="margin-top:12px">{{ error }} <button class="btn btn-sm" @click="load">重试</button></div>
    <div v-if="notice" class="badge badge-ok" style="margin-top:12px; align-self:flex-start">{{ notice }}</div>
    <div v-if="loading" class="row muted" style="margin:24px 0"><span class="spinner"/> 加载中...</div>
    <div v-else-if="!items.length" class="empty">
      <div class="empty-icon"><AppIcon name="volumes" :size="24" /></div>
      <div class="empty-title">暂无数据卷</div>
      <div class="empty-desc">数据卷用于持久化容器数据，删除后数据无法恢复</div>
    </div>
    <div v-else class="table-wrap" style="margin-top:12px">
      <table class="table">
        <thead><tr><th>名称</th><th>驱动</th><th>挂载点</th><th style="width:100px"></th></tr></thead>
        <tbody>
          <tr v-for="v in items" :key="v.name">
            <td><strong>{{ v.name }}</strong></td>
            <td><span class="tag">{{ v.driver }}</span></td>
            <td class="mono small muted truncate" style="max-width:480px">{{ v.mountpoint }}</td>
            <td>
              <div class="actions">
                <button class="btn btn-sm btn-danger" @click="removeTarget=v">删除</button>
              </div>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- 创建卷弹窗 -->
    <div v-if="createOpen" class="overlay" @click.self="createOpen=false">
      <div class="modal" style="width:min(440px,92vw)">
        <h3>创建数据卷</h3>
        <div class="field" style="margin-top:12px">
          <label>卷名称</label>
          <input v-model="createName" class="input mono" placeholder="my-data" @keyup.enter="doCreate" />
        </div>
        <div v-if="createErr" class="error-panel" style="margin-top:12px">{{ createErr }}</div>
        <div class="modal-actions">
          <button class="btn" @click="createOpen=false">取消</button>
          <button class="btn btn-primary" :disabled="createBusy || !createName.trim()" @click="doCreate">
            <span v-if="createBusy" class="spinner" /> 创建
          </button>
        </div>
      </div>
    </div>

    <ConfirmDialog
      :open="removeTarget !== null"
      title="确认删除数据卷"
      :message="`即将删除数据卷「${removeTarget?.name}」。\n\n卷内全部数据将被永久删除且无法恢复！请确认没有容器仍在使用此卷。`"
      confirm-text="确认删除" danger
      @confirm="doRemove" @cancel="removeTarget=null"
    />
  </div>
</template>
