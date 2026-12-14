//! Session state for restore-on-launch: project folder, open tabs per
//! editor group, expanded tree folders, and the window rectangle.
//!
//! Serialized hand-rolled over `serde_json::Value` like settings, and
//! just as forgiving: a damaged or hand-edited file yields defaults (or
//! `None` when it is not a JSON object at all), never a startup failure.
//! Paths are stored as strings; the app layer decides what still exists.

use std::path::PathBuf;

/// One persisted tab: a file-backed tab only (untitled tabs have no path
/// and are not restored).
#[derive(Debug, Clone, PartialEq)]
pub struct SessionTab {
    pub path: PathBuf,
    /// First visible line at save time.
    pub scroll_line: usize,
    /// Caret position as a buffer char index.
    pub caret: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionGroup {
    pub tabs: Vec<SessionTab>,
    /// Index into `tabs` (persisted tabs only).
    pub active: usize,
    /// Relative column width (the app's split-divider proportion);
    /// missing or invalid values restore as equal widths.
    pub weight: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionWindow {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    /// Open maximized next time; width/height stay the restore size.
    pub maximized: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Session {
    pub project_root: Option<PathBuf>,
    pub groups: Vec<SessionGroup>,
    pub active_group: usize,
    /// Expanded sidebar folders, by absolute path.
    pub expanded: Vec<PathBuf>,
    pub window: Option<SessionWindow>,
}

impl Session {
    pub fn to_json(&self) -> String {
        let tab = |tab: &SessionTab| {
            serde_json::json!({
                "path": tab.path.to_string_lossy(),
                "scroll": tab.scroll_line,
                "caret": tab.caret,
            })
        };
        serde_json::json!({
            "projectRoot": self
                .project_root
                .as_ref()
                .map_or(std::borrow::Cow::Borrowed(""), |p| p.to_string_lossy()),
            "activeGroup": self.active_group,
            "expanded": self.expanded.iter().map(|p| p.to_string_lossy().to_string()).collect::<Vec<_>>(),
            "window": self.window.as_ref().map(|w| serde_json::json!({
                "x": w.x, "y": w.y, "width": w.width, "height": w.height,
                "maximized": w.maximized,
            })),
            "groups": self.groups.iter().map(|group| serde_json::json!({
                "active": group.active,
                "weight": group.weight,
                "tabs": group.tabs.iter().map(tab).collect::<Vec<_>>(),
            })).collect::<Vec<_>>(),
        })
        .to_string()
    }

    /// Parse session JSON. `None` for text that is not a JSON object;
    /// individual bad fields fall back to defaults, bad tab entries are
    /// skipped.
    pub fn from_json(text: &str) -> Option<Session> {
        let value: serde_json::Value = serde_json::from_str(text).ok()?;
        let object = value.as_object()?;
        let path_list = |key: &str| -> Vec<PathBuf> {
            object
                .get(key)
                .and_then(serde_json::Value::as_array)
                .map(|items| {
                    items
                        .iter()
                        .filter_map(serde_json::Value::as_str)
                        .filter(|text| !text.is_empty())
                        .map(PathBuf::from)
                        .collect()
                })
                .unwrap_or_default()
        };
        let groups = object
            .get("groups")
            .and_then(serde_json::Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(|group| {
                        let group = group.as_object()?;
                        let tabs = group
                            .get("tabs")
                            .and_then(serde_json::Value::as_array)
                            .map(|tabs| {
                                tabs.iter()
                                    .filter_map(|tab| {
                                        let tab = tab.as_object()?;
                                        let path =
                                            tab.get("path")?.as_str().filter(|s| !s.is_empty())?;
                                        let count = |key: &str| {
                                            tab.get(key)
                                                .and_then(serde_json::Value::as_u64)
                                                .unwrap_or(0)
                                                as usize
                                        };
                                        Some(SessionTab {
                                            path: PathBuf::from(path),
                                            scroll_line: count("scroll"),
                                            caret: count("caret"),
                                        })
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        Some(SessionGroup {
                            tabs,
                            active: group
                                .get("active")
                                .and_then(serde_json::Value::as_u64)
                                .unwrap_or(0) as usize,
                            weight: group
                                .get("weight")
                                .and_then(serde_json::Value::as_f64)
                                .map(|n| n as f32)
                                .filter(|w| w.is_finite() && *w > 0.0)
                                .unwrap_or(1.0),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let window = object.get("window").and_then(|window| {
            let window = window.as_object()?;
            let num = |key: &str| {
                window
                    .get(key)
                    .and_then(serde_json::Value::as_f64)
                    .map(|n| n as f32)
            };
            Some(SessionWindow {
                x: num("x")?,
                y: num("y")?,
                width: num("width").filter(|w| *w > 0.0)?,
                height: num("height").filter(|h| *h > 0.0)?,
                maximized: window
                    .get("maximized")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            })
        });
        Some(Session {
            project_root: object
                .get("projectRoot")
                .and_then(serde_json::Value::as_str)
                .filter(|text| !text.is_empty())
                .map(PathBuf::from),
            groups,
            active_group: object
                .get("activeGroup")
                .and_then(serde_json::Value::as_u64)
                .unwrap_or(0) as usize,
            expanded: path_list("expanded"),
            window,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Session {
        Session {
            project_root: Some(PathBuf::from("/work/project")),
            groups: vec![
                SessionGroup {
                    tabs: vec![
                        SessionTab {
                            path: PathBuf::from("/work/project/a.rs"),
                            scroll_line: 12,
                            caret: 340,
                        },
                        SessionTab {
                            path: PathBuf::from("/work/project/b.rs"),
                            scroll_line: 0,
                            caret: 5,
                        },
                    ],
                    active: 1,
                    weight: 2.5,
                },
                SessionGroup {
                    tabs: vec![SessionTab {
                        path: PathBuf::from("/work/project/c.md"),
                        scroll_line: 3,
                        caret: 0,
                    }],
                    active: 0,
                    weight: 1.0,
                },
            ],
            active_group: 1,
            expanded: vec![
                PathBuf::from("/work/project/src"),
                PathBuf::from("/work/project/src/nested"),
            ],
            window: Some(SessionWindow {
                x: 10.0,
                y: 20.0,
                width: 1280.0,
                height: 800.0,
                maximized: true,
            }),
        }
    }

    #[test]
    fn roundtrip_preserves_session() {
        let session = sample();
        assert_eq!(Session::from_json(&session.to_json()), Some(session));
    }

    #[test]
    fn defaults_and_junk() {
        assert_eq!(Session::from_json("not json"), None);
        assert_eq!(Session::from_json("[1]"), None);
        assert_eq!(Session::from_json("{}"), Some(Session::default()));
        // Empty path strings mean "none", not a relative path.
        let parsed = Session::from_json(r#"{"projectRoot": "", "expanded": ["", "/x"]}"#).unwrap();
        assert_eq!(parsed.project_root, None);
        assert_eq!(parsed.expanded, vec![PathBuf::from("/x")]);
    }

    #[test]
    fn invalid_weights_restore_as_equal() {
        let text = r#"{"groups": [
            {"active": 0, "weight": 2.0, "tabs": []},
            {"active": 0, "weight": 0, "tabs": []},
            {"active": 0, "weight": -3, "tabs": []},
            {"active": 0, "weight": "wide", "tabs": []},
            {"active": 0, "tabs": []}
        ]}"#;
        let parsed = Session::from_json(text).unwrap();
        let weights: Vec<f32> = parsed.groups.iter().map(|g| g.weight).collect();
        assert_eq!(weights, vec![2.0, 1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn bad_tabs_and_window_are_dropped_not_fatal() {
        let text = r#"{
            "groups": [{"active": 9, "tabs": [
                {"path": "/ok.rs", "scroll": 2, "caret": 3},
                {"scroll": 1},
                {"path": ""},
                "junk"
            ]}],
            "window": {"x": 0, "y": 0, "width": -5, "height": 100}
        }"#;
        let parsed = Session::from_json(text).unwrap();
        assert_eq!(parsed.groups.len(), 1);
        assert_eq!(parsed.groups[0].tabs.len(), 1);
        assert_eq!(parsed.groups[0].tabs[0].path, PathBuf::from("/ok.rs"));
        assert_eq!(parsed.groups[0].active, 9);
        assert_eq!(parsed.window, None);
    }
}
