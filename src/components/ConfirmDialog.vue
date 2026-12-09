<script setup lang="ts">
import { ref, computed } from 'vue'

const props = defineProps<{
  open: boolean
  title: string
  message: string
  confirmText?: string
  danger?: boolean
  requirePhrase?: string
}>()
const emit = defineEmits<{ confirm: []; cancel: [] }>()

const typed = ref('')
const canConfirm = computed(() => !props.requirePhrase || typed.value.trim() === props.requirePhrase)

function doConfirm() {
  if (!canConfirm.value) return
  emit('confirm')
  typed.value = ''
}
function doCancel() {
  typed.value = ''
  emit('cancel')
}
</script>

<template>
  <div v-if="open" class="overlay" @click.self="doCancel">
    <div class="modal">
      <h3>{{ title }}</h3>
      <p class="small" style="white-space:pre-wrap; line-height:1.6">{{ message }}</p>
      <div v-if="requirePhrase" class="field" style="margin-top:16px">
        <label>请输入确认短语：<code class="mono">{{ requirePhrase }}</code></label>
        <input v-model="typed" class="input mono" :placeholder="requirePhrase" />
      </div>
      <div class="modal-actions">
        <button class="btn" @click="doCancel">取消</button>
        <button :class="['btn', danger ? 'btn-danger' : 'btn-primary']" :disabled="!canConfirm" @click="doConfirm">
          {{ confirmText || '确认' }}
        </button>
      </div>
    </div>
  </div>
</template>
