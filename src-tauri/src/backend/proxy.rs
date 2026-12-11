//! 镜像代理 / 加速：国内拉取 Docker Hub 镜像常失败，这里提供两种方案：
//!   1. daemon.json 的 registry-mirrors（引擎级，对所有拉取生效）
//!   2. 拉取时给镜像名加代理前缀（应用级，不改 daemon）
//!
//! 注意：与 systemd 的 `-H fd://` 不冲突，因为 registry-mirrors 与 hosts 是不同字段。

use super::command::{run_in_distro, CmdOutcome};
use serde::{Deserialize, Serialize};

/// 内置国内镜像加速源预设
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MirrorPreset {
    pub id: String,
    pub name: String,
    pub url: String,
    pub description: String,
}

pub fn presets() -> Vec<MirrorPreset> {
    vec![
        MirrorPreset {
            id: "daocloud".to_string(),
            name: "DaoCloud".to_string(),
            url: "https://docker.m.daocloud.io".to_string(),
            description: "DaoCloud 公共加速器".to_string(),
        },
        MirrorPreset {
            id: "ustc".to_string(),
            name: "中科大 USTC".to_string(),
            url: "https://docker.mirrors.ustc.edu.cn".to_string(),
            description: "中国科学技术大学镜像站".to_string(),
        },
        MirrorPreset {
            id: "163".to_string(),
            name: "网易云".to_string(),
            url: "https://hub-mirror.c.163.com".to_string(),
            description: "网易云 Docker 镜像加速".to_string(),
        },
        MirrorPreset {
            id: "aliyun".to_string(),
            name: "阿里云个人加速器".to_string(),
            url: "".to_string(),
            description: "需在阿里云控制台获取专属地址，填入自定义 URL".to_string(),
        },
        MirrorPreset {
            id: "tencent".to_string(),
            name: "腾讯云".to_string(),
            url: "https://mirror.ccs.tencentyun.com".to_string(),
            description: "腾讯云 Docker 镜像加速（仅内网/云服务器）".to_string(),
        },
    ]
}

/// 拉取镜像时的代理前缀方案
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PrefixPreset {
    pub id: String,
    pub name: String,
    /// 前缀模板，{image} 会被替换为原始镜像名
    pub template: String,
    pub description: String,
}

pub fn prefix_presets() -> Vec<PrefixPreset> {
    vec![
        PrefixPreset {
            id: "none".to_string(),
            name: "不使用前缀".to_string(),
            template: "{image}".to_string(),
            description: "直接拉取原始镜像名".to_string(),
        },
        PrefixPreset {
            id: "daocloud".to_string(),
            name: "DaoCloud 前缀".to_string(),
            template: "docker.m.daocloud.io/{image}".to_string(),
            description: "把 docker.io 官方镜像替换为 DaoCloud 前缀".to_string(),
        },
        PrefixPreset {
            id: "aliyun".to_string(),
            name: "阿里云前缀".to_string(),
            template: "registry.cn-hangzhou.aliyuncs.com/{image}".to_string(),
            description: "阿里云容器镜像服务（需自建命名空间镜像）".to_string(),
        },
    ]
}

/// 应用前缀到镜像名。
/// 规则：
/// - 若镜像已包含 registry（含 '.' 或 ':' 且第一段不是 library），视为非官方镜像，默认不加前缀
/// - docker.io/library/nginx → {prefix}/library/nginx
/// - nginx → {prefix}/library/nginx
/// - library/nginx → {prefix}/library/nginx
pub fn apply_prefix(image: &str, template: &str) -> String {
    if template.is_empty() || template == "{image}" {
        return image.to_string();
    }
    let normalized = image.strip_prefix("docker.io/").unwrap_or(image);
    let first_seg = normalized.split('/').next().unwrap_or("");
    let is_official = !first_seg.contains('.') && !first_seg.contains(':');
    let target = if is_official && !normalized.contains('/') {
        format!("library/{}", normalized)
    } else {
        normalized.to_string()
    };
    // 非官方镜像（带 registry）不套前缀
    if !is_official {
        return normalized.to_string();
    }
    let mut result = template.replace("{image}", &target);
    // 模板本身已写 library/ 时，避免与官方镜像自动补全的 library/ 叠加成 library/library/
    if target.starts_with("library/") {
        result = result.replace("library/library/", "library/");
    }
    result
}

/// 读取当前 registry-mirrors 配置
pub fn get_mirrors(distro: &str) -> Vec<String> {
    let script = r#"
if [ -f /etc/docker/daemon.json ]; then
python3 - <<'PY'
import json
try:
    cfg=json.load(open('/etc/docker/daemon.json'))
    ms=cfg.get('registry-mirrors', [])
    print('\n'.join(ms) if isinstance(ms, list) else ms)
except Exception:
    pass
PY
fi
"#;
    let out = run_in_distro(distro, script);
    out.stdout.lines().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect()
}

/// 设置 registry-mirrors（保留其他配置，不动 hosts 字段，避免与 systemd -H 冲突）
pub fn set_mirrors(distro: &str, mirrors: &[String]) -> CmdOutcome {
    let list_json = serde_json::to_string(&mirrors.iter().map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>()).unwrap_or_else(|_| "[]".to_string());
    let script = format!(
        r#"
set -e
mkdir -p /etc/docker
python3 - <<'PY'
import json, os
p='/etc/docker/daemon.json'
try:
    cfg=json.load(open(p))
except Exception:
    cfg={{}}
cfg['registry-mirrors']={list_json}
if not cfg['registry-mirrors']:
    del cfg['registry-mirrors']
json.dump(cfg, open(p,'w'), indent=2)
print('registry-mirrors 已更新')
PY
if command -v systemctl >/dev/null 2>&1; then
    systemctl reset-failed docker.service 2>/dev/null || true
    systemctl restart docker
    sleep 3
    systemctl is-active docker && echo 'ENGINE_ACTIVE'
else
    service docker restart
    sleep 3
    echo 'ENGINE_ACTIVE'
fi
"#,
        list_json = list_json
    );
    let out = run_in_distro(distro, &script);
    let ok = out.success && (out.stdout.contains("ENGINE_ACTIVE") || out.stdout.contains("已更新"));
    CmdOutcome { success: ok, ..out }
}

/// 测试镜像加速是否生效：用 daemon 的 registry-mirrors 拉取一个极小镜像探测
pub fn test_mirror(distro: &str, image: &str) -> CmdOutcome {
    let script = format!("timeout 60 docker pull '{}' 2>&1 | tail -20", image.replace('\'', "'\\''"));
    run_in_distro(distro, &script)
}
