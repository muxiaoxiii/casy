//! 对象化实体（W6 · Capacities 式单一事实源）
//! 法官/客户/对方律师/法院为独立对象；更新一处，所有挂载案件同步可见。
use rusqlite::params;
use serde::Serialize;

use super::run_blocking;
use crate::db;

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PersonDto {
    pub id: String,
    pub kind: String,
    pub name: String,
    pub org: Option<String>,
    pub phone: Option<String>,
    pub email: Option<String>,
    pub preferences: Option<String>,
    pub notes: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
    /// 关联案件数（列表页展示）
    pub case_count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CasePersonDto {
    pub link_id: String,
    pub person: PersonDto,
    pub role: Option<String>,
}

#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct PersonCaseDto {
    pub link_id: String,
    pub case_id: String,
    pub case_name: String,
    pub case_no: Option<String>,
    pub role: Option<String>,
}

const VALID_KINDS: [&str; 5] = ["judge", "client", "opposing_counsel", "court", "contact"];

fn row_to_person(row: &rusqlite::Row) -> rusqlite::Result<PersonDto> {
    Ok(PersonDto {
        id: row.get("id")?,
        kind: row.get("kind")?,
        name: row.get("name")?,
        org: row.get("org")?,
        phone: row.get("phone")?,
        email: row.get("email")?,
        preferences: row.get("preferences")?,
        notes: row.get("notes")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
        case_count: None,
    })
}

const PERSON_COLS: &str =
    "id, kind, name, org, phone, email, preferences, notes, created_at, updated_at";

/// 原来是裸的 `format!("%{kw}%")`：搜 `50%` 会命中全表（`LIKE '%%'`），
/// 搜 `王_明` 会把 `王X明` 也捞出来。通配符转义现在统一走
/// `super::like_pattern`（配套这里的 `ESCAPE '\'`）。
///
/// 抽成同步函数，让单测能驱动**同一条** SQL（命令本身是 async + run_blocking，
/// 单测里驱动不了；抄一份进测试只会得到一个会漂移的副本）。
fn query_persons(
    conn: &rusqlite::Connection,
    kind: Option<&str>,
    keyword: Option<&str>,
) -> rusqlite::Result<Vec<PersonDto>> {
    let mut sql = format!(
        "SELECT {PERSON_COLS}, (SELECT COUNT(*) FROM case_persons cp WHERE cp.person_id = persons.id) AS case_count
         FROM persons WHERE 1=1"
    );
    let mut vals: Vec<String> = Vec::new();
    if let Some(k) = kind {
        sql.push_str(" AND kind = ?");
        vals.push(k.to_owned());
    }
    if let Some(kw) = keyword {
        sql.push_str(" AND (name LIKE ? ESCAPE '\\' OR org LIKE ? ESCAPE '\\')");
        vals.push(super::like_pattern(kw));
        vals.push(super::like_pattern(kw));
    }
    sql.push_str(" ORDER BY updated_at DESC");
    let mut stmt = conn.prepare(&sql)?;
    let params_ref: Vec<&dyn rusqlite::ToSql> =
        vals.iter().map(|s| s as &dyn rusqlite::ToSql).collect();
    let rows = stmt.query_map(params_ref.as_slice(), |row| {
        let mut p = row_to_person(row)?;
        p.case_count = Some(row.get("case_count")?);
        Ok(p)
    })?;
    let rows = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

#[tauri::command]
pub async fn list_persons(
    kind: Option<String>,
    keyword: Option<String>,
) -> Result<Vec<PersonDto>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        Ok(query_persons(&conn, kind.as_deref(), keyword.as_deref())?)
    })
    .await
}

/// 新增或更新（id 为空 → 新建）
#[tauri::command]
#[allow(clippy::too_many_arguments)]
pub async fn upsert_person(
    id: Option<String>,
    kind: String,
    name: String,
    org: Option<String>,
    phone: Option<String>,
    email: Option<String>,
    preferences: Option<String>,
    notes: Option<String>,
) -> Result<String, String> {
    run_blocking(move || {
        if !VALID_KINDS.contains(&kind.as_str()) {
            return Err(anyhow::anyhow!("无效的实体类型: {kind}"));
        }
        if name.trim().is_empty() {
            return Err(anyhow::anyhow!("名称不能为空"));
        }
        let conn = db::open_db()?;
        match &id {
            Some(pid) => {
                let n = conn.execute(
                    "UPDATE persons SET kind=?2, name=?3, org=?4, phone=?5, email=?6,
                     preferences=?7, notes=?8, updated_at=datetime('now','localtime')
                     WHERE id=?1",
                    params![pid, kind, name, org, phone, email, preferences, notes],
                )?;
                if n == 0 {
                    return Err(anyhow::anyhow!("实体不存在: {pid}"));
                }
                Ok(pid.clone())
            }
            None => {
                let new_id = db::new_id();
                conn.execute(
                    "INSERT INTO persons (id, kind, name, org, phone, email, preferences, notes)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                    params![new_id, kind, name, org, phone, email, preferences, notes],
                )?;
                Ok(new_id)
            }
        }
    })
    .await
}

