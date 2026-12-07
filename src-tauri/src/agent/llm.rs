use crate::agent::sessions::ToolCallRecord;
use crate::config::{self, AppConfig};
use anyhow::{anyhow, Context, Result};
use futures_util::StreamExt;
use reqwest::Client;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::time::Duration;
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone)]
pub struct StreamedTurn {
    pub content: String,
    pub reasoning_content: String,
    pub tool_calls: Vec<ToolCallRecord>,
    pub finish_reason: Option<String>,
}

fn parse_tool_calls_from_message(msg: &Value) -> Vec<ToolCallRecord> {
    if let Some(arr) = msg.get("tool_calls").and_then(|v| v.as_array()) {
        return arr
            .iter()
            .enumerate()
            .filter_map(|(i, item)| {
                let func = item.get("function")?;
                let name = func.get("name")?.as_str()?.trim().to_string();
                if name.is_empty() {
                    return None;
                }
                let arguments = match func.get("arguments") {
                    Some(Value::String(s)) => s.clone(),
                    Some(v) if !v.is_null() => v.to_string(),
                    _ => "{}".to_string(),
                };
                let id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .unwrap_or_else(|| format!("call_{i}"));
                Some(ToolCallRecord {
                    id,
                    name,
                    arguments,
                    result_preview: None,
                    approved: None,
                })
            })
            .collect();
    }
    if let Some(fc) = msg.get("function_call").and_then(|v| v.as_object()) {
        if let Some(name) = fc.get("name").and_then(|v| v.as_str()).map(str::trim).filter(|s| !s.is_empty()) {
            let arguments = match fc.get("arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(v) if !v.is_null() => v.to_string(),
                _ => "{}".to_string(),
            };
            return vec![ToolCallRecord {
                id: "call_fc_0".to_string(),
                name: name.to_string(),
                arguments,
                result_preview: None,
                approved: None,
            }];
        }
    }
    Vec::new()
}

pub fn extract_text_embedded_tool_calls(content: &str) -> (String, Vec<ToolCallRecord>) {
    let mut cleaned = String::with_capacity(content.len());
    let mut extracted = Vec::new();
    let mut rest = content;
    let mut idx = 0usize;

    while let Some(start) = rest.find("<tool_call>") {
        cleaned.push_str(&rest[..start]);
        let after_open = &rest[start + "<tool_call>".len()..];
        let Some(end) = after_open.find("</tool_call>") else {
            cleaned.push_str(&rest[start..]);
            rest = "";
            break;
        };
        let raw_inner = after_open[..end].trim();
        let inner = raw_inner
            .strip_prefix("```json")
            .or_else(|| raw_inner.strip_prefix("```"))
            .map(str::trim)
            .and_then(|s| s.strip_suffix("```"))
            .map(str::trim)
            .unwrap_or(raw_inner);

        if let Ok(val) = serde_json::from_str::<Value>(inner) {
            let name = val
                .get("name")
                .and_then(|v| v.as_str())
                .map(str::trim)
                .unwrap_or("");
            if !name.is_empty() {
                let args_val = val.get("arguments").or_else(|| val.get("parameters"));
                let arguments = match args_val {
                    Some(Value::String(s)) => s.clone(),
                    Some(v) if !v.is_null() => v.to_string(),
                    _ => "{}".to_string(),
                };
                extracted.push(ToolCallRecord {
                    id: format!("call_embedded_{idx}"),
                    name: name.to_string(),
                    arguments,
                    result_preview: None,
                    approved: None,
                });
                idx += 1;
            } else {
                cleaned.push_str(&rest[start..start + "<tool_call>".len() + end + "</tool_call>".len()]);
            }
        } else {
            cleaned.push_str(&rest[start..start + "<tool_call>".len() + end + "</tool_call>".len()]);
        }
        rest = &after_open[end + "</tool_call>".len()..];
    }
    cleaned.push_str(rest);
    (cleaned.trim().to_string(), extracted)
}

fn build_final_turn(
    mut content: String,
    reasoning_content: String,
    mut tool_calls: Vec<ToolCallRecord>,
    finish_reason: Option<String>,
) -> StreamedTurn {
    if tool_calls.is_empty() && content.contains("<tool_call>") {
        let (stripped, embedded) = extract_text_embedded_tool_calls(&content);
        if !embedded.is_empty() {
            content = stripped;
            tool_calls = embedded;
        }
    }
    StreamedTurn {
        content,
        reasoning_content,
        tool_calls,
        finish_reason,
    }
}

