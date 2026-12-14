//! Docker 在 WSL 发行版内的安装、配置与生命周期管理。

use super::command::{
    run_in_distro, run_in_distro_streaming, run_program, CmdOutcome,
};
use super::wsl;

/// Docker Engine 对 Windows 侧暴露的 TCP 端点（仅 localhost，安全）。
pub const ENGINE_ENDPOINT: &str = "tcp://127.0.0.1:2375";
pub const ENGINE_HTTP: &str = "http://127.0.0.1:2375";

/// 检查发行版内是否安装了 docker CLI。
pub fn is_docker_installed(distro: &str) -> bool {
    let out = run_in_distro(distro, "command -v docker >/dev/null 2>&1 && echo yes || echo no");
    out.stdout.trim() == "yes"
}

/// 获取 docker 版本字符串。
pub fn docker_version(distro: &str) -> String {
    let out = run_in_distro(distro, "docker --version 2>/dev/null || true");
    out.stdout.trim().to_string()
}

/// 检查 docker daemon 是否活跃（systemctl 优先，退回 service / pgrep）。
pub fn is_engine_running(distro: &str) -> bool {
    let out = run_in_distro(
        distro,
        "if command -v systemctl >/dev/null 2>&1; then systemctl is-active --quiet docker; \
         elif command -v service >/dev/null 2>&1; then service docker status >/dev/null 2>&1; \
         else pgrep -x dockerd >/dev/null 2>&1; fi && echo RUNNING || echo STOPPED",
    );
    out.stdout.contains("RUNNING")
}

/// 把字符串包装为 shell 单引号字面量（内嵌单引号用 '\'' 转义），用于脚本参数化。
fn sh_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// 检查当前用户是否已在 docker 组内。
pub fn is_user_in_docker_group(distro: &str, user: &str) -> bool {
    let out = run_in_distro(distro, &format!("id -nG {} 2>/dev/null", sh_quote(user)));
    out.stdout
        .split_whitespace()
        .any(|g| g.eq_ignore_ascii_case("docker"))
}

/// 检查 TCP 端点是否在监听（在 WSL 内用 ss 或 curl 探测）。
pub fn is_tcp_endpoint_ready(distro: &str) -> bool {
    let out = run_in_distro(
        distro,
        "if command -v ss >/dev/null 2>&1; then ss -ltn 2>/dev/null | grep -q ':2375'; \
         elif command -v netstat >/dev/null 2>&1; then netstat -ltn 2>/dev/null | grep -q ':2375'; \
         else curl -s --max-time 2 http://127.0.0.1:2375/_ping >/dev/null 2>&1; fi && echo YES || echo NO",
    );
    out.stdout.contains("YES")
}

/// 安装 Docker（apt 方式），流式输出日志。
pub fn install_docker<F>(distro: &str, mut log: F) -> CmdOutcome
where
    F: FnMut(&str),
{
    log(&format!("[1/4] 更新 apt 索引（发行版: {}）...", distro));
    let r1 = run_in_distro_streaming(
        distro,
        "export DEBIAN_FRONTEND=noninteractive; apt-get update -y",
        |l| log(l),
    );
    if !r1.success {
        return r1;
    }

    log("[2/4] 安装 docker.io 及其依赖...");
    let r2 = run_in_distro_streaming(
        distro,
        "export DEBIAN_FRONTEND=noninteractive; apt-get install -y docker.io ca-certificates curl",
        |l| log(l),
    );
    if !r2.success {
        return r2;
    }

    log("[3/4] 配置 daemon 监听 TCP 127.0.0.1:2375...");
    let r3 = configure_daemon(distro);
    if !r3.success {
        return r3;
    }
    log(&r3.combined());

    log("[4/4] 启动 Docker 服务...");
    let r4 = start_engine(distro);
    log(&r4.combined());

    let ok = r4.success && is_engine_running(distro);
    CmdOutcome {
        success: ok,
        code: if ok { Some(0) } else { Some(1) },
        stdout: String::new(),
        stderr: if ok {
            String::new()
        } else {
            "安装已完成但引擎未能启动，请查看日志".to_string()
        },
    }
}

