use crate::config::{self, AppConfig, AVAILABLE_MIMO_MODELS};
use anyhow::Result;
use chrono::Local;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::time::Duration;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCallRecord {
    pub id: String,
    pub name: String,
    pub arguments: String,
    #[serde(default)]
    pub result_preview: Option<String>,
    #[serde(default)]
    pub approved: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionMessage {
    pub id: String,
    pub timestamp: String,
    pub role: String, // "user" | "assistant" | "tool" | "system"
    pub content: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCallRecord>,
    #[serde(default)]
    pub tool_call_id: Option<String>,
    #[serde(default)]
    pub tool_name: Option<String>,
    #[serde(default)]
    pub model: Option<String>,
    #[serde(default)]
    pub reasoning_content: String,
    #[serde(default)]
    pub interrupted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionMeta {
    pub id: String,
    pub title: String,
    pub model: String,
    pub created_at: String,
    pub updated_at: String,
    pub message_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LoadedSession {
    pub meta: AgentSessionMeta,
    pub messages: Vec<SessionMessage>,
}

fn now_iso() -> String {
    Local::now().format("%Y-%m-%dT%H:%M:%S%:z").to_string()
}

fn session_file(sessions_dir: &PathBuf, session_id: &str) -> PathBuf {
    sessions_dir.join(format!("{session_id}.jsonl"))
}

fn index_file(sessions_dir: &PathBuf) -> PathBuf {
    sessions_dir.join("index.json")
}

fn read_index(sessions_dir: &PathBuf) -> Vec<AgentSessionMeta> {
    let p = index_file(sessions_dir);
    let Ok(text) = fs::read_to_string(p) else {
        return Vec::new();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

fn write_index(sessions_dir: &PathBuf, items: &[AgentSessionMeta]) -> Result<()> {
    let _ = fs::create_dir_all(sessions_dir);
    let tmp = sessions_dir.join("index.json.tmp");
    fs::write(&tmp, serde_json::to_string_pretty(items)?)?;
    fs::rename(tmp, index_file(sessions_dir))?;
    Ok(())
}

pub fn list_sessions(sessions_dir: &PathBuf) -> Result<Vec<AgentSessionMeta>> {
    let mut items = read_index(sessions_dir);
    items.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(items)
}

pub fn create_session(
    sessions_dir: &PathBuf,
    title: Option<&str>,
    model: Option<&str>,
) -> Result<AgentSessionMeta> {
    let _ = fs::create_dir_all(sessions_dir);
    let id = format!("sess-{}", Uuid::new_v4().simple());
    let now = now_iso();
    let meta = AgentSessionMeta {
        id: id.clone(),
        title: title
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "新法务协作对话".to_string()),
        model: model
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| AVAILABLE_MIMO_MODELS[0].to_string()),
        created_at: now.clone(),
        updated_at: now,
        message_count: 0,
    };
    fs::write(session_file(sessions_dir, &id), "")?;
    let mut items = read_index(sessions_dir);
    items.insert(0, meta.clone());
    write_index(sessions_dir, &items)?;
    Ok(meta)
}

pub fn load_session(sessions_dir: &PathBuf, session_id: &str) -> Result<LoadedSession> {
    let items = read_index(sessions_dir);
    let path = session_file(sessions_dir, session_id);
    let mut messages = Vec::new();
    if path.exists() {
        let text = fs::read_to_string(&path)?;
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(msg) = serde_json::from_str::<SessionMessage>(trimmed) {
                messages.push(msg);
            }
        }
    }
    let meta = items
        .into_iter()
        .find(|m| m.id == session_id)
        .unwrap_or_else(|| AgentSessionMeta {
            id: session_id.to_string(),
            title: "历史对话".into(),
            model: AVAILABLE_MIMO_MODELS[0].to_string(),
            created_at: now_iso(),
            updated_at: now_iso(),
            message_count: messages.len(),
        });
    Ok(LoadedSession { meta, messages })
}

pub fn append_message(
    sessions_dir: &PathBuf,
    session_id: &str,
    msg: &SessionMessage,
) -> Result<()> {
    let _ = fs::create_dir_all(sessions_dir);
    let path = session_file(sessions_dir, session_id);
    let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
    writeln!(file, "{}", serde_json::to_string(msg)?)?;

    let mut items = read_index(sessions_dir);
    let now = now_iso();
    if let Some(meta) = items.iter_mut().find(|m| m.id == session_id) {
        meta.updated_at = now;
        meta.message_count += 1;
        if msg.role == "user" && (meta.title == "新法务协作对话" || meta.title.is_empty()) {
            let preview: String = msg.content.chars().take(22).collect();
            if !preview.trim().is_empty() {
                meta.title = preview.trim().to_string();
            }
        }
        if let Some(ref m) = msg.model {
            meta.model = m.clone();
        }
    } else {
        let title = if msg.role == "user" {
            msg.content.chars().take(22).collect()
        } else {
            "新法务协作对话".to_string()
        };
        items.insert(
            0,
            AgentSessionMeta {
                id: session_id.to_string(),
                title,
                model: msg
                    .model
                    .clone()
                    .unwrap_or_else(|| AVAILABLE_MIMO_MODELS[0].to_string()),
                created_at: now.clone(),
                updated_at: now,
                message_count: 1,
            },
        );
    }
    write_index(sessions_dir, &items)?;
    Ok(())
}

pub fn delete_session(sessions_dir: &PathBuf, session_id: &str) -> Result<()> {
    let p = session_file(sessions_dir, session_id);
    if p.exists() {
        let _ = fs::remove_file(p);
    }
    let items: Vec<AgentSessionMeta> = read_index(sessions_dir)
        .into_iter()
        .filter(|m| m.id != session_id)
        .collect();
    write_index(sessions_dir, &items)?;
    Ok(())
}

pub async fn compact_session(
    config: &AppConfig,
    session_id: &str,
) -> Result<LoadedSession> {
    let loaded = load_session(&config.sessions_dir, session_id)?;
    if loaded.messages.len() <= 6 {
        return Ok(loaded);
    }
    let split_idx = loaded.messages.len().saturating_sub(4);
    let older = &loaded.messages[..split_idx];
    let recent = &loaded.messages[split_idx..];

    let mut transcript = String::new();
    for m in older {
        transcript.push_str(&format!("[{}]: {}\n", m.role, m.content));
    }

    let summary = if !config.is_ai_ready() {
        format!(
            "（历史压缩摘要：已折叠此前 {} 条对话消息。）",
            older.len()
        )
    } else {
        let client = Client::builder()
            .no_proxy()
            .timeout(Duration::from_secs(25))
            .build()?;
        let resp = config
            .post_chat_completions(&client)
            .json(&config.fast_chat_payload(
                json!([
                    {"role": "system", "content": "请将以下法律工作台历史对话压缩为简洁中文要点，保留涉及的案号、节点编号、关键日期与已确认决定。"},
                    {"role": "user", "content": transcript}
                ]),
                0.2,
                500,
            ))
            .send()
            .await?;
        if resp.status().is_success() {
            let v = config::parse_json_response(resp).await?;
            v["choices"][0]["message"]["content"]
                .as_str()
                .unwrap_or("历史对话已完成上下文压缩。")
                .trim()
                .to_string()
        } else {
            format!("（历史压缩摘要：已折叠此前 {} 条消息。）", older.len())
        }
    };

    let mut new_msgs = vec![SessionMessage {
        id: format!("msg-{}", Uuid::new_v4().simple()),
        timestamp: now_iso(),
        role: "system".into(),
        content: format!("[历史对话摘要]\n{summary}"),
        tool_calls: Vec::new(),
        tool_call_id: None,
        tool_name: None,
        model: None,
        reasoning_content: String::new(),
        interrupted: false,
    }];
    new_msgs.extend_from_slice(recent);

    let path = session_file(&config.sessions_dir, session_id);
    let mut out = String::new();
    for m in &new_msgs {
        out.push_str(&serde_json::to_string(m)?);
        out.push('\n');
    }
    fs::write(path, out)?;

    let mut items = read_index(&config.sessions_dir);
    if let Some(meta) = items.iter_mut().find(|m| m.id == session_id) {
        meta.message_count = new_msgs.len();
        meta.updated_at = now_iso();
    }
    write_index(&config.sessions_dir, &items)?;
    load_session(&config.sessions_dir, session_id)
}

/// Ensure every assistant message carrying tool_calls has matching tool results before subsequent turns,
/// injecting synthetic ABORTED_BEFORE_DISPATCH closures for any interrupted or incomplete tool calls.
pub fn heal_orphaned_tool_calls(messages: &[SessionMessage]) -> Vec<SessionMessage> {
    let mut healed: Vec<SessionMessage> = Vec::with_capacity(messages.len());
    let mut pending_tcs: Vec<ToolCallRecord> = Vec::new();
    let mut resolved_ids: std::collections::HashSet<String> = std::collections::HashSet::new();

    let flush_pending =
        |out: &mut Vec<SessionMessage>,
         pending: &mut Vec<ToolCallRecord>,
         resolved: &mut std::collections::HashSet<String>| {
            for tc in pending.drain(..) {
                if !resolved.contains(&tc.id) {
                    out.push(SessionMessage {
                        id: format!("msg-heal-{}", tc.id),
                        timestamp: now_iso(),
                        role: "tool".into(),
                        content: json!({
                            "ok": false,
                            "code": "ABORTED_BEFORE_DISPATCH",
                            "message": "前序工具调用被中断或插队取消，未执行写入"
                        })
                        .to_string(),
                        tool_calls: Vec::new(),
                        tool_call_id: Some(tc.id),
                        tool_name: Some(tc.name),
                        model: None,
                        reasoning_content: String::new(),
                        interrupted: true,
                    });
                }
            }
            resolved.clear();
        };

    for m in messages {
        match m.role.as_str() {
            "tool" => {
                if let Some(ref tid) = m.tool_call_id {
                    resolved_ids.insert(tid.clone());
                }
                healed.push(m.clone());
            }
            "assistant" => {
                flush_pending(&mut healed, &mut pending_tcs, &mut resolved_ids);
                healed.push(m.clone());
                if !m.tool_calls.is_empty() {
                    pending_tcs = m.tool_calls.clone();
                }
            }
            _ => {
                flush_pending(&mut healed, &mut pending_tcs, &mut resolved_ids);
                healed.push(m.clone());
            }
        }
    }
    flush_pending(&mut healed, &mut pending_tcs, &mut resolved_ids);
    healed
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn test_jsonl_session_roundtrip() {
        let dir = TempDir::new().unwrap();
        let dir_buf = dir.path().to_path_buf();
        let meta = create_session(&dir_buf, Some("测试示例案"), Some("mimo-v2.6-pro")).unwrap();
        append_message(
            &dir_buf,
            &meta.id,
            &SessionMessage {
                id: "m1".into(),
                timestamp: "2026-12-02T18:00:00+08:00".into(),
                role: "user".into(),
                content: "查看 C-101 节点".into(),
                tool_calls: vec![],
                tool_call_id: None,
                tool_name: None,
                model: Some("mimo-v2.6-pro".into()),
                reasoning_content: String::new(),
                interrupted: false,
            },
        )
        .unwrap();

        let loaded = load_session(&dir_buf, &meta.id).unwrap();
        assert_eq!(loaded.messages.len(), 1);
        assert_eq!(loaded.messages[0].content, "查看 C-101 节点");

        let list = list_sessions(&dir_buf).unwrap();
        assert_eq!(list.len(), 1);

        delete_session(&dir_buf, &meta.id).unwrap();
        assert!(list_sessions(&dir_buf).unwrap().is_empty());
    }

    #[test]
    fn test_heal_orphaned_tool_calls_injects_missing_closure() {
        let msgs = vec![
            SessionMessage {
                id: "u1".into(),
                timestamp: "t".into(),
                role: "user".into(),
                content: "hi".into(),
                tool_calls: vec![],
                tool_call_id: None,
                tool_name: None,
                model: None,
                reasoning_content: String::new(),
                interrupted: false,
            },
            SessionMessage {
                id: "a1".into(),
                timestamp: "t".into(),
                role: "assistant".into(),
                content: "".into(),
                tool_calls: vec![
                    ToolCallRecord {
                        id: "c1".into(),
                        name: "pepin_brief".into(),
                        arguments: "{}".into(),
                        result_preview: None,
                        approved: None,
                    },
                    ToolCallRecord {
                        id: "c2".into(),
                        name: "pepin_add_node".into(),
                        arguments: "{}".into(),
                        result_preview: None,
                        approved: None,
                    },
                ],
                tool_call_id: None,
                tool_name: None,
                model: None,
                reasoning_content: String::new(),
                interrupted: false,
            },
            SessionMessage {
                id: "t1".into(),
                timestamp: "t".into(),
                role: "tool".into(),
                content: "{\"ok\":true}".into(),
                tool_calls: vec![],
                tool_call_id: Some("c1".into()),
                tool_name: Some("pepin_brief".into()),
                model: None,
                reasoning_content: String::new(),
                interrupted: false,
            },
            SessionMessage {
                id: "u2".into(),
                timestamp: "t".into(),
                role: "user".into(),
                content: "插队先做另一件事".into(),
                tool_calls: vec![],
                tool_call_id: None,
                tool_name: None,
                model: None,
                reasoning_content: String::new(),
                interrupted: false,
            },
        ];

        let healed = heal_orphaned_tool_calls(&msgs);
        assert_eq!(healed.len(), 5);
        assert_eq!(healed[3].role, "tool");
        assert_eq!(healed[3].tool_call_id.as_deref(), Some("c2"));
        assert!(healed[3].content.contains("ABORTED_BEFORE_DISPATCH"));
    }
}
