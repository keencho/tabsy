//! Claude Code 구성 보기: 훅 · 플러그인 · 스킬 · MCP · 기타(CLAUDE.md·에이전트·명령).
//!
//! 보기 전용. 합쳐지는 규칙은 Claude Code 안쪽이라 버전마다 바뀔 수 있어서
//! "최종 적용값" 을 계산하지 않고, 항목마다 어디서 왔는지(출처)를 붙여 늘어놓는다.
//! 플러그인 켬/끔만은 전역 → 레포 → 레포 로컬 순으로 덮어써서 보여 준다.

use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CfgKind {
    Hook,
    Plugin,
    Skill,
    Mcp,
    /// CLAUDE.md · 에이전트 · 명령
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CfgItem {
    pub kind: CfgKind,
    /// 훅: 이벤트(+ matcher), 플러그인: name@마켓, 스킬·MCP: 이름, 기타: 종류 + 이름
    pub name: String,
    /// 훅: 명령, 플러그인: 버전 · 설명, 스킬: 설명, MCP: 실행 명령·주소, 기타: 경로
    pub detail: String,
    /// 전역 · 레포 · 레포 로컬 · 상위 폴더 · 플러그인 이름
    pub source: String,
    /// 꺼져 있음 (플러그인이 꺼졌거나 MCP 를 껐음)
    pub off: bool,
    /// 파일로 열 수 있는 위치
    pub path: Option<PathBuf>,
}

pub const SRC_GLOBAL: &str = "전역";
pub const SRC_REPO: &str = "레포";
pub const SRC_LOCAL: &str = "레포 로컬";
pub const SRC_PARENT: &str = "상위 폴더";

fn read_json(p: &Path) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(p).ok()?).ok()
}

/// 한 줄로 (길면 자름)
fn one_line(s: &str, max: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > max {
        format!("{}…", s.chars().take(max).collect::<String>())
    } else {
        s
    }
}

/// `---` 사이 frontmatter 에서 한 줄짜리 key 값
fn front(text: &str, key: &str) -> Option<String> {
    let mut lines = text.lines();
    if lines.next()?.trim() != "---" {
        return None;
    }
    let mut found: Option<String> = None;
    for l in lines {
        if l.trim() == "---" {
            break;
        }
        if let Some(found) = found.as_mut() {
            // `description: >` 처럼 다음 줄들로 이어지는 값
            if found.is_empty() && l.starts_with(' ') {
                *found = l.trim().to_string();
            }
            if !found.is_empty() {
                break;
            }
            continue;
        }
        if let Some(v) = l.strip_prefix(key).and_then(|r| r.strip_prefix(':')) {
            let v = v.trim().trim_matches('"').trim_matches('\'');
            let v = if v == ">" || v == "|" || v == ">-" || v == "|-" { "" } else { v };
            found = Some(v.to_string());
            if !v.is_empty() {
                break;
            }
        }
    }
    found.filter(|s| !s.is_empty())
}

/// 훅 묶음 `{이벤트: [{matcher, hooks:[{command}]}]}` → 항목
fn push_hooks(out: &mut Vec<CfgItem>, hooks: &Value, source: &str, off: bool, path: &Path) {
    let Some(map) = hooks.as_object() else { return };
    for (event, groups) in map {
        for g in groups.as_array().into_iter().flatten() {
            let matcher = g["matcher"].as_str().filter(|m| !m.is_empty() && *m != "*");
            for h in g["hooks"].as_array().into_iter().flatten() {
                let cmd = h["command"].as_str().or(h["prompt"].as_str()).or(h["url"].as_str()).unwrap_or("");
                out.push(CfgItem {
                    kind: CfgKind::Hook,
                    name: match matcher {
                        Some(m) => format!("{event} · {}", one_line(m, 60)),
                        None => event.clone(),
                    },
                    detail: one_line(cmd, 200),
                    source: source.to_string(),
                    off,
                    path: Some(path.to_path_buf()),
                });
            }
        }
    }
}

/// MCP 서버 묶음 `{이름: {command,args}|{url}}` → 항목
fn push_mcp(out: &mut Vec<CfgItem>, servers: &Value, source: &str, off: &dyn Fn(&str) -> bool, path: &Path) {
    let Some(map) = servers.as_object() else { return };
    for (name, v) in map {
        let detail = if let Some(url) = v["url"].as_str() {
            url.to_string()
        } else {
            let args = v["args"].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).collect::<Vec<_>>().join(" ")).unwrap_or_default();
            one_line(&format!("{} {args}", v["command"].as_str().unwrap_or("")), 200)
        };
        out.push(CfgItem { kind: CfgKind::Mcp, name: name.clone(), detail, source: source.to_string(), off: off(name), path: Some(path.to_path_buf()) });
    }
}