/// 配置 daemon 监听 TCP 127.0.0.1:2375。
///
/// 关键点：不能把 hosts 写进 daemon.json —— systemd 的 docker.service
/// 已带 `-H fd://`，两者会冲突导致 dockerd 启动失败。
/// 正确做法是用 systemd drop-in 覆盖 ExecStart，追加 TCP 监听。
/// 对非 systemd 系统（旧 WSL）则退回修改 /etc/default/docker 的 DOCKER_OPTS。
pub fn configure_daemon(distro: &str) -> CmdOutcome {
    let script = r#"
set -e
# 清理 daemon.json 中可能存在的 hosts（避免与 -H 参数冲突）
if [ -f /etc/docker/daemon.json ] && command -v python3 >/dev/null 2>&1; then
python3 - <<'PY'
import json, os
p='/etc/docker/daemon.json'
try:
    cfg=json.load(open(p))
except Exception:
    cfg={}
if 'hosts' in cfg:
    del cfg['hosts']
    if cfg:
        json.dump(cfg, open(p,'w'), indent=2)
    else:
        os.remove(p)
    print('已从 daemon.json 移除 hosts')
PY
fi

if command -v systemctl >/dev/null 2>&1; then
    # 探测发行版内 dockerd 的实际路径，避免硬编码 /usr/bin/dockerd
    DOCKERD_BIN=$(command -v dockerd 2>/dev/null || true)
    if [ -z "$DOCKERD_BIN" ]; then
        echo '未找到 dockerd，跳过 drop-in 配置'
        exit 1
    fi
    echo "dockerd 路径: $DOCKERD_BIN"
    mkdir -p /etc/systemd/system/docker.service.d
    cat > /etc/systemd/system/docker.service.d/wsldock.conf <<EOF
[Service]
ExecStart=
ExecStart=$DOCKERD_BIN -H fd:// -H tcp://127.0.0.1:2375 --containerd=/run/containerd/containerd.sock
EOF
    echo 'systemd drop-in 已写入'
    systemctl daemon-reload
    systemctl reset-failed docker.service 2>/dev/null || true
    systemctl restart docker
    sleep 3
    systemctl is-active docker && echo 'ENGINE_ACTIVE'
else
    # 非 systemd 系统：修改 DOCKER_OPTS
    if ! grep -q 'wsldock-tcp' /etc/default/docker 2>/dev/null; then
        echo '# wsldock-tcp: expose engine on localhost' >> /etc/default/docker
        echo 'DOCKER_OPTS="$DOCKER_OPTS -H tcp://127.0.0.1:2375"' >> /etc/default/docker
    fi
    service docker restart
    sleep 3
    echo 'DOCKER_OPTS 已配置'
fi

# 验证端口
if command -v ss >/dev/null 2>&1; then
    ss -ltn | grep -q ':2375' && echo 'PORT_READY' || echo 'PORT_NOT_READY'
else
    curl -s --max-time 2 http://127.0.0.1:2375/_ping >/dev/null 2>&1 && echo 'PORT_READY' || echo 'PORT_NOT_READY'
fi
"#;
    let out = run_in_distro(distro, script);
    let ok = out.success && out.stdout.contains("PORT_READY");
    CmdOutcome {
        success: ok,
        code: if ok { Some(0) } else { Some(1) },
        stdout: out.stdout,
        stderr: out.stderr,
    }
}

/// 将指定用户加入 docker 组（需要重新登录 WSL 会话才生效）。
pub fn add_user_to_docker_group(distro: &str, user: &str) -> CmdOutcome {
    run_in_distro(distro, &format!("usermod -aG docker {} && echo OK", sh_quote(user)))
}

/// 启动 Docker 引擎。
pub fn start_engine(distro: &str) -> CmdOutcome {
    run_in_distro(
        distro,
        "if command -v systemctl >/dev/null 2>&1; then systemctl start docker; \
         else service docker start; fi; echo done",
    )
}

/// 停止 Docker 引擎。
pub fn stop_engine(distro: &str) -> CmdOutcome {
    run_in_distro(
        distro,
        "if command -v systemctl >/dev/null 2>&1; then systemctl stop docker; \
         else service docker stop; fi; echo done",
    )
}

