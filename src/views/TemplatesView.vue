<script setup lang="ts">
import { ref } from 'vue'
import RunContainerDialog from '@/components/RunContainerDialog.vue'
import AppIcon from '@/components/AppIcon.vue'
import type { RunPrefill } from '@/components/RunContainerDialog.vue'
import { call, errorText } from '@/services/tauri'
import { useAppStore } from '@/stores/app'

const store = useAppStore()

interface Template {
  key: string
  name: string
  desc: string
  icon: string
  image: string
  prefill: Partial<RunPrefill>
}

const templates: Template[] = [
  {
    key: 'nginx', name: 'Nginx', desc: '高性能 Web 服务器 / 反向代理', icon: 'globe',
    image: 'nginx:latest',
    prefill: { name: 'nginx', ports: [{ host: '8080', container: '80/tcp' }], restart_policy: 'unless-stopped' },
  },
  {
    key: 'redis', name: 'Redis', desc: '内存键值数据库 / 缓存', icon: 'zap',
    image: 'redis:latest',
    prefill: { name: 'redis', ports: [{ host: '6379', container: '6379/tcp' }], restart_policy: 'unless-stopped' },
  },
  {
    key: 'postgres', name: 'PostgreSQL', desc: '关系型数据库', icon: 'database',
    image: 'postgres:16',
    prefill: {
      name: 'postgres', ports: [{ host: '5432', container: '5432/tcp' }],
      envs: [{ key: 'POSTGRES_PASSWORD', value: 'changeme' }, { key: 'PGDATA', value: '/var/lib/postgresql/data/pgdata' }],
      binds: [{ host: 'postgres-data', container: '/var/lib/postgresql/data', ro: false }],
      restart_policy: 'unless-stopped',
    },
  },
  {
    key: 'mysql', name: 'MySQL 8', desc: '关系型数据库', icon: 'database',
    image: 'mysql:8',
    prefill: {
      name: 'mysql', ports: [{ host: '3306', container: '3306/tcp' }],
      envs: [{ key: 'MYSQL_ROOT_PASSWORD', value: 'changeme' }],
      binds: [{ host: 'mysql-data', container: '/var/lib/mysql', ro: false }],
      restart_policy: 'unless-stopped',
    },
  },
  {
    key: 'mongo', name: 'MongoDB', desc: '文档型 NoSQL 数据库', icon: 'leaf',
    image: 'mongo:7',
    prefill: { name: 'mongo', ports: [{ host: '27017', container: '27017/tcp' }], restart_policy: 'unless-stopped' },
  },
  {
    key: 'portainer', name: 'Portainer CE', desc: '容器管理面板（Web）', icon: 'shield',
    image: 'portainer/portainer-ce:latest',
    prefill: {
      name: 'portainer', ports: [{ host: '9443', container: '9443/tcp' }],
      binds: [{ host: 'portainer-data', container: '/data', ro: false }, { host: '/var/run/docker.sock', container: '/var/run/docker.sock', ro: false }],
      restart_policy: 'unless-stopped',
    },
  },
  {
    key: 'adminer', name: 'Adminer', desc: '轻量数据库管理界面', icon: 'database',
    image: 'adminer:latest',
    prefill: { name: 'adminer', ports: [{ host: '8081', container: '8080/tcp' }], restart_policy: 'unless-stopped' },
  },
  {
    key: 'registry', name: 'Docker Registry', desc: '私有镜像仓库', icon: 'package',
    image: 'registry:2',
    prefill: {
      name: 'registry', ports: [{ host: '5000', container: '5000/tcp' }],
      binds: [{ host: 'registry-data', container: '/var/lib/registry', ro: false }],
      envs: [{ key: 'REGISTRY_STORAGE_DELETE_ENABLED', value: 'true' }],
      restart_policy: 'unless-stopped',
    },
  },
  {
    key: 'n8n', name: 'n8n', desc: '工作流自动化平台', icon: 'git',
    image: 'n8nio/n8n:latest',
    prefill: {
      name: 'n8n', ports: [{ host: '5678', container: '5678/tcp' }],
      envs: [{ key: 'GENERIC_TIMEZONE', value: 'Asia/Shanghai' }],
      binds: [{ host: 'n8n-data', container: '/home/node/.n8n', ro: false }],
      restart_policy: 'unless-stopped',
    },
  },
  {
    key: 'wordpress', name: 'WordPress', desc: '博客 / 建站（需配 MySQL）', icon: 'file',
    image: 'wordpress:latest',
    prefill: {
      name: 'wordpress', ports: [{ host: '8088', container: '80/tcp' }],
      envs: [{ key: 'WORDPRESS_DB_HOST', value: 'mysql' }, { key: 'WORDPRESS_DB_USER', value: 'root' }, { key: 'WORDPRESS_DB_PASSWORD', value: 'changeme' }],
      binds: [{ host: 'wp-content', container: '/var/www/html/wp-content', ro: false }],
      restart_policy: 'unless-stopped',
    },
  },
  {
    key: 'watchtower', name: 'Watchtower', desc: '自动更新运行中的容器', icon: 'refresh',
    image: 'containrrr/watchtower',
    prefill: {
      name: 'watchtower',
      binds: [{ host: '/var/run/docker.sock', container: '/var/run/docker.sock', ro: false }],
      envs: [{ key: 'WATCHTOWER_CLEANUP', value: 'true' }],
      restart_policy: 'unless-stopped',
    },
  },
  {
    key: 'whoami', name: 'whoami', desc: '网络连通性测试（返回请求头）', icon: 'search',
    image: 'traefik/whoami',
    prefill: { name: 'whoami', ports: [{ host: '8123', container: '80/tcp' }] },
  },
  {
    key: 'alpine', name: 'Alpine 工具箱', desc: '轻量 Linux 环境（保持运行，可开终端）', icon: 'server',
    image: 'alpine:latest',
    prefill: { name: 'alpine', cmdText: 'sleep infinity', restart_policy: 'unless-stopped' },
  },
]