/// `skills/*/SKILL.md` (한 단계 더 안쪽까지)
fn push_skills(out: &mut Vec<CfgItem>, dir: &Path, source: &str, off: bool) {
    let mut stack = vec![(dir.to_path_buf(), 0)];
    while let Some((d, depth)) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_dir() {
                continue;
            }
            let md = p.join("SKILL.md");
            if let Ok(text) = fs::read_to_string(&md) {
                let name = front(&text, "name").unwrap_or_else(|| e.file_name().to_string_lossy().to_string());
                let detail = front(&text, "description").map(|d| one_line(&d, 200)).unwrap_or_default();
                out.push(CfgItem { kind: CfgKind::Skill, name, detail, source: source.to_string(), off, path: Some(md) });
            } else if depth < 1 {
                stack.push((p, depth + 1));
            }
        }
    }
}

/// `agents/*.md`, `commands/*.md` → 기타
fn push_md_dir(out: &mut Vec<CfgItem>, dir: &Path, label: &str, source: &str, off: bool) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut files: Vec<PathBuf> = rd.flatten().map(|e| e.path()).filter(|p| p.extension().and_then(|x| x.to_str()) == Some("md")).collect();
    files.sort();
    for p in files {
        let stem = p.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let desc = fs::read_to_string(&p).ok().and_then(|t| front(&t, "description")).map(|d| one_line(&d, 160)).unwrap_or_default();
        out.push(CfgItem { kind: CfgKind::Other, name: format!("{label} · {stem}"), detail: desc, source: source.to_string(), off, path: Some(p) });
    }
}

fn push_memory(out: &mut Vec<CfgItem>, p: PathBuf, source: &str) {
    if p.is_file() {
        let name = format!("메모리 · {}", p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default());
        out.push(CfgItem { kind: CfgKind::Other, name, detail: p.to_string_lossy().to_string(), source: source.to_string(), off: false, path: Some(p) });
    }
}

/// enabledPlugins 를 덮어쓰기
fn overlay_enabled(map: &mut BTreeMap<String, bool>, settings: &Option<Value>) {
    if let Some(Value::Object(m)) = settings.as_ref().map(|s| &s["enabledPlugins"]) {
        for (k, v) in m {
            if let Some(b) = v.as_bool() {
                map.insert(k.clone(), b);
            }
        }
    }
}

/// 플러그인 하나와 그 안의 훅·스킬·MCP·에이전트·명령
fn push_plugin(out: &mut Vec<CfgItem>, id: &str, install: &Path, version: &str, enabled: bool) {
    let short = id.split('@').next().unwrap_or(id).to_string();
    let manifest = read_json(&install.join(".claude-plugin/plugin.json")).or_else(|| read_json(&install.join("plugin.json")));
    let desc = manifest.as_ref().and_then(|m| m["description"].as_str()).map(|d| one_line(d, 160)).unwrap_or_default();
    let detail = if desc.is_empty() { format!("v{version}") } else { format!("v{version} · {desc}") };
    out.push(CfgItem { kind: CfgKind::Plugin, name: id.to_string(), detail, source: SRC_GLOBAL.to_string(), off: !enabled, path: Some(install.to_path_buf()) });
    let src = format!("플러그인 {short}");
    let off = !enabled;
    // 훅: hooks/hooks.json ({"hooks":{...}} 또는 바로 {...})
    let hp = install.join("hooks/hooks.json");
    if let Some(h) = read_json(&hp) {
        let inner = if h["hooks"].is_object() { h["hooks"].clone() } else { h };
        push_hooks(out, &inner, &src, off, &hp);
    }
    // MCP: plugin.json 의 mcpServers (객체 또는 파일 경로), 없으면 .mcp.json
    let mcp_file = match manifest.as_ref().map(|m| &m["mcpServers"]) {
        Some(Value::Object(_)) => None,
        Some(Value::String(rel)) => Some(install.join(rel)),
        _ => Some(install.join(".mcp.json")),
    };
    let mcp = match &mcp_file {
        Some(p) => read_json(p).map(|v| if v["mcpServers"].is_object() { v["mcpServers"].clone() } else { v }),
        None => manifest.as_ref().map(|m| m["mcpServers"].clone()),
    };
    if let Some(m) = mcp {
        let at = mcp_file.unwrap_or_else(|| install.join(".claude-plugin/plugin.json"));
        push_mcp(out, &m, &src, &|_| off, &at);
    }
    push_skills(out, &install.join("skills"), &src, off);
    push_md_dir(out, &install.join("agents"), "에이전트", &src, off);
    push_md_dir(out, &install.join("commands"), "명령", &src, off);
}

