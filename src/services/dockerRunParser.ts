/**
 * docker run 命令 → compose.yaml 转换（借鉴 Dockge 的 docker run 转 compose）。
 * 纯前端解析，支持常用参数；不认识的参数进 warnings 提示人工处理。
 */

export interface RunParseResult {
  service: string
  yaml: string
  warnings: string[]
}

/** 按空白切分，支持单双引号包裹 */
function tokenize(s: string): string[] {
  const out: string[] = []
  let cur = ''
  let quote: string | null = null
  for (let i = 0; i < s.length; i++) {
    const ch = s[i]
    if (quote) {
      if (ch === quote) quote = null
      else cur += ch
    } else if (ch === '"' || ch === "'") {
      quote = ch
    } else if (ch === ' ' || ch === '\t' || ch === '\n' || ch === '\r') {
      if (cur) { out.push(cur); cur = '' }
    } else {
      cur += ch
    }
  }
  if (cur) out.push(cur)
  return out
}

/** YAML 值按需加引号（含特殊字符时） */
function yq(s: string): string {
  if (/[:#{}\[\],&*'\"!?|>%@`]|^\s|\s$|^$|^(true|false|null|~|-?\d+(\.\d+)?)$/i.test(s)) {
    return JSON.stringify(s)
  }
  return s
}

/** 需要一个参数值的选项 */
const VALUE_FLAGS = new Set([
  '--name', '-p', '--publish', '-v', '--volume', '--mount',
  '-e', '--env', '--env-file', '--restart', '-w', '--workdir',
  '--network', '--net', '--entrypoint', '-u', '--user',
  '-h', '--hostname', '--platform', '--pull', '--ip', '--link',
  '--add-host', '--gpus', '--log-driver', '--label', '--device',
])

interface ServiceSpec {
  image?: string
  container_name?: string
  restart?: string
  ports: string[]
  volumes: string[]
  environment: string[]
  networks: string[]
  working_dir?: string
  privileged?: boolean
  user?: string
  hostname?: string
  platform?: string
  stdin_open?: boolean
  tty?: boolean
  entrypoint?: string[]
  command?: string[]
}

export function parseDockerRun(input: string): RunParseResult {
  const warnings: string[] = []
  const tokens = tokenize(input.trim())

  // 去掉开头的 docker / sudo docker / docker container run 前缀
  while (tokens.length && tokens[0] === 'sudo') tokens.shift()
  if (tokens[0] === 'docker') tokens.shift()
  while (tokens.length && ['container', 'run', 'create'].includes(tokens[0])) {
    if (tokens[0] === 'create') warnings.push('原文是 docker create（不启动容器）；compose 默认会启动服务')
    tokens.shift()
  }

  const s: ServiceSpec = {
    ports: [],
    volumes: [],
    environment: [],
    networks: [],
  }
  let image = ''
  const cmd: string[] = []

  let i = 0
  while (i < tokens.length) {
    const t = tokens[i]
    if (!t.startsWith('-')) {
      // 第一个位置参数是镜像，其余是命令
      if (!image) image = t
      else cmd.push(t)
      i++
      continue
    }
    // --flag=value 形式
    let flag = t
    let inlineVal = ''
    if (flag.startsWith('--') && flag.includes('=')) {
      const eq = flag.indexOf('=')
      inlineVal = flag.slice(eq + 1)
      flag = flag.slice(0, eq)
    }
    const next = (): string => {
      if (inlineVal) return inlineVal
      i++
      if (i >= tokens.length) { warnings.push(`参数 ${flag} 缺少值，已忽略`); return '' }
      return tokens[i]
    }

    if (!VALUE_FLAGS.has(flag)) {
      switch (flag) {
        case '-d': case '--detach': break
        case '-i': case '--interactive': s.stdin_open = true; break
        case '-t': case '--tty': s.tty = true; break
        case '-it': case '-ti': s.stdin_open = true; s.tty = true; break
        case '--privileged': s.privileged = true; break
        case '--rm': warnings.push('compose 无 --rm 等价项；如需自动删除请保留 docker run 方式运行')
        break
        case '--init': warnings.push('--init 请在 compose 中写 init: true')
        break
        default:
          warnings.push(`忽略未知参数 ${flag}`)
          break
      }
      i++
      continue
    }

    const arg = next()
    switch (flag) {
      case '--name': if (arg) s.container_name = arg; break
      case '-p': case '--publish':
        if (arg) {
          if (!arg.includes(':')) {
            warnings.push(`-p ${arg}（未指定宿主端口，已临时写为 ${arg}:${arg}，请改成实际宿主端口）`)
          }
          s.ports!.push(arg.includes(':') ? arg : `${arg}:${arg}`)
        }
        break
      case '-v': case '--volume':
        if (arg) s.volumes!.push(arg)
        break
      case '--mount':
        if (arg) warnings.push(`--mount ${arg} 需手动转换为 volumes 语法`)
        break
      case '-e': case '--env':
        if (arg) s.environment!.push(arg)
        break
      case '--env-file':
        if (arg) warnings.push(`--env-file ${arg} 请改用 compose 的 env_file 字段`)
        break
      case '--restart':
        if (arg && arg !== 'no') s.restart = arg
        break
      case '-w': case '--workdir': if (arg) s.working_dir = arg; break
      case '--network': case '--net':
        if (arg && arg !== 'default') s.networks!.push(arg)
        break
      case '--gpus':
        warnings.push('--gpus 请在 compose 中使用 deploy.resources.reservations.devices（需手动补充）')
        break
      case '--entrypoint':
        if (arg) s.entrypoint = [arg]
        break
      case '-u': case '--user': if (arg) s.user = arg; break
      case '-h': case '--hostname': if (arg) s.hostname = arg; break
      case '--platform': if (arg) s.platform = arg; break
      case '--device':
        if (arg) s.volumes!.push(arg)
        break
      case '--label':
        warnings.push(`--label ${arg} 请在 compose 的 labels 字段手动添加`)
        break
      default:
        warnings.push(`忽略参数 ${flag}${arg ? ' ' + arg : ''}（compose 转换暂不支持）`)
        break
    }
    i++
  }

  if (!image) {
    throw new Error('未在命令中找到镜像名（第一个非参数项）')
  }
  s.image = image
  if (cmd.length) s.command = cmd

  // 服务名：镜像 repo 最后一段，去掉 tag，非法字符转 -
  const service = (image.split('@')[0].split(':')[0].split('/').pop() || 'app')
    .toLowerCase()
    .replace(/[^a-z0-9_.-]+/g, '-')
    .replace(/^-+|-+$/g, '') || 'app'

  return { service, yaml: buildYaml(service, s), warnings }
}

function buildYaml(service: string, s: ServiceSpec): string {
  const L: string[] = []
  L.push('services:')
  L.push(`  ${service}:`)
  L.push(`    image: ${yq(s.image || '')}`)
  if (s.container_name) L.push(`    container_name: ${yq(s.container_name)}`)
  if (s.restart) L.push(`    restart: ${s.restart}`)
  if (s.platform) L.push(`    platform: ${yq(s.platform)}`)
  if (s.user) L.push(`    user: ${yq(s.user)}`)
  if (s.hostname) L.push(`    hostname: ${yq(s.hostname)}`)
  if (s.working_dir) L.push(`    working_dir: ${yq(s.working_dir)}`)
  if (s.entrypoint?.length) L.push(`    entrypoint: [${s.entrypoint.map(x => yq(x)).join(', ')}]`)
  if (s.command?.length) {
    L.push(s.command.length === 1
      ? `    command: ${yq(s.command[0])}`
      : `    command: [${s.command.map(x => yq(x)).join(', ')}]`)
  }
  if (s.stdin_open) L.push('    stdin_open: true')
  if (s.tty) L.push('    tty: true')
  if (s.privileged) L.push('    privileged: true')
  if (s.ports?.length) {
    L.push('    ports:')
    for (const p of s.ports) L.push(`      - ${yq(p)}`)
  }
  if (s.volumes?.length) {
    L.push('    volumes:')
    for (const v of s.volumes) L.push(`      - ${yq(v)}`)
  }
  if (s.environment?.length) {
    L.push('    environment:')
    for (const e of s.environment) L.push(`      - ${yq(e)}`)
  }
  if (s.networks?.length) {
    L.push('    networks:')
    for (const n of s.networks) L.push(`      - ${n}`)
  }
  return L.join('\n')
}
