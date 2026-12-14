<script setup lang="ts">
import { computed, ref } from 'vue'
import RunContainerDialog from '@/components/RunContainerDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import type { RunPrefill } from '@/components/RunContainerDialog.vue'
import { call, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'
import { apps, categories, countByCategory } from '@/data/apps'
import type { CategoryId, StoreApp } from '@/data/apps'

const store = useAppStore()

const query = ref('')
const activeCategory = ref<CategoryId | 'all'>('all')
const onlyFeatured = ref(false)
const deployingKey = ref('')

const featuredApps = computed(() => apps.filter(a => a.featured).slice(0, 8))
const currentCategory = computed(() => categories.find(c => c.id === activeCategory.value))
const showFeatured = computed(() => !query.value.trim() && activeCategory.value === 'all' && !onlyFeatured.value)

const visibleApps = computed(() => {
  const q = query.value.trim().toLowerCase()
  return apps.filter((a) => {
    if (activeCategory.value !== 'all' && a.category !== activeCategory.value) return false
    if (onlyFeatured.value && !a.featured) return false
    if (!q) return true
    const haystack = [a.name, a.desc, a.image, a.key, categoryLabel(a.category), ...a.tags]
    return haystack.some(s => s.toLowerCase().includes(q))
  })
})

function categoryLabel(id: CategoryId) {
  return categories.find(c => c.id === id)?.label || id
}

function chooseCategory(id: CategoryId | 'all') {
  activeCategory.value = id
}

async function deploy(app: StoreApp) {
  if (deployingKey.value) return
  // 商店里的镜像可能尚未拉取：先查本地，缺失时自动拉取（走已配置的加速前缀）
  deployingKey.value = app.key
  try {
    const images = await call<{ name: string }[]>('docker_list_images', {})
    const wanted = app.image.includes(':') ? app.image : `${app.image}:latest`
    const exists = images.some(i => i.name === app.image || i.name === wanted)
    if (!exists) {
      store.toast(`首次安装「${app.name}」，正在拉取镜像 ${app.image}…`, 'info')
      await call<string[]>('docker_pull_image', { image: app.image })
      store.toast(`镜像 ${app.image} 拉取完成`, 'ok')
    }
  } catch (e) {
    store.toast(`镜像拉取失败：${errorText(e)}`, 'err')
    deployingKey.value = ''
    return
  }
  deployingKey.value = ''
  runImage.value = app.image
  runPrefill.value = {
    name: app.prefill.name || app.key,
    cmdText: app.prefill.cmdText || '',
    envs: [...(app.prefill.envs || [])],
    binds: [...(app.prefill.binds || [])],
    ports: [...(app.prefill.ports || [])],
    restart_policy: app.prefill.restart_policy || 'unless-stopped',
    working_dir: app.prefill.working_dir || '',
    network: app.prefill.network || 'default',
    auto_remove: app.prefill.auto_remove || false,
    privileged: app.prefill.privileged || false,
    tty: app.prefill.tty || false,
    gpus: app.prefill.gpus || false,
  } as RunPrefill
  runOpen.value = true
}

const runOpen = ref(false)
const runImage = ref('')
const runPrefill = ref<RunPrefill | null>(null)

function onDone() {
  setTimeout(() => { runOpen.value = false }, 300)
}
</script>

<template>
  <div class="page store-page">
    <div class="page-head">
      <div>
        <div class="page-title">应用商店</div>
        <div class="page-sub">按分类浏览精选自托管应用，一键拉取镜像并创建容器</div>
      </div>
      <div class="page-actions">
        <span class="tag">{{ apps.length }} 款应用 · {{ categories.length }} 个分类</span>
      </div>
    </div>

    <!-- 精选区 -->
    <div v-if="showFeatured" class="featured">
      <div class="section-head">
        <AppIcon name="star" :size="14" />
        <span>本周精选</span>
        <span class="small muted">热门且易上手，点击即可安装</span>
      </div>
      <div class="feature-grid">
        <div v-for="app in featuredApps" :key="app.key" class="feature-card" :class="`tone-${app.category}`">
          <div class="feature-icon"><AppIcon :name="app.icon" :size="17" /></div>
          <div class="feature-name">{{ app.name }}</div>
          <div class="small muted feature-desc">{{ app.desc }}</div>
          <div class="feature-foot">
            <code class="mini-image mono">{{ app.image }}</code>
            <button
              class="btn btn-sm btn-primary"
              :disabled="deployingKey === app.key"
              @click="deploy(app)"
            >
              <AppIcon v-if="deployingKey === app.key" name="refresh" :size="12" />
              {{ deployingKey === app.key ? '拉取中' : '安装' }}
            </button>
          </div>
        </div>
      </div>
    </div>

    <div class="store-layout">
      <!-- 分类侧栏 -->
      <aside class="cat-rail">
        <div class="rail-title">应用分类</div>
        <button
          class="cat-item"
          :class="{ active: activeCategory === 'all' }"
          @click="chooseCategory('all')"
        >
          <AppIcon name="layers" :size="15" />
          <span class="cat-label">全部应用</span>
          <span class="cat-count">{{ countByCategory('all') }}</span>
        </button>
        <button
          v-for="c in categories"
          :key="c.id"
          class="cat-item"
          :class="{ active: activeCategory === c.id }"
          :title="c.desc"
          @click="chooseCategory(c.id)"
        >
          <AppIcon :name="c.icon" :size="15" />
          <span class="cat-label">{{ c.label }}</span>
          <span class="cat-count">{{ countByCategory(c.id) }}</span>
        </button>
        <div class="rail-note small muted">
          所有应用均在本地 Docker 中运行，数据由你掌控。
        </div>
      </aside>

      <!-- 应用列表 -->
      <section class="store-main">
        <div class="toolbar">
          <div class="search-box search-field">
            <AppIcon name="search" :size="14" />
            <input v-model="query" class="input" placeholder="搜索应用、镜像或标签…" />
          </div>
          <div class="seg">
            <button class="seg-item" :class="{ active: !onlyFeatured }" @click="onlyFeatured = false">全部</button>
            <button class="seg-item" :class="{ active: onlyFeatured }" @click="onlyFeatured = true">仅看精选</button>
          </div>
        </div>

        <div class="result-head">
          <div class="result-title">{{ currentCategory?.label || '全部应用' }}</div>
          <span class="small muted">
            {{ visibleApps.length }} 款 · {{ currentCategory?.desc || '覆盖工作、娱乐、开发与效率场景' }}
          </span>
        </div>

        <div v-if="visibleApps.length" class="tpl-grid">
          <button
            v-for="app in visibleApps"
            :key="app.key"
            class="tpl-card"
            :class="`tone-${app.category}`"
            :disabled="deployingKey === app.key"
            @click="deploy(app)"
          >
            <div class="tpl-icon"><AppIcon :name="app.icon" :size="18" /></div>
            <div class="tpl-body">
              <div class="row" style="gap:6px">
                <span class="tpl-name">{{ app.name }}</span>
                <span v-if="app.featured" class="star-mark" title="精选"><AppIcon name="star" :size="11" /></span>
                <div class="spacer" />
                <span v-if="deployingKey === app.key" class="spinner" />
                <span v-else class="install-hint">安装 <AppIcon name="chevR" :size="11" /></span>
              </div>
              <div class="small muted tpl-desc">{{ app.desc }}</div>
              <div class="tag-row">
                <span class="mini-tag cat-tag">{{ categoryLabel(app.category) }}</span>
                <span v-for="tag in app.tags" :key="tag" class="mini-tag">{{ tag }}</span>
              </div>
              <code class="tpl-image mono">
                {{ deployingKey === app.key ? '正在拉取镜像…' : app.image }}
              </code>
              <div v-if="app.note" class="app-note">
                <AppIcon name="shield" :size="11" />
                <span>{{ app.note }}</span>
              </div>
            </div>
          </button>
        </div>

        <div v-else class="empty">
          <div class="empty-icon"><AppIcon name="search" :size="22" /></div>
          <div class="empty-title">没有找到匹配的应用</div>
          <div class="empty-desc">换个关键词，或从左侧选择一个分类</div>
        </div>

        <div class="small muted foot-note">
          挂载卷（如 <code class="mono">postgres-data</code>）会以 Docker 命名卷自动创建；安装前可在弹窗中修改端口、环境变量、挂载与启动参数。带 <AppIcon name="shield" :size="11" /> 的条目请留意部署提示。
        </div>
      </section>
    </div>

    <RunContainerDialog
      :open="runOpen"
      :image="runImage"
      :initial="runPrefill"
      @close="runOpen = false"
      @done="onDone"
    />
  </div>
</template>

<style scoped>
/* ---------- 精选 ---------- */
.featured { margin-bottom: 18px; }
.section-head {
  display: flex; align-items: center; gap: 7px;
  font-size: 13px; font-weight: 600; color: var(--text);
  margin-bottom: 10px;
}
.section-head .app-icon { color: var(--warning); }
.section-head .small { font-weight: 400; margin-left: 4px; }
.feature-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(238px, 1fr));
  gap: 12px;
}
.feature-card {
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  padding: 13px 14px;
  display: flex; flex-direction: column; gap: 5px;
  min-width: 0;
}
.feature-icon {
  width: 30px; height: 30px; border-radius: 8px;
  display: grid; place-items: center; margin-bottom: 3px;
  background: var(--accent-soft); color: var(--accent-2);
  border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
}
.feature-name { font-weight: 620; font-size: 13.5px; }
.feature-desc { line-height: 1.45; min-height: 34px; }
.feature-foot { display: flex; align-items: center; gap: 8px; margin-top: 4px; }
.mini-image {
  flex: 1; min-width: 0; font-size: 10.5px; color: var(--muted);
  background: var(--bg-2); border: 1px solid var(--border);
  padding: 3px 6px; border-radius: 5px;
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}

