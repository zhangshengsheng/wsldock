<script setup lang="ts">
import { ref, watch } from 'vue'
import { useRoute, useRouter } from 'vue-router'
import AppIcon from '@/components/AppIcon.vue'
import NetworksView from '@/views/NetworksView.vue'
import VolumesView from '@/views/VolumesView.vue'

const route = useRoute()
const router = useRouter()
const tab = ref(route.query.tab === 'volumes' ? 'volumes' : 'networks')

watch(() => route.query.tab, (v) => {
  tab.value = v === 'volumes' ? 'volumes' : 'networks'
})

function setTab(t: 'networks' | 'volumes') {
  tab.value = t
  router.replace({ name: 'resources', query: { tab: t } })
}
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div>
        <div class="page-title">网络与数据卷</div>
        <div class="page-sub">Docker 资源统一管理，按类型切换查看</div>
      </div>
      <div class="page-actions">
        <div class="seg">
          <button class="seg-item" :class="{ active: tab === 'networks' }" @click="setTab('networks')">
            <AppIcon name="networks" :size="13" /> 网络
          </button>
          <button class="seg-item" :class="{ active: tab === 'volumes' }" @click="setTab('volumes')">
            <AppIcon name="volumes" :size="13" /> 数据卷
          </button>
        </div>
      </div>
    </div>

    <NetworksView v-if="tab === 'networks'" />
    <VolumesView v-else />
  </div>
</template>