/// 계정 루트(`~/.claude` 또는 CLAUDE_CONFIG_DIR) 에 딸린 `.claude.json`
pub fn claude_json_path(home: &Path, root: &Path) -> PathBuf {
    if root == home.join(".claude") {
        home.join(".claude.json")
    } else {
        root.join(".claude.json")
    }
}

/// `.claude.json` 의 projects 키 (슬래시, 대소문자 그대로)
fn project_key(dir: &Path) -> String {
    dir.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string()
}

/// 구성 모으기. `project` 가 있으면 그 레포 것을 더하고 플러그인 켬/끔을 덮어쓴다.
pub fn collect(home: &Path, root: &Path, project: Option<&Path>) -> Vec<CfgItem> {
    let mut out = Vec::new();
    let gs_path = root.join("settings.json");
    let gs = read_json(&gs_path);
    let (ps_path, ls_path) = match project {
        Some(p) => (Some(p.join(".claude/settings.json")), Some(p.join(".claude/settings.local.json"))),
        None => (None, None),
    };
    let ps = ps_path.as_deref().and_then(read_json);
    let ls = ls_path.as_deref().and_then(read_json);
    let cj = read_json(&claude_json_path(home, root));
    let proj_state = project.and_then(|p| {
        let key = project_key(p);
        let projects = cj.as_ref()?["projects"].as_object()?;
        projects.iter().find(|(k, _)| k.eq_ignore_ascii_case(&key)).map(|(_, v)| v.clone())
    });

    // 훅
    if let Some(s) = &gs {
        push_hooks(&mut out, &s["hooks"], SRC_GLOBAL, false, &gs_path);
    }
    if let (Some(s), Some(p)) = (&ps, &ps_path) {
        push_hooks(&mut out, &s["hooks"], SRC_REPO, false, p);
    }
    if let (Some(s), Some(p)) = (&ls, &ls_path) {
        push_hooks(&mut out, &s["hooks"], SRC_LOCAL, false, p);
    }

    // 플러그인 (+ 안의 훅·스킬·MCP)
    let mut enabled = BTreeMap::new();
    overlay_enabled(&mut enabled, &gs);
    overlay_enabled(&mut enabled, &ps);
    overlay_enabled(&mut enabled, &ls);
    if let Some(Value::Object(plugins)) = read_json(&root.join("plugins/installed_plugins.json")).map(|v| v["plugins"].clone()) {
        for (id, entries) in plugins {
            // 같은 플러그인이 범위별로 여러 개면 맨 마지막(가장 최근) 것
            let Some(e) = entries.as_array().and_then(|a| a.last()) else { continue };
            let Some(install) = e["installPath"].as_str() else { continue };
            let version = e["version"].as_str().unwrap_or("");
            push_plugin(&mut out, &id, Path::new(install), version, enabled.get(&id).copied().unwrap_or(true));
        }
    }

    // 스킬·에이전트·명령
    push_skills(&mut out, &root.join("skills"), SRC_GLOBAL, false);
    push_md_dir(&mut out, &root.join("agents"), "에이전트", SRC_GLOBAL, false);
    push_md_dir(&mut out, &root.join("commands"), "명령", SRC_GLOBAL, false);
    if let Some(p) = project {
        push_skills(&mut out, &p.join(".claude/skills"), SRC_REPO, false);
        push_md_dir(&mut out, &p.join(".claude/agents"), "에이전트", SRC_REPO, false);
        push_md_dir(&mut out, &p.join(".claude/commands"), "명령", SRC_REPO, false);
    }

    // MCP
    let cj_path = claude_json_path(home, root);
    if let Some(c) = &cj {
        push_mcp(&mut out, &c["mcpServers"], SRC_GLOBAL, &|_| false, &cj_path);
    }
    if let Some(p) = project {
        let state = proj_state.clone().unwrap_or(Value::Object(Map::new()));
        push_mcp(&mut out, &state["mcpServers"], SRC_LOCAL, &|_| false, &cj_path);
        let mp = p.join(".mcp.json");
        if let Some(m) = read_json(&mp) {
            let disabled: Vec<String> = state["disabledMcpjsonServers"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(str::to_string)).collect();
            push_mcp(&mut out, &m["mcpServers"], SRC_REPO, &|n| disabled.iter().any(|d| d == n), &mp);
        }
    }

    // CLAUDE.md
    push_memory(&mut out, root.join("CLAUDE.md"), SRC_GLOBAL);
    if let Some(p) = project {
        let mut parents: Vec<&Path> = p.ancestors().skip(1).collect();
        parents.reverse();
        for a in parents {
            push_memory(&mut out, a.join("CLAUDE.md"), SRC_PARENT);
        }
        push_memory(&mut out, p.join("CLAUDE.md"), SRC_REPO);
        push_memory(&mut out, p.join(".claude/CLAUDE.md"), SRC_REPO);
        push_memory(&mut out, p.join("CLAUDE.local.md"), SRC_LOCAL);
        // 레포 화면: 레포 것 → 전역 → 플러그인 순 (같은 순위 안은 그대로)
        let rank = |s: &str| match s {
            SRC_REPO | SRC_LOCAL | SRC_PARENT => 0,
            SRC_GLOBAL => 1,
            _ => 2,
        };
        out.sort_by_key(|i| rank(&i.source));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    fn write(p: PathBuf, s: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, s).unwrap();
    }

    #[test]
    fn frontmatter_values() {
        let t = "---\nname: grill-me\ndescription: 계획을 캐묻는다\n---\n본문";
        assert_eq!(front(t, "name").as_deref(), Some("grill-me"));
        assert_eq!(front(t, "description").as_deref(), Some("계획을 캐묻는다"));
        let folded = "---\nname: x\ndescription: >\n  여러 줄\n  설명\n---\n";
        assert_eq!(front(folded, "description").as_deref(), Some("여러 줄"));
        assert_eq!(front("본문만", "name"), None);
    }

    #[test]
    fn collects_global_project_and_plugin_items() {
        let h = TempHome::new();
        let home = h.dir.clone();
        let root = home.join(".claude");
        let plug = root.join("plugins/cache/mk/demo/1.0.0");
        let proj = home.join("work/repo");
        write(root.join("settings.json"), r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"python guard.py"}]}]},"enabledPlugins":{"demo@mk":true}}"#);
        write(root.join("plugins/installed_plugins.json"), &format!(r#"{{"version":2,"plugins":{{"demo@mk":[{{"scope":"user","installPath":{},"version":"1.0.0"}}]}}}}"#, serde_json::to_string(&plug.to_string_lossy()).unwrap()));
        write(plug.join(".claude-plugin/plugin.json"), r#"{"name":"demo","description":"데모","mcpServers":"./.mcp.json"}"#);
        write(plug.join(".mcp.json"), r#"{"mcpServers":{"demo-mcp":{"type":"http","url":"https://x"}}}"#);
        write(plug.join("hooks/hooks.json"), r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"check"}]}]}}"#);
        write(plug.join("skills/one/SKILL.md"), "---\nname: one\ndescription: 하나\n---\n");
        write(root.join("skills/mine/SKILL.md"), "---\nname: mine\ndescription: 내 것\n---\n");
        write(home.join(".claude.json"), &format!(r#"{{"mcpServers":{{"g":{{"command":"npx","args":["g-mcp"]}}}},"projects":{{{}:{{"disabledMcpjsonServers":["r2"]}}}}}}"#, serde_json::to_string(&project_key(&proj)).unwrap()));
        write(proj.join(".claude/settings.local.json"), r#"{"enabledPlugins":{"demo@mk":false}}"#);
        write(proj.join(".mcp.json"), r#"{"mcpServers":{"r1":{"command":"a"},"r2":{"command":"b"}}}"#);
        write(proj.join("CLAUDE.md"), "규칙");
        write(home.join("work/CLAUDE.md"), "상위 규칙");

        let g = collect(&home, &root, None);
        let names = |items: &[CfgItem], k: CfgKind| items.iter().filter(|i| i.kind == k).map(|i| format!("{}|{}|{}", i.name, i.source, i.off)).collect::<Vec<_>>();
        assert_eq!(names(&g, CfgKind::Hook), ["Stop|전역|false", "PreToolUse · Bash|플러그인 demo|false"]);
        assert_eq!(names(&g, CfgKind::Plugin), ["demo@mk|전역|false"]);
        assert_eq!(names(&g, CfgKind::Skill), ["one|플러그인 demo|false", "mine|전역|false"]);
        assert_eq!(names(&g, CfgKind::Mcp), ["demo-mcp|플러그인 demo|false", "g|전역|false"]);

        // 레포: 로컬 설정이 플러그인을 끔 → 안의 것도 꺼짐, .mcp.json r2 는 꺼둠
        let p = collect(&home, &root, Some(&proj));
        assert_eq!(names(&p, CfgKind::Plugin), ["demo@mk|전역|true"]);
        assert!(p.iter().filter(|i| i.source == "플러그인 demo").all(|i| i.off));
        assert_eq!(names(&p, CfgKind::Mcp), ["r1|레포|false", "r2|레포|true", "g|전역|false", "demo-mcp|플러그인 demo|true"]);
        let mem: Vec<_> = p.iter().filter(|i| i.kind == CfgKind::Other).map(|i| i.source.as_str()).collect();
        assert_eq!(mem, [SRC_PARENT, SRC_REPO]);
    }
}
