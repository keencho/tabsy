//! 세션 라벨·프로젝트 라벨·세션 제목·즐겨찾기·메타데이터 내보내기/가져오기.

use crate::paths::{read_json, write_json_pretty, Paths};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

/// `session-labels.json` 의 `{"labels": {sid: [..]}}`.
///
/// 읽을 때는 구버전 형태(문자열 하나, 빈 문자열)도 받고, 쓸 때는 항상 배열.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Labels {
    pub labels: HashMap<String, Vec<String>>,
}

impl<'de> Deserialize<'de> for Labels {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        struct RawLabels {
            #[serde(default)]
            labels: HashMap<String, serde_json::Value>,
        }
        let raw = RawLabels::deserialize(deserializer)?;
        let mut labels = HashMap::new();
        for (k, v) in raw.labels {
            let vec = match v {
                serde_json::Value::String(s) => {
                    if s.is_empty() {
                        vec![]
                    } else {
                        vec![s]
                    }
                }
                serde_json::Value::Array(arr) => arr
                    .into_iter()
                    .filter_map(|item| item.as_str().map(String::from))
                    .collect(),
                _ => vec![],
            };
            labels.insert(k, vec);
        }
        Ok(Labels { labels })
    }
}

impl Serialize for Labels {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry("labels", &self.labels)?;
        map.end()
    }
}

/// 고정 프로젝트 하나. 폴더 이름은 경로로 되돌릴 수 없어 경로를 같이 둔다.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct PinnedProject {
    pub folder: String,
    pub path: String,
}

/// 경로 비교용: 소문자, `/` → `\`, 끝 구분자 제거 (Windows 기준)
pub fn norm_path(p: &str) -> String {
    p.replace('/', "\\").trim_end_matches('\\').to_lowercase()
}

/// `path` 가 속한 가장 가까운 최상위 폴더와, 그 안에서의 상대 경로 (`path` 자체가 최상위면 빈 문자열).
pub fn nearest_root<'a>(path: &str, roots: &'a [String]) -> Option<(&'a str, String)> {
    let segs: Vec<&str> = path.split(['\\', '/']).filter(|x| !x.is_empty()).collect();
    roots
        .iter()
        .filter_map(|r| {
            let rs: Vec<&str> = r.split(['\\', '/']).filter(|x| !x.is_empty()).collect();
            let under = rs.len() <= segs.len() && rs.iter().zip(&segs).all(|(a, b)| a.to_lowercase() == b.to_lowercase());
            under.then(|| (r.as_str(), rs.len(), segs[rs.len()..].join("\\")))
        })
        .max_by_key(|(_, n, _)| *n)
        .map(|(r, _, rel)| (r, rel))
}

/// 메타데이터 파일 경로들 (설정 > 데이터 화면 표시용).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MetadataPaths {
    pub claude_dir: String,
    pub session_labels: String,
    pub project_labels: String,
    pub session_titles: String,
}

/// 내보내기 파일 형식 (3키).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct MetadataExport {
    pub session_labels: serde_json::Value,
    pub project_labels: serde_json::Value,
    pub session_titles: serde_json::Value,
}

impl Paths {
    // --- 세션 라벨 ---

    /// `session-labels.json` 을 읽는다 (없거나 깨지면 빈 값).
    pub fn load_labels(&self) -> Labels {
        read_json(&self.session_labels_file()).unwrap_or_default()
    }

    /// `session-labels.json` 을 pretty 로 쓴다.
    pub fn save_labels(&self, labels: &Labels) -> Result<(), String> {
        write_json_pretty(&self.session_labels_file(), labels)
    }

    /// 세션 하나의 라벨.
    pub fn labels_for_session(&self, session_id: &str) -> Vec<String> {
        self.load_labels()
            .labels
            .get(session_id)
            .cloned()
            .unwrap_or_default()
    }

    /// 세션 라벨을 바꾼다 (빈 문자열은 버리고, 남은 게 없으면 항목 삭제).
    pub fn set_labels(&self, session_id: &str, labels: Vec<String>) -> Result<(), String> {
        let mut all = self.load_labels();
        let filtered: Vec<String> = labels.into_iter().filter(|l| !l.is_empty()).collect();
        if filtered.is_empty() {
            all.labels.remove(session_id);
        } else {
            all.labels.insert(session_id.to_string(), filtered);
        }
        self.save_labels(&all)
    }

    // --- 프로젝트 라벨 ---

    /// `project-labels.json` `{folder: label}`.
    pub fn load_project_labels(&self) -> HashMap<String, String> {
        read_json(&self.project_labels_file()).unwrap_or_default()
    }

    /// `project-labels.json` 을 pretty 로 쓴다.
    pub fn save_project_labels(&self, labels: &HashMap<String, String>) -> Result<(), String> {
        write_json_pretty(&self.project_labels_file(), labels)
    }

    /// 프로젝트 라벨을 바꾼다 (빈 문자열 = 삭제).
    pub fn set_project_label(&self, project_folder: &str, label: &str) -> Result<(), String> {
        let mut labels = self.load_project_labels();
        if label.is_empty() {
            labels.remove(project_folder);
        } else {
            labels.insert(project_folder.to_string(), label.to_string());
        }
        self.save_project_labels(&labels)
    }

