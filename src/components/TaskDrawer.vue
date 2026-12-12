<script setup lang="ts">
import { ref, computed } from 'vue'
import { useAppStore } from '@/stores/app'
import AppIcon from '@/components/AppIcon.vue'

const store = useAppStore()
const open = ref(false)
const activeTasks = computed(() => store.tasks.filter(t => t.status === 'running'))
const allTasks = computed(() => store.tasks)
</script>

<template>
  <div v-if="activeTasks.length" class="drawer" v-show="open">
    <div class="drawer-header">
      <strong>任务中心</strong>
      <div class="spacer" />
      <button class="btn btn-sm btn-icon" @click="open = false"><AppIcon name="close" :size="13" /></button>
    </div>
    <div class="drawer-body">
      <div v-for="t in allTasks" :key="t.id" class="task-item">
        <div class="row">
          <span v-if="t.status === 'running'" class="spinner" />
          <span v-else-if="t.status === 'succeeded'" style="color:var(--success)">✓</span>
          <span v-else style="color:var(--danger)">✗</span>
          <strong class="small">{{ t.title }}</strong>
          <div class="spacer" />
          <span class="small muted">{{ t.status }}</span>
        </div>
        <div v-if="t.error" class="small" style="color:var(--danger); margin-top:6px">{{ t.error }}</div>
        <div v-if="t.logs.length" class="task-log">{{ t.logs.join('\n') }}</div>
      </div>
    </div>
  </div>

  <button v-if="activeTasks.length && !open" class="task-fab" @click="open = true">
    <span class="spinner" />
    {{ activeTasks.length }} 个任务进行中
  </button>
</template>

<style scoped>
.task-fab {
  position: fixed;
  bottom: 20px;
  left: 50%;
  transform: translateX(-50%);
  z-index: 80;
  display: inline-flex;
  align-items: center;
  gap: 8px;
  height: 36px;
  padding: 0 16px;
  border-radius: 99px;
  border: 1px solid var(--border-strong);
  background: var(--panel);
  color: var(--text);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
  box-shadow: var(--shadow-lg);
}
</style>