/// 重启 Docker 引擎。
pub fn restart_engine(distro: &str) -> CmdOutcome {
    run_in_distro(
        distro,
        "if command -v systemctl >/dev/null 2>&1; then systemctl restart docker; \
         else service docker restart; fi; echo done",
    )
}

/// 一键修复权限：把当前用户加入 docker 组（用于已有 Docker 但报 permission denied 的场景）。
pub fn fix_permission(distro: &str, user: &str) -> CmdOutcome {
    add_user_to_docker_group(distro, user)
}

/// 综合环境体检：返回一份状态摘要。
#[derive(Debug, Clone)]
pub struct HealthReport {
    pub distro_installed: bool,
    pub docker_installed: bool,
    pub engine_running: bool,
    pub user_in_group: bool,
    pub tcp_ready: bool,
    pub docker_version: String,
}

pub fn health_check(distro: &str, user: &str) -> HealthReport {
    // 发行版是否存在：优先按名字精确匹配，列表读取失败时退回"名字非空"判断
    let distros = list_distros();
    let distro_installed = if distros.is_empty() {
        !distro.is_empty()
    } else {
        distros.iter().any(|d| d.name == distro)
    };

    if distro.is_empty() {
        return HealthReport {
            distro_installed,
            docker_installed: false,
            engine_running: false,
            user_in_group: false,
            tcp_ready: false,
            docker_version: String::new(),
        };
    }

    // 一次 wsl.exe 调用采集全部指标：冷启动时每次调用可达数秒，逐项检查会拖到几十秒。
    let script = format!(
        r#"
command -v docker >/dev/null 2>&1 && echo "DOCKER_BIN=yes" || echo "DOCKER_BIN=no"
echo "VERSION=$(docker --version 2>/dev/null | tr -d '\n')"
if command -v systemctl >/dev/null 2>&1; then
  systemctl is-active --quiet docker && echo "ENGINE=yes" || echo "ENGINE=no"
elif command -v service >/dev/null 2>&1; then
  service docker status >/dev/null 2>&1 && echo "ENGINE=yes" || echo "ENGINE=no"
else
  pgrep -x dockerd >/dev/null 2>&1 && echo "ENGINE=yes" || echo "ENGINE=no"
fi
id -nG {user} 2>/dev/null | tr ' ' '\n' | grep -qx docker && echo "GROUP=yes" || echo "GROUP=no"
if command -v ss >/dev/null 2>&1; then
  ss -ltn 2>/dev/null | grep -q ':2375' && echo "TCP=yes" || echo "TCP=no"
elif command -v netstat >/dev/null 2>&1; then
  netstat -ltn 2>/dev/null | grep -q ':2375' && echo "TCP=yes" || echo "TCP=no"
else
  curl -s --max-time 2 http://127.0.0.1:2375/_ping >/dev/null 2>&1 && echo "TCP=yes" || echo "TCP=no"
fi
"#,
        user = sh_quote(user)
    );

    let out = run_in_distro(distro, &script);
    let text = out.combined();
    let field = |key: &str| -> String {
        let prefix = format!("{}=", key);
        text.lines()
            .find_map(|l| l.trim().strip_prefix(prefix.as_str()).map(|v| v.trim().to_string()))
            .unwrap_or_default()
    };
    let yes = |key: &str| field(key).eq_ignore_ascii_case("yes");

    let installed = yes("DOCKER_BIN");
    HealthReport {
        distro_installed,
        docker_installed: installed,
        engine_running: installed && yes("ENGINE"),
        user_in_group: installed && yes("GROUP"),
        tcp_ready: installed && yes("TCP"),
        docker_version: if installed { field("VERSION") } else { String::new() },
    }
}

fn list_distros() -> Vec<wsl::Distro> {
    wsl::list_distros()
}

/// 在 Windows 侧创建 Docker context，指向 WSL 暴露的 TCP 端点（方便CLI也能用）。
pub fn create_windows_context() -> CmdOutcome {
    // 先删除可能存在的同名 context，再创建
    let _ = run_program("docker.exe", &["context", "rm", "-f", "wsldock"]);
    run_program(
        "docker.exe",
        &[
            "context",
            "create",
            "wsldock",
            "--docker",
            &format!("host={}", ENGINE_ENDPOINT),
        ],
    )
}