#[tauri::command]
pub async fn delete_person(id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute("DELETE FROM persons WHERE id = ?1", params![id])?;
        Ok(())
    })
    .await
}

#[tauri::command]
pub async fn attach_person_to_case(
    case_id: String,
    person_id: String,
    role: Option<String>,
) -> Result<String, String> {
    run_blocking(move || {
        let mut conn = db::open_db()?;
        let role = role.map(|value| value.trim().to_owned()).filter(|value| !value.is_empty());
        // SQLite UNIQUE permits repeated NULL roles. Serialize check and insert.
        let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let exists: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM case_persons WHERE case_id=?1 AND person_id=?2 AND COALESCE(TRIM(role),'')=COALESCE(?3,''))",
            params![case_id, person_id, role], |row| row.get(0),
        )?;
        if exists {
            anyhow::bail!("该实体已以相同角色挂载到本案");
        }
        let id = db::new_id();
        tx.execute(
            "INSERT INTO case_persons (id, case_id, person_id, role) VALUES (?1, ?2, ?3, ?4)",
            params![id, case_id, person_id, role],
        )
        .map_err(|e| {
            if e.to_string().contains("UNIQUE") {
                anyhow::anyhow!("该实体已以相同角色挂载到本案")
            } else {
                anyhow::anyhow!(e.to_string())
            }
        })?;
        tx.commit()?;
        Ok(id)
    })
    .await
}

#[tauri::command]
pub async fn detach_person_from_case(link_id: String) -> Result<(), String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        conn.execute("DELETE FROM case_persons WHERE id = ?1", params![link_id])?;
        Ok(())
    })
    .await
}