/* ---------- 布局 ---------- */
.store-layout {
  display: grid;
  grid-template-columns: 186px minmax(0, 1fr);
  gap: 16px;
  align-items: start;
}
.cat-rail {
  position: sticky; top: 12px;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  padding: 10px 8px;
  display: flex; flex-direction: column; gap: 2px;
}
.rail-title {
  font-size: 11px; font-weight: 600; color: var(--faint);
  letter-spacing: .04em; padding: 4px 8px 8px;
}
.cat-item {
  display: flex; align-items: center; gap: 9px;
  width: 100%; height: 32px; padding: 0 9px;
  background: transparent; border: 1px solid transparent;
  border-radius: 7px; color: var(--text-2);
  font-size: 12.5px; text-align: left; cursor: pointer;
  transition: background .12s ease, color .12s ease;
}
.cat-item:hover { background: var(--panel-2); color: var(--text); }
.cat-item.active {
  background: var(--accent-soft); color: var(--accent-2);
  font-weight: 600;
}
.cat-item .app-icon { color: var(--muted); }
.cat-item.active .app-icon { color: var(--accent-2); }
.cat-label { flex: 1; min-width: 0; }
.cat-count {
  font-size: 10.5px; color: var(--faint);
  background: var(--panel-3); border-radius: 4px;
  padding: 1px 5px;
}
.cat-item.active .cat-count { color: var(--accent-2); }
.rail-note {
  border-top: 1px solid var(--border);
  margin-top: 8px; padding: 10px 8px 2px;
  line-height: 1.5; font-size: 10.5px;
}

