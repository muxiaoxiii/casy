//! 仪表盘聚合查询（B4 · 数据可视化）
//!
//! 全部为只读 GROUP BY 聚合，避免前端拉全量数据自算。
//! 维度：案件状态 / 案件轨道 / 任务月度趋势 / 近期庭审。

use super::run_blocking;
use crate::db;
use chrono::{Datelike, Duration};

#[derive(serde::Serialize, specta::Type)]
pub struct NameCount {
    pub label: String,
    pub value: i64,
}

/// 非案件项目状态分布。legal 项目是案件的兼容镜像，不在看板重复统计。
#[tauri::command]
pub async fn get_project_status_distribution() -> Result<Vec<NameCount>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut stmt = conn.prepare(
            "SELECT COALESCE(NULLIF(status,''),'active') AS s, COUNT(*)
             FROM projects WHERE kind = 'personal'
             GROUP BY s ORDER BY COUNT(*) DESC",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(NameCount {
                    label: r.get(0)?,
                    value: r.get(1)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .await
}

/// 案件轨道分布，与案件列表使用同一事实表。
#[tauri::command]
pub async fn get_track_distribution() -> Result<Vec<NameCount>, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let mut stmt = conn.prepare(
            "SELECT COALESCE(NULLIF(track,''),'未分类') AS t, COUNT(*)
             FROM cases GROUP BY t ORDER BY COUNT(*) DESC, t",
        )?;
        let rows = stmt
            .query_map([], |r| {
                Ok(NameCount {
                    label: r.get(0)?,
                    value: r.get(1)?,
                })
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .await
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct MonthTrendPoint {
    pub month: String, // YYYY-MM
    pub created: i64,
    pub completed: i64,
}

/// 月度任务趋势：未删除任务的创建量及当前已完成任务的最后完成月份。
/// 审计 P2 修正：按真实日历月回推（原 30 天步进在月末会重复/跳月）
#[tauri::command]
pub async fn get_monthly_task_trend(months: Option<i32>) -> Result<Vec<MonthTrendPoint>, String> {
    run_blocking(move || {
        let n = months.unwrap_or(6).clamp(1, 24);
        let conn = db::open_db()?;
        let today = chrono::Local::now().date_naive();

        // 从当前月起逐月回推，生成 n 个 (year, month)
        let mut ym: Vec<(i32, u32)> = Vec::with_capacity(n as usize);
        let (mut y, mut m) = (today.year(), today.month());
        for _ in 0..n {
            ym.push((y, m));
            if m == 1 {
                y -= 1;
                m = 12;
            } else {
                m -= 1;
            }
        }
        ym.reverse(); // 时间升序

        let mut out = Vec::new();
        for (yy, mm) in &ym {
            let key = format!("{yy:04}-{mm:02}");
            let created: i64 = conn.query_row(
                "SELECT COUNT(*) FROM tasks WHERE substr(created_date,1,7) = ?1 AND deleted_at IS NULL",
                rusqlite::params![key],
                |r| r.get(0),
            )?;
            let completed: i64 = conn.query_row(
                "SELECT COUNT(*) FROM (
                   SELECT e.task_id, MAX(e.occurred_at) AS completed_at
                   FROM task_events e JOIN tasks t ON t.id=e.task_id
                   WHERE e.event_type='completed' AND t.completed=1 AND t.deleted_at IS NULL
                   GROUP BY e.task_id
                 ) WHERE substr(completed_at,1,7)=?1",
                rusqlite::params![key],
                |r| r.get(0),
            )?;
            out.push(MonthTrendPoint {
                month: key,
                created,
                completed,
            });
        }
        Ok(out)
    })
    .await
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct UpcomingHearing {
    pub id: String,
    pub title: String,
    pub date: String,
    pub case_id: String,
    pub case_name: String,
    pub days_left: i64,
}

/// 近期庭审时间线（未来 N 天内的庭审，含今天）
///
/// 抽成同步函数是为了让单测能驱动**同一条** SQL（命令本身是
/// async + run_blocking，单测里驱动不了；抄一份进测试只会得到一个会漂移的副本）。
fn query_upcoming_hearings(
    conn: &rusqlite::Connection,
    today: chrono::NaiveDate,
    end: chrono::NaiveDate,
) -> rusqlite::Result<Vec<UpcomingHearing>> {
    let mut stmt = conn.prepare(
        "SELECT h.id, h.hearing_date, COALESCE(NULLIF(h.hearing_name,''),'庭审'), c.id, c.case_name
         FROM hearings h JOIN cases c ON c.id = h.case_id
         WHERE substr(h.hearing_date,1,10) BETWEEN ?1 AND ?2 AND COALESCE(h.actual_status,'未开') != '已开' AND h.lifecycle_status='scheduled'
         ORDER BY h.hearing_date ASC, h.id",
    )?;
    let rows = stmt
        .query_map(rusqlite::params![today.to_string(), end.to_string()], |r| {
            // hearing_date 在库里是 `YYYY-MM-DD HH:mm:ss`（见
            // CaseDetailView 的 el-date-picker value-format），而
            // UpcomingHearing.date 的契约是 `YYYY-MM-DD`
            // （shared/charts/GanttTimeline.vue:11 的注释，以及
            // 它把 date 原样塞进 aria-label / title 的事实）。
            // 原来整列透传，时间戳就漏到了无障碍标签和浮层里。
            let date: String = r.get::<_, String>(1)?.chars().take(10).collect();
            let d = chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d")
                .map_err(|e| rusqlite::Error::FromSqlConversionFailure(1, rusqlite::types::Type::Text, Box::new(e)))?;
            Ok(UpcomingHearing {
                id: r.get(0)?,
                title: r.get(2)?,
                days_left: (d - today).num_days(),
                date,
                case_id: r.get(3)?,
                case_name: r.get(4)?,
            })
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;
    Ok(rows)
}

#[tauri::command]
pub async fn get_upcoming_hearings(days: Option<i32>) -> Result<Vec<UpcomingHearing>, String> {
    run_blocking(move || {
        let n = days.unwrap_or(30).clamp(1, 180);
        let conn = db::open_db()?;
        let today = chrono::Local::now().date_naive();
        // `end` 用 n-1：BETWEEN 是闭区间，加 n 天会得到 n+1 个日历日。
        // 看板那边写着"未来 30 天"、GanttTimeline 的坐标轴也是 0..30，
        // 多出来的一天让最右边那根柱子压在 left:100% 上、被裁掉一半。
        let end = today + Duration::days(n as i64 - 1);
        Ok(query_upcoming_hearings(&conn, today, end)?)
    })
    .await
}

#[derive(serde::Serialize, specta::Type)]
#[serde(rename_all = "camelCase")]
pub struct TodayKpis {
    pub today_events: i64,
    pub due_today: i64,
    pub waiting_overdue: i64,
    pub review_due: i64,
}

/// 今日 KPI 四项。仅数据看板消费（DashboardView），首页摘要走另一条路。
///
/// 同样抽成同步函数供单测驱动同一条 SQL。
fn query_today_kpis(conn: &rusqlite::Connection, today: &str) -> rusqlite::Result<TodayKpis> {
    let today_events: i64 = conn.query_row(
        // 与 calendar.rs:79 的按日查询保持同一口径：排除延期 / 取消，
        // 但**保留已开过的**——"今日庭审"要点进去看的就是日历那一天的
        // 样子（KPI 的跳转目标正是 calendar?view=day）。
        // 原来这里一个状态都不筛，延期和取消的庭审也 counted，
        // 同一屏上"今日庭审 3 场"配一张空时间线。
        "SELECT COUNT(*) FROM hearings
         WHERE substr(hearing_date,1,10) = ?1
           AND lifecycle_status NOT IN ('postponed','cancelled')",
        rusqlite::params![today],
        |r| r.get(0),
    )?;
        let due_today: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks
             WHERE completed = 0 AND COALESCE(NULLIF(due_date,''),deadline) = ?1 AND deleted_at IS NULL",
            rusqlite::params![today],
            |r| r.get(0),
        )?;
        let waiting_overdue: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks
             WHERE completed = 0 AND (task_type = 'waiting' OR COALESCE(waiting_for,'') != '')
               AND NULLIF(follow_up_date,'') IS NOT NULL AND follow_up_date < ?1
               AND deleted_at IS NULL",
            rusqlite::params![today],
            |r| r.get(0),
        )?;
        let review_due: i64 = conn.query_row(
            "SELECT COUNT(*) FROM tasks
             WHERE completed = 0 AND NULLIF(next_review_date,'') IS NOT NULL AND next_review_date <= ?1
               AND deleted_at IS NULL",
            rusqlite::params![today],
            |r| r.get(0),
        )?;
    Ok(TodayKpis {
        today_events,
        due_today,
        waiting_overdue,
        review_due,
    })
}

#[tauri::command]
pub async fn get_today_kpis() -> Result<TodayKpis, String> {
    run_blocking(move || {
        let conn = db::open_db()?;
        let today = chrono::Local::now().date_naive().to_string();
        Ok(query_today_kpis(&conn, &today)?)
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

    fn seed_case(conn: &rusqlite::Connection, id: &str, track: Option<&str>) {
        conn.execute(
            "INSERT INTO cases (id, case_name, client_name, track) VALUES (?1, ?2, '委托人', ?3)",
            rusqlite::params![id, format!("案件{id}"), track],
        )
        .unwrap();
    }

    fn seed_hearing(
        conn: &rusqlite::Connection,
        id: &str,
        case_id: &str,
        date: &str,
        lifecycle: &str,
        actual: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO hearings (id, case_id, hearing_record, hearing_name, hearing_date, lifecycle_status, actual_status)
             VALUES (?1, ?2, ?3, ?3, ?4, ?5, ?6)",
            rusqlite::params![id, case_id, format!("庭审{id}"), date, lifecycle, actual],
        )
        .unwrap();
    }

    /// 今日庭审必须和日历按日查询同一口径（calendar.rs:79）：
    /// 延期 / 取消不计，已开过的照计——KPI 点进去就是 calendar?view=day。
    /// 原来这里一个状态都不筛，"今日庭审 3 场"配一张空时间线。
    #[test]
    fn today_events_matches_the_calendar_day_view_scope() {
        let conn = fixture();
        seed_case(&conn, "c", Some("civil_tort"));
        let today = chrono::Local::now().date_naive();
        let tomorrow = today + Duration::days(1);

        seed_hearing(&conn, "h_sched", "c", &format!("{today} 09:00:00"), "scheduled", None);
        seed_hearing(&conn, "h_held", "c", &format!("{today} 14:00:00"), "held", Some("已开"));
        seed_hearing(&conn, "h_cancel", "c", &today.to_string(), "cancelled", None);
        seed_hearing(&conn, "h_postpone", "c", &today.to_string(), "postponed", None);
        seed_hearing(&conn, "h_tomorrow", "c", &format!("{tomorrow} 09:00:00"), "scheduled", None);

        let kpis = query_today_kpis(&conn, &today.to_string()).unwrap();
        assert_eq!(kpis.today_events, 2, "今天 scheduled + held 各一场；取消、延期、明天都不计");
    }

    /// UpcomingHearing.date 的契约是 `YYYY-MM-DD`（GanttTimeline.vue:11），
    /// 而 hearing_date 在库里是 `YYYY-MM-DD HH:mm:ss`。原来整列透传，
    /// 时间戳漏进了无障碍标签和浮层。
    #[test]
    fn upcoming_hearing_date_is_date_only() {
        let conn = fixture();
        seed_case(&conn, "c", Some("civil_tort"));
        let today = chrono::Local::now().date_naive();
        seed_hearing(&conn, "h1", "c", &format!("{today} 09:30:00"), "scheduled", None);
        // 已开过的不属于"近期庭审"
        seed_hearing(&conn, "h2", "c", &format!("{} 15:00:00", today + Duration::days(2)), "held", Some("已开"));

        let rows = query_upcoming_hearings(&conn, today, today + Duration::days(30)).unwrap();
        assert_eq!(rows.len(), 1, "已开过的那场不该出现在近期庭审里");
        assert_eq!(rows[0].id, "h1");
        assert_eq!(rows[0].date, today.to_string());
        assert!(!rows[0].date.contains(' '), "date 不能带时间部分");
        assert_eq!(rows[0].days_left, 0);
        assert_eq!(rows[0].case_name, "案件c");
    }

    /// 轨道分布只会出现 CHECK 允许的四个取值（schema.rs:15），
    /// 而看板的 tracks 映射表原先漏了 'other'——那一根柱子于是显示成
    /// 原文 'other'。这条测试钉住"取值域只有四个"这件事。
    #[test]
    fn track_distribution_only_emits_check_allowed_values() {
        let conn = fixture();
        seed_case(&conn, "a", Some("civil_tort"));
        seed_case(&conn, "b", Some("civil_tort"));
        seed_case(&conn, "c", Some("other"));

        let rows: Vec<NameCount> = conn
            .prepare(
                "SELECT COALESCE(NULLIF(track,''),'未分类') AS t, COUNT(*)
                 FROM cases GROUP BY t ORDER BY COUNT(*) DESC, t",
            )
            .unwrap()
            .query_map([], |r| Ok(NameCount { label: r.get(0)?, value: r.get(1)? }))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();

        let labels: Vec<&str> = rows.iter().map(|r| r.label.as_str()).collect();
        assert_eq!(labels, vec!["civil_tort", "other"]);
        assert_eq!(rows.iter().find(|r| r.label == "other").unwrap().value, 1);

        // 空轨道写不进去（NOT NULL DEFAULT + CHECK），所以 COALESCE 的
        // '未分类' 分支是不可达的防御——真出现了才该有人知道。
        assert!(!labels.contains(&"未分类"), "cases.track 有 CHECK 约束，'未分类' 不该出现");
        for label in &labels {
            assert!(
                ["patent_invalidation", "admin_litigation", "civil_tort", "other"].contains(label),
                "未知轨道取值 {label}：看板的 tracks 表会退化成原文"
            );
        }
    }
}
