/**
 * 应用商店目录
 *
 * 每个条目既是「介绍卡片」，也是一份容器创建预填配置。
 * 部署时只做两件事：确认镜像存在（缺失则拉取）→ 打开参数弹窗，用户仍可完整修改。
 */

export type CategoryId =
  | 'work' | 'media' | 'ai' | 'dev' | 'tools' | 'download' | 'productivity' | 'games'

export interface Category {
  id: CategoryId
  label: string
  icon: string
  desc: string
}

export interface AppPrefill {
  name?: string
  cmdText?: string
  envs?: Array<{ key: string; value: string }>
  binds?: Array<{ host: string; container: string; ro: boolean }>
  ports?: Array<{ host: string; container: string }>
  restart_policy?: string
  working_dir?: string
  network?: string
  auto_remove?: boolean
  privileged?: boolean
  tty?: boolean
  gpus?: boolean
}

export interface StoreApp {
  key: string
  name: string
  desc: string
  icon: string
  image: string
  category: CategoryId
  tags: string[]
  /** 首页精选 */
  featured?: boolean
  /** 部署提示（密钥、依赖、网络等） */
  note?: string
  prefill: AppPrefill
}

export const categories: Category[] = [
  { id: 'work', label: '工作办公', icon: 'briefcase', desc: '协作、文档与团队沟通' },
  { id: 'media', label: '影音娱乐', icon: 'film', desc: '媒体库、影音管理与订阅' },
  { id: 'ai', label: 'AI 智能', icon: 'sparkles', desc: '大模型、推理与智能应用' },
  { id: 'dev', label: '开发编码', icon: 'code', desc: '数据库、运行时与开发工具' },
  { id: 'tools', label: '实用工具', icon: 'wrench', desc: '运维、监控与容器管理' },
  { id: 'download', label: '下载传输', icon: 'download', desc: '种子、网盘与文件同步' },
  { id: 'productivity', label: '效率提升', icon: 'zap', desc: '自动化、搜索与知识管理' },
  { id: 'games', label: '游戏娱乐', icon: 'gamepad', desc: '游戏服务器与联机环境' },
]

const restart = 'unless-stopped'
const data = (host: string, container: string, ro = false) => ({ host, container, ro })
const port = (host: string, container: string) => ({ host, container })

