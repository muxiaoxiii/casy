//! projects CRUD（A1-1/D-9 垂直拆表 · 阶段一绞杀式）
//!
//! - kind='personal'：直写本表（个人项目，无法律列）
//! - kind='legal'：由 cases 经触发器镜像；本阶段法律流仍以 cases 为事实源，
//!   因此 legal 行禁止在此删除/改名（走案件管理路径），只读透出
use super::run_blocking;
use crate::db;

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRow {
    pub id: String,
    pub name: String,
    pub kind: String,
    pub description: Option<String>,
    pub status: String,
    pub area_id: Option<String>,
    pub color: Option<String>,
    pub sort_order: i64,
    pub created_at: String,
    pub updated_at: String,
}

#[tauri::command]
pub async fn list_projects(query: Option<String>) -> Result<Vec<ProjectRow>, String> {
    run_blocking(move || {
        db::with_conn(|conn| {
            let like = query
                .as_deref()
                .map(|q| format!("%{}%", q.trim().replace('%', "")));
            let mut sql = String::from(
                "SELECT id, name, kind, description, status, area_id, color, sort_order, created_at, updated_at
                 FROM projects",
            );
            if like.is_some() {
                sql.push_str(" WHERE name LIKE ?1");
            }
            sql.push_str(" ORDER BY kind ASC, sort_order ASC, updated_at DESC");
            let mut stmt = conn.prepare(&sql)?;
            let map = |r: &rusqlite::Row| -> rusqlite::Result<ProjectRow> {
                Ok(ProjectRow {
                    id: r.get("id")?,
                    name: r.get("name")?,
                    kind: r.get("kind")?,
                    description: r.get("description")?,
                    status: r.get("status")?,
                    area_id: r.get("area_id")?,
                    color: r.get("color")?,
                    sort_order: r.get("sort_order")?,
                    created_at: r.get("created_at")?,
                    updated_at: r.get("updated_at")?,
                })
            };
            let rows = match &like {
                Some(l) => stmt.query_map(rusqlite::params![l], map)?.collect::<std::result::Result<Vec<_>, _>>()?,
                None => stmt.query_map([], map)?.collect::<std::result::Result<Vec<_>, _>>()?,
            };
            Ok(rows)
        })
    })
    .await
}

/// 创建个人项目。kind 恒为 'personal'——legal 项目只能经案件创建流程产生
/// （触发器自动镜像到本表），避免双写分歧。
#[tauri::command]
pub async fn create_personal_project(data: serde_json::Value) -> Result<ProjectRow, String> {
    run_blocking(move || {
        db::with_conn(|conn| create_project_in_transaction(conn, data))
    })
    .await
}

pub(super) fn create_project_in_transaction(conn: &rusqlite::Connection, data: serde_json::Value) -> anyhow::Result<ProjectRow> {
            let name = data["name"]
                .as_str()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| anyhow::anyhow!(crate::error_code::err(
                    crate::error_code::codes::PROJECT_NAME_REQUIRED,
                    "项目名称不能为空",
                )))?;
            let id = db::new_id();
            let now = db::now_local();

            conn.execute(
                "INSERT INTO projects (id, name, kind, description, status, area_id, color, created_at, updated_at)
                 VALUES (?1, ?2, 'personal', ?3, 'active', ?4, ?5, ?6, ?6)",
                rusqlite::params![
                    id,
                    name,
                    data["description"].as_str(),
                    data["areaId"].as_str(),
                    data["color"].as_str(),
                    now,
                ],
            )?;

            let p = conn.query_row(
                "SELECT id, name, kind, description, status, area_id, color, sort_order, created_at, updated_at
                 FROM projects WHERE id = ?1",
                rusqlite::params![id],
                |r| {
                    Ok(ProjectRow {
                        id: r.get("id")?,
                        name: r.get("name")?,
                        kind: r.get("kind")?,
                        description: r.get("description")?,
                        status: r.get("status")?,
                        area_id: r.get("area_id")?,
                        color: r.get("color")?,
                        sort_order: r.get("sort_order")?,
                        created_at: r.get("created_at")?,
                        updated_at: r.get("updated_at")?,
                    })
                },
            )?;
            Ok(p)
}

