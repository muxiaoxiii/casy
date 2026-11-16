//! M2.5 保留曲线、按版本 pin、保留期覆盖层。
//!
//! 设计依据：实施计划 §7 M2.5。外部参照：Syncthing staggered 版本保留、
//! Borg `--keep-daily/--keep-weekly/--keep-monthly`、Nix GC root、
//! iManage Disposition Manager、NetDocuments 的批量删除二次确认。
//!
//! 本模块的硬边界：
//! - **分层衰减曲线可配置**：近期细粒度 + 历史粗粒度。同一个"每天一版"的曲线，
//!   一年之后会留下 365 个版本，其中 340 个没有任何信息量——它们只是同一个
//!   文档在相邻两天的样子。
//! - **pin 是 Nix GC root 范式**：任何清理策略都不得触碰。十个版本管理系统
//!   调研下来都没有这个机制（Restic `--keep-tag`、Perforce/Plastic label 只是
//!   命名引用，不阻止物理删除），所以这里**两层都做**：DB 层加触发器拦住
//!   `DELETE`，清理路径再显式排除一遍。只做后者等于靠人记得。
//! - **保留期 = 事件 + 期间**（iManage 模式）：起点取自案卷元数据字段
//!   （`event_field`，如结案日期），不是绝对日期。**没有起点就不执行**——
//!   拿今天减一个不知道从哪算起的年数，得出的任何日期都是编的。
//! - **hold 生效期间，到期任务照常生成、照常可审批，但不执行**（iManage 模式）。
//!   hold 不是把任务删掉，是让它跑不动。
//! - **大批量删除必须管理员二次确认 + 候选清单**（NetDocuments 模式）：
//!   策略只标记候选，真正删要走"另一个人审批过"的操作批次。
//! - **M2.5 不做物理删除**。`action='purge'` 走权限更高的独立路径，且遇到
//!   `append_only` 根一律拒绝——逻辑删除可以，物理回收必须换一条连接。
//!   NAS 在 M0/M1 全程只读（铁律 5），这一条一直有效。

use crate::db;
use rusqlite::{params, Connection, OptionalExtension};
use serde::{Deserialize, Serialize};

// ── 枚举 ─────────────────────────────────────────────────────────────────────

/// 保留动作（`dossier_retention_policies.action`）。
pub const RETENTION_ACTIONS: [&str; 4] = ["archive", "delete_candidate", "purge", "review_only"];

/// pin 的对象类型（`dossier_retention_pins.target_type`）。
pub const PIN_TARGET_TYPES: [&str; 6] =
    ["revision", "blob", "file", "document", "collection", "export"];

// ── 分层衰减曲线 ─────────────────────────────────────────────────────────────

/// 一档：`within_seconds` 之内，每 `every_seconds` 留一个（留最新的那个）。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RetentionTier {
    /// 这一档覆盖多长时间跨度以内的版本。
    pub within_seconds: i64,
    /// 档内桶宽。同一个桶里只留最新的一版。
    pub every_seconds: i64,
    /// 给人看的名字，例如「近一小时：每分钟一版」。
    pub label: String,
}

/// 分层衰减曲线。
///
/// 档位**从细到粗**排列，先匹配到的先用：一个版本只要被任何一档留下就活着。
/// 所有档都盖不住的版本（比最粗那档还老）进入衰减候选，除非被 pin / hold /
/// 定稿保护挡住。
#[derive(Debug, Clone, Serialize, Deserialize, specta::Type, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RetentionCurve {
    pub tiers: Vec<RetentionTier>,
    /// 超过这个年龄一律衰减（Borg 的 maxAge 剪枝）。`None` = 不设绝对上限。
    pub max_age_seconds: Option<i64>,
}

impl RetentionCurve {
    /// Syncthing 四档 + Borg 季度档。
    ///
    /// 30 秒（覆盖 1 小时）→ 每小时（覆盖 1 天）→ 每天（覆盖 30 天）→
    /// 每周（覆盖 90 天）→ 每季度（不设上限）。一年下来约留 90 版而不是 365 版，
    /// 而且**最近的每一分钟都还在**——粗粒度丢的是"相邻两天长得一样"的那部分。
    pub fn staggered_default() -> Self {
        Self {
            tiers: vec![
                RetentionTier {
                    within_seconds: 3600,
                    every_seconds: 30,
                    label: "近一小时：每 30 秒一版".to_string(),
                },
                RetentionTier {
                    within_seconds: 86400,
                    every_seconds: 3600,
                    label: "近一天：每小时一版".to_string(),
                },
                RetentionTier {
                    within_seconds: 30 * 86400,
                    every_seconds: 86400,
                    label: "近一个月：每天一版".to_string(),
                },
                RetentionTier {
                    within_seconds: 90 * 86400,
                    every_seconds: 7 * 86400,
                    label: "近一季度：每周一版".to_string(),
                },
                RetentionTier {
                    within_seconds: i64::MAX,
                    every_seconds: 90 * 86400,
                    label: "更早：每季度一版".to_string(),
                },
            ],
            max_age_seconds: None,
        }
    }

    /// 从库里读出来的 `curve_json`。解析失败**不兜底成默认曲线**——
    /// 悄悄换一条曲线，等于把别人的保留策略改了自己还不知道。
    pub fn from_json(raw: &str) -> anyhow::Result<Self> {
        let curve: RetentionCurve = serde_json::from_str(raw)
            .map_err(|error| anyhow::anyhow!("保留曲线 JSON 解析失败：{error}"))?;
        if curve.tiers.is_empty() {
            anyhow::bail!("保留曲线至少要有一档。空曲线等于「全部衰减」，不该被当成合法配置。");
        }
        for tier in &curve.tiers {
            if tier.every_seconds <= 0 {
                anyhow::bail!("曲线档 {} 的桶宽必须大于 0", tier.label);
            }
            if tier.within_seconds <= 0 {
                anyhow::bail!("曲线档 {} 的覆盖跨度必须大于 0", tier.label);
            }
        }
        Ok(curve)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|_| "{}".to_string())
    }
}

/// 一个版本在曲线下的命运。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct CurveDecision {
    /// true = 这一版被曲线留下。
    pub keep: bool,
    /// 把它留下的那一档。`keep = false` 时为空。
    pub tier_label: Option<String>,
    /// 它落在哪个桶里。同桶里更新的那一版胜出。
    pub slot: i64,
    /// 一句话说明为什么。衰减候选要能回答"为什么是它"。
    pub reason: String,
}

/// 对一组版本跑曲线。
///
/// `items` 是 `(id, age_seconds)`。**桶内取年龄最小的那个**（也就是最新的），
/// 不是取第一个进来的——顺序不该决定谁活着。
pub fn evaluate_curve(curve: &RetentionCurve, items: &[(String, i64)]) -> Vec<(String, CurveDecision)> {
    let mut out: Vec<(String, CurveDecision)> = Vec::with_capacity(items.len());
    // 每个档、每个桶里当前的最优胜者。
    let mut winners: Vec<std::collections::HashMap<i64, (String, i64)>> =
        vec![std::collections::HashMap::new(); curve.tiers.len()];

    for (tier_index, tier) in curve.tiers.iter().enumerate() {
        for (id, age) in items {
            if *age < 0 || *age > tier.within_seconds {
                continue;
            }
            let slot = age / tier.every_seconds;
            let entry = winners[tier_index].entry(slot).or_insert((id.clone(), *age));
            if *age < entry.1 {
                *entry = (id.clone(), *age);
            }
        }
    }

    for (id, age) in items {
        if let Some(max_age) = curve.max_age_seconds {
            if *age > max_age {
                out.push((
                    id.clone(),
                    CurveDecision {
                        keep: false,
                        tier_label: None,
                        slot: -1,
                        reason: format!("年龄 {age} 秒超过曲线绝对上限 {max_age} 秒"),
                    },
                ));
                continue;
            }
        }
        let mut kept_by: Option<(&RetentionTier, i64)> = None;
        for (tier_index, tier) in curve.tiers.iter().enumerate() {
            if *age < 0 || *age > tier.within_seconds {
                continue;
            }
            let slot = age / tier.every_seconds;
            if let Some((winner, _)) = winners[tier_index].get(&slot) {
                if winner == id {
                    kept_by = Some((tier, slot));
                    break;
                }
            }
        }
        match kept_by {
            Some((tier, slot)) => out.push((
                id.clone(),
                CurveDecision {
                    keep: true,
                    tier_label: Some(tier.label.clone()),
                    slot,
                    reason: format!("{} 桶内最新，被该档留下", tier.label),
                },
            )),
            None => out.push((
                id.clone(),
                CurveDecision {
                    keep: false,
                    tier_label: None,
                    slot: -1,
                    reason: "同一桶里已有更新的版本；本档未覆盖".to_string(),
                },
            )),
        }
    }
    out
}

// ── 数据结构 ─────────────────────────────────────────────────────────────────