export const apps: StoreApp[] = [
  // ==================== 工作办公 ====================
  {
    key: 'nextcloud', name: 'Nextcloud', desc: '私有云盘与在线协作套件', icon: 'cloud',
    image: 'nextcloud:apache', category: 'work', tags: ['私有云', '文件同步'], featured: true,
    prefill: {
      name: 'nextcloud', ports: [port('8080', '80/tcp')],
      binds: [data('nextcloud-data', '/var/www/html')], restart_policy: restart,
    },
  },
  {
    key: 'gitea', name: 'Gitea', desc: '轻量自托管 Git 代码仓库', icon: 'git',
    image: 'gitea/gitea:1.22', category: 'work', tags: ['Git', '代码托管'], featured: true,
    prefill: {
      name: 'gitea', ports: [port('3000', '3000/tcp'), port('2222', '22/tcp')],
      binds: [data('gitea-data', '/data')], restart_policy: restart,
    },
  },
  {
    key: 'vaultwarden', name: 'Vaultwarden', desc: '密码管理器，兼容 Bitwarden 客户端', icon: 'shield',
    image: 'vaultwarden/server:latest', category: 'work', tags: ['密码管理', '安全'],
    note: '默认允许注册，公网访问前请关闭注册并配置 HTTPS。',
    prefill: {
      name: 'vaultwarden', ports: [port('8222', '80/tcp')],
      binds: [data('vaultwarden-data', '/data')], restart_policy: restart,
    },
  },
  {
    key: 'mattermost', name: 'Mattermost', desc: '团队消息与频道协作平台', icon: 'chat',
    image: 'mattermost/mattermost-team-edition:latest', category: 'work', tags: ['沟通', '团队'],
    prefill: {
      name: 'mattermost', ports: [port('8065', '8065/tcp')],
      binds: [data('mattermost-data', '/mattermost/data')], restart_policy: restart,
    },
  },
  {
    key: 'drawio', name: 'draw.io', desc: '在线流程图与思维导图白板', icon: 'edit',
    image: 'jgraph/drawio:latest', category: 'work', tags: ['绘图', '白板'],
    prefill: { name: 'drawio', ports: [port('8084', '8080/tcp')], restart_policy: restart },
  },
  {
    key: 'hedgedoc', name: 'HedgeDoc', desc: '多人实时协作的 Markdown 笔记', icon: 'file',
    image: 'hackmdio/hedgedoc:1.9', category: 'work', tags: ['笔记', 'Markdown'],
    prefill: {
      name: 'hedgedoc', ports: [port('3004', '3000/tcp')],
      binds: [data('hedgedoc-data', '/app/database')], restart_policy: restart,
    },
  },

  // ==================== 影音娱乐 ====================
  {
    key: 'jellyfin', name: 'Jellyfin', desc: '开源媒体服务器，完全免费无追踪', icon: 'play',
    image: 'jellyfin/jellyfin:latest', category: 'media', tags: ['媒体库', '影视'], featured: true,
    note: '建议把影片目录挂载到 /media 后在界面中添加媒体库。',
    prefill: {
      name: 'jellyfin', ports: [port('8096', '8096/tcp')],
      binds: [data('jellyfin-config', '/config'), data('media', '/media', true)], restart_policy: restart,
    },
  },
  {
    key: 'plex', name: 'Plex Media Server', desc: '成熟的多端影音中心与远程访问', icon: 'film',
    image: 'plexinc/pms-docker:latest', category: 'media', tags: ['媒体库', '远程'], featured: true,
    prefill: {
      name: 'plex', ports: [port('32400', '32400/tcp')],
      binds: [data('plex-config', '/config'), data('plex-transcode', '/transcode'), data('media', '/media', true)],
      restart_policy: restart,
    },
  },
  {
    key: 'emby', name: 'Emby Server', desc: '易用型家庭影音服务器', icon: 'tv',
    image: 'emby/embyserver:latest', category: 'media', tags: ['媒体库', '家庭'],
    prefill: {
      name: 'emby', ports: [port('8097', '8096/tcp')],
      binds: [data('emby-config', '/config'), data('media', '/media', true)], restart_policy: restart,
    },
  },
  {
    key: 'sonarr', name: 'Sonarr', desc: '剧集自动订阅、下载与整理', icon: 'tv',
    image: 'lscr.io/linuxserver/sonarr:latest', category: 'media', tags: ['剧集', '自动化'],
    prefill: {
      name: 'sonarr', ports: [port('8989', '8989/tcp')],
      binds: [data('sonarr-config', '/config'), data('downloads', '/downloads'), data('media', '/media')],
      restart_policy: restart,
    },
  },
  {
    key: 'radarr', name: 'Radarr', desc: '电影自动订阅、下载与整理', icon: 'film',
    image: 'lscr.io/linuxserver/radarr:latest', category: 'media', tags: ['电影', '自动化'],
    prefill: {
      name: 'radarr', ports: [port('7878', '7878/tcp')],
      binds: [data('radarr-config', '/config'), data('downloads', '/downloads'), data('media', '/media')],
      restart_policy: restart,
    },
  },
  {
    key: 'lidarr', name: 'Lidarr', desc: '音乐专辑自动管理与整理', icon: 'music',
    image: 'lscr.io/linuxserver/lidarr:latest', category: 'media', tags: ['音乐', '自动化'],
    prefill: {
      name: 'lidarr', ports: [port('8687', '8687/tcp')],
      binds: [data('lidarr-config', '/config'), data('downloads', '/downloads'), data('media', '/media')],
      restart_policy: restart,
    },
  },
  {
    key: 'bazarr', name: 'Bazarr', desc: '为影视自动匹配下载字幕', icon: 'file',
    image: 'lscr.io/linuxserver/bazarr:latest', category: 'media', tags: ['字幕', '影视'],
    prefill: {
      name: 'bazarr', ports: [port('6767', '6767/tcp')],
      binds: [data('bazarr-config', '/config'), data('media', '/media')], restart_policy: restart,
    },
  },

  // ==================== AI 智能 ====================
  {
    key: 'ollama', name: 'Ollama', desc: '本地运行 Llama、Qwen 等大模型', icon: 'brain',
    image: 'ollama/ollama:latest', category: 'ai', tags: ['大模型', '本地推理'], featured: true,
    note: '有 NVIDIA 显卡时，可在参数弹窗中开启 GPU 直通。',
    prefill: {
      name: 'ollama', ports: [port('11434', '11434/tcp')],
      binds: [data('ollama-models', '/root/.ollama')], restart_policy: restart,
    },
  },
  {
    key: 'open-webui', name: 'Open WebUI', desc: 'ChatGPT 风格的本地大模型网页界面', icon: 'sparkles',
    image: 'ghcr.io/open-webui/open-webui:main', category: 'ai', tags: ['聊天界面', '大模型'], featured: true,
    note: '需搭配 Ollama：把 OLLAMA_BASE_URL 指向 http://<ollama 容器名>:11434。',
    prefill: {
      name: 'open-webui', ports: [port('3005', '8080/tcp')],
      envs: [{ key: 'OLLAMA_BASE_URL', value: 'http://ollama:11434' }],
      binds: [data('open-webui-data', '/app/backend/data')], restart_policy: restart,
    },
  },
  {
    key: 'anythingllm', name: 'AnythingLLM', desc: '带知识库的私有文档问答应用', icon: 'book',
    image: 'mintplexlabs/anythingllm:latest', category: 'ai', tags: ['知识库', 'RAG'],
    prefill: {
      name: 'anythingllm', ports: [port('3006', '3001/tcp')],
      envs: [{ key: 'STORAGE_DIR', value: '/app/server/storage' }],
      binds: [data('anythingllm-data', '/app/server/storage')], restart_policy: restart,
    },
  },
  {
    key: 'librechat', name: 'LibreChat', desc: '多模型聚合聊天界面与 Agent', icon: 'chat',
    image: 'ghcr.io/danny-avila/librechat:latest', category: 'ai', tags: ['多模型', '聊天界面'],
    prefill: {
      name: 'librechat', ports: [port('3080', '3080/tcp')],
      binds: [data('librechat-data', '/app/data')], restart_policy: restart,
    },
  },
  {
    key: 'localai', name: 'LocalAI', desc: '兼容 OpenAI API 的本地推理服务', icon: 'cpu',
    image: 'mudler/localai:latest', category: 'ai', tags: ['OpenAI API', '本地推理'],
    prefill: {
      name: 'localai', ports: [port('8086', '8080/tcp')],
      binds: [data('localai-models', '/models')], restart_policy: restart,
    },
  },
  {
    key: 'searxng', name: 'SearXNG', desc: '隐私友好的元搜索引擎（可作 AI 检索源）', icon: 'search',
    image: 'searxng/searxng:latest', category: 'ai', tags: ['搜索', '隐私'],
    prefill: {
      name: 'searxng', ports: [port('8888', '8080/tcp')],
      binds: [data('searxng-data', '/etc/searxng')], restart_policy: restart,
    },
  },

  // ==================== 开发编码 ====================
  {
    key: 'nginx', name: 'Nginx', desc: '高性能 Web 服务器与反向代理', icon: 'globe',
    image: 'nginx:latest', category: 'dev', tags: ['Web', '反向代理'], featured: true,
    prefill: { name: 'nginx', ports: [port('8081', '80/tcp')], restart_policy: restart },
  },
  {
    key: 'redis', name: 'Redis', desc: '内存键值数据库与缓存', icon: 'zap',
    image: 'redis:latest', category: 'dev', tags: ['缓存', '数据库'], featured: true,
    prefill: { name: 'redis', ports: [port('6379', '6379/tcp')], restart_policy: restart },
  },
  {
    key: 'postgres', name: 'PostgreSQL', desc: '功能完整的关系型数据库', icon: 'database',
    image: 'postgres:16', category: 'dev', tags: ['数据库', 'SQL'], featured: true,
    prefill: {
      name: 'postgres', ports: [port('5432', '5432/tcp')],
      envs: [
        { key: 'POSTGRES_PASSWORD', value: 'changeme' },
        { key: 'PGDATA', value: '/var/lib/postgresql/data/pgdata' },
      ],
      binds: [data('postgres-data', '/var/lib/postgresql/data')], restart_policy: restart,
    },
  },
  {
    key: 'mysql', name: 'MySQL 8', desc: '广泛使用的关系型数据库', icon: 'database',
    image: 'mysql:8', category: 'dev', tags: ['数据库', 'SQL'],
    prefill: {
      name: 'mysql', ports: [port('3306', '3306/tcp')],
      envs: [{ key: 'MYSQL_ROOT_PASSWORD', value: 'changeme' }],
      binds: [data('mysql-data', '/var/lib/mysql')], restart_policy: restart,
    },
  },
  {
    key: 'mariadb', name: 'MariaDB', desc: 'MySQL 兼容的开源数据库分支', icon: 'database',
    image: 'mariadb:11', category: 'dev', tags: ['数据库', 'SQL'],
    prefill: {
      name: 'mariadb', ports: [port('3307', '3306/tcp')],
      envs: [{ key: 'MARIADB_ROOT_PASSWORD', value: 'changeme' }],
      binds: [data('mariadb-data', '/var/lib/mysql')], restart_policy: restart,
    },
  },
  {
    key: 'mongo', name: 'MongoDB', desc: '文档型 NoSQL 数据库', icon: 'leaf',
    image: 'mongo:7', category: 'dev', tags: ['数据库', 'NoSQL'],
    prefill: { name: 'mongo', ports: [port('27017', '27017/tcp')], restart_policy: restart },
  },
  {
    key: 'adminer', name: 'Adminer', desc: '单文件数据库管理界面', icon: 'database',
    image: 'adminer:latest', category: 'dev', tags: ['数据库', '管理工具'],
    prefill: { name: 'adminer', ports: [port('8082', '8080/tcp')], restart_policy: restart },
  },
  {
    key: 'code-server', name: 'code-server', desc: '浏览器里运行的 VS Code', icon: 'code',
    image: 'codercom/code-server:latest', category: 'dev', tags: ['IDE', '远程开发'],
    note: '默认密码 changeme，公网使用请务必修改。',
    prefill: {
      name: 'code-server', ports: [port('8443', '8080/tcp')],
      envs: [{ key: 'PASSWORD', value: 'changeme' }],
      binds: [data('code-server-projects', '/home/coder/project')], restart_policy: restart,
    },
  },
  {
    key: 'jenkins', name: 'Jenkins', desc: '经典 CI/CD 自动化流水线', icon: 'layers',
    image: 'jenkins/jenkins:lts', category: 'dev', tags: ['CI/CD', '构建'],
    prefill: {
      name: 'jenkins', ports: [port('8083', '8080/tcp'), port('50000', '50000/tcp')],
      binds: [data('jenkins-home', '/var/jenkins_home')], restart_policy: restart,
    },
  },

  // ==================== 实用工具 ====================
  {
    key: 'portainer', name: 'Portainer CE', desc: '可视化容器管理面板', icon: 'shield',
    image: 'portainer/portainer-ce:latest', category: 'tools', tags: ['容器管理', '面板'], featured: true,
    prefill: {
      name: 'portainer', ports: [port('9443', '9443/tcp')],
      binds: [data('portainer-data', '/data'), data('/var/run/docker.sock', '/var/run/docker.sock')],
      restart_policy: restart,
    },
  },
  {
    key: 'watchtower', name: 'Watchtower', desc: '自动拉取并更新运行中的容器', icon: 'refresh',
    image: 'containrrr/watchtower:latest', category: 'tools', tags: ['运维', '自动更新'], featured: true,
    prefill: {
      name: 'watchtower', envs: [{ key: 'WATCHTOWER_CLEANUP', value: 'true' }],
      binds: [data('/var/run/docker.sock', '/var/run/docker.sock')], restart_policy: restart,
    },
  },
  {
    key: 'registry', name: 'Docker Registry', desc: '搭建私有镜像仓库', icon: 'package',
    image: 'registry:2', category: 'tools', tags: ['镜像仓库', '私有'],
    prefill: {
      name: 'registry', ports: [port('5000', '5000/tcp')],
      envs: [{ key: 'REGISTRY_STORAGE_DELETE_ENABLED', value: 'true' }],
      binds: [data('registry-data', '/var/lib/registry')], restart_policy: restart,
    },
  },
  {
    key: 'nginx-proxy-manager', name: 'Nginx Proxy Manager', desc: '图形化反向代理与证书管理', icon: 'globe',
    image: 'jc21/nginx-proxy-manager:latest', category: 'tools', tags: ['反向代理', 'HTTPS'],
    prefill: {
      name: 'npm', ports: [port('8085', '80/tcp'), port('8181', '81/tcp'), port('8444', '443/tcp')],
      binds: [data('npm-data', '/data'), data('npm-letsencrypt', '/etc/letsencrypt')], restart_policy: restart,
    },
  },
  {
    key: 'uptime-kuma', name: 'Uptime Kuma', desc: '服务可用性监控与告警', icon: 'activity',
    image: 'louislam/uptime-kuma:latest', category: 'tools', tags: ['监控', '告警'],
    prefill: {
      name: 'uptime-kuma', ports: [port('3007', '3001/tcp')],
      binds: [data('uptime-kuma-data', '/app/data')], restart_policy: restart,
    },
  },
  {
    key: 'grafana', name: 'Grafana', desc: '指标可视化仪表盘', icon: 'activity',
    image: 'grafana/grafana:latest', category: 'tools', tags: ['监控', '图表'],
    prefill: {
      name: 'grafana', ports: [port('3008', '3000/tcp')],
      binds: [data('grafana-data', '/var/lib/grafana')], restart_policy: restart,
    },
  },
  {
    key: 'alpine', name: 'Alpine 工具箱', desc: '轻量 Linux 环境，可开终端调试', icon: 'server',
    image: 'alpine:latest', category: 'tools', tags: ['调试', '轻量'],
    prefill: { name: 'alpine', cmdText: 'sleep infinity', restart_policy: restart },
  },
  {
    key: 'whoami', name: 'whoami', desc: '返回请求头，快速验证代理连通性', icon: 'search',
    image: 'traefik/whoami:latest', category: 'tools', tags: ['测试', '网络'],
    prefill: { name: 'whoami', ports: [port('8123', '80/tcp')] },
  },

  // ==================== 下载传输 ====================
  {
    key: 'qbittorrent', name: 'qBittorrent', desc: '带 WebUI 的 BT 下载客户端', icon: 'download',
    image: 'lscr.io/linuxserver/qbittorrent:latest', category: 'download', tags: ['BT', '下载'], featured: true,
    prefill: {
      name: 'qbittorrent', ports: [port('8089', '8080/tcp'), port('6881', '6881/tcp')],
      envs: [{ key: 'WEBUI_PORT', value: '8080' }],
      binds: [data('qbt-config', '/config'), data('downloads', '/downloads')], restart_policy: restart,
    },
  },
  {
    key: 'transmission', name: 'Transmission', desc: '轻量 BT 客户端与远程 Web 控制', icon: 'download',
    image: 'lscr.io/linuxserver/transmission:latest', category: 'download', tags: ['BT', '轻量'],
    prefill: {
      name: 'transmission', ports: [port('9091', '9091/tcp'), port('51413', '51413/tcp')],
      binds: [data('transmission-config', '/config'), data('downloads', '/downloads')], restart_policy: restart,
    },
  },
  {
    key: 'aria2', name: 'aria2', desc: '多协议高速下载器（HTTP/BT/磁力）', icon: 'download',
    image: 'p3terx/aria2-pro:latest', category: 'download', tags: ['多协议', '高速'],
    note: '默认 RPC 密钥 changeme，请在参数弹窗中修改。',
    prefill: {
      name: 'aria2', ports: [port('6800', '6800/tcp')],
      envs: [{ key: 'RPC_SECRET', value: 'changeme' }],
      binds: [data('aria2-config', '/config'), data('aria2-downloads', '/downloads')], restart_policy: restart,
    },
  },
  {
    key: 'alist', name: 'AList', desc: '聚合网盘与本地存储的文件列表', icon: 'cloud',
    image: 'alist-team/alist:latest', category: 'download', tags: ['网盘', '文件列表'],
    prefill: {
      name: 'alist', ports: [port('5244', '5244/tcp')],
      binds: [data('alist-data', '/opt/alist/data')], restart_policy: restart,
    },
  },
  {
    key: 'syncthing', name: 'Syncthing', desc: '去中心化的设备间文件同步', icon: 'refresh',
    image: 'lscr.io/linuxserver/syncthing:latest', category: 'download', tags: ['同步', '文件'],
    prefill: {
      name: 'syncthing', ports: [port('8384', '8384/tcp'), port('22000', '22000/tcp')],
      binds: [data('syncthing-config', '/config'), data('syncthing-data', '/data')], restart_policy: restart,
    },
  },

  // ==================== 效率提升 ====================
  {
    key: 'n8n', name: 'n8n', desc: '可视化工作流自动化平台', icon: 'git',
    image: 'n8nio/n8n:latest', category: 'productivity', tags: ['自动化', '工作流'], featured: true,
    prefill: {
      name: 'n8n', ports: [port('5678', '5678/tcp')],
      envs: [{ key: 'GENERIC_TIMEZONE', value: 'Asia/Shanghai' }],
      binds: [data('n8n-data', '/home/node/.n8n')], restart_policy: restart,
    },
  },
  {
    key: 'wordpress', name: 'WordPress', desc: '经典博客与内容管理系统', icon: 'file',
    image: 'wordpress:latest', category: 'productivity', tags: ['建站', 'CMS'], featured: true,
    note: '需配合 MySQL/MariaDB；数据库地址填容器名，并确保两者在同一网络。',
    prefill: {
      name: 'wordpress', ports: [port('8088', '80/tcp')],
      envs: [
        { key: 'WORDPRESS_DB_HOST', value: 'mysql:3306' },
        { key: 'WORDPRESS_DB_USER', value: 'root' },
        { key: 'WORDPRESS_DB_PASSWORD', value: 'changeme' },
      ],
      binds: [data('wp-content', '/var/www/html/wp-content')], restart_policy: restart,
    },
  },
  {
    key: 'stirling-pdf', name: 'Stirling-PDF', desc: 'PDF 合并、拆分、转换与 OCR', icon: 'file',
    image: 'frooodle/s-pdf:latest', category: 'productivity', tags: ['PDF', '文档'],
    prefill: {
      name: 'stirling-pdf', ports: [port('8090', '8080/tcp')],
      binds: [data('stirling-pdf-data', '/trainingData')], restart_policy: restart,
    },
  },
  {
    key: 'meilisearch', name: 'Meilisearch', desc: '闪电般的全文搜索引擎', icon: 'search',
    image: 'getmeili/meilisearch:v1.11', category: 'productivity', tags: ['搜索', 'API'],
    note: '生产环境请修改 MEILI_MASTER_KEY。',
    prefill: {
      name: 'meilisearch', ports: [port('7700', '7700/tcp')],
      envs: [{ key: 'MEILI_MASTER_KEY', value: 'changeme' }],
      binds: [data('meilisearch-data', '/meili_data')], restart_policy: restart,
    },
  },
  {
    key: 'rsshub', name: 'RSSHub', desc: '把任意网站转成 RSS 订阅源', icon: 'refresh',
    image: 'diygod/rsshub:latest', category: 'productivity', tags: ['RSS', '订阅'],
    prefill: { name: 'rsshub', ports: [port('1200', '1200/tcp')], restart_policy: restart },
  },
  {
    key: 'linkding', name: 'linkding', desc: '自托管书签与稍后阅读', icon: 'book',
    image: 'sissbruecker/linkding:latest', category: 'productivity', tags: ['书签', '稍后读'],
    prefill: {
      name: 'linkding', ports: [port('9092', '9090/tcp')],
      binds: [data('linkding-data', '/etc/linkding/data')], restart_policy: restart,
    },
  },
  {
    key: 'focalboard', name: 'Focalboard', desc: '开源看板与项目管理工具', icon: 'layers',
    image: 'mattermost/focalboard:latest', category: 'productivity', tags: ['看板', '项目'],
    prefill: {
      name: 'focalboard', ports: [port('3009', '4000/tcp')],
      binds: [data('focalboard-data', '/data')], restart_policy: restart,
    },
  },

  // ==================== 游戏娱乐 ====================
  {
    key: 'minecraft', name: 'Minecraft Java', desc: '我的世界 Java 版服务器（Paper）', icon: 'gamepad',
    image: 'itzg/minecraft-server:latest', category: 'games', tags: ['沙盒', '联机'], featured: true,
    note: 'EULA 已设为 TRUE；首次启动会自动下载服务端，请确认已接受官方协议。',
    prefill: {
      name: 'minecraft', ports: [port('25565', '25565/tcp')],
      envs: [
        { key: 'EULA', value: 'TRUE' }, { key: 'TYPE', value: 'PAPER' }, { key: 'MEMORY', value: '2G' },
      ],
      binds: [data('minecraft-data', '/data')], restart_policy: restart,
    },
  },
  {
    key: 'minecraft-bedrock', name: 'Minecraft Bedrock', desc: '我的世界基岩版服务器（手机/主机可连）', icon: 'gamepad',
    image: 'itzg/minecraft-bedrock-server:latest', category: 'games', tags: ['沙盒', '基岩版'],
    prefill: {
      name: 'minecraft-bedrock', ports: [port('19132', '19132/udp')],
      binds: [data('bedrock-data', '/data')], restart_policy: restart,
    },
  },
  {
    key: 'valheim', name: 'Valheim', desc: '英灵神殿专用联机服务器', icon: 'gamepad',
    image: 'lloesche/valheim-server:latest', category: 'games', tags: ['联机', '生存'],
    note: '请在参数弹窗中修改 SERVER_PASS， UDP 端口需同时放行。',
    prefill: {
      name: 'valheim', ports: [port('2456', '2456/udp'), port('2457', '2457/udp')],
      envs: [
        { key: 'SERVER_NAME', value: 'MyValheim' },
        { key: 'WORLD_NAME', value: 'Dedicated' },
        { key: 'SERVER_PASS', value: 'changeme' },
      ],
      binds: [data('valheim-data', '/config')], restart_policy: restart,
    },
  },
  {
    key: 'steamcmd', name: 'SteamCMD', desc: 'Steam 游戏服务端下载与更新环境', icon: 'server',
    image: 'cm2network/steamcmd:latest', category: 'games', tags: ['游戏服务器', '工具'],
    prefill: { name: 'steamcmd', tty: true, restart_policy: restart },
  },
]

/** 分类计数（含「全部」） */
export function countByCategory(id: CategoryId | 'all'): number {
  return id === 'all' ? apps.length : apps.filter(a => a.category === id).length
}