/// 更新个人项目的通用字段。legal 行拒绝在此修改（名称/状态归案件管理管）
///
/// # ⚠️ 混合补丁语义（与 `update_area` 同一套，见 commands/areas.rs:47-49）
///
/// `name` / `status` / `color` 用 `COALESCE(?n, col)`：**不传即保留**。
/// `description` / `area_id` 是**直接赋值**：**不传即清空**（None → SQL NULL）。
///
/// 所以前端必须**整组提交**当前值，只发想改的那一个字段会把其余两个擦掉。
/// ProjectsView.saveEdit 因此要先把当前行取出来再提交全部字段；
/// src/core/services/projects.ts 的 updatePersonal 文档里也写了这条。
///
/// 别把 description/area_id 也改成 COALESCE——"传 null 就是清空"是这个
/// 字段的既定语义（新建时 description 就是可空的），改了会让前端再也无法
/// 清备注。真要统一，两边一起改并在契约层说明。
///
/// 抽成同步函数（而不是把 SQL 摊在 command 里）是为了让单测能驱动**同一条**
/// UPDATE——命令本身是 async + run_blocking，单测里驱动不了。
pub(super) fn update_personal_project_in_transaction(
    conn: &rusqlite::Connection,
    id: &str,
    data: &serde_json::Value,
) -> anyhow::Result<()> {
    let kind: String = conn
        .query_row("SELECT kind FROM projects WHERE id = ?1", rusqlite::params![id], |r| r.get(0))
        .map_err(|_| {
            anyhow::anyhow!(crate::error_code::err(
                crate::error_code::codes::PROJECT_NOT_FOUND,
                "项目不存在",
            ))
        })?;
    if kind != "personal" {
        return Err(anyhow::anyhow!(crate::error_code::err(
            crate::error_code::codes::PROJECT_LEGAL_READONLY,
            "法律项目请在案件管理中维护",
        )));
    }
    let changed = conn.execute(
        "UPDATE projects SET
            name = COALESCE(?1, name),
            description = ?2,
            status = COALESCE(?3, status),
            area_id = ?4,
            color = COALESCE(?5, color),
            updated_at = ?6
         WHERE id = ?7",
        rusqlite::params![
            data["name"].as_str(),
            data["description"].as_str(),
            data["status"].as_str(),
            data["areaId"].as_str(),
            data["color"].as_str(),
            db::now_local(),
            id,
        ],
    )?;
    if changed == 0 {
        return Err(anyhow::anyhow!(crate::error_code::err(
            crate::error_code::codes::PROJECT_NOT_FOUND,
            "项目不存在",
        )));
    }
    Ok(())
}

#[tauri::command]
pub async fn update_personal_project(id: String, data: serde_json::Value) -> Result<(), String> {
    run_blocking(move || db::with_conn(|conn| update_personal_project_in_transaction(conn, &id, &data)))
        .await
}