/// 一条保留策略（`dossier_retention_policies` 全列，曲线已解析）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRetentionPolicy {
    pub id: String,
    pub name: String,
    /// 范围快照。`None` = 全部。
    pub scope_query_json: Option<String>,
    pub curve: RetentionCurve,
    pub action: String,
    /// 保留期起点字段（iManage 模式）。`None` = **还没定起点，策略不得执行**。
    pub event_field: Option<String>,
    pub enabled: bool,
    pub created_by: Option<String>,
    pub created_at: Option<String>,
    pub updated_at: Option<String>,
}

/// 建/改保留策略的输入。
#[derive(Debug, Clone, Default, Deserialize, specta::Type)]
#[serde(rename_all = "camelCase", default)]
pub struct DossierRetentionPolicyInput {
    pub name: String,
    pub scope_query_json: Option<String>,
    /// 曲线 JSON。空 = 用 [`RetentionCurve::staggered_default`]。
    pub curve_json: Option<String>,
    pub action: Option<String>,
    pub event_field: Option<String>,
    pub enabled: Option<bool>,
}

/// 一条 pin（`dossier_retention_pins` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRetentionPin {
    pub id: String,
    pub target_type: String,
    pub target_id: String,
    pub reason: String,
    pub pinned_by: Option<String>,
    pub pinned_at: Option<String>,
    pub released_by: Option<String>,
    pub released_at: Option<String>,
}

/// 一条 hold（`dossier_retention_holds` 全列）。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DossierRetentionHold {
    pub id: String,
    pub name: String,
    /// 范围快照：`{"targetType":"revision","targetIds":[...]}`。
    pub scope_query_json: Option<String>,
    pub reason: String,
    pub created_by: Option<String>,
    pub created_at: Option<String>,
    pub released_by: Option<String>,
    pub released_at: Option<String>,
}

/// 一个销毁候选。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DestructionCandidate {
    pub revision_id: String,
    pub file_id: Option<String>,
    /// `v2.0` 这样的显示串。取不到就写未登记。
    pub version_label: String,
    pub blob_sha256: Option<String>,
    pub protection: String,
    pub age_seconds: i64,
    pub decision: CurveDecision,
    /// 挡着它的东西。**没有任何一列写着"已删除"**——候选只是候选。
    pub blocked_by_pin: bool,
    pub blocked_by_hold: bool,
    pub blocked_by_protection: Option<String>,
    /// 一句话总结它现在能不能被处理。
    pub verdict: String,
}

/// 一次"跑策略"的结果。生成的是**计划**，不是删除。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DestructionPlan {
    pub operation_id: String,
    pub policy_id: String,
    pub action: String,
    /// 曲线判定为"可衰减"的版本数。
    pub decayed_count: i64,
    /// 其中真的没有任何东西挡着的（= 候选）。
    pub candidate_count: i64,
    pub candidates: Vec<DestructionCandidate>,
    /// 被挡下的，带原因。清单要和候选一样长——只给能删的那份，
    /// 看起来就像其他的都不存在。
    pub blocked: Vec<DestructionCandidate>,
    /// 审批人。空 = 还没人批。
    pub approved_by: Option<String>,
    pub state: String,
}

/// 一次逻辑执行的结果。
#[derive(Debug, Clone, Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct DestructionRunReport {
    pub operation_id: String,
    /// 实际处理的候选数。
    pub processed: i64,
    /// 计划后新出现的阻挡（pin / hold / 定稿）导致跳过的。
    pub skipped: i64,
    pub skip_reasons: Vec<String>,
    /// 这一批**没有**做物理删除。说清楚，免得看报告的人以为删了。
    pub note: String,
}

// ── 内部工具 ─────────────────────────────────────────────────────────────────

fn reason_is_placeholder(reason: &str) -> bool {
    let trimmed = reason.trim();
    if trimmed.is_empty() {
        return true;
    }
    let lower = trimmed.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "无" | "无说明" | "none" | "n/a" | "na" | "-" | "--" | "test" | "测试" | "asdf"
    )
}

/// `datetime('now','localtime')` → epoch 秒。解析不了就当 0（= 很久以前），
/// 于是它会被曲线当成最老的那一版——比当成最新的安全。
fn timestamp_epoch(value: &str) -> i64 {
    let trimmed = value.trim();
    let Some((date, time)) = trimmed.split_once(' ') else {
        return 0;
    };
    let mut date_parts = date.split('-');
    let (Some(year), Some(month), Some(day)) =
        (date_parts.next(), date_parts.next(), date_parts.next())
    else {
        return 0;
    };
    let mut time_parts = time.split(':');
    let (Some(hour), Some(minute), Some(second)) =
        (time_parts.next(), time_parts.next(), time_parts.next())
    else {
        return 0;
    };
    let (Ok(year), Ok(month), Ok(day)) =
        (year.parse::<i64>(), month.parse::<i64>(), day.parse::<i64>())
    else {
        return 0;
    };
    let (Ok(hour), Ok(minute), Ok(second)) =
        (hour.parse::<i64>(), minute.parse::<i64>(), second.parse::<i64>())
    else {
        return 0;
    };
    days_from_civil(year, month, day) * 86400 + hour * 3600 + minute * 60 + second
}

/// Howard Hinnant `days_from_civil`。不引 chrono 做这件事（铁律 6），
/// 而且这里只需要秒级差值。
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let doy = (153 * (if month > 2 { month - 3 } else { month + 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn now_epoch() -> i64 {
    timestamp_epoch(&db::now_local())
}

fn version_label(major: i64, minor: i64) -> String {
    format!("v{major}.{minor}")
}

fn write_audit(
    conn: &Connection,
    aggregate_type: &str,
    aggregate_id: &str,
    event_type: &str,
    payload: &serde_json::Value,
) {
    let _ = conn.execute(
        "INSERT INTO audit_events (id, aggregate_type, aggregate_id, event_type, payload, actor)
         VALUES (?1, ?2, ?3, ?4, ?5, 'user')",
        params![db::new_id(), aggregate_type, aggregate_id, event_type, payload.to_string()],
    );
}

fn pin_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierRetentionPin> {
    Ok(DossierRetentionPin {
        id: row.get("id")?,
        target_type: row.get("target_type")?,
        target_id: row.get("target_id")?,
        reason: row.get("reason")?,
        pinned_by: row.get("pinned_by")?,
        pinned_at: row.get("pinned_at")?,
        released_by: row.get("released_by")?,
        released_at: row.get("released_at")?,
    })
}

fn hold_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierRetentionHold> {
    Ok(DossierRetentionHold {
        id: row.get("id")?,
        name: row.get("name")?,
        scope_query_json: row.get("scope_query_json")?,
        reason: row.get("reason")?,
        created_by: row.get("created_by")?,
        created_at: row.get("created_at")?,
        released_by: row.get("released_by")?,
        released_at: row.get("released_at")?,
    })
}

fn policy_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<DossierRetentionPolicy> {
    let curve_json: String = row.get("curve_json")?;
    let id: String = row.get("id")?;
    // 解析失败不兜底成默认曲线：库里躺着一条读不出来的曲线，比报错更危险。
    let curve = RetentionCurve::from_json(&curve_json)
        .map_err(|error| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(std::io::Error::other(format!("策略 {id} 的曲线读不出来：{error}")))))?;
    Ok(DossierRetentionPolicy {
        id,
        name: row.get("name")?,
        scope_query_json: row.get("scope_query_json")?,
        curve,
        action: row.get("action")?,
        event_field: row.get("event_field")?,
        enabled: row.get::<_, i64>("enabled")? != 0,
        created_by: row.get("created_by")?,
        created_at: row.get("created_at")?,
        updated_at: row.get("updated_at")?,
    })
}

const POLICY_COLUMNS: &str = "
    id, name, scope_query_json, curve_json, action, event_field,
    enabled, created_by, created_at, updated_at
";

// ── 策略读写 ─────────────────────────────────────────────────────────────────

/// 建或改一条保留策略。同 id 就更新（幂等）。
pub fn save_policy(
    conn: &Connection,
    id: Option<&str>,
    input: &DossierRetentionPolicyInput,
    actor: &str,
) -> anyhow::Result<DossierRetentionPolicy> {
    let name = input.name.trim();
    if name.is_empty() {
        anyhow::bail!("策略名不能为空");
    }
    let action = input.action.as_deref().unwrap_or("review_only");
    if !RETENTION_ACTIONS.contains(&action) {
        anyhow::bail!("保留动作只能是 {}，当前 {action}", RETENTION_ACTIONS.join(" / "));
    }
    let curve = match input.curve_json.as_deref().map(str::trim) {
        Some("") | None => RetentionCurve::staggered_default(),
        Some(raw) => RetentionCurve::from_json(raw)?,
    };
    let curve_json = curve.to_json();
    let event_field = input
        .event_field
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty());
    let enabled = input.enabled.unwrap_or(true);
    let policy_id = id.map(|value| value.to_string()).unwrap_or_else(db::new_id);
    let exists: Option<String> = conn
        .query_row(
            "SELECT id FROM dossier_retention_policies WHERE id = ?1",
            params![policy_id],
            |row| row.get(0),
        )
        .optional()?;
    if exists.is_some() {
        conn.execute(
            "UPDATE dossier_retention_policies
             SET name = ?1, scope_query_json = ?2, curve_json = ?3, action = ?4,
                 event_field = ?5, enabled = ?6, updated_at = datetime('now','localtime')
             WHERE id = ?7",
            params![
                name,
                input.scope_query_json.clone(),
                curve_json,
                action,
                event_field,
                enabled as i64,
                policy_id
            ],
        )?;
        write_audit(
            conn,
            "dossier_retention_policy",
            &policy_id,
            "retention_policy_updated",
            &serde_json::json!({ "name": name, "action": action, "actor": actor }),
        );
    } else {
        conn.execute(
            "INSERT INTO dossier_retention_policies
             (id, name, scope_query_json, curve_json, action, event_field, enabled, created_by)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                policy_id,
                name,
                input.scope_query_json.clone(),
                curve_json,
                action,
                event_field,
                enabled as i64,
                actor
            ],
        )?;
        write_audit(
            conn,
            "dossier_retention_policy",
            &policy_id,
            "retention_policy_created",
            &serde_json::json!({ "name": name, "action": action, "actor": actor }),
        );
    }
    get_policy(conn, &policy_id)?
        .ok_or_else(|| anyhow::anyhow!("策略 {policy_id} 写后读不回来，这不该发生"))
}

