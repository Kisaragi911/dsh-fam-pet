use super::*;
use serde::de::IgnoredAny;
use std::{
    collections::HashSet,
    ffi::{c_char, c_void, CStr, OsStr},
    io::{BufRead, BufReader},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
};

unsafe extern "C" {
    fn fam_codex_writers(visit: extern "C" fn(*mut c_void, *const c_char), context: *mut c_void);
}

fn writers() -> HashSet<PathBuf> {
    extern "C" fn visit(context: *mut c_void, name: *const c_char) {
        // SAFETY: the SDK buffer is NUL-terminated and borrowed for this call.
        // The synchronous C loop visits one descriptor at a time.
        unsafe {
            let paths = &mut *context.cast::<HashSet<PathBuf>>();
            paths.insert(PathBuf::from(OsStr::from_bytes(
                CStr::from_ptr(name).to_bytes(),
            )));
        }
    }
    let mut paths = HashSet::new();
    // SAFETY: neither pointer escapes the synchronous call.
    unsafe { fam_codex_writers(visit, (&mut paths as *mut HashSet<PathBuf>).cast()) };
    paths
}

// Only consume metadata for standard rollout paths below the configured home.
fn eligible(root: &Path, path: &Path, pin: Option<&str>) -> bool {
    let Ok(relative) = path.strip_prefix(root) else {
        return false;
    };
    let mut parts = relative.iter();
    for width in [4, 2, 2] {
        let Some(part) = parts.next().and_then(OsStr::to_str) else {
            return false;
        };
        if part.len() != width || !part.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
    }
    let Some(file) = parts.next().and_then(OsStr::to_str) else {
        return false;
    };
    let Some(stem) = file
        .strip_prefix("rollout-")
        .and_then(|s| s.strip_suffix(".jsonl"))
    else {
        return false;
    };
    let Some(id) = stem.get(stem.len().saturating_sub(36)..) else {
        return false;
    };
    parts.next().is_none()
        && id.len() == 36
        && pin.is_none_or(|p| p == id)
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

#[derive(Deserialize)]
struct Header {
    #[serde(rename = "type")]
    kind: String,
    payload: Meta,
}
#[derive(Deserialize)]
struct Meta {
    source: Option<Source>,
    thread_source: Option<Source>,
    agent_nickname: Option<IgnoredAny>,
    agent_role: Option<IgnoredAny>,
    parent_thread_id: Option<IgnoredAny>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Source {
    Name(String),
    Object { subagent: Option<IgnoredAny> },
}

fn primary(file: &mut File) -> Option<bool> {
    let mut line = Vec::new();
    BufReader::new(file.take(MAX_READ))
        .read_until(b'\n', &mut line)
        .ok()?;
    if !line.ends_with(b"\n") {
        return None;
    }
    let header: Header = serde_json::from_slice(&line).ok()?;
    let meta = header.payload;
    let child = [meta.source, meta.thread_source]
        .into_iter()
        .flatten()
        .any(|s| match s {
            Source::Name(name) => name.eq_ignore_ascii_case("subagent"),
            Source::Object { subagent } => subagent.is_some(),
        });
    Some(
        header.kind == "session_meta"
            && !child
            && meta.agent_nickname.is_none()
            && meta.agent_role.is_none()
            && meta.parent_thread_id.is_none(),
    )
}

// An incomplete quota window must not discard its sibling or the token count.
pub(super) fn window<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<UsageWindow>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Field {
        Valid(UsageWindow),
        Other(IgnoredAny),
    }
    Ok(match Field::deserialize(input)? {
        Field::Valid(value) => Some(value),
        Field::Other(_) => None,
    })
}

#[derive(Deserialize)]
pub(super) struct Item {
    #[serde(rename = "type")]
    kind: Option<String>,
    status: Option<String>,
    exit_code: Option<i32>,
}

impl Snapshot {
    // Process status fields only. Tool inputs, results, reasoning and message
    // contents are deliberately absent from the deserialization schema.
    pub(super) fn mac_event(&mut self, record: &Record) {
        let event = record.payload.as_ref();
        let kind = event.and_then(|e| e.kind.as_deref()).unwrap_or_default();
        match (record.kind.as_str(), kind) {
            ("event_msg", "task_started" | "turn_started") | ("turn_context", _) => {
                self.running = true;
                self.phase = None;
            }
            ("event_msg", "task_complete" | "turn_aborted") => self.phase = None,
            ("event_msg", "turn_complete") => {
                self.running = false;
                self.phase = None;
                self.action_event("cheer");
            }
            ("compacted", _) | ("event_msg", "context_compacted") => {
                self.used = None;
                self.phase = None;
                self.action_event("compaction");
            }
            ("event_msg", "error" | "turn_failed") => {
                self.running = false;
                self.phase = None;
                self.action_event("puke");
            }
            ("response_item", "reasoning") | ("event_msg", "agent_reasoning") => {
                self.running = true;
                self.phase = Some("thinking");
            }
            ("response_item", "function_call" | "custom_tool_call" | "web_search_call")
            | ("event_msg", "exec_command_begin" | "mcp_tool_call_begin") => {
                self.running = true;
                self.phase = Some("tool");
            }
            ("response_item", "function_call_output" | "custom_tool_call_output" | "message") => {
                self.phase = None;
            }
            ("event_msg", "item_completed") => {
                let Some(item) = event.and_then(|e| e.item.as_ref()) else {
                    return;
                };
                match item.kind.as_deref() {
                    Some("Reasoning" | "reasoning") => {
                        self.running = true;
                        self.phase = Some("thinking");
                    }
                    Some(
                        "CommandExecution" | "FileChange" | "McpToolCall" | "WebSearch"
                        | "command_execution" | "file_change" | "mcp_tool_call" | "web_search",
                    ) => self.tool_result(item.status.as_deref(), item.exit_code),
                    Some("ContextCompaction" | "context_compaction") => {
                        self.used = None;
                        self.action_event("compaction");
                    }
                    _ => {}
                }
            }
            ("event_msg", "exec_command_end" | "mcp_tool_call_end") => {
                if let Some(event) = event {
                    self.tool_result(event.status.as_deref(), event.exit_code);
                }
            }
            _ => {}
        }
    }

    fn tool_result(&mut self, status: Option<&str>, exit_code: Option<i32>) {
        self.running = true;
        self.phase = None;
        if matches!(status, Some("failed" | "error" | "declined"))
            || exit_code.is_some_and(|n| n != 0)
        {
            self.action_event("puke");
        } else if matches!(status, Some("completed" | "success")) || exit_code == Some(0) {
            self.action_event("victory");
        }
    }

    fn action_event(&mut self, action: &'static str) {
        let priority = |name| match name {
            "compaction" => 5,
            "puke" => 4,
            "interrupt" | "cheer" => 3,
            "victory" => 2,
            _ => 1,
        };
        if self
            .action
            .is_none_or(|old| priority(action) >= priority(old))
        {
            self.action = Some(action);
        }
    }
}

struct Log {
    identity: (u64, u64),
    observed_len: u64,
    tail: Option<Tail>, // None caches a rejected subagent until its writer closes.
}

pub struct Monitor {
    home: Option<PathBuf>,
    pin: Option<String>,
    paths: HashSet<PathBuf>,
    logs: HashMap<PathBuf, Log>,
    scanned: Option<Instant>,
    selected: Option<PathBuf>,
    index_stamp: Option<(u64, SystemTime)>,
    title: Option<String>,
}

impl Monitor {
    pub fn new() -> Self {
        let home = env::var_os("CODEX_HOME")
            .filter(|p| !p.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|h| h.join(".codex")));
        let pin = env::var("FAM_CODEX_THREAD").ok().filter(|s| !s.is_empty());
        Self {
            home,
            pin,
            paths: HashSet::new(),
            logs: HashMap::new(),
            scanned: None,
            selected: None,
            index_stamp: None,
            title: None,
        }
    }

    pub fn poll(&mut self) -> Option<Snapshot> {
        if self
            .scanned
            .is_none_or(|t| t.elapsed() >= Duration::from_secs(3))
        {
            self.scanned = Some(Instant::now());
            self.paths.clear();
            let root = self.home.as_ref()?.join("sessions").canonicalize().ok()?;
            self.paths = writers()
                .into_iter()
                .filter(|p| eligible(&root, p, self.pin.as_deref()))
                .collect();
        }
        self.sample()
    }

    fn sample(&mut self) -> Option<Snapshot> {
        self.logs.retain(|path, _| self.paths.contains(path));
        let mut best = None;
        for path in &self.paths {
            let Ok(meta) = fs::symlink_metadata(path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let identity = (meta.dev(), meta.ino());
            if self
                .logs
                .get(path)
                .is_none_or(|log| log.identity != identity)
            {
                let Ok(mut f) = File::open(path) else {
                    continue;
                };
                let Some(main) = primary(&mut f) else {
                    continue;
                };
                self.logs.insert(
                    path.clone(),
                    Log {
                        identity,
                        observed_len: 0,
                        tail: main.then(Tail::default),
                    },
                );
            }
            let Some(Log {
                tail: Some(tail),
                observed_len,
                ..
            }) = self.logs.get_mut(path)
            else {
                continue;
            };
            tail.snapshot.action = None;
            // The tail offset excludes an unfinished line. Wait for growth
            // before reading those bytes again, even for very large records.
            if meta.len() != *observed_len {
                let Ok(mut file) = File::open(path) else {
                    continue;
                };
                if tail.update(&mut file, meta.len()).is_err() {
                    continue;
                }
                *observed_len = meta.len();
            }
            let mut state = tail.snapshot.clone();
            let Some(at) = state.active_at.or_else(|| meta.modified().ok()) else {
                continue;
            };
            if at.elapsed().unwrap_or_default() > Duration::from_secs(600) {
                state.running = false;
                state.phase = None;
            }
            // Prefer a working main thread, then recent activity. On ties keep
            // the previous selection to avoid alternating between open tabs.
            let key = (
                state.running,
                at,
                Some(path) == self.selected.as_ref(),
                path,
            );
            if best.as_ref().is_none_or(|(prev, _)| key > *prev) {
                best = Some((key, state));
            }
        }
        let Some(((_, _, _, path), mut state)) = best else {
            self.selected = None;
            self.title = None;
            return None;
        };
        state.switched = self.selected.as_ref() != Some(path);
        if state.switched {
            self.selected = Some(path.clone());
            state.action = None;
        }
        let index = self.home.as_ref()?.join("session_index.jsonl");
        let stamp = fs::symlink_metadata(&index)
            .ok()
            .filter(|m| m.is_file())
            .and_then(|m| Some((m.len(), m.modified().ok()?)));
        if state.switched || stamp != self.index_stamp {
            self.index_stamp = stamp;
            self.title = stamp.and_then(|_| thread_title(&index, path));
        }
        state.title.clone_from(&self.title);
        Some(state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn local_rollout_shapes_and_action_priority() {
        let mut s = Snapshot::default();
        s.apply(br#"{"type":"response_item","payload":{"type":"reasoning","encrypted_content":"PRIVATE"}}"#);
        assert_eq!(s.phase, Some("thinking"));
        s.apply(
            br#"{"type":"response_item","payload":{"type":"custom_tool_call","input":"PRIVATE"}}"#,
        );
        assert!(s.running);
        assert_eq!(s.phase, Some("tool"));
        s.apply(br#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"CommandExecution","status":"completed","exit_code":0,"aggregated_output":"PRIVATE"}}}"#);
        assert_eq!(s.action, Some("victory"));
        s.apply(br#"{"type":"event_msg","payload":{"type":"item_completed","item":{"type":"McpToolCall","status":"failed","result":"PRIVATE"}}}"#);
        assert_eq!(s.action, Some("puke"));
        s.apply(br#"{"type":"event_msg","payload":{"type":"task_complete","last_agent_message":"PRIVATE"}}"#);
        assert_eq!(s.action, Some("puke"));
        assert!(!s.running);
        assert!(!serde_json::to_string(&s).unwrap().contains("PRIVATE"));
        s.apply(br#"{"type":"event_msg","payload":{"type":"context_compacted"}}"#);
        s.apply(br#"{"type":"event_msg","payload":{"type":"error"}}"#);
        assert_eq!(s.action, Some("compaction"));
    }

    #[test]
    fn changed_plan_drops_missing_window() {
        let mut s = Snapshot::default();
        s.apply(br#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"window_minutes":300,"used_percent":3},"secondary":{"window_minutes":10080,"used_percent":17}}}}"#);
        assert!(s.five_hour.is_some() && s.week.is_some());
        s.apply(br#"{"type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"window_minutes":10080,"used_percent":7},"secondary":null}}}"#);
        assert!(s.five_hour.is_none());
        assert_eq!(s.week.unwrap().used_percent, 7.);
    }

    #[test]
    fn incomplete_window_does_not_hide_other_metrics() {
        let mut s = Snapshot::default();
        s.apply(br#"{"type":"event_msg","payload":{"type":"token_count","info":{"last_token_usage":{"total_tokens":123},"model_context_window":500},"rate_limits":{"primary":{"window_minutes":null},"secondary":{"window_minutes":300,"used_percent":0}}}}"#);
        assert_eq!((s.used, s.capacity), (Some(123), Some(500)));
        assert_eq!(s.five_hour.unwrap().used_percent, 0.);
        assert!(s.week.is_none());
    }

    #[test]
    fn live_main_only_no_replay_and_rename() {
        let dir = env::temp_dir().join(format!("fam-mac-codex-{}", std::process::id()));
        let root = dir.join("sessions");
        let day = root.join("2026/12/20");
        fs::create_dir_all(&day).unwrap();
        let file = |n| {
            day.join(format!(
                "rollout-2026-12-20T01-02-03-00000000-0000-0000-0000-{n:012}.jsonl"
            ))
        };
        let index = dir.join("session_index.jsonl");
        let rename = |title: &str| {
            fs::write(&index,format!("{{\"id\":\"00000000-0000-0000-0000-000000000001\",\"thread_name\":\"{title}\"}}\n")).unwrap()
        };
        rename("first");
        let main = file(1);
        assert!(eligible(&root, &main, None));
        assert!(!eligible(&dir, &main, None));
        assert!(!eligible(&root, &main, Some("unrelated")));
        let mut a = File::create(&main).unwrap();
        writeln!(
            a,
            r#"{{"type":"session_meta","payload":{{"source":"vscode"}}}}"#
        )
        .unwrap();
        writeln!(
            a,
            r#"{{"type":"event_msg","payload":{{"type":"task_started"}}}}"#
        )
        .unwrap();
        let idle = file(2);
        fs::write(
            &idle,
            b"{\"type\":\"session_meta\",\"payload\":{\"source\":\"cli\"}}\n",
        )
        .unwrap();
        let child = file(3);
        fs::write(&child,b"{\"type\":\"session_meta\",\"payload\":{\"source\":{\"subagent\":{\"thread_spawn\":{}}}}}\n{\"type\":\"event_msg\",\"payload\":{\"type\":\"task_started\"}}\n").unwrap();
        let mut m = Monitor::new();
        m.home = Some(dir.clone());
        assert!(m.sample().is_none());
        m.paths.extend([main.clone(), idle.clone(), child.clone()]);
        let first = m.sample().unwrap();
        assert_eq!(first.title.as_deref(), Some("first"));
        assert!(first.switched && first.running && first.action.is_none());
        rename("renamed");
        m.paths.remove(&idle);
        writeln!(
            a,
            r#"{{"type":"event_msg","payload":{{"type":"task_complete"}}}}"#
        )
        .unwrap();
        let done = m.sample().unwrap();
        assert_eq!(done.title.as_deref(), Some("renamed"));
        assert_eq!(done.action, Some("cheer"));
        assert!(!done.running && !done.switched);
        assert!(m.sample().unwrap().action.is_none());
        // A second main thread starts, aborts, then closes. Switching
        // back should not replay the first thread's completion.
        let mut b = File::options().append(true).open(&idle).unwrap();
        writeln!(
            b,
            r#"{{"type":"event_msg","payload":{{"type":"task_started"}}}}"#
        )
        .unwrap();
        m.paths.insert(idle.clone());
        let other = m.sample().unwrap();
        assert!(other.switched && other.running && other.title.is_none());
        writeln!(
            b,
            r#"{{"type":"event_msg","payload":{{"type":"turn_aborted"}}}}"#
        )
        .unwrap();
        // Use an explicit older timestamp to avoid ties on coarse filesystems.
        writeln!(a, r#"{{"timestamp":"2020-01-01T00:00:00Z","type":"event_msg","payload":{{"type":"task_started"}}}}"#).unwrap();
        assert_eq!(m.sample().unwrap().action, Some("interrupt"));
        m.paths.remove(&idle);
        let restored = m.sample().unwrap();
        assert!(restored.switched && !restored.running && restored.action.is_none());
        assert_eq!(restored.title.as_deref(), Some("renamed"));
        m.paths.remove(&main);
        assert!(m.sample().is_none());
        m.paths.insert(main);
        assert!(m.sample().unwrap().action.is_none());
        fs::remove_dir_all(dir).unwrap();
    }
}
