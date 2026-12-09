<script setup lang="ts">
import { ref, onMounted } from 'vue'
import { callRetry, call, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import ConfirmDialog from '@/components/ConfirmDialog.vue'

const store = useAppStore()
const items = ref<any[]>([])
const loading = ref(false)
const error = ref('')
const notice = ref('')
const removeTarget = ref<any | null>(null)

// 创建网络
const createOpen = ref(false)
const createName = ref('')
const createDriver = ref('bridge')
const createBusy = ref(false)
const createErr = ref('')

async function load() {
  loading.value = true; error.value = ''
  try { items.value = await callRetry<any[]>('docker_list_networks') }
  catch (e) { error.value = errorText(e) }
  finally { loading.value = false }
}

async function doCreate() {
  if (!createName.value.trim() || createBusy.value) return
  createBusy.value = true; createErr.value = ''
  try {
    await call('docker_create_network', { name: createName.value.trim(), driver: createDriver.value })
    notice.value = `✓ 已创建网络「${createName.value.trim()}」`
    createOpen.value = false
    await load()
  } catch (e) { createErr.value = errorText(e) }
  finally { createBusy.value = false }
}

async function doRemove() {
  if (!removeTarget.value) return
  try {
    await call('docker_remove_network', { id: removeTarget.value.id })
    notice.value = `✓ 已删除网络「${removeTarget.value.name}」`
    await load()
  } catch (e) { error.value = errorText(e) }
  finally { removeTarget.value = null }
}

onMounted(load)
</script>

<template>
  <div>
    <div class="row"><div><div class="page-title">网络</div><div class="page-sub">Docker 网络概览</div></div>
      <div class="spacer"/>
      <button class="btn btn-sm btn-primary" @click="createOpen=true">＋ 创建网络</button>
      <button class="btn btn-sm" @click="load" :disabled="loading">🔄 刷新</button></div>
    <div v-if="error" class="error-panel" style="margin-top:12px">{{ error }} <button class="btn btn-sm" @click="load">重试</button></div>
    <div v-if="notice" class="badge badge-ok" style="margin-top:12px">{{ notice }}</div>
    <div v-if="loading" class="row" style="margin:20px 0"><span class="spinner"/> 加载中...</div>
    <div v-else-if="!items.length" class="empty"><div class="empty-icon">◎</div>暂无网络</div>
    <div v-else class="card" style="margin-top:14px; overflow-x:auto">
      <table class="table"><thead><tr><th>名称</th><th>ID</th><th>Driver</th><th>Scope</th><th style="width:110px">操作</th></tr></thead>
        <tbody>
          <tr v-for="n in items" :key="n.id">
            <td><strong>{{ n.name }}</strong></td>
            <td class="mono small">{{ n.id.slice(0,12) }}</td>
            <td>{{ n.driver }}</td>
            <td>{{ n.scope }}</td>
            <td>
              <button
                v-if="!['bridge','host','none'].includes(n.name)"
                class="btn btn-sm btn-danger"
                @click="removeTarget=n"
              >🗑 删除</button>
              <span v-else class="small muted">内置</span>
            </td>
          </tr>
        </tbody>
      </table>
    </div>

    <!-- 创建网络弹窗 -->
    <div v-if="createOpen" class="overlay" @click.self="createOpen=false">
      <div class="modal" style="width:min(440px,92vw)">
        <h3>＋ 创建网络</h3>
        <div class="field" style="margin-top:12px">
          <label>网络名称</label>
          <input v-model="createName" class="input mono" placeholder="my-network" @keyup.enter="doCreate" />
        </div>
        <div class="field">
          <label>驱动</label>
          <select v-model="createDriver" class="select">
            <option value="bridge">bridge（默认桥接）</option>
            <option value="overlay">overlay（跨主机）</option>
            <option value="macvlan">macvlan（直通物理网络）</option>
          </select>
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
      title="确认删除网络"
      :message="`即将删除网络「${removeTarget?.name}」。连接在该网络上的容器会失去此网络的连通性。`"
      confirm-text="确认删除" danger
      @confirm="doRemove" @cancel="removeTarget=null"
    />
  </div>
</template>