pub fn parse_non_streaming_json(val: &Value) -> Result<StreamedTurn> {
    if let Some(err) = val.get("error").filter(|v| !v.is_null()) {
        let msg = err
            .get("message")
            .and_then(|v| v.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Err(anyhow!("AI 接口返回错误: {msg}"));
    }
    let choice = val
        .get("choices")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
        .ok_or_else(|| anyhow!("AI 响应缺少 choices 字段"))?;
    let finish_reason = choice
        .get("finish_reason")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let msg = choice
        .get("message")
        .or_else(|| choice.get("delta"))
        .ok_or_else(|| anyhow!("AI 响应缺少 choices[0].message 字段"))?;

    let content = match msg.get("content") {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(|p| p.get("text").and_then(|v| v.as_str()))
            .collect::<Vec<_>>()
            .join(""),
        _ => String::new(),
    };
    let reasoning_content = msg
        .get("reasoning_content")
        .or_else(|| msg.get("reasoning"))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_string();
    let mut tool_calls = parse_tool_calls_from_message(msg);
    if tool_calls.is_empty() {
        tool_calls = parse_tool_calls_from_message(choice);
    }
    Ok(build_final_turn(content, reasoning_content, tool_calls, finish_reason))
}

#[allow(clippy::too_many_arguments)]
fn process_sse_line<F, R>(
    line_bytes: &[u8],
    full_content: &mut String,
    full_reasoning: &mut String,
    tc_map: &mut BTreeMap<usize, (String, String, String)>,
    idx_remap: &mut BTreeMap<usize, usize>,
    finish_reason: &mut Option<String>,
    saw_finish: &mut bool,
    saw_done: &mut bool,
    on_delta: &mut F,
    on_reasoning: &mut R,
) -> Result<()>
where
    F: FnMut(&str),
    R: FnMut(&str),
{
    let raw_line = String::from_utf8_lossy(line_bytes);
    let line = raw_line.trim();
    if line.is_empty() || line.starts_with(':') {
        return Ok(());
    }
    if !line.starts_with("data:") {
        // Handle gateways returning a single non-SSE JSON error body on 200 OK
        if line.starts_with('{') {
            if let Ok(v) = serde_json::from_str::<Value>(line) {
                if let Some(err) = v.get("error").filter(|x| !x.is_null()) {
                    let msg = err
                        .get("message")
                        .and_then(|x| x.as_str())
                        .map(str::to_string)
                        .unwrap_or_else(|| err.to_string());
                    return Err(anyhow!("AI 接口返回错误: {msg}"));
                }
            }
        }
        return Ok(());
    }
    let data = line.trim_start_matches("data:").trim();
    if data.is_empty() {
        return Ok(());
    }
    if data == "[DONE]" {
        *saw_done = true;
        return Ok(());
    }
    let Ok(parsed) = serde_json::from_str::<Value>(data) else {
        return Ok(());
    };
    if let Some(err) = parsed.get("error").filter(|x| !x.is_null()) {
        let msg = err
            .get("message")
            .and_then(|x| x.as_str())
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Err(anyhow!("AI 接口流内返回错误: {msg}"));
    }
    let Some(choice) = parsed
        .get("choices")
        .and_then(|v| v.as_array())
        .and_then(|a| a.first())
    else {
        return Ok(());
    };
    if let Some(fr) = choice
        .get("finish_reason")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        *saw_finish = true;
        *finish_reason = Some(fr.to_string());
    }

    if let Some(delta) = choice.get("delta").and_then(|v| v.as_object()) {
        if let Some(r_txt) = delta
            .get("reasoning_content")
            .or_else(|| delta.get("reasoning"))
            .and_then(|v| v.as_str())
        {
            if !r_txt.is_empty() {
                full_reasoning.push_str(r_txt);
                on_reasoning(r_txt);
            }
        }
        if let Some(text) = delta.get("content").and_then(|v| v.as_str()) {
            if !text.is_empty() {
                full_content.push_str(text);
                on_delta(text);
            }
        }
        if let Some(arr) = delta.get("tool_calls").and_then(|v| v.as_array()) {
            for item in arr {
                let raw_idx = item.get("index").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
                let incoming_id = item
                    .get("id")
                    .and_then(|v| v.as_str())
                    .map(str::trim)
                    .unwrap_or("");
                let func_obj = item.get("function").and_then(|v| v.as_object());
                let incoming_name = func_obj
                    .and_then(|f| f.get("name"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");

                let target_idx = if !incoming_id.is_empty() {
                    if let Some((&existing_key, _)) =
                        tc_map.iter().find(|(_, (eid, _, _))| eid == incoming_id)
                    {
                        idx_remap.insert(raw_idx, existing_key);
                        existing_key
                    } else {
                        let mapped = *idx_remap.get(&raw_idx).unwrap_or(&raw_idx);
                        let collides = tc_map
                            .get(&mapped)
                            .map(|(eid, ename, _)| {
                                (!eid.is_empty() && eid != incoming_id)
                                    || (!incoming_name.is_empty() && !ename.is_empty())
                            })
                            .unwrap_or(false);
                        let next_key = if collides {
                            tc_map.keys().next_back().map(|k| k + 1).unwrap_or(0)
                        } else {
                            mapped
                        };
                        idx_remap.insert(raw_idx, next_key);
                        next_key
                    }
                } else {
                    *idx_remap.entry(raw_idx).or_insert(raw_idx)
                };

                let entry = tc_map
                    .entry(target_idx)
                    .or_insert_with(|| (String::new(), String::new(), String::new()));
                if !incoming_id.is_empty() {
                    entry.0 = incoming_id.to_string();
                }
                if let Some(func) = func_obj {
                    if let Some(n) = func.get("name").and_then(|v| v.as_str()) {
                        entry.1.push_str(n);
                    }
                    if let Some(a) = func.get("arguments").and_then(|v| v.as_str()) {
                        entry.2.push_str(a);
                    }
                }
            }
        }
        if let Some(fc) = delta.get("function_call").and_then(|v| v.as_object()) {
            let target_idx = *idx_remap.entry(0).or_insert(0);
            let entry = tc_map
                .entry(target_idx)
                .or_insert_with(|| (String::new(), String::new(), String::new()));
            if let Some(n) = fc.get("name").and_then(|v| v.as_str()) {
                entry.1.push_str(n);
            }
            if let Some(a) = fc.get("arguments").and_then(|v| v.as_str()) {
                entry.2.push_str(a);
            }
        }
    }

    // Extract complete tool_calls from `choice.message` even when content was already streamed
    if tc_map.is_empty() {
        if let Some(msg_val) = choice.get("message") {
            let msg_tcs = parse_tool_calls_from_message(msg_val);
            if !msg_tcs.is_empty() {
                for (i, tc) in msg_tcs.into_iter().enumerate() {
                    tc_map.insert(i, (tc.id, tc.name, tc.arguments));
                }
                *saw_finish = true;
            }
            if full_content.is_empty() || full_reasoning.is_empty() {
                if let Ok(turn) = parse_non_streaming_json(&parsed) {
                    if full_reasoning.is_empty() && !turn.reasoning_content.is_empty() {
                        full_reasoning.push_str(&turn.reasoning_content);
                        on_reasoning(&turn.reasoning_content);
                    }
                    if full_content.is_empty() && !turn.content.is_empty() {
                        full_content.push_str(&turn.content);
                        on_delta(&turn.content);
                    }
                    *saw_finish = true;
                }
            }
        }
    }
    Ok(())
}

fn finalize_tool_calls(tc_map: BTreeMap<usize, (String, String, String)>) -> Vec<ToolCallRecord> {
    tc_map
        .into_iter()
        .filter(|(_, (_, name, _))| !name.trim().is_empty())
        .map(|(i, (id, name, arguments))| ToolCallRecord {
            id: if id.is_empty() { format!("call_{i}") } else { id },
            name: name.trim().to_string(),
            arguments: if arguments.trim().is_empty() {
                "{}".into()
            } else {
                arguments
            },
            result_preview: None,
            approved: None,
        })
        .collect()
}

pub fn decode_sse_byte_chunks<F, R>(
    chunks: &[&[u8]],
    mut on_delta: F,
    mut on_reasoning: R,
) -> Result<StreamedTurn>
where
    F: FnMut(&str),
    R: FnMut(&str),
{
    let mut byte_buf: Vec<u8> = Vec::new();
    let mut full_content = String::new();
    let mut full_reasoning = String::new();
    let mut tc_map: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut idx_remap: BTreeMap<usize, usize> = BTreeMap::new();
    let mut finish_reason: Option<String> = None;
    let mut saw_finish = false;
    let mut saw_done = false;

    for chunk in chunks {
        byte_buf.extend_from_slice(chunk);
        while let Some(pos) = byte_buf.iter().position(|&b| b == b'\n') {
            let line_bytes: Vec<u8> = byte_buf.drain(..=pos).collect();
            process_sse_line(
                &line_bytes,
                &mut full_content,
                &mut full_reasoning,
                &mut tc_map,
                &mut idx_remap,
                &mut finish_reason,
                &mut saw_finish,
                &mut saw_done,
                &mut on_delta,
                &mut on_reasoning,
            )?;
            if saw_done {
                break;
            }
        }
        if saw_done {
            break;
        }
    }

    if !saw_done && !byte_buf.is_empty() {
        process_sse_line(
            &byte_buf,
            &mut full_content,
            &mut full_reasoning,
            &mut tc_map,
            &mut idx_remap,
            &mut finish_reason,
            &mut saw_finish,
            &mut saw_done,
            &mut on_delta,
            &mut on_reasoning,
        )?;
    }

    Ok(build_final_turn(
        full_content,
        full_reasoning,
        finalize_tool_calls(tc_map),
        finish_reason,
    ))
}

fn build_chat_payload(
    chosen_model: &str,
    messages: &[Value],
    tools: &[Value],
    stream: bool,
    tool_choice: &str,
    include_max_tokens: bool,
    allow_thinking_param: bool,
) -> Value {
    let mut payload = json!({
        "model": chosen_model,
        "messages": messages,
        "tools": tools,
        "tool_choice": tool_choice,
        "stream": stream,
        "temperature": 0.2,
    });
    if include_max_tokens {
        payload["max_tokens"] = json!(8192);
    }
    // Disable hidden reasoning monologue when tool definitions are active on MiMo models so
    // tool-calling agent rounds respond in 2-5s instead of timing out in 40s-90s reasoning loops.
    if allow_thinking_param
        && chosen_model.starts_with("mimo-")
        && (chosen_model == "mimo-v2.6-flash" || !tools.is_empty())
    {
        payload["thinking"] = json!({ "type": "disabled" });
    }
    payload
}

async fn send_with_compat_retry(
    config: &AppConfig,
    client: &Client,
    chosen_model: &str,
    messages: &[Value],
    tools: &[Value],
    stream: bool,
    tool_choice: &str,
    cancel: &CancellationToken,
) -> Result<reqwest::Response> {
    let mut cur_tool_choice = tool_choice.to_string();
    let mut include_max_tokens = true;
    let mut allow_thinking = true;
    let mut augmented_messages: Option<Vec<Value>> = None;

    for attempt in 0..3 {
        let msg_slice: &[Value] = augmented_messages
            .as_deref()
            .unwrap_or(messages);
        let payload = build_chat_payload(
            chosen_model,
            msg_slice,
            tools,
            stream,
            &cur_tool_choice,
            include_max_tokens,
            allow_thinking,
        );
        let resp = tokio::select! {
            _ = cancel.cancelled() => anyhow::bail!("已中止本次 AI 运行"),
            res = config.post_chat_completions(client).json(&payload).send() => res.context("连接 AI 接口失败")?,
        };
        if resp.status().is_success() {
            return Ok(resp);
        }
        let status = resp.status();
        let bytes = resp.bytes().await.unwrap_or_default();
        let text = String::from_utf8_lossy(&bytes);
        let lower = text.to_ascii_lowercase();

        if status.as_u16() != 400 || attempt == 2 {
            return Err(anyhow!("AI 接口返回 {status}: {text}"));
        }

        let mut changed = false;
        if allow_thinking && lower.contains("thinking") {
            allow_thinking = false;
            changed = true;
        }
        if include_max_tokens
            && (lower.contains("max_tokens") || lower.contains("max_completion_tokens"))
        {
            include_max_tokens = false;
            changed = true;
        }
        if cur_tool_choice == "required" && lower.contains("tool_choice") {
            cur_tool_choice = "auto".into();
            let mut next_msgs = msg_slice.to_vec();
            next_msgs.push(json!({
                "role": "user",
                "content": "【系统强制工具调用】本轮必须立刻发起至少一个 tool_calls 工具调用（如 pepin_update_node / pepin_add_node / pepin_add_nodes_batch / pepin_done_nodes），严禁仅回复纯文本。"
            }));
            augmented_messages = Some(next_msgs);
            changed = true;
        }

        if !changed {
            // Broad single fallback only if an unrecognized 400 parameter error occurred
            allow_thinking = false;
            include_max_tokens = false;
            if cur_tool_choice == "required" {
                cur_tool_choice = "auto".into();
            }
        }
    }

    Err(anyhow!("AI 接口兼容重试后仍失败"))
}

#[allow(clippy::too_many_arguments)]
async fn run_non_streaming_completion<F, R>(
    config: &AppConfig,
    client: &Client,
    chosen_model: &str,
    messages: &[Value],
    tools: &[Value],
    tool_choice: &str,
    cancel: &CancellationToken,
    mut on_delta: F,
    mut on_reasoning: R,
) -> Result<StreamedTurn>
where
    F: FnMut(&str),
    R: FnMut(&str),
{
    let resp = send_with_compat_retry(
        config,
        client,
        chosen_model,
        messages,
        tools,
        false,
        tool_choice,
        cancel,
    )
    .await?;

    let val = tokio::select! {
        _ = cancel.cancelled() => anyhow::bail!("已中止本次 AI 运行"),
        res = config::parse_json_response(resp) => res?,
    };
    let turn = parse_non_streaming_json(&val)?;
    if !turn.reasoning_content.is_empty() {
        on_reasoning(&turn.reasoning_content);
    }
    if !turn.content.is_empty() {
        on_delta(&turn.content);
    }
    Ok(turn)
}

pub async fn stream_chat_completion<F, R>(
    config: &AppConfig,
    model: &str,
    messages: &[Value],
    tools: &[Value],
    tool_choice_override: Option<&str>,
    cancel: CancellationToken,
    mut on_delta: F,
    mut on_reasoning: R,
) -> Result<StreamedTurn>
where
    F: FnMut(&str),
    R: FnMut(&str),
{
    if !config.is_ai_ready() {
        return Err(anyhow!("尚未配置 AI 接口或 API Key（请打开 偏好设置 ⌘, → AI 模型与接口 完成配置）"));
    }

    let chosen_model = if model.trim().is_empty() {
        config.mimo_default_model.trim()
    } else {
        model.trim()
    };
    let tool_choice = tool_choice_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto");

    let client = Client::builder()
        .no_proxy()
        .http1_only()
        .connect_timeout(Duration::from_secs(12))
        .timeout(Duration::from_secs(110))
        .tcp_keepalive(Duration::from_secs(20))
        .build()?;

    let resp = send_with_compat_retry(
        config,
        &client,
        chosen_model,
        messages,
        tools,
        true,
        tool_choice,
        &cancel,
    )
    .await?;

    let content_type = resp
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();

    if content_type.contains("application/json") {
        let val = config::parse_json_response(resp).await?;
        let turn = parse_non_streaming_json(&val)?;
        if !turn.reasoning_content.is_empty() {
            on_reasoning(&turn.reasoning_content);
        }
        if !turn.content.is_empty() {
            on_delta(&turn.content);
        }
        return Ok(turn);
    }

    let mut stream = resp.bytes_stream();
    let mut byte_buf: Vec<u8> = Vec::new();
    let mut full_content = String::new();
    let mut full_reasoning = String::new();
    let mut tc_map: BTreeMap<usize, (String, String, String)> = BTreeMap::new();
    let mut idx_remap: BTreeMap<usize, usize> = BTreeMap::new();
    let mut finish_reason: Option<String> = None;
    let mut saw_finish = false;
    let mut saw_done = false;
    let mut fallback_needed = false;

    loop {
        tokio::select! {
            _ = cancel.cancelled() => {
                return Err(anyhow!("已中止本次 AI 运行"));
            }
            next_chunk = tokio::time::timeout(Duration::from_secs(50), stream.next()) => {
                let maybe_chunk = match next_chunk {
                    Ok(v) => v,
                    Err(_) => {
                        if saw_done || saw_finish || !tc_map.is_empty() {
                            break;
                        }
                        if full_content.is_empty() {
                            fallback_needed = true;
                            break;
                        }
                        return Err(anyhow!("AI 响应分片超时（超过 50 秒无新数据）"));
                    }
                };
                let Some(chunk_res) = maybe_chunk else { break; };
                let bytes = match chunk_res {
                    Ok(b) => b,
                    Err(e) => {
                        if saw_done || saw_finish || !tc_map.is_empty() {
                            break;
                        }
                        if full_content.is_empty() && byte_buf.is_empty() {
                            fallback_needed = true;
                            break;
                        }
                        return Err(anyhow!("读取 AI 流式响应失败: {e:#}"));
                    }
                };
                byte_buf.extend_from_slice(&bytes);

                while let Some(pos) = byte_buf.iter().position(|&b| b == b'\n') {
                    let line_bytes: Vec<u8> = byte_buf.drain(..=pos).collect();
                    process_sse_line(
                        &line_bytes,
                        &mut full_content,
                        &mut full_reasoning,
                        &mut tc_map,
                        &mut idx_remap,
                        &mut finish_reason,
                        &mut saw_finish,
                        &mut saw_done,
                        &mut on_delta,
                        &mut on_reasoning,
                    )?;
                    if saw_done {
                        break;
                    }
                }
                if saw_done {
                    break;
                }
            }
        }
    }

    if fallback_needed {
        return run_non_streaming_completion(
            config,
            &client,
            chosen_model,
            messages,
            tools,
            tool_choice,
            &cancel,
            on_delta,
            on_reasoning,
        )
        .await;
    }

    if !saw_done && !byte_buf.is_empty() {
        let trimmed_str = String::from_utf8_lossy(&byte_buf);
        let trimmed = trimmed_str.trim();
        if trimmed.starts_with('{') && full_content.is_empty() && tc_map.is_empty() {
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                let turn = parse_non_streaming_json(&val)?;
                if !turn.reasoning_content.is_empty() {
                    on_reasoning(&turn.reasoning_content);
                }
                if !turn.content.is_empty() {
                    on_delta(&turn.content);
                }
                return Ok(turn);
            }
        }
        process_sse_line(
            &byte_buf,
            &mut full_content,
            &mut full_reasoning,
            &mut tc_map,
            &mut idx_remap,
            &mut finish_reason,
            &mut saw_finish,
            &mut saw_done,
            &mut on_delta,
            &mut on_reasoning,
        )?;
    }

    Ok(build_final_turn(
        full_content,
        full_reasoning,
        finalize_tool_calls(tc_map),
        finish_reason,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sse_split_utf8_tool_call_and_immediate_done_break() {
        // Multi-byte UTF-8 Chinese characters ("检索诉讼") intentionally split mid-rune across chunks
        let sse1 = concat!(
            "data: {\"choices\":[{\"delta\":{\"reasoning_content\":\"正在解析\",\"content\":\"已读取：\"}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"call_abc\",\"function\":{\"name\":\"pepin_add_nodes_batch\",\"arguments\":\"{\\\"title\\\":\\\""
        )
        .as_bytes()
        .to_vec();
        let utf8_phrase = "检索诉讼进展".as_bytes();
        let split_at = 4usize; // inside the second 3-byte Chinese rune

        let mut chunk1 = sse1;
        chunk1.extend_from_slice(&utf8_phrase[..split_at]);

        let mut chunk2 = utf8_phrase[split_at..].to_vec();
        chunk2.extend_from_slice(
            concat!(
                "\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n",
                "data: [DONE]\n",
                "INVALID_TRAILING_GARBAGE_SHOULD_NOT_MATTER\n"
            )
            .as_bytes(),
        );

        let mut streamed = String::new();
        let mut reasoning = String::new();
        let turn = decode_sse_byte_chunks(
            &[&chunk1, &chunk2],
            |d| streamed.push_str(d),
            |r| reasoning.push_str(r),
        )
        .unwrap();

        assert_eq!(streamed, "已读取：");
        assert_eq!(reasoning, "正在解析");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "call_abc");
        assert_eq!(turn.tool_calls[0].name, "pepin_add_nodes_batch");
        let parsed_args: Value = serde_json::from_str(&turn.tool_calls[0].arguments).unwrap();
        assert_eq!(parsed_args["title"], "检索诉讼进展");
    }

    #[test]
    fn test_non_streaming_json_choice_decoding() {
        let val = json!({
            "choices": [{
                "message": {
                    "role": "assistant",
                    "content": "完成拆解",
                    "reasoning_content": "先分析404与405两案",
                    "tool_calls": [{
                        "id": "tc_1",
                        "type": "function",
                        "function": {
                            "name": "pepin_add_node",
                            "arguments": "{\"matter_code\":\"M-404\"}"
                        }
                    }]
                }
            }]
        });
        let turn = parse_non_streaming_json(&val).unwrap();
        assert_eq!(turn.content, "完成拆解");
        assert_eq!(turn.reasoning_content, "先分析404与405两案");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].name, "pepin_add_node");
    }

    #[test]
    fn test_streamed_prose_then_final_message_tool_calls_preserved() {
        let chunk = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"先分析完事项，现在发起写入：\"}}]}\n",
            "data: {\"choices\":[{\"delta\":{},\"message\":{\"role\":\"assistant\",\"content\":\"先分析完事项，现在发起写入：\",\"tool_calls\":[{\"id\":\"tc_final\",\"type\":\"function\",\"function\":{\"name\":\"pepin_add_nodes_batch\",\"arguments\":\"{\\\"items\\\":[{\\\"matter_codes\\\":[\\\"M-101\\\"],\\\"title\\\":\\\"提交答辩意见\\\"}]}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n",
            "data: [DONE]\n"
        );
        let mut streamed = String::new();
        let turn = decode_sse_byte_chunks(&[chunk.as_bytes()], |d| streamed.push_str(d), |_| {}).unwrap();
        assert_eq!(streamed, "先分析完事项，现在发起写入：");
        assert_eq!(turn.content, "先分析完事项，现在发起写入：");
        assert_eq!(turn.finish_reason.as_deref(), Some("tool_calls"));
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].id, "tc_final");
        assert_eq!(turn.tool_calls[0].name, "pepin_add_nodes_batch");
    }

    #[test]
    fn test_colliding_index_zero_tool_calls_separated_by_id() {
        let chunk = concat!(
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c1\",\"function\":{\"name\":\"pepin_brief\",\"arguments\":\"{}\"}}]}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"id\":\"c2\",\"function\":{\"name\":\"pepin_add_node\",\"arguments\":\"{\\\"matter_code\\\":\\\"M-101\\\",\\\"title\\\":\\\"\"}}]}}]}\n",
            "data: {\"choices\":[{\"delta\":{\"tool_calls\":[{\"index\":0,\"function\":{\"arguments\":\"提交证据\\\"}\"}}]},\"finish_reason\":\"tool_calls\"}]}\n",
            "data: [DONE]\n"
        );
        let turn = decode_sse_byte_chunks(&[chunk.as_bytes()], |_| {}, |_| {}).unwrap();
        assert_eq!(turn.tool_calls.len(), 2);
        assert_eq!(turn.tool_calls[0].id, "c1");
        assert_eq!(turn.tool_calls[0].name, "pepin_brief");
        assert_eq!(turn.tool_calls[1].id, "c2");
        assert_eq!(turn.tool_calls[1].name, "pepin_add_node");
        let parsed: Value = serde_json::from_str(&turn.tool_calls[1].arguments).unwrap();
        assert_eq!(parsed["matter_code"], "M-101");
        assert_eq!(parsed["title"], "提交证据");
    }

    #[test]
    fn test_xml_embedded_tool_call_fallback() {
        let chunk = concat!(
            "data: {\"choices\":[{\"delta\":{\"content\":\"收到，正在建卡：<tool_call>\\n{\\\"name\\\":\\\"pepin_add_node\\\",\\\"arguments\\\":{\\\"matter_code\\\":\\\"M-102\\\",\\\"title\\\":\\\"补充鉴定沟通\\\"}}\\n</tool_call>\"},\"finish_reason\":\"stop\"}]}\n",
            "data: [DONE]\n"
        );
        let turn = decode_sse_byte_chunks(&[chunk.as_bytes()], |_| {}, |_| {}).unwrap();
        assert_eq!(turn.content, "收到，正在建卡：");
        assert_eq!(turn.tool_calls.len(), 1);
        assert_eq!(turn.tool_calls[0].name, "pepin_add_node");
        let parsed: Value = serde_json::from_str(&turn.tool_calls[0].arguments).unwrap();
        assert_eq!(parsed["matter_code"], "M-102");
    }
}