const runOpen = ref(false)
const runImage = ref('')
const runPrefill = ref<RunPrefill | null>(null)
const pullingKey = ref('')

async function deploy(t: Template) {
  if (pullingKey.value) return
  // 模板镜像可能尚未拉取：先查本地，缺失时自动拉取（走配置的加速前缀），再打开参数弹窗
  pullingKey.value = t.key
  try {
    const images = await call<{ name: string }[]>('docker_list_images', {})
    const wanted = t.image.includes(':') ? t.image : `${t.image}:latest`
    const exists = images.some(i => i.name === t.image || i.name === wanted)
    if (!exists) {
      store.toast(`首次部署「${t.name}」，正在拉取镜像 ${t.image}…`, 'info')
      await call<string[]>('docker_pull_image', { image: t.image })
      store.toast(`镜像 ${t.image} 拉取完成`, 'ok')
    }
  } catch (e) {
    store.toast(`镜像拉取失败：${errorText(e)}`, 'err')
    pullingKey.value = ''
    return
  }
  pullingKey.value = ''
  runImage.value = t.image
  runPrefill.value = {
    name: t.prefill.name || t.key,
    cmdText: '',
    envs: t.prefill.envs ? [...t.prefill.envs] : [],
    binds: t.prefill.binds ? [...t.prefill.binds] : [],
    ports: t.prefill.ports ? [...t.prefill.ports] : [],
    restart_policy: t.prefill.restart_policy || 'unless-stopped',
    working_dir: '',
    network: '',
    auto_remove: false,
    privileged: false,
    tty: false,
    gpus: false,
  } as RunPrefill
  runOpen.value = true
}

function onDone(name: string) {
  setTimeout(() => { runOpen.value = false }, 300)
  void name
}
</script>

<template>
  <div class="page">
    <div class="page-head">
      <div>
        <div class="page-title">应用模板</div>
        <div class="page-sub">一键部署常用服务，镜像缺失时自动拉取，参数可继续调整</div>
      </div>
      <div class="page-actions">
        <span class="tag">{{ templates.length }} 个模板</span>
      </div>
    </div>

    <div class="tpl-grid">
      <button v-for="t in templates" :key="t.key" class="tpl-card" :disabled="pullingKey === t.key" @click="deploy(t)">
        <div class="tpl-icon"><AppIcon :name="t.icon" :size="18" /></div>
        <div class="tpl-body">
          <div class="row" style="gap:8px">
            <span class="tpl-name">{{ t.name }}</span>
            <div class="spacer" />
            <span v-if="pullingKey === t.key" class="spinner" />
          </div>
          <div class="small muted tpl-desc">{{ t.desc }}</div>
          <code class="tpl-image mono">{{ pullingKey === t.key ? '正在拉取镜像…' : t.image }}</code>
        </div>
      </button>
    </div>

    <div class="small muted">
      模板中的挂载卷（如 postgres-data）会以命名卷形式创建；部署前可修改端口、环境变量等全部参数。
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
.tpl-grid {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(232px, 1fr));
  gap: 12px;
}
.tpl-card {
  display: flex;
  gap: 12px;
  align-items: flex-start;
  text-align: left;
  background: var(--panel);
  border: 1px solid var(--border);
  border-radius: var(--radius-lg);
  padding: 14px;
  cursor: pointer;
  transition: transform .14s ease, border-color .14s ease, background .14s ease;
}
.tpl-card:hover {
  transform: translateY(-1px);
  border-color: var(--border-accent);
  background: var(--panel-2);
}
.tpl-card:disabled { opacity: .6; cursor: progress; transform: none; }
.tpl-icon {
  width: 34px;
  height: 34px;
  border-radius: 9px;
  display: grid;
  place-items: center;
  flex: none;
  background: var(--accent-soft);
  color: var(--accent-2);
  border: 1px solid rgba(96, 132, 255, .18);
}
.tpl-body { min-width: 0; display: flex; flex-direction: column; gap: 4px; flex: 1; }
.tpl-name { font-weight: 600; font-size: 13.5px; }
.tpl-desc { line-height: 1.5; }
.tpl-image {
  font-size: 11px;
  color: var(--muted);
  background: var(--bg-2);
  border: 1px solid var(--border);
  padding: 2px 6px;
  border-radius: 5px;
  width: fit-content;
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}
</style>