.toolbar { display: flex; align-items: center; gap: 10px; margin-bottom: 14px; flex-wrap: wrap; }
.search-field { flex: 1; min-width: 220px; max-width: 400px; }
.result-head { display: flex; align-items: baseline; gap: 10px; margin-bottom: 11px; flex-wrap: wrap; }
.result-title { font-size: 14px; font-weight: 620; }

/* ---------- 应用卡片 ---------- */
.tpl-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(272px, 1fr));
  gap: 12px;
}
.tpl-card {
  display: flex; gap: 11px; align-items: flex-start;
  text-align: left; background: var(--panel);
  border: 1px solid var(--border); border-radius: var(--radius-lg);
  padding: 13px; cursor: pointer; min-width: 0;
  transition: transform .14s ease, border-color .14s ease, background .14s ease;
}
.tpl-card:hover {
  transform: translateY(-1px);
  border-color: var(--border-accent); background: var(--panel-2);
}
.tpl-card:disabled { opacity: .65; cursor: progress; transform: none; }
.tpl-icon {
  width: 34px; height: 34px; border-radius: 9px;
  display: grid; place-items: center; flex: none;
  background: var(--accent-soft); color: var(--accent-2);
  border: 1px solid color-mix(in srgb, var(--accent) 20%, transparent);
}
.tpl-body { min-width: 0; display: flex; flex-direction: column; gap: 5px; flex: 1; }
.tpl-name { font-weight: 620; font-size: 13.5px; }
.tpl-desc { line-height: 1.45; }
.star-mark { color: var(--warning); display: flex; }
.install-hint {
  display: flex; align-items: center; gap: 1px;
  font-size: 11px; color: var(--faint);
  opacity: 0; transition: opacity .12s ease;
}
.tpl-card:hover .install-hint { opacity: 1; color: var(--accent-2); }
.tag-row { display: flex; flex-wrap: wrap; gap: 4px; }
.mini-tag {
  font-size: 10px; line-height: 1.6;
  padding: 0 5px; border-radius: 4px;
  background: var(--bg-2); color: var(--muted);
  border: 1px solid var(--border);
}
.cat-tag { background: var(--accent-softer); color: var(--accent-2); }
.tpl-image {
  font-size: 10.5px; color: var(--muted);
  background: var(--bg-2); border: 1px solid var(--border);
  padding: 2px 6px; border-radius: 5px;
  width: fit-content; max-width: 100%;
  overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
}
.app-note {
  display: flex; gap: 5px; align-items: flex-start;
  font-size: 10.5px; line-height: 1.45; color: var(--muted);
  border-left: 2px solid var(--warning-soft);
  padding-left: 6px; margin-top: 1px;
}
.app-note .app-icon { color: var(--warning); margin-top: 1px; }
.foot-note { margin-top: 14px; line-height: 1.6; font-size: 10.5px; }
.foot-note .app-icon { display: inline-block; vertical-align: -1px; color: var(--warning); }
.foot-note code { background: var(--bg-2); padding: 0 3px; border-radius: 3px; }