/// 删除个人项目。legal 行拒绝（删除必须走案件管理，保证级联与审计完整）
#[tauri::command]
pub async fn delete_project(id: String) -> Result<(), String> {
    run_blocking(move || {
        db::with_conn(|conn| {
            let (kind, name): (String, String) = conn
                .query_row(
                    "SELECT kind, name FROM projects WHERE id = ?1",
                    rusqlite::params![id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(|_| {
                    anyhow::anyhow!(crate::error_code::err(
                        crate::error_code::codes::PROJECT_NOT_FOUND,
                        "项目不存在",
                    ))
                })?;
            if kind != "personal" {
                return Err(anyhow::anyhow!(crate::error_code::err(
                    crate::error_code::codes::PROJECT_LEGAL_READONLY,
                    "法律项目请在案件管理中删除",
                )));
            }
            let linked: i64 = conn.query_row(
                "SELECT COUNT(*) FROM tasks WHERE case_id = ?1 AND completed = 0 AND deleted_at IS NULL",
                rusqlite::params![id],
                |r| r.get(0),
            )?;
            if linked > 0 {
                return Err(anyhow::anyhow!(crate::error_code::err(
                    crate::error_code::codes::PROJECT_HAS_ACTIVE_TASKS,
                    format!("「{name}」下仍有 {linked} 个未完成任务，请先处理"),
                )));
            }
            // Personal projects reuse tasks.case_id; clear residual (completed/soft-deleted) rows
            // so they do not dangle against a deleted project id.
            conn.execute(
                "UPDATE tasks SET case_id = NULL WHERE case_id = ?1",
                rusqlite::params![id],
            )?;
            conn.execute("DELETE FROM projects WHERE id = ?1", rusqlite::params![id])?;
            Ok(())
        })
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("PRAGMA foreign_keys=ON").unwrap();
        db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    fn seed_personal(conn: &rusqlite::Connection, id: &str, name: &str, description: Option<&str>) {
        conn.execute(
            "INSERT INTO projects (id, name, kind, description, status, created_at, updated_at)
             VALUES (?1, ?2, 'personal', ?3, 'active', '2026-01-01', '2026-01-01')",
            rusqlite::params![id, name, description],
        )
        .unwrap();
    }

    fn read(conn: &rusqlite::Connection, id: &str) -> (String, Option<String>, String) {
        conn.query_row(
            "SELECT name, description, status FROM projects WHERE id = ?1",
            rusqlite::params![id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap()
    }

    /// 钉住混合补丁语义：name/status/color 不传即保留，description/area_id
    /// 不传即清空。前端 ProjectsView.saveEdit 靠"整组提交"绕开后者，
    /// 这条测试就是那份契约的锚——谁把 description 改成 COALESCE，
    /// 这里会红，并且能看到为什么不能那么改。
    #[test]
    fn update_preserves_unset_fields_but_clears_description_when_omitted() {
        let conn = fixture();
        seed_personal(&conn, "p1", "常年顾问", Some("每季度合规复查一次"));

        // 只改名字（前端修前的写法）：description 被擦掉
        update_personal_project_in_transaction(&conn, "p1", &serde_json::json!({ "name": "改名后" }))
            .unwrap();
        let (name, description, status) = read(&conn, "p1");
        assert_eq!(name, "改名后");
        assert_eq!(description, None, "description 是直接赋值：缺 key 即 SQL NULL");
        assert_eq!(status, "active", "status 是 COALESCE：缺 key 即保留");

        // 整组提交（前端修后的写法）：三个字段都保住
        seed_personal(&conn, "p2", "尽调", Some("标的公司"));
        update_personal_project_in_transaction(
            &conn,
            "p2",
            &serde_json::json!({
                "name": "尽调（二期）",
                "description": "标的公司",
                "status": "active",
                "areaId": null,
                "color": null,
            }),
        )
        .unwrap();
        let (name, description, status) = read(&conn, "p2");
        assert_eq!(name, "尽调（二期）");
        assert_eq!(description.as_deref(), Some("标的公司"), "整组提交才保得住描述");
        assert_eq!(status, "active");
    }

    /// 显式传 null 就是清空——这是 description 的既定语义，不能为了
    /// "防止误删" 把它改成 COALESCE。
    #[test]
    fn explicit_null_clears_description() {
        let conn = fixture();
        seed_personal(&conn, "p1", "项目", Some("要删掉的备注"));
        update_personal_project_in_transaction(
            &conn,
            "p1",
            &serde_json::json!({ "name": "项目", "description": null }),
        )
        .unwrap();
        assert_eq!(read(&conn, "p1").1, None);
    }

    #[test]
    fn update_rejects_legal_rows_and_missing_ids() {
        let conn = fixture();
        seed_personal(&conn, "p1", "个人项目", None);
        conn.execute(
            "INSERT INTO projects (id, name, kind, created_at, updated_at)
             VALUES ('legal1', '镜像案件', 'legal', '2026-01-01', '2026-01-01')",
            [],
        )
        .unwrap();

        let err = update_personal_project_in_transaction(
            &conn,
            "legal1",
            &serde_json::json!({ "name": "想改名" }),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("案件管理"), "legal 行必须拒绝，实际: {err}");

        let err = update_personal_project_in_transaction(
            &conn,
            "nope",
            &serde_json::json!({ "name": "x" }),
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("项目不存在"), "不存在的 id 要报不存在，实际: {err}");
    }
}