    // --- 세션 제목 ---

    /// `session-titles.json` `{sid: title}`.
    pub fn load_session_titles(&self) -> HashMap<String, String> {
        read_json(&self.session_titles_file()).unwrap_or_default()
    }

    /// `session-titles.json` 을 pretty 로 쓴다.
    pub fn save_session_titles(&self, titles: &HashMap<String, String>) -> Result<(), String> {
        write_json_pretty(&self.session_titles_file(), titles)
    }

    /// 세션 제목을 바꾼다 (빈 문자열 = 삭제).
    pub fn set_session_title(&self, session_id: &str, title: &str) -> Result<(), String> {
        let mut titles = self.load_session_titles();
        if title.is_empty() {
            titles.remove(session_id);
        } else {
            titles.insert(session_id.to_string(), title.to_string());
        }
        self.save_session_titles(&titles)
    }

    // --- 즐겨찾기 ---

    /// `favorite-sessions.json` `[sid]`. 없으면 빈 목록, 깨졌으면 에러.
    pub fn get_favorite_sessions(&self) -> Result<Vec<String>, String> {
        let p = self.favorites_file();
        if !p.exists() {
            return Ok(vec![]);
        }
        let content = fs::read_to_string(&p).map_err(|e| e.to_string())?;
        serde_json::from_str(&content).map_err(|e| e.to_string())
    }

    /// 즐겨찾기를 켜거나 끄고 새 목록을 돌려준다.
    pub fn set_session_favorite(
        &self,
        session_id: &str,
        favorite: bool,
    ) -> Result<Vec<String>, String> {
        let mut list = self.get_favorite_sessions().unwrap_or_default();
        if favorite {
            if !list.iter().any(|s| s == session_id) {
                list.push(session_id.to_string());
            }
        } else {
            list.retain(|s| s != session_id);
        }
        write_json_pretty(&self.favorites_file(), &list)?;
        Ok(list)
    }

    /// 즐겨찾기를 뒤집는다. (새 상태, 새 목록)
    pub fn toggle_session_favorite(&self, session_id: &str) -> Result<(bool, Vec<String>), String> {
        let now = self
            .get_favorite_sessions()
            .unwrap_or_default()
            .iter()
            .any(|s| s == session_id);
        let list = self.set_session_favorite(session_id, !now)?;
        Ok((!now, list))
    }

    // --- 고정 프로젝트 ---

    /// `pinned-projects.json` `[{folder, path}]`. 세션이 없어도 사이드바에 남길 프로젝트.
    pub fn load_pinned_projects(&self) -> Vec<PinnedProject> {
        read_json(&self.pinned_projects_file()).unwrap_or_default()
    }

    /// 프로젝트 고정을 켜거나 끄고 새 목록을 돌려준다.
    pub fn set_project_pinned(
        &self,
        project_folder: &str,
        project_path: &str,
        pinned: bool,
    ) -> Result<Vec<PinnedProject>, String> {
        let mut list = self.load_pinned_projects();
        list.retain(|p| p.folder != project_folder);
        if pinned {
            list.push(PinnedProject {
                folder: project_folder.to_string(),
                path: project_path.to_string(),
            });
        }
        write_json_pretty(&self.pinned_projects_file(), &list)?;
        Ok(list)
    }

    // --- 최상위 폴더 ---

    /// `project-roots.json` `["D:\workspace\keencho", …]`. 사이드바에서 하위 폴더 프로젝트를 묶는 부모 폴더.
    pub fn load_project_roots(&self) -> Vec<String> {
        read_json(&self.project_roots_file()).unwrap_or_default()
    }

    /// 최상위 폴더 지정을 켜거나 끄고 새 목록을 돌려준다.
    pub fn set_project_root(&self, path: &str, on: bool) -> Result<Vec<String>, String> {
        let mut list = self.load_project_roots();
        let key = norm_path(path);
        list.retain(|p| norm_path(p) != key);
        if on {
            list.push(path.trim_end_matches(['\\', '/']).to_string());
        }
        write_json_pretty(&self.project_roots_file(), &list)?;
        Ok(list)
    }

    // --- 메타데이터 ---

    /// 메타데이터 파일 경로들.
    pub fn metadata_paths(&self) -> MetadataPaths {
        let s = |p: &Path| p.to_string_lossy().to_string();
        MetadataPaths {
            claude_dir: s(&self.claude_dir()),
            session_labels: s(&self.session_labels_file()),
            project_labels: s(&self.project_labels_file()),
            session_titles: s(&self.session_titles_file()),
        }
    }