/* ---------- 分类配色 ---------- */
.tone-media .tpl-icon, .tone-media .feature-icon {
  background: var(--violet-soft); color: var(--violet);
  border-color: color-mix(in srgb, var(--violet) 24%, transparent);
}
.tone-ai .tpl-icon, .tone-ai .feature-icon {
  background: var(--violet-soft); color: var(--violet);
  border-color: color-mix(in srgb, var(--violet) 24%, transparent);
}
.tone-dev .tpl-icon, .tone-dev .feature-icon {
  background: var(--success-soft); color: var(--success);
  border-color: color-mix(in srgb, var(--success) 24%, transparent);
}
.tone-tools .tpl-icon, .tone-tools .feature-icon {
  background: var(--warning-soft); color: var(--warning);
  border-color: color-mix(in srgb, var(--warning) 24%, transparent);
}
.tone-download .tpl-icon, .tone-download .feature-icon {
  background: var(--accent-soft); color: var(--accent-2);
}
.tone-productivity .tpl-icon, .tone-productivity .feature-icon {
  background: var(--violet-soft); color: var(--accent-2);
  border-color: color-mix(in srgb, var(--accent) 24%, transparent);
}
.tone-games .tpl-icon, .tone-games .feature-icon {
  background: var(--danger-soft); color: var(--danger);
  border-color: color-mix(in srgb, var(--danger) 24%, transparent);
}
.tone-media .cat-tag, .tone-ai .cat-tag,
.tone-media .install-hint, .tone-ai .install-hint { color: var(--violet); }
.tone-dev .cat-tag, .tone-dev .install-hint { color: var(--success); }
.tone-tools .cat-tag, .tone-tools .install-hint { color: var(--warning); }
.tone-games .cat-tag, .tone-games .install-hint { color: var(--danger); }

@media (max-width: 880px) {
  .store-layout { grid-template-columns: 1fr; }
  .cat-rail {
    position: static;
    flex-direction: row; flex-wrap: nowrap;
    overflow-x: auto; padding: 6px;
  }
  .rail-title, .rail-note { display: none; }
  .cat-item { width: auto; flex: none; }
  .cat-count { display: none; }
}
</style>