/// 案件侧：本案挂载的全部实体
#[tauri::command]
pub async fn list_case_persons(case_id: String) -> Result<Vec<CasePersonDto>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut stmt = conn.prepare(
            "SELECT cp.id AS link_id, cp.role, persons.id, persons.kind, persons.name,
                    persons.org, persons.phone, persons.email, persons.preferences,
                    persons.notes, persons.created_at, persons.updated_at
             FROM case_persons cp JOIN persons ON persons.id = cp.person_id
             WHERE cp.case_id = ?1
             ORDER BY persons.kind, persons.name",
        )?;
        let rows = stmt.query_map(params![case_id], |row| {
            Ok(CasePersonDto {
                link_id: row.get("link_id")?,
                role: row.get("role")?,
                person: row_to_person(row)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    })
    .await
}

/// 实体侧：该法官/客户/机构涉及的全部案件（单一事实源验证面）
#[tauri::command]
pub async fn list_person_cases(person_id: String) -> Result<Vec<PersonCaseDto>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut stmt = conn.prepare(
            "SELECT cp.id AS link_id, c.id AS case_id, c.case_name, c.case_no, cp.role
             FROM case_persons cp JOIN cases c ON c.id = cp.case_id
             WHERE cp.person_id = ?1
             ORDER BY c.updated_at DESC",
        )?;
        let rows = stmt.query_map(params![person_id], |row| {
            Ok(PersonCaseDto {
                link_id: row.get("link_id")?,
                case_id: row.get("case_id")?,
                case_name: row.get("case_name")?,
                case_no: row.get("case_no")?,
                role: row.get("role")?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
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

    fn seed_person(
        conn: &rusqlite::Connection,
        id: &str,
        kind: &str,
        name: &str,
        org: Option<&str>,
        updated_at: &str,
    ) {
        conn.execute(
            "INSERT INTO persons (id, kind, name, org, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![id, kind, name, org, updated_at],
        )
        .unwrap();
    }

    fn seed_case(conn: &rusqlite::Connection, id: &str) {
        conn.execute(
            "INSERT INTO cases (id, case_name, client_name) VALUES (?1, ?2, ?3)",
            params![id, format!("案件{id}"), "委托人"],
        )
        .unwrap();
    }

    fn names(conn: &rusqlite::Connection, keyword: &str) -> Vec<String> {
        query_persons(conn, None, Some(keyword))
            .unwrap()
            .into_iter()
            .map(|p| p.name)
            .collect()
    }

    /// LIKE 通配符必须按字面转义。
    ///
    /// 修前 keyword 是裸的 `format!("%{kw}%")`：搜 `50%` → `LIKE '%%'`
    /// 命中全表；搜 `王_明` → `_` 匹配任意单字符，`王X明` 也被捞出来。
    /// 挂载对话框的远程搜索用的正是这条命令，于是"没有可挂载的实体"和
    /// "全表都出来了"都可能是假的。
    #[test]
    fn person_keyword_escapes_like_wildcards() {
        let conn = fixture();
        seed_person(&conn, "p1", "judge", "王小明", Some("某法院"), "2026-01-01");
        seed_person(&conn, "p2", "judge", "王X明", Some("某法院"), "2026-01-02");
        seed_person(&conn, "p3", "judge", "王_明", Some("某法院"), "2026-01-03");
        seed_person(&conn, "p4", "client", "甲公司", Some("持股50%"), "2026-01-04");
        seed_person(&conn, "p5", "client", "乙公司", Some("持股100"), "2026-01-05");

        // 王姓三人，updated_at 递增 → DESC 序为 p3, p2, p1
        assert_eq!(
            names(&conn, "王_明"),
            vec!["王_明"],
            "_ 必须按字面匹配：王小明/王X明 都不该被捞出来"
        );
        assert_eq!(
            names(&conn, "50%"),
            vec!["甲公司"],
            "% 必须按字面匹配，不能放开成全表"
        );
        assert_eq!(
            names(&conn, "%"),
            vec!["甲公司"],
            "只有一个 org 里真的有 % 字符"
        );
        assert_eq!(names(&conn, "\\"), Vec::<String>::new(), "反斜杠是转义符本身");
        assert_eq!(names(&conn, "a\\b"), Vec::<String>::new());

        // 转义不能把正常搜索弄坏：子串、org 命中都要照旧
        assert_eq!(
            names(&conn, "王"),
            vec!["王_明", "王X明", "王小明"],
            "updated_at DESC"
        );
        assert_eq!(
            names(&conn, "法院"),
            vec!["王_明", "王X明", "王小明"],
            "org 也要能搜"
        );
        assert_eq!(names(&conn, "持股"), vec!["乙公司", "甲公司"], "updated_at DESC");
    }

    /// caseCount 子查询与 kind 过滤的锚。挂载对话框靠 kind=null 拿全量，
    /// 实体管理页的 Tab 靠 kind 过滤，两边共用同一条 SQL。
    #[test]
    fn person_list_counts_links_and_filters_by_kind() {
        let conn = fixture();
        seed_case(&conn, "c1");
        seed_person(&conn, "judge1", "judge", "张法官", None, "2026-01-02");
        seed_person(&conn, "client1", "client", "甲公司", None, "2026-01-01");
        // 同一个人在同一案件里挂两个角色 = 两条挂载（schema UNIQUE 允许）
        conn.execute(
            "INSERT INTO case_persons (id, case_id, person_id, role) VALUES ('l1','c1','judge1','主审法官')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO case_persons (id, case_id, person_id, role) VALUES ('l2','c1','judge1','二审法官')",
            [],
        )
        .unwrap();

        let all = query_persons(&conn, None, None).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "张法官", "ORDER BY updated_at DESC");
        assert_eq!(all[0].case_count, Some(2), "两个角色算两条挂载");
        assert_eq!(all[1].case_count, Some(0), "没有挂载的实体是 0 不是 null");

        let judges = query_persons(&conn, Some("judge"), None).unwrap();
        assert_eq!(judges.len(), 1);
        assert_eq!(judges[0].name, "张法官");

        // kind + keyword 可以叠加
        let hit = query_persons(&conn, Some("client"), Some("甲")).unwrap();
        assert_eq!(hit.len(), 1);
        assert_eq!(hit[0].name, "甲公司");
        assert!(query_persons(&conn, Some("judge"), Some("甲")).unwrap().is_empty());
    }

    /// PersonsView 的删除确认写着"将同时解除其在全部案件中的挂载"，
    /// 这句话靠的是 case_persons.person_id 的 ON DELETE CASCADE
    /// （schema.rs 的 case_persons 定义）。谁把外键改成 RESTRICT，
    /// 这句话就变成了谎话，而前端只会看到一句 "删除失败"。
    #[test]
    fn delete_person_cascades_case_links() {
        let conn = fixture();
        seed_case(&conn, "c1");
        seed_person(&conn, "p1", "judge", "张法官", None, "2026-01-01");
        conn.execute(
            "INSERT INTO case_persons (id, case_id, person_id, role) VALUES ('l1','c1','p1','主审法官')",
            [],
        )
        .unwrap();

        conn.execute("DELETE FROM persons WHERE id = ?1", params!["p1"])
            .unwrap();

        let left: i64 = conn
            .query_row("SELECT COUNT(*) FROM case_persons", [], |r| r.get(0))
            .unwrap();
        assert_eq!(left, 0, "删除实体必须级联清掉全部挂载，否则列表页的关联案数是空的");
        // 案件本身不受影响
        let cases: i64 = conn.query_row("SELECT COUNT(*) FROM cases", [], |r| r.get(0)).unwrap();
        assert_eq!(cases, 1);
    }
}
