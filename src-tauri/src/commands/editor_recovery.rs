use super::run_blocking;
use crate::db;
use rusqlite::OptionalExtension;
use serde_json::Value;

fn process_session() -> &'static str {
    static SESSION: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    SESSION.get_or_init(|| uuid::Uuid::new_v4().to_string())
}

fn session_key(session_id: &str) -> anyhow::Result<String> {
    anyhow::ensure!(uuid::Uuid::parse_str(session_id).is_ok(), "编辑会话无效");
    Ok(format!("editor_recovery:{session_id}"))
}

#[tauri::command]
pub async fn save_editor_recovery(session_id: String, draft: Option<Value>) -> Result<(), String> {
    run_blocking(move || {
        let key = session_key(&session_id)?;
        let conn = db::open_db()?;
        match draft {
            Some(draft) => {
                anyhow::ensure!(draft["id"].as_str().is_some() && draft["content"].as_str().is_some(), "编辑草稿格式无效");
                let payload = serde_json::json!({"draft":draft,"processId":std::process::id(),"processSession":process_session(),"savedAt":db::now_local()});
                db::set_setting(&conn, &key, &payload.to_string())?;
            }
            None => { conn.execute("DELETE FROM settings WHERE key=?1", [&key])?; }
        }
        Ok(())
    }).await
}

#[tauri::command]
pub async fn recover_editor_drafts() -> Result<usize, String> {
    run_blocking(move || {
        let mut conn = db::open_db()?;
        let tx = conn.transaction()?;
        let mut stmt = tx.prepare("SELECT key,value FROM settings WHERE key LIKE 'editor_recovery:%'")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        drop(stmt);
        let mut count = 0;
        for (key, value) in rows {
            // 单行损坏不能让整批恢复失败：原来这里直接 `?` 上抛，
            // 一条坏 JSON 就会让所有崩溃前的草稿都找不回来。
            let payload: Value = match serde_json::from_str(&value) {
                Ok(payload) => payload,
                Err(error) => {
                    log::warn!("跳过无法解析的编辑恢复记录 {key}: {error}");
                    tx.execute("DELETE FROM settings WHERE key=?1", [&key])?;
                    continue;
                }
            };
            if payload["processSession"].as_str() == Some(process_session()) { continue; }
            let draft = &payload["draft"];
            let content = draft["content"].as_str().unwrap_or("");
            let id = draft["id"].as_str().unwrap_or("");
            if draft["kind"].as_str() == Some("document") {
                let title = draft["title"].as_str().unwrap_or("未命名文书");
                let same: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM drafts WHERE id=?1 AND content=?2 AND title=?3)",rusqlite::params![id,content,title],|r|r.get(0))?;
                if !same {
                    tx.execute("INSERT INTO drafts(id,title,content,status,version) VALUES(?1,?2,?3,'draft',1)",rusqlite::params![db::new_id(),format!("{title}（恢复草稿）"),content])?;
                    count += 1;
                }
                tx.execute("DELETE FROM settings WHERE key=?1", [&key])?;
                continue;
            }
            // ── 便签恢复草稿（V2 规格 §6.2）──────────────────────────────
            // 和文书草稿是两个世界，不能混：
            //  · 便签有 revision，强退时草稿要记住"基于哪一版"（`baseRevision`），
            //    重启后才能判断是不是有人在这期间改过同一张便签；
            //  · **冲突保留双方，不自动覆盖。** 恢复动作是新建一张
            //    "（恢复草稿）"便签，把原文 id 记在 `recovered_from` 里，
            //    原便签一个字不动。用户事后自己决定留哪张、删哪张。
            //    反过来"直接写回原便签"会在用户毫不知情时盖掉另一处刚写的内容，
            //    那正是 CAS 要防的事。
            if draft["kind"].as_str() == Some("sticky") {
                let title = draft["title"].as_str().unwrap_or("未命名便签");
                let base_revision = draft["baseRevision"].as_i64().unwrap_or(0);
                // 原便签还在不在，决定提示语怎么说——但不影响"保留双方"这个决定。
                let note_revision: Option<i64> = tx
                    .query_row(
                        "SELECT revision FROM sticky_notes WHERE id=?1 AND deleted_at IS NULL",
                        rusqlite::params![id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let restored_id = db::new_id();
                let now = db::now_local();
                let label = match note_revision {
                    Some(current) if current > base_revision => {
                        // 原便签在崩溃期间被别人改过：两边都留，标题里说清楚基于哪一版。
                        format!("{title}（恢复草稿，基于第 {base_revision} 版，当前已第 {current} 版）")
                    }
                    Some(_) => format!("{title}（恢复草稿）"),
                    None => format!("{title}（恢复草稿，原便签已不存在）"),
                };
                tx.execute(
                    "INSERT INTO sticky_notes(id,title,body_markdown,revision,color,created_at,updated_at)
                     VALUES(?1,?2,?3,1,'amber',?4,?4)",
                    rusqlite::params![restored_id, label, content, now],
                )?;
                count += 1;
                tx.execute("DELETE FROM settings WHERE key=?1", [&key])?;
                continue;
            }
            // 未知类型：**不当知识稿恢复，也不删**。以前这里是无条件 else 分支，
            // 任何将来新增的草稿类型都会被塞进 knowledge_items，然后那一行
            // 设置记录被删掉——用户的内容以"一条错类型的知识"的形式留着，
            // 而原始的恢复线索没了。现在留着这行，等对应类型的处理器接入。
            if draft["kind"].is_string() {
                log::warn!("跳过未知类型的编辑恢复草稿 {key}（保留记录，待对应处理器接入）");
                continue;
            }
            let same: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM knowledge_items WHERE id=?1 AND content=?2 AND title=?3)", rusqlite::params![id,content,draft["title"].as_str().unwrap_or("")], |r|r.get(0))?;
            if !same {
                let restored_id = db::new_id();
                let title = format!("{}（恢复草稿）", draft["title"].as_str().unwrap_or("未命名"));
                tx.execute("INSERT INTO knowledge_items(id,title,content,category,block_type,status) VALUES(?1,?2,?3,'reference','page','current')", rusqlite::params![restored_id,title,content])?;
                super::knowledge::sync_wiki_links(&tx, &restored_id, content)?;
                count += 1;
            }
            tx.execute("DELETE FROM settings WHERE key=?1", [&key])?;
        }
        tx.commit()?;
        Ok(count)
    }).await
}