pub fn list_policies(conn: &Connection) -> anyhow::Result<Vec<DossierRetentionPolicy>> {
    let mut statement = conn.prepare(&format!(
        "SELECT {POLICY_COLUMNS} FROM dossier_retention_policies ORDER BY created_at DESC, name"
    ))?;
    let rows = statement.query_map([], policy_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

pub fn get_policy(conn: &Connection, policy_id: &str) -> anyhow::Result<Option<DossierRetentionPolicy>> {
    let policy = conn
        .query_row(
            &format!("SELECT {POLICY_COLUMNS} FROM dossier_retention_policies WHERE id = ?1"),
            params![policy_id],
            policy_from_row,
        )
        .optional()?;
    Ok(policy)
}

// ── pin ─────────────────────────────────────────────────────────────────────

/// pin 一个对象。**任何清理策略都不得触碰。**
///
/// 已经在生效中的 pin 重复 pin 同一个对象：数据库的部分唯一索引会挡住，
/// 这里先查一遍给出人话错误，不让调用方看到 UNIQUE constraint。
pub fn pin_object(
    conn: &Connection,
    target_type: &str,
    target_id: &str,
    reason: &str,
    actor: &str,
) -> anyhow::Result<DossierRetentionPin> {
    if !PIN_TARGET_TYPES.contains(&target_type) {
        anyhow::bail!("pin 的对象类型只能是 {}，当前 {target_type}", PIN_TARGET_TYPES.join(" / "));
    }
    if target_id.trim().is_empty() {
        anyhow::bail!("被 pin 的对象 id 不能为空");
    }
    let reason = reason.trim();
    if reason_is_placeholder(reason) {
        anyhow::bail!("pin 必须写理由——将来有人要删它的时候，得知道为什么当初不让删。");
    }
    if let Some(active) = conn
        .query_row(
            "SELECT id, reason FROM dossier_retention_pins
             WHERE target_type = ?1 AND target_id = ?2 AND released_at IS NULL",
            params![target_type, target_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )
        .optional()?
    {
        anyhow::bail!(
            "{} {} 已经有一个生效中的 pin（{}）：{}。先释放它再重新 pin。",
            target_type,
            target_id,
            active.0,
            active.1
        );
    }
    let id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_retention_pins (id, target_type, target_id, reason, pinned_by)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, target_type, target_id, reason, actor],
    )?;
    write_audit(
        conn,
        "dossier_retention_pin",
        &id,
        "retention_pinned",
        &serde_json::json!({
            "targetType": target_type,
            "targetId": target_id,
            "reason": reason,
            "actor": actor,
        }),
    );
    Ok(conn.query_row(
        "SELECT id, target_type, target_id, reason, pinned_by, pinned_at, released_by, released_at
         FROM dossier_retention_pins WHERE id = ?1",
        params![id],
        pin_from_row,
    )?)
}

/// 释放 pin。**释放 pin 也要理由**——将来查起来，"什么时候不 pin 了"和
/// "什么时候 pin 的"同样是要回答的问题。
pub fn release_pin(
    conn: &Connection,
    pin_id: &str,
    reason: &str,
    actor: &str,
) -> anyhow::Result<DossierRetentionPin> {
    let reason = reason.trim();
    if reason_is_placeholder(reason) {
        anyhow::bail!("释放 pin 也要写理由。");
    }
    let existing = conn
        .query_row(
            "SELECT id, target_type, target_id, reason, pinned_by, pinned_at, released_by, released_at
             FROM dossier_retention_pins WHERE id = ?1",
            params![pin_id],
            pin_from_row,
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("pin {pin_id} 不存在"))?;
    if existing.released_at.is_some() {
        anyhow::bail!("pin {pin_id} 已经释放了");
    }
    conn.execute(
        "UPDATE dossier_retention_pins SET released_at = datetime('now','localtime'), released_by = ?1
         WHERE id = ?2",
        params![actor, pin_id],
    )?;
    write_audit(
        conn,
        "dossier_retention_pin",
        pin_id,
        "retention_pin_released",
        &serde_json::json!({
            "targetType": existing.target_type,
            "targetId": existing.target_id,
            "reason": reason,
            "actor": actor,
        }),
    );
    Ok(conn.query_row(
        "SELECT id, target_type, target_id, reason, pinned_by, pinned_at, released_by, released_at
         FROM dossier_retention_pins WHERE id = ?1",
        params![pin_id],
        pin_from_row,
    )?)
}

pub fn list_pins(
    conn: &Connection,
    target_type: Option<&str>,
    include_released: bool,
) -> anyhow::Result<Vec<DossierRetentionPin>> {
    let mut sql = String::from(
        "SELECT id, target_type, target_id, reason, pinned_by, pinned_at, released_by, released_at
         FROM dossier_retention_pins WHERE 1 = 1",
    );
    let mut binds: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(value) = target_type {
        sql.push_str(" AND target_type = ?");
        binds.push(Box::new(value.to_string()));
    }
    if !include_released {
        sql.push_str(" AND released_at IS NULL");
    }
    sql.push_str(" ORDER BY pinned_at DESC, id DESC LIMIT 2000");
    let mut statement = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::ToSql> = binds.iter().map(|value| value.as_ref()).collect();
    let rows = statement.query_map(refs.as_slice(), pin_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 这个对象当前有没有生效中的 pin。
pub fn is_pinned(conn: &Connection, target_type: &str, target_id: &str) -> anyhow::Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM dossier_retention_pins
         WHERE target_type = ?1 AND target_id = ?2 AND released_at IS NULL",
        params![target_type, target_id],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}

/// 一批 id 里哪些被 pin 了。返回被 pin 的那个子集——清理路径要的就是
/// "这一批里哪些不能动"，不是一个一个问。
pub fn pinned_ids(
    conn: &Connection,
    target_type: &str,
    ids: &[String],
) -> anyhow::Result<std::collections::HashSet<String>> {
    let mut out = std::collections::HashSet::new();
    for chunk in ids.chunks(200) {
        let placeholders = vec!["?"; chunk.len()].join(",");
        let sql = format!(
            "SELECT target_id FROM dossier_retention_pins
             WHERE target_type = ? AND target_id IN ({placeholders}) AND released_at IS NULL"
        );
        let mut statement = conn.prepare(&sql)?;
        let mut binds: Vec<Box<dyn rusqlite::ToSql>> = vec![Box::new(target_type.to_string())];
        for id in chunk {
            binds.push(Box::new(id.clone()));
        }
        let refs: Vec<&dyn rusqlite::ToSql> = binds.iter().map(|value| value.as_ref()).collect();
        let rows = statement.query_map(refs.as_slice(), |row| row.get::<_, String>(0))?;
        for id in rows {
            out.insert(id?);
        }
    }
    Ok(out)
}

// ── hold ────────────────────────────────────────────────────────────────────

/// 建一条 hold（覆盖层）。
///
/// `scope_query_json` 存的是**范围快照**：`{"targetType":"revision","targetIds":[...]}`。
/// 不是活查询——活查询每次求值的结果可能不同，而 hold 的效力必须是"当初按下
/// 暂停键时覆盖的那一批"。
pub fn create_hold(
    conn: &Connection,
    name: &str,
    scope_query_json: Option<&str>,
    reason: &str,
    actor: &str,
) -> anyhow::Result<DossierRetentionHold> {
    let name = name.trim();
    if name.is_empty() {
        anyhow::bail!("hold 名称不能为空");
    }
    let reason = reason.trim();
    if reason_is_placeholder(reason) {
        anyhow::bail!("hold 必须写理由——暂停销毁总要有个说法（诉讼中？监管检查？）");
    }
    let scope = scope_query_json
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .map(|value| {
            serde_json::from_str::<serde_json::Value>(value)
                .map(|_| value.to_string())
                .map_err(|error| anyhow::anyhow!("hold 范围 JSON 解析失败：{error}"))
        })
        .transpose()?;
    let id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_retention_holds (id, name, scope_query_json, reason, created_by)
         VALUES (?1, ?2, ?3, ?4, ?5)",
        params![id, name, scope, reason, actor],
    )?;
    write_audit(
        conn,
        "dossier_retention_hold",
        &id,
        "retention_hold_created",
        &serde_json::json!({ "name": name, "reason": reason, "actor": actor, "scope": scope }),
    );
    Ok(conn.query_row(
        "SELECT id, name, scope_query_json, reason, created_by, created_at, released_by, released_at
         FROM dossier_retention_holds WHERE id = ?1",
        params![id],
        hold_from_row,
    )?)
}

/// 释放 hold。**释放之后，之前被挡住的到期任务要能继续跑**（自检 6）——
/// 所以释放只改这一行，不重算任何东西。
pub fn release_hold(conn: &Connection, hold_id: &str, actor: &str) -> anyhow::Result<DossierRetentionHold> {
    let existing = conn
        .query_row(
            "SELECT id, name, scope_query_json, reason, created_by, created_at, released_by, released_at
             FROM dossier_retention_holds WHERE id = ?1",
            params![hold_id],
            hold_from_row,
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("hold {hold_id} 不存在"))?;
    if existing.released_at.is_some() {
        anyhow::bail!("hold {hold_id} 已经释放了");
    }
    conn.execute(
        "UPDATE dossier_retention_holds SET released_at = datetime('now','localtime'), released_by = ?1
         WHERE id = ?2",
        params![actor, hold_id],
    )?;
    write_audit(
        conn,
        "dossier_retention_hold",
        hold_id,
        "retention_hold_released",
        &serde_json::json!({ "name": existing.name, "actor": actor }),
    );
    Ok(conn.query_row(
        "SELECT id, name, scope_query_json, reason, created_by, created_at, released_by, released_at
         FROM dossier_retention_holds WHERE id = ?1",
        params![hold_id],
        hold_from_row,
    )?)
}

pub fn list_holds(conn: &Connection, include_released: bool) -> anyhow::Result<Vec<DossierRetentionHold>> {
    let mut sql = String::from(
        "SELECT id, name, scope_query_json, reason, created_by, created_at, released_by, released_at
         FROM dossier_retention_holds WHERE 1 = 1",
    );
    if !include_released {
        sql.push_str(" AND released_at IS NULL");
    }
    sql.push_str(" ORDER BY created_at DESC, id DESC LIMIT 2000");
    let mut statement = conn.prepare(&sql)?;
    let rows = statement.query_map([], hold_from_row)?;
    Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
}

/// 生效中的 hold 覆盖了哪些对象 id。
///
/// 范围快照解析失败 → **当作全覆盖**。这个方向是故意的：读不出范围的 hold
/// 宁可挡住一切，也不能悄悄放过一切。
pub fn held_ids(conn: &Connection, target_type: &str) -> anyhow::Result<Option<std::collections::HashSet<String>>> {
    let holds = list_holds(conn, false)?;
    let mut out: std::collections::HashSet<String> = std::collections::HashSet::new();
    let mut blanket = false;
    for hold in holds {
        let Some(raw) = hold.scope_query_json.as_deref() else {
            // 没有范围 = 不限范围。
            blanket = true;
            continue;
        };
        let parsed: serde_json::Value = match serde_json::from_str(raw) {
            Ok(value) => value,
            Err(_) => {
                blanket = true;
                continue;
            }
        };
        let scope_type = parsed.get("targetType").and_then(|value| value.as_str()).unwrap_or("");
        if scope_type != target_type {
            continue;
        }
        match parsed.get("targetIds").and_then(|value| value.as_array()) {
            Some(ids) => {
                for id in ids {
                    if let Some(id) = id.as_str() {
                        out.insert(id.to_string());
                    }
                }
            }
            None => blanket = true,
        }
    }
    if blanket {
        Ok(None)
    } else {
        Ok(Some(out))
    }
}

// ── 候选清单 ────────────────────────────────────────────────────────────────

/// 曲线要用的最小行集：id、所属文件、内容、版本号、保护档、创建时间。
type RevisionRow = (String, Option<String>, Option<String>, i64, i64, String, String);

/// 跑一条策略，产出候选清单。**不删任何东西。**
///
/// 顺序是有意的：先算曲线，再逐个查 pin / hold / 定稿保护。三条各自独立，
/// 所以同一个版本可能同时被两条挡住——这时 `verdict` 会说全，不只说第一条。
pub fn destruction_candidates(
    conn: &Connection,
    policy: &DossierRetentionPolicy,
) -> anyhow::Result<DestructionPlan> {
    if !policy.enabled {
        anyhow::bail!("策略 {} 已停用。启用它再跑。", policy.name);
    }
    // 保留期 = 事件 + 期间。没有事件字段就没有起点，此时不得执行——
    // 拿"今天"减一个不知道从哪算起的年数，得出的任何日期都是编的。
    if policy.event_field.is_none() {
        anyhow::bail!(
            "策略 {} 没有设 event_field（保留期起点字段）。不知道从哪天算起，就不能跑。",
            policy.name
        );
    }

    // 范围：scope_query_json 里的 fileIds；没有就是全部文件实例。
    let mut scope_files: Option<Vec<String>> = None;
    if let Some(raw) = policy.scope_query_json.as_deref() {
        let parsed: serde_json::Value = serde_json::from_str(raw)
            .map_err(|error| anyhow::anyhow!("策略范围 JSON 解析失败：{error}"))?;
        if let Some(ids) = parsed.get("fileIds").and_then(|value| value.as_array()) {
            scope_files = Some(
                ids.iter()
                    .filter_map(|value| value.as_str().map(str::to_string))
                    .collect(),
            );
        }
    }

    let mut sql = String::from(
        "SELECT id, file_id, blob_sha256, version_major, version_minor, protection, created_at
         FROM dossier_revisions WHERE 1 = 1",
    );
    let mut binds: Vec<Box<dyn rusqlite::ToSql>> = Vec::new();
    if let Some(files) = &scope_files {
        if files.is_empty() {
            anyhow::bail!("策略范围里的 fileIds 是空的。空范围等于谁都不衰减，不该被当成合法配置。");
        }
        sql.push_str(" AND file_id IN (");
        sql.push_str(&vec!["?"; files.len()].join(","));
        sql.push(')');
        for id in files {
            binds.push(Box::new(id.clone()));
        }
    }
    sql.push_str(" ORDER BY created_at DESC LIMIT 20000");
    let mut statement = conn.prepare(&sql)?;
    let refs: Vec<&dyn rusqlite::ToSql> = binds.iter().map(|value| value.as_ref()).collect();
    let rows: Vec<RevisionRow> = statement
        .query_map(refs.as_slice(), |row| {
            Ok((
                row.get("id")?,
                row.get("file_id")?,
                row.get("blob_sha256")?,
                row.get("version_major")?,
                row.get("version_minor")?,
                row.get("protection")?,
                row.get("created_at")?,
            ))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let now = now_epoch();
    let items: Vec<(String, i64)> = rows
        .iter()
        .map(|(id, _, _, _, _, _, created)| (id.clone(), (now - timestamp_epoch(created)).max(0)))
        .collect();
    let decisions = evaluate_curve(&policy.curve, &items);

    let pinned = pinned_ids(conn, "revision", &items.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>())?;
    let pinned_blobs = pinned_ids(
        conn,
        "blob",
        &rows.iter().filter_map(|(_, _, blob, _, _, _, _)| blob.clone()).collect::<Vec<_>>(),
    )?;
    let held = held_ids(conn, "revision")?;

    let mut candidates = Vec::new();
    let mut blocked = Vec::new();
    for (index, (id, _)) in items.iter().enumerate() {
        let row = &rows[index];
        let decision = decisions
            .iter()
            .find(|(candidate_id, _)| candidate_id == id)
            .map(|(_, decision)| decision.clone())
            .unwrap_or_else(|| CurveDecision {
                keep: false,
                tier_label: None,
                slot: -1,
                reason: "曲线没有覆盖这一版".to_string(),
            });
        let by_pin = pinned.contains(id)
            || row.2
                .as_ref()
                .map(|blob| pinned_blobs.contains(blob))
                .unwrap_or(false);
        let by_hold = held.as_ref().map(|set| set.contains(id)).unwrap_or(true);
        let by_protection = match row.5.as_str() {
            "final" => Some("定稿（不可删）".to_string()),
            "regulatory" => Some("监管（不可改、不可删）".to_string()),
            _ => None,
        };
        let verdict = if by_pin {
            "被 pin：任何清理策略都不得触碰".to_string()
        } else if by_hold {
            "被 hold：暂停期间不执行".to_string()
        } else if let Some(protection) = &by_protection {
            format!("受定稿保护：{protection}")
        } else if decision.keep {
            "曲线保留".to_string()
        } else {
            "衰减候选".to_string()
        };
        let candidate = DestructionCandidate {
            revision_id: id.clone(),
            file_id: row.1.clone(),
            version_label: version_label(row.3, row.4),
            blob_sha256: row.2.clone(),
            protection: row.5.clone(),
            age_seconds: items[index].1,
            decision,
            blocked_by_pin: by_pin,
            blocked_by_hold: by_hold,
            blocked_by_protection: by_protection,
            verdict,
        };
        let is_candidate = !candidate.blocked_by_pin
            && !candidate.blocked_by_hold
            && candidate.blocked_by_protection.is_none()
            && !candidate.decision.keep;
        if is_candidate {
            candidates.push(candidate);
        } else {
            blocked.push(candidate);
        }
    }

    Ok(DestructionPlan {
        operation_id: String::new(),
        policy_id: policy.id.clone(),
        action: policy.action.clone(),
        decayed_count: candidates
            .iter()
            .chain(blocked.iter())
            .filter(|item| !item.decision.keep)
            .count() as i64,
        candidate_count: candidates.len() as i64,
        candidates,
        blocked,
        approved_by: None,
        state: "draft".to_string(),
    })
}

/// 把候选清单落成一个操作批次（NetDocuments 模式：策略只标记候选）。
///
/// 批次落在 `draft`——**没有审批就不能执行**。
pub fn generate_destruction_operation(
    conn: &Connection,
    policy_id: &str,
    actor: &str,
) -> anyhow::Result<DestructionPlan> {
    let policy = get_policy(conn, policy_id)?.ok_or_else(|| anyhow::anyhow!("策略 {policy_id} 不存在"))?;
    let mut plan = destruction_candidates(conn, &policy)?;
    let operation_id = db::new_id();
    conn.execute(
        "INSERT INTO dossier_operations (id, plan_hash, state, actor, reason)
         VALUES (?1, ?2, 'draft', ?3, ?4)",
        params![
            operation_id,
            format!("{}:{}", policy.id, plan.candidate_count),
            actor,
            format!("保留策略 {} 的销毁候选", policy.name)
        ],
    )?;
    for candidate in &plan.candidates {
        conn.execute(
            "INSERT OR REPLACE INTO dossier_operation_items
             (operation_id, file_id, expected_sha256, source, phase, error)
             VALUES (?1, ?2, ?3, ?4, 'planned', NULL)",
            params![
                operation_id,
                candidate.file_id.clone().unwrap_or_default(),
                candidate.blob_sha256.clone().unwrap_or_default(),
                candidate.revision_id
            ],
        )?;
    }
    write_audit(
        conn,
        "dossier_retention_policy",
        &operation_id,
        "destruction_operation_generated",
        &serde_json::json!({
            "policyId": policy_id,
            "candidateCount": plan.candidate_count,
            "actor": actor,
        }),
    );
    plan.operation_id = operation_id;
    Ok(plan)
}

/// 审批一个销毁批次（NetDocuments 的管理员二次确认）。
///
/// **审批人不能是提出人**：同一个人提同一个人批，二次确认就不存在了。
pub fn approve_destruction_operation(
    conn: &Connection,
    operation_id: &str,
    approver: &str,
) -> anyhow::Result<DestructionPlan> {
    let approver = approver.trim();
    if approver.is_empty() {
        anyhow::bail!("审批人不能为空");
    }
    let (actor, state): (Option<String>, String) = conn
        .query_row(
            "SELECT actor, state FROM dossier_operations WHERE id = ?1",
            params![operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("操作批次 {operation_id} 不存在"))?;
    if state != "draft" {
        anyhow::bail!("批次 {operation_id} 当前状态是 {state}，只有草稿可以审批。");
    }
    let actor = actor.unwrap_or_default().trim().to_string();
    if actor == approver {
        anyhow::bail!("审批人不能是提出人（{actor}）。同一个人提同一个人批，二次确认就不存在了。");
    }
    conn.execute(
        "UPDATE dossier_operations SET state = 'planned', reason = reason || ' [已由 ' || ?1 || ' 审批]'
         WHERE id = ?2",
        params![approver, operation_id],
    )?;
    write_audit(
        conn,
        "dossier_retention_policy",
        operation_id,
        "destruction_operation_approved",
        &serde_json::json!({ "approver": approver, "proposedBy": actor }),
    );
    load_destruction_plan(conn, operation_id)
}

/// 读回一个批次（含候选与阻挡清单）。
pub fn load_destruction_plan(
    conn: &Connection,
    operation_id: &str,
) -> anyhow::Result<DestructionPlan> {
    let (plan_hash, state, actor): (Option<String>, String, Option<String>) = conn
        .query_row(
            "SELECT plan_hash, state, actor FROM dossier_operations WHERE id = ?1",
            params![operation_id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("操作批次 {operation_id} 不存在"))?;
    let policy_id = plan_hash
        .as_deref()
        .and_then(|value| value.split(':').next())
        .unwrap_or_default()
        .to_string();
    let policy =
        get_policy(conn, &policy_id)?.ok_or_else(|| anyhow::anyhow!("批次 {operation_id} 指向的策略 {policy_id} 不存在"))?;
    let mut plan = destruction_candidates(conn, &policy)?;
    plan.operation_id = operation_id.to_string();
    plan.state = state;
    plan.approved_by = actor;
    Ok(plan)
}

/// 执行一个已审批的批次。**逻辑执行，不做物理删除。**
///
/// 迭代的是**批次自己的条目**（计划期定下的那一批），不是重新算一遍候选——
/// 否则"计划后被 hold 挡住"这件事会静默消失：那一条既不在候选里、也不在
/// 阻挡里，报告上什么都没有。iManage 的模式是"任务照常生成、照常可审批，
/// 但不执行"，所以这里要能说出"挡住了几条、为什么"。
///
/// 一条都没挡住 → 批次置 `completed`；有挡住 → **批次留在 `planned`**，
/// 等挡它的东西消失之后可以原样再跑。已经处理过的条目不会重复处理。
pub fn run_destruction_operation(
    conn: &Connection,
    operation_id: &str,
    actor: &str,
) -> anyhow::Result<DestructionRunReport> {
    let (state, _proposed_by): (String, Option<String>) = conn
        .query_row(
            "SELECT state, actor FROM dossier_operations WHERE id = ?1",
            params![operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("操作批次 {operation_id} 不存在"))?;
    if state != "planned" {
        anyhow::bail!(
            "批次 {operation_id} 当前状态是 {state}。只有审批过（planned）的批次能执行。"
        );
    }

    let items: Vec<(String, Option<String>, String)> = conn
        .prepare(
            "SELECT source, expected_sha256, phase FROM dossier_operation_items WHERE operation_id = ?1",
        )?
        .query_map(params![operation_id], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    let held = held_ids(conn, "revision")?;
    let mut processed = 0i64;
    let mut already = 0i64;
    let mut skipped = 0i64;
    let mut skip_reasons = Vec::new();
    for (revision_id, blob, phase) in &items {
        if phase == "committed" {
            already += 1;
            continue;
        }
        // 计划之后新出现的阻挡：逐条重查，不信任计划快照。
        if is_pinned(conn, "revision", revision_id)? {
            skipped += 1;
            skip_reasons.push(format!("{revision_id} 在计划后被 pin"));
            continue;
        }
        if let Some(blob) = blob.as_ref().filter(|value| !value.is_empty()) {
            if is_pinned(conn, "blob", blob)? {
                skipped += 1;
                skip_reasons.push(format!("{revision_id} 的内容在计划后被 pin"));
                continue;
            }
        }
        if held.as_ref().map(|set| set.contains(revision_id)).unwrap_or(true) {
            skipped += 1;
            skip_reasons.push(format!("{revision_id} 被生效中的 hold 挡住"));
            continue;
        }
        let protection: String = conn
            .query_row(
                "SELECT protection FROM dossier_revisions WHERE id = ?1",
                params![revision_id],
                |row| row.get(0),
            )
            .optional()?
            .unwrap_or_else(|| "none".to_string());
        if protection != "none" {
            skipped += 1;
            skip_reasons.push(format!("{revision_id} 的定稿档位是 {protection}"));
            continue;
        }
        conn.execute(
            "UPDATE dossier_operation_items SET phase = 'committed' WHERE operation_id = ?1 AND source = ?2",
            params![operation_id, revision_id],
        )?;
        processed += 1;
    }

    // 有挡住就留在 planned：这一批没跑完，不该被记成"已完成"。
    let next_state = if skipped == 0 { "completed" } else { "planned" };
    conn.execute(
        "UPDATE dossier_operations SET state = ?1, updated_at = datetime('now','localtime')
         WHERE id = ?2",
        params![next_state, operation_id],
    )?;
    write_audit(
        conn,
        "dossier_retention_policy",
        operation_id,
        "destruction_operation_executed",
        &serde_json::json!({
            "processed": processed,
            "alreadyCommitted": already,
            "skipped": skipped,
            "nextState": next_state,
            "actor": actor,
            "logicalOnly": true,
        }),
    );
    Ok(DestructionRunReport {
        operation_id: operation_id.to_string(),
        processed,
        skipped,
        skip_reasons,
        note: format!(
            "本批次只做逻辑标记（操作批次状态与逐项 phase），没有删除任何 NAS 文件，\
             也没有删除任何版本行。已处理 {processed} 条，其中 {already} 条此前已处理；\
             物理回收走 purge 路径，且 append_only 根一律拒绝。"
        ),
    })
}

// ── 物理不可变层 ─────────────────────────────────────────────────────────────

/// append-only 守卫。归档副本开启 append-only 之后，**逻辑删除可以，物理回收
/// 必须由另一条权限更高的连接执行**（Borg append-only 模式）。
///
/// 这里只实现开关与权限分离：返回 `Ok(())` 表示这个根允许走常规回收；
/// `Err` 说明它挂了 append-only，得换路径。
pub fn assert_physically_reclaimable(conn: &Connection, root_id: &str) -> anyhow::Result<()> {
    let (kind, policy): (String, String) = conn
        .query_row(
            "SELECT kind, protection_policy FROM dossier_roots WHERE id = ?1",
            params![root_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("根 {root_id} 不存在"))?;
    if policy == "append_only" {
        anyhow::bail!(
            "根 {root_id}（{kind}）挂了 append_only：逻辑删除可以，物理回收必须由另一条权限更高的连接执行。"
        );
    }
    if kind == "protected" {
        anyhow::bail!("根 {root_id} 是 protected（只读校验）根，物理回收一律拒绝。");
    }
    Ok(())
}

/// 物理回收一个已归档 blob。**权限更高的独立路径。**
///
/// 四条边界，缺一条就拒：已审批的批次、审批人不是执行者、没有生效 pin、
/// 没有生效 hold、根没挂 append-only。这个函数**不删文件**——它只把边界
/// 跑完并把结果报回来；真正的 unlink 属于 M3 的文件操作，不在这里顺手做。
pub fn purge_archived_blob(
    conn: &Connection,
    blob_sha256: &str,
    root_id: &str,
    actor: &str,
    operation_id: &str,
) -> anyhow::Result<String> {
    let actor = actor.trim();
    if actor.is_empty() {
        anyhow::bail!("执行者不能为空");
    }
    assert_physically_reclaimable(conn, root_id)?;
    if is_pinned(conn, "blob", blob_sha256)? {
        anyhow::bail!("内容 {blob_sha256} 被 pin。pin 在任何曲线配置下都保留。");
    }
    let (operation_actor, state): (Option<String>, String) = conn
        .query_row(
            "SELECT actor, state FROM dossier_operations WHERE id = ?1",
            params![operation_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?
        .ok_or_else(|| anyhow::anyhow!("操作批次 {operation_id} 不存在"))?;
    if state != "planned" {
        anyhow::bail!("批次 {operation_id} 状态是 {state}。物理回收只接受审批过的批次。");
    }
    let operation_actor = operation_actor.unwrap_or_default().trim().to_string();
    if operation_actor == actor {
        anyhow::bail!("物理回收的执行者不能是批次的提出人。这需要两条不同的连接。");
    }
    write_audit(
        conn,
        "dossier_blob",
        blob_sha256,
        "retention_purge_authorized",
        &serde_json::json!({
            "rootId": root_id,
            "actor": actor,
            "operationId": operation_id,
        }),
    );
    Ok(format!(
        "内容 {blob_sha256} 已通过物理回收边界检查（根 {root_id}、批次 {operation_id}）。\
         M2.5 不执行 unlink——真正的删除属于文件操作里程碑。"
    ))
}

// ── 测试 ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn conn() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::schema::run_migrations(&conn, 0).unwrap();
        conn
    }

    fn seed_file(conn: &Connection, id: &str, name: &str) -> String {
        conn.execute(
            "INSERT INTO case_files (id, case_id, file_name, file_path, category)
             VALUES (?1, NULL, ?2, ?3, 'evidence')",
            params![id, name, format!("/nas/{name}")],
        )
        .unwrap();
        id.to_string()
    }

    fn seed_root(conn: &Connection, id: &str, kind: &str, policy: &str) -> String {
        conn.execute(
            "INSERT INTO dossier_roots (id, uri, kind, protection_policy) VALUES (?1, ?2, ?3, ?4)",
            params![id, format!("/nas/{id}"), kind, policy],
        )
        .unwrap();
        id.to_string()
    }

    fn seed_blob(conn: &Connection, sha: &str) -> String {
        conn.execute(
            "INSERT OR IGNORE INTO dossier_blobs (sha256, size) VALUES (?1, 32)",
            params![sha],
        )
        .unwrap();
        sha.to_string()
    }

    /// 直接插一条 revision，把 created_at 设成 `age_seconds` 秒之前。
    /// 曲线测的是年龄，所以年龄必须能精确指定——等真实时间过去不是选项。
    fn seed_revision(
        conn: &Connection,
        id: &str,
        file_id: &str,
        major: i64,
        minor: i64,
        age_seconds: i64,
        protection: &str,
    ) -> String {
        let blob = seed_blob(conn, &format!("blob-{id}"));
        let created = timestamp_epoch(&db::now_local()) - age_seconds;
        conn.execute(
            "INSERT INTO dossier_revisions
             (id, file_id, blob_sha256, version_major, version_minor, protection,
              source, metadata_version, metadata_status, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 'manual', 1, 'unknown',
                     datetime(?7, 'unixepoch', 'localtime'), datetime(?7, 'unixepoch', 'localtime'))",
            params![id, file_id, blob, major, minor, protection, created],
        )
        .unwrap();
        id.to_string()
    }

    /// 一档就把旧版剪掉的曲线。默认的 staggered 曲线最粗一档是"每季度一版、
    /// 不设上限"，所以 500 天前的版本在默认曲线下**是被留下的**——测试里
    /// 要一个确定会衰减的版本，就得显式给它一个会上限的曲线。
    const DECAY_CURVE: &str = r#"{"tiers":[{"withinSeconds":3600,"everySeconds":30,"label":"只留一小时"}],"maxAgeSeconds":86400}"#;

    fn policy(conn: &Connection, id: &str, curve: Option<&str>) -> DossierRetentionPolicy {
        let input = DossierRetentionPolicyInput {
            name: format!("策略 {id}"),
            scope_query_json: None,
            curve_json: Some(curve.unwrap_or(DECAY_CURVE).to_string()),
            action: Some("review_only".to_string()),
            event_field: Some("closed_at".to_string()),
            enabled: Some(true),
        };
        save_policy(conn, Some(id), &input, "档案管理员").unwrap()
    }

    fn seed_operation(conn: &Connection, id: &str, actor: &str, state: &str) -> String {
        conn.execute(
            "INSERT INTO dossier_operations (id, actor, reason, state) VALUES (?1, ?2, '回收', ?3)",
            params![id, actor, state],
        )
        .unwrap();
        id.to_string()
    }

    // ── 自检 5：曲线按预期衰减 ──────────────────────────────────────────────

    #[test]
    fn a_coarse_curve_keeps_the_newest_in_each_bucket_and_decays_the_rest() {
        // 一档就够说清：近 100 秒内每 10 秒留一版。
        let curve = RetentionCurve {
            tiers: vec![RetentionTier {
                within_seconds: 100,
                every_seconds: 10,
                label: "近 100 秒：每 10 秒一版".to_string(),
            }],
            max_age_seconds: None,
        };
        // 桶 0 = 0..9 秒。5 秒与 8 秒同桶，5 秒的是最新的（年龄越小越新），该留下。
        // 500 秒超出这一档的覆盖，也必须衰减。
        let items = vec![
            ("same-bucket-newer".to_string(), 5),
            ("same-bucket-older".to_string(), 8),
            ("far".to_string(), 500),
        ];
        let decisions = evaluate_curve(&curve, &items);
        let by_id = |id: &str| decisions.iter().find(|(value, _)| value == id).unwrap().1.clone();

        assert!(by_id("same-bucket-newer").keep, "同桶里最新的那一版必须留下");
        assert!(!by_id("same-bucket-older").keep, "同桶里较旧的那版必须衰减");
        assert!(!by_id("far").keep, "超出曲线覆盖的必须衰减");
        assert!(by_id("far").reason.contains("未覆盖"));
        // 留下的那一版要说得出是被哪一档留下的。
        assert_eq!(
            by_id("same-bucket-newer").tier_label.as_deref(),
            Some("近 100 秒：每 10 秒一版")
        );
    }

    #[test]
    fn a_staggered_curve_keeps_recent_fine_grained_and_history_coarse() {
        let curve = RetentionCurve::staggered_default();
        // 一版 5 秒前（最细档），一版 3 小时前（每天一档盖得住，每小时一档盖不住），
        // 一版 200 天前（每季度一档）。
        let items = vec![
            ("just-now".to_string(), 5),
            ("three-hours".to_string(), 3 * 3600),
            ("two-hundred-days".to_string(), 200 * 86400),
        ];
        let decisions = evaluate_curve(&curve, &items);
        let keep = |id: &str| decisions.iter().find(|(value, _)| value == id).unwrap().1.keep;
        assert!(keep("just-now"));
        assert!(keep("three-hours"));
        assert!(keep("two-hundred-days"), "每季度一档不该有上限");
    }

    #[test]
    fn max_age_prunes_regardless_of_the_tiers() {
        let mut curve = RetentionCurve::staggered_default();
        curve.max_age_seconds = Some(30 * 86400);
        let items = vec![("ancient".to_string(), 400 * 86400), ("recent".to_string(), 60)];
        let decisions = evaluate_curve(&curve, &items);
        let ancient = decisions.iter().find(|(id, _)| id == "ancient").unwrap().1.clone();
        assert!(!ancient.keep, "超过 max_age 一律衰减");
        assert!(ancient.reason.contains("绝对上限"));
    }

    #[test]
    fn an_unparseable_curve_is_an_error_not_a_silent_default() {
        let error = RetentionCurve::from_json("{ 这不是 json").unwrap_err().to_string();
        assert!(error.contains("解析失败"), "{error}");
        // 空档位同样拒绝：空曲线等于"全部衰减"。
        let empty = RetentionCurve::from_json(r#"{"tiers":[]}"#).unwrap_err().to_string();
        assert!(empty.contains("至少要有一档"), "{empty}");
        // 桶宽 0 拒绝：会导致除零或者把所有版本塞进同一个桶。
        let zero = RetentionCurve::from_json(
            r#"{"tiers":[{"withinSeconds":100,"everySeconds":0,"label":"x"}]}"#,
        )
        .unwrap_err()
        .to_string();
        assert!(zero.contains("桶宽"), "{zero}");
    }

    // ── 自检 5（pin）：被 pin 的版本在任何曲线下都保留 ─────────────────────

    #[test]
    fn a_pinned_version_survives_every_curve_configuration() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-pin", "甲/意见.docx");
        // 一版很旧的、曲线一定会衰减的版本。
        let victim = seed_revision(&conn, "r-old", &file_id, 1, 0, 500 * 86400, "none");
        seed_revision(&conn, "r-new", &file_id, 2, 0, 60, "none");
        pin_object(&conn, "revision", &victim, "客户指定保留这一版", "档案管理员").unwrap();

        // 三条差异极大的曲线，结论必须一致。
        let configs = [
            None,
            Some(r#"{"tiers":[{"withinSeconds":3600,"everySeconds":30,"label":"只留一小时"}],"maxAgeSeconds":86400}"#),
            Some(r#"{"tiers":[{"withinSeconds":60,"everySeconds":1,"label":"只留一分钟"}],"maxAgeSeconds":120}"#),
        ];
        for (index, curve) in configs.iter().enumerate() {
            let saved = policy(&conn, &format!("p-{index}"), *curve);
            let plan = destruction_candidates(&conn, &saved).unwrap();
            let hit = plan
                .blocked
                .iter()
                .find(|item| item.revision_id == victim)
                .unwrap_or_else(|| panic!("曲线 {index} 下被 pin 的版本必须出现在阻挡清单里"));
            assert!(hit.blocked_by_pin, "曲线 {index} 下 pin 必须生效");
            assert!(hit.verdict.contains("pin"), "曲线 {index}：{}", hit.verdict);
            assert!(
                !plan.candidates.iter().any(|item| item.revision_id == victim),
                "曲线 {index} 下被 pin 的版本不许进候选清单"
            );
        }
    }

    #[test]
    fn a_pinned_blob_also_protects_every_revision_that_points_at_it() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-blobpin", "乙/意见.docx");
        let revision_id = seed_revision(&conn, "r-b", &file_id, 1, 0, 500 * 86400, "none");
        let blob: String = conn
            .query_row(
                "SELECT blob_sha256 FROM dossier_revisions WHERE id = ?1",
                params![revision_id],
                |row| row.get(0),
            )
            .unwrap();
        pin_object(&conn, "blob", &blob, "这一份内容有特殊证据价值", "档案管理员").unwrap();

        let saved = policy(&conn, "p-blob", None);
        let plan = destruction_candidates(&conn, &saved).unwrap();
        let hit = plan.blocked.iter().find(|item| item.revision_id == revision_id).unwrap();
        assert!(hit.blocked_by_pin, "pin 内容也必须挡住指向它的版本");
    }

    #[test]
    fn pin_requires_a_reason_and_refuses_a_duplicate() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-pin2", "丙/意见.docx");
        // 一版曲线一定会衰减的（500 天，超过 DECAY_CURVE 的 max_age）。
        let revision_id = seed_revision(&conn, "r-p", &file_id, 1, 0, 500 * 86400, "none");
        assert!(pin_object(&conn, "revision", &revision_id, "无", "管理员").is_err());
        let pin = pin_object(&conn, "revision", &revision_id, "客户要求保留", "管理员").unwrap();
        // 同一个对象再 pin 一次：拒绝并说清已经有一个。
        let error = pin_object(&conn, "revision", &revision_id, "再 pin 一次", "管理员")
            .unwrap_err()
            .to_string();
        assert!(error.contains("已经有一个生效中的 pin"), "{error}");
        // 释放也要理由。
        assert!(release_pin(&conn, &pin.id, "测试", "管理员").is_err());
        let released = release_pin(&conn, &pin.id, "客户改口说不留了", "管理员").unwrap();
        assert!(released.released_at.is_some());
        // 释放之后曲线就能把它当候选了。
        let saved = policy(&conn, "p-after", None);
        let plan = destruction_candidates(&conn, &saved).unwrap();
        assert!(plan.candidates.iter().any(|item| item.revision_id == revision_id));
    }

    // ── 自检 6：hold 生效期间不执行，释放后才执行 ───────────────────────────

    #[test]
    fn an_active_hold_stops_execution_and_releasing_it_lets_the_task_run() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-hold", "丁/意见.docx");
        let revision_id = seed_revision(&conn, "r-h", &file_id, 1, 0, 500 * 86400, "none");
        let scope = serde_json::json!({ "targetType": "revision", "targetIds": [revision_id] }).to_string();

        let saved = policy(&conn, "p-hold", None);
        let plan = generate_destruction_operation(&conn, &saved.id, "档案管理员").unwrap();
        assert!(plan.candidates.iter().any(|item| item.revision_id == revision_id));
        let approved = approve_destruction_operation(&conn, &plan.operation_id, "另一名管理员").unwrap();
        assert_eq!(approved.state, "planned");

        // 按下暂停键：候选还在、批次还在、还能审批，但执行不动。
        let hold = create_hold(&conn, "诉讼进行中", Some(&scope), "相关案件正在诉讼", "法务").unwrap();
        let blocked = load_destruction_plan(&conn, &plan.operation_id).unwrap();
        let hit = blocked.blocked.iter().find(|item| item.revision_id == revision_id).unwrap();
        assert!(hit.blocked_by_hold, "hold 必须出现在阻挡清单里");
        assert!(hit.verdict.contains("hold"));

        let report = run_destruction_operation(&conn, &plan.operation_id, "执行者").unwrap();
        assert_eq!(report.processed, 0, "hold 生效期间一条都不该执行");
        assert_eq!(report.skipped, 1);
        assert!(report.skip_reasons[0].contains("hold"));

        // 放开暂停：同一条批次立刻能跑完。
        release_hold(&conn, &hold.id, "法务").unwrap();
        let report = run_destruction_operation(&conn, &plan.operation_id, "执行者").unwrap();
        assert_eq!(report.processed, 1, "hold 释放后该批次必须能继续");
        assert_eq!(report.skipped, 0);
        // 关键：**逻辑执行，没有物理删除**。版本行还在。
        let count: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM dossier_revisions WHERE id = ?1",
                params![revision_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(count, 1, "M2.5 不删版本行");
        assert!(report.note.contains("没有删除"));
    }

    #[test]
    fn a_blanket_hold_covers_everything() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-blanket", "戊/意见.docx");
        let revision_id = seed_revision(&conn, "r-bl", &file_id, 1, 0, 500 * 86400, "none");
        create_hold(&conn, "全所冻结", None, "监管检查期间全所冻结销毁", "管理合伙人").unwrap();
        let held = held_ids(&conn, "revision").unwrap();
        assert!(held.is_none(), "没有范围的 hold = 全覆盖");
        let saved = policy(&conn, "p-blanket", None);
        let plan = destruction_candidates(&conn, &saved).unwrap();
        let hit = plan.blocked.iter().find(|item| item.revision_id == revision_id).unwrap();
        assert!(hit.blocked_by_hold);
    }

    #[test]
    fn an_unreadable_hold_scope_blocks_everything_rather_than_nothing() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-badscope", "己/意见.docx");
        let revision_id = seed_revision(&conn, "r-bs", &file_id, 1, 0, 500 * 86400, "none");
        conn.execute(
            "INSERT INTO dossier_retention_holds (id, name, scope_query_json, reason)
             VALUES ('h-bad', '读不出范围的 hold', '这不是 json', '测试')",
            [],
        )
        .unwrap();
        let held = held_ids(&conn, "revision").unwrap();
        assert!(held.is_none(), "读不出范围必须按全覆盖处理");
        let saved = policy(&conn, "p-badscope", None);
        let plan = destruction_candidates(&conn, &saved).unwrap();
        assert!(plan.blocked.iter().any(|item| item.revision_id == revision_id));
    }

    // ── 自检 7：保留期引用案卷元数据日期字段 ───────────────────────────────

    #[test]
    fn a_policy_without_an_event_field_refuses_to_run() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-noevent", "庚/意见.docx");
        seed_revision(&conn, "r-ne", &file_id, 1, 0, 500 * 86400, "none");
        let input = DossierRetentionPolicyInput {
            name: "没有起点".to_string(),
            event_field: None,
            action: Some("review_only".to_string()),
            ..Default::default()
        };
        let saved = save_policy(&conn, Some("p-noevent"), &input, "档案管理员").unwrap();
        let error = destruction_candidates(&conn, &saved).unwrap_err().to_string();
        assert!(error.contains("event_field"), "{error}");
        assert!(error.contains("从哪天算起"), "{error}");
    }

    #[test]
    fn the_default_curve_is_syncthing_four_tiers_plus_a_borg_quarterly_tier() {
        let curve = RetentionCurve::staggered_default();
        assert_eq!(curve.tiers.len(), 5);
        assert_eq!(curve.tiers[0].every_seconds, 30);
        assert_eq!(curve.tiers[1].every_seconds, 3600);
        assert_eq!(curve.tiers[2].every_seconds, 86400);
        assert_eq!(curve.tiers[3].every_seconds, 7 * 86400);
        assert_eq!(curve.tiers[4].every_seconds, 90 * 86400);
        assert!(curve.max_age_seconds.is_none(), "默认曲线不设绝对上限");
        // 档位必须从细到粗：反过来会让细档永远盖不住粗档已经盖住的范围。
        for pair in curve.tiers.windows(2) {
            assert!(pair[0].within_seconds <= pair[1].within_seconds);
            assert!(pair[0].every_seconds <= pair[1].every_seconds);
        }
    }

    #[test]
    fn the_event_field_is_recorded_so_the_period_can_be_recomputed() {
        let conn = conn();
        let saved = policy(&conn, "p-event", None);
        assert_eq!(saved.event_field.as_deref(), Some("closed_at"));
        assert_eq!(saved.action, "review_only");
        assert_eq!(saved.curve.tiers.len(), 1, "测试用的 DECAY_CURVE 只有一档");
        // 停用的策略不给跑。
        let off = save_policy(
            &conn,
            Some("p-off"),
            &DossierRetentionPolicyInput {
                name: "停用".to_string(),
                enabled: Some(false),
                event_field: Some("closed_at".to_string()),
                ..Default::default()
            },
            "档案管理员",
        )
        .unwrap();
        assert!(destruction_candidates(&conn, &off).is_err());
    }

    // ── 大批量删除：二次确认 + 候选清单 ────────────────────────────────────

    #[test]
    fn a_destruction_batch_needs_a_second_person_to_approve() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-approve", "辛/意见.docx");
        seed_revision(&conn, "r-ap", &file_id, 1, 0, 500 * 86400, "none");
        let saved = policy(&conn, "p-approve", None);
        let plan = generate_destruction_operation(&conn, &saved.id, "档案管理员").unwrap();
        assert_eq!(plan.state, "draft", "生成的批次必须是草稿");
        assert_eq!(plan.candidate_count, 1);
        assert!(plan.approved_by.is_none());

        // 自己批自己：拒。
        let error = approve_destruction_operation(&conn, &plan.operation_id, "档案管理员")
            .unwrap_err()
            .to_string();
        assert!(error.contains("二次确认"), "{error}");

        // 没审批就执行：拒。
        let run_error = run_destruction_operation(&conn, &plan.operation_id, "执行者").unwrap_err().to_string();
        assert!(run_error.contains("审批"), "{run_error}");

        approve_destruction_operation(&conn, &plan.operation_id, "另一名管理员").unwrap();
        let report = run_destruction_operation(&conn, &plan.operation_id, "执行者").unwrap();
        assert_eq!(report.processed, 1);
        // 执行完再执行一次：拒（状态已变）。
        assert!(run_destruction_operation(&conn, &plan.operation_id, "执行者").is_err());
    }

    #[test]
    fn a_final_revision_never_becomes_a_candidate() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-final", "壬/意见.docx");
        let kept = seed_revision(&conn, "r-final", &file_id, 1, 0, 500 * 86400, "final");
        let regulatory = seed_revision(&conn, "r-reg", &file_id, 2, 0, 500 * 86400, "regulatory");
        let saved = policy(&conn, "p-final", None);
        let plan = destruction_candidates(&conn, &saved).unwrap();
        for id in [&kept, &regulatory] {
            let hit = plan.blocked.iter().find(|item| &item.revision_id == id).unwrap();
            assert!(hit.blocked_by_protection.is_some(), "{id} 必须被定稿保护挡住");
            assert!(hit.verdict.contains("定稿"), "{}", hit.verdict);
        }
        assert_eq!(plan.candidate_count, 0);
    }

    #[test]
    fn the_candidate_list_and_the_blocked_list_are_both_reported() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-both", "癸/意见.docx");
        seed_revision(&conn, "r-decay", &file_id, 1, 0, 500 * 86400, "none");
        seed_revision(&conn, "r-kept", &file_id, 2, 0, 500 * 86400, "final");
        let saved = policy(&conn, "p-both", None);
        let plan = destruction_candidates(&conn, &saved).unwrap();
        assert_eq!(plan.candidate_count, 1);
        assert!(!plan.blocked.is_empty(), "被挡下的也要给清单——只给能删的那份，看起来像其他的都不存在");
    }

    // ── 物理不可变层 ────────────────────────────────────────────────────────

    #[test]
    fn an_append_only_root_refuses_physical_reclaim() {
        let conn = conn();
        let root = seed_root(&conn, "root-ao", "managed", "append_only");
        let error = assert_physically_reclaimable(&conn, &root).unwrap_err().to_string();
        assert!(error.contains("append_only"), "{error}");
        assert!(error.contains("权限更高"), "{error}");

        // protected 根同样拒绝。
        let protected = seed_root(&conn, "root-p", "protected", "readonly");
        assert!(assert_physically_reclaimable(&conn, &protected).is_err());

        // 普通 managed 根放行。
        let managed = seed_root(&conn, "root-m", "managed", "managed");
        assert!(assert_physically_reclaimable(&conn, &managed).is_ok());
    }

    #[test]
    fn physical_reclaim_needs_a_batch_a_different_actor_and_no_pin() {
        let conn = conn();
        let root = seed_root(&conn, "root-r", "managed", "managed");
        let file_id = seed_file(&conn, "f-purge", "甲/意见.docx");
        let revision_id = seed_revision(&conn, "r-purge", &file_id, 1, 0, 10, "none");
        let blob: String = conn
            .query_row(
                "SELECT blob_sha256 FROM dossier_revisions WHERE id = ?1",
                params![revision_id],
                |row| row.get(0),
            )
            .unwrap();
        let op = seed_operation(&conn, "op-purge", "档案管理员", "planned");

        // 批次提出人自己执行：拒（需要两条不同的连接）。
        assert!(purge_archived_blob(&conn, &blob, &root, "档案管理员", &op).is_err());
        // 批次没审批：拒。
        let draft = seed_operation(&conn, "op-draft", "档案管理员", "draft");
        assert!(purge_archived_blob(&conn, &blob, &root, "另一名管理员", &draft).is_err());
        // 换个人、批过了：放行。
        let note = purge_archived_blob(&conn, &blob, &root, "另一名管理员", &op).unwrap();
        assert!(note.contains("边界检查"), "{note}");
        assert!(note.contains("不执行 unlink"), "{note}");

        // pin 住之后，同一条路径也被挡。
        pin_object(&conn, "blob", &blob, "证据保全", "法务").unwrap();
        assert!(purge_archived_blob(&conn, &blob, &root, "另一名管理员", &op).is_err());
    }

    #[test]
    fn pin_and_hold_and_protection_are_three_independent_blocks() {
        let conn = conn();
        let file_id = seed_file(&conn, "f-three", "甲/意见.docx");
        let pinned = seed_revision(&conn, "r-1", &file_id, 1, 0, 500 * 86400, "none");
        let held = seed_revision(&conn, "r-2", &file_id, 2, 0, 500 * 86400, "none");
        let protected = seed_revision(&conn, "r-3", &file_id, 3, 0, 500 * 86400, "regulatory");
        pin_object(&conn, "revision", &pinned, "客户要求", "管理员").unwrap();
        create_hold(
            &conn,
            "局部冻结",
            Some(&serde_json::json!({ "targetType": "revision", "targetIds": [held] }).to_string()),
            "这个版本在另一个案件里",
            "法务",
        )
        .unwrap();

        let saved = policy(&conn, "p-three", None);
        let plan = destruction_candidates(&conn, &saved).unwrap();
        let blocked_by = |id: &str| {
            plan.blocked
                .iter()
                .find(|item| item.revision_id == id)
                .map(|item| (item.blocked_by_pin, item.blocked_by_hold, item.blocked_by_protection.clone()))
                .unwrap_or_else(|| panic!("{id} 必须出现在阻挡清单里"))
        };
        assert_eq!(blocked_by(&pinned), (true, false, None));
        assert_eq!(blocked_by(&held), (false, true, None));
        assert_eq!(blocked_by(&protected), (false, false, Some("监管（不可改、不可删）".to_string())));
        assert_eq!(plan.candidate_count, 0);
    }
}