    /// 라벨·프로젝트 라벨·제목 3파일을 하나의 JSON 으로 내보낸다 (없거나 깨진 파일은 `{}`).
    pub fn export_metadata_to(&self, target_path: &Path) -> Result<(), String> {
        let read =
            |p: &Path| -> serde_json::Value { read_json(p).unwrap_or(serde_json::json!({})) };
        let data = MetadataExport {
            session_labels: read(&self.session_labels_file()),
            project_labels: read(&self.project_labels_file()),
            session_titles: read(&self.session_titles_file()),
        };
        let json = serde_json::to_string_pretty(&data).map_err(|e| e.to_string())?;
        fs::write(target_path, json).map_err(|e| e.to_string())
    }

    /// 내보낸 JSON 을 읽어 3파일을 덮어쓴다.
    pub fn import_metadata_from(&self, source_path: &Path) -> Result<(), String> {
        let content = fs::read_to_string(source_path).map_err(|e| e.to_string())?;
        let data: MetadataExport =
            serde_json::from_str(&content).map_err(|e| format!("JSON 파싱 실패: {}", e))?;
        fs::create_dir_all(self.claude_dir()).map_err(|e| e.to_string())?;
        write_json_pretty(&self.session_labels_file(), &data.session_labels)?;
        write_json_pretty(&self.project_labels_file(), &data.project_labels)?;
        write_json_pretty(&self.session_titles_file(), &data.session_titles)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::test_util::TempHome;

    #[test]
    fn labels_read_legacy_string_forms() {
        let json = r#"{"labels":{"a":"work","b":"","c":["x","y",3],"d":null}}"#;
        let l: Labels = serde_json::from_str(json).unwrap();
        assert_eq!(l.labels["a"], vec!["work"]);
        assert!(l.labels["b"].is_empty());
        assert_eq!(l.labels["c"], vec!["x", "y"]);
        assert!(l.labels["d"].is_empty());
        // 쓸 때는 배열
        let out = serde_json::to_value(&l).unwrap();
        assert_eq!(out["labels"]["a"], serde_json::json!(["work"]));
        // 키 없는 파일도 OK
        let empty: Labels = serde_json::from_str("{}").unwrap();
        assert!(empty.labels.is_empty());
    }

    #[test]
    fn labels_titles_favorites_roundtrip() {
        let t = TempHome::new();
        let p = t.paths();
        p.set_labels("s1", vec!["a".into(), "".into(), "b".into()])
            .unwrap();
        assert_eq!(p.labels_for_session("s1"), vec!["a", "b"]);
        p.set_labels("s1", vec!["".into()]).unwrap();
        assert!(p.load_labels().labels.is_empty());

        p.set_project_label("C--x", "X").unwrap();
        assert_eq!(p.load_project_labels()["C--x"], "X");
        p.set_project_label("C--x", "").unwrap();
        assert!(p.load_project_labels().is_empty());

        p.set_session_title("s1", "제목").unwrap();
        assert_eq!(p.load_session_titles()["s1"], "제목");

        assert!(p.load_pinned_projects().is_empty());
        p.set_project_pinned("C--x", "C:/x", true).unwrap();
        p.set_project_pinned("C--x", "C:/x", true).unwrap();
        assert_eq!(p.load_pinned_projects().len(), 1);
        assert!(p.set_project_pinned("C--x", "C:/x", false).unwrap().is_empty());
        assert_eq!(p.set_project_root("D:/w/k/", true).unwrap(), vec!["D:/w/k"]);
        assert_eq!(p.set_project_root("d:/W/k", true).unwrap().len(), 1);
        assert!(p.set_project_root("D:/w/K", false).unwrap().is_empty());
        assert!(p.get_favorite_sessions().unwrap().is_empty());
        assert_eq!(p.set_session_favorite("s1", true).unwrap(), vec!["s1"]);
        assert_eq!(p.set_session_favorite("s1", true).unwrap(), vec!["s1"]);
        let (on, list) = p.toggle_session_favorite("s1").unwrap();
        assert!(!on && list.is_empty());
    }

    #[test]
    fn metadata_export_import() {
        let t = TempHome::new();
        let p = t.paths();
        p.set_labels("s1", vec!["a".into()]).unwrap();
        p.set_session_title("s1", "T").unwrap();
        let out = t.dir.join("export.json");
        p.export_metadata_to(&out).unwrap();
        let v: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(v["project_labels"], serde_json::json!({}));
        fs::remove_file(p.session_labels_file()).unwrap();
        fs::remove_file(p.session_titles_file()).unwrap();
        p.import_metadata_from(&out).unwrap();
        assert_eq!(p.labels_for_session("s1"), vec!["a"]);
        assert_eq!(p.load_session_titles()["s1"], "T");
    }

    #[test]
    fn nearest_root_picks_deepest() {
        let roots = vec!["D:/w".to_string(), "D:/w/keencho".to_string()];
        assert_eq!(nearest_root("D:/w/keencho/tabsy/native", &roots), Some(("D:/w/keencho", "tabsy\\native".into())));
        assert_eq!(nearest_root("d:/W/Keencho/", &roots), Some(("D:/w/keencho", String::new())));
        assert_eq!(nearest_root("D:/w/pimz/ams", &roots), Some(("D:/w", "pimz\\ams".into())));
        assert_eq!(nearest_root("D:/wx/a", &roots), None);
    }
}
