import { createRouter, createWebHashHistory } from 'vue-router'

const routes = [
  { path: '/', name: 'dashboard', component: () => import('@/views/DashboardView.vue'), meta: { title: '总览', icon: 'dashboard', sub: '引擎状态与资源概览' } },
  { path: '/containers', name: 'containers', component: () => import('@/views/ContainersView.vue'), meta: { title: '容器', icon: 'containers', sub: '运行、监控与调试容器' } },
  { path: '/images', name: 'images', component: () => import('@/views/ImagesView.vue'), meta: { title: '镜像', icon: 'images', sub: '拉取、构建与分发镜像' } },
  { path: '/logs', name: 'logs', component: () => import('@/views/LogsCenterView.vue'), meta: { title: '日志中心', icon: 'file', sub: '多容器日志实时聚合' } },
  { path: '/compose', name: 'compose', component: () => import('@/views/ComposeView.vue'), meta: { title: 'Compose 项目', icon: 'compose', sub: '编排文件的编辑与一键启停' } },
  { path: '/store', name: 'store', component: () => import('@/views/StoreView.vue'), meta: { title: '应用商店', icon: 'package', sub: '分类浏览、一键部署常用自托管应用' } },
  { path: '/templates', redirect: { name: 'store' } },
  { path: '/resources', name: 'resources', component: () => import('@/views/ResourcesView.vue'), meta: { title: '网络与数据卷', icon: 'networks', sub: 'Docker 资源的管理与清理' } },
  { path: '/system', name: 'system', component: () => import('@/views/SystemView.vue'), meta: { title: '系统与诊断', icon: 'system', sub: '引擎连接、体检与数据迁移' } },
  { path: '/settings', name: 'settings', component: () => import('@/views/SettingsView.vue'), meta: { title: '设置', icon: 'settings', sub: '镜像代理、安装与版本更新' } },
  { path: '/networks', redirect: { name: 'resources', query: { tab: 'networks' } } },
  { path: '/volumes', redirect: { name: 'resources', query: { tab: 'volumes' } } },
  { path: '/migration', redirect: { name: 'system', query: { tab: 'migration' } } },
]

export default createRouter({
  history: createWebHashHistory(),
  routes,
})
