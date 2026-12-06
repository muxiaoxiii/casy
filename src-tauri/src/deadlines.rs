use chrono::{Datelike, Duration, NaiveDate, Weekday};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// Built-in State Council statutory holidays and makeup workdays for 2025-2026.
pub struct HolidayCalendar {
    holidays: HashMap<NaiveDate, &'static str>,
    workdays: HashSet<NaiveDate>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StatutoryRuleMeta {
    pub id: String,
    pub label: String,
    pub unit: String,
    pub default_amount: u32,
    #[serde(default)]
    pub postal_grace_days: u32,
    pub basis: String,
    pub default_node_kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeadlineResult {
    pub rule_id: String,
    pub rule_label: String,
    pub base_date: String,
    #[serde(default)]
    pub effective_base_date: String,
    #[serde(default)]
    pub postal_grace_days: u32,
    pub raw_due_date: String,
    pub final_due_date: String,
    pub extended_reasons: Vec<String>,
    pub holiday_verified: bool,
    pub warning: Option<String>,
    pub basis: String,
    pub default_node_kind: String,
    pub internal_draft_start: String,
    pub internal_review_date: String,
    pub send_client_date: String,
}

impl HolidayCalendar {
    pub fn builtin() -> Self {
        let mut holidays = HashMap::new();
        let mut workdays = HashSet::new();

        // 2025 statutory holidays (including 2025-10-08 National Day / Mid-Autumn bridge)
        let h2025 = [
            ("2025-01-01", "元旦"),
            ("2025-01-28", "春节"),
            ("2025-01-29", "春节"),
            ("2025-01-30", "春节"),
            ("2025-01-31", "春节"),
            ("2025-02-01", "春节"),
            ("2025-02-02", "春节"),
            ("2025-02-03", "春节"),
            ("2025-02-04", "春节"),
            ("2025-04-04", "清明节"),
            ("2025-04-05", "清明节"),
            ("2025-04-06", "清明节"),
            ("2025-05-01", "劳动节"),
            ("2025-05-02", "劳动节"),
            ("2025-05-03", "劳动节"),
            ("2025-05-04", "劳动节"),
            ("2025-05-05", "劳动节"),
            ("2025-05-31", "端午节"),
            ("2025-06-01", "端午节"),
            ("2025-06-02", "端午节"),
            ("2025-10-01", "国庆节"),
            ("2025-10-02", "国庆节"),
            ("2025-10-03", "国庆节"),
            ("2025-10-04", "国庆节"),
            ("2025-10-05", "国庆节"),
            ("2025-10-06", "中秋节"),
            ("2025-10-07", "国庆节"),
            ("2025-10-08", "国庆节"),
        ];
        for (d, name) in h2025 {
            holidays.insert(NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap(), name);
        }
        for d in [
            "2025-01-26",
            "2025-02-08",
            "2025-04-27",
            "2025-09-28",
            "2025-10-11",
        ] {
            workdays.insert(NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap());
        }

        // 2026 State Council official holiday calendar
        let h2026 = [
            ("2026-01-01", "元旦"),
            ("2026-01-02", "元旦"),
            ("2026-01-03", "元旦"),
            ("2026-02-15", "春节"),
            ("2026-02-16", "春节"),
            ("2026-02-17", "春节"),
            ("2026-02-18", "春节"),
            ("2026-02-19", "春节"),
            ("2026-02-20", "春节"),
            ("2026-02-21", "春节"),
            ("2026-02-22", "春节"),
            ("2026-02-23", "春节"),
            ("2026-04-04", "清明节"),
            ("2026-04-05", "清明节"),
            ("2026-04-06", "清明节"),
            ("2026-05-01", "劳动节"),
            ("2026-05-02", "劳动节"),
            ("2026-05-03", "劳动节"),
            ("2026-05-04", "劳动节"),
            ("2026-05-05", "劳动节"),
            ("2026-06-19", "端午节"),
            ("2026-06-20", "端午节"),
            ("2026-06-21", "端午节"),
            ("2026-09-25", "中秋节"),
            ("2026-09-26", "中秋节"),
            ("2026-09-27", "中秋节"),
            ("2026-10-01", "国庆节"),
            ("2026-10-02", "国庆节"),
            ("2026-10-03", "国庆节"),
            ("2026-10-04", "国庆节"),
            ("2026-10-05", "国庆节"),
            ("2026-10-06", "国庆节"),
            ("2026-10-07", "国庆节"),
        ];
        for (d, name) in h2026 {
            holidays.insert(NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap(), name);
        }
        for d in [
            "2026-01-04",
            "2026-02-14",
            "2026-02-28",
            "2026-05-09",
            "2026-09-20",
            "2026-10-10",
        ] {
            workdays.insert(NaiveDate::parse_from_str(d, "%Y-%m-%d").unwrap());
        }

        Self { holidays, workdays }
    }

    pub fn covers_year(&self, year: i32) -> bool {
        year == 2025 || year == 2026
    }

    pub fn day_status(&self, date: NaiveDate) -> (bool, Option<&'static str>, &'static str) {
        if self.workdays.contains(&date) {
            return (true, Some("调休上班"), "makeup_workday");
        }
        if let Some(name) = self.holidays.get(&date) {
            return (false, Some(name), "holiday");
        }
        if matches!(date.weekday(), Weekday::Sat | Weekday::Sun) {
            return (false, Some("周末"), "weekend");
        }
        (true, None, "workday")
    }

    pub fn is_workday(&self, date: NaiveDate) -> bool {
        self.day_status(date).0
    }

    pub fn extend_to_workday(&self, date: NaiveDate) -> (NaiveDate, Vec<String>) {
        let mut reasons = Vec::new();
        let mut cur = date;
        loop {
            let (work, label, _) = self.day_status(cur);
            if work {
                return (cur, reasons);
            }
            reasons.push(format!(
                "{} ({})",
                cur.format("%Y-%m-%d"),
                label.unwrap_or("休息日")
            ));
            cur += Duration::days(1);
        }
    }

    pub fn add_workdays(&self, date: NaiveDate, workdays_delta: i32) -> NaiveDate {
        if workdays_delta == 0 {
            return date;
        }
        let step = if workdays_delta > 0 { 1 } else { -1 };
        let mut remaining = workdays_delta.abs();
        let mut cur = date;
        while remaining > 0 {
            cur += Duration::days(step);
            if self.is_workday(cur) {
                remaining -= 1;
            }
        }
        cur
    }
}

pub fn days_in_month(year: i32, month: u32) -> u32 {
    let next = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1).unwrap()
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1).unwrap()
    };
    (next - Duration::days(1)).day()
}

pub fn add_months(base: NaiveDate, months: u32) -> NaiveDate {
    let total_months = (base.month0() as i32) + (months as i32);
    let target_year = base.year() + total_months.div_euclid(12);
    let target_month = (total_months.rem_euclid(12) + 1) as u32;
    let max_day = days_in_month(target_year, target_month);
    let target_day = base.day().min(max_day);
    NaiveDate::from_ymd_opt(target_year, target_month, target_day).unwrap()
}

pub fn list_statutory_rules() -> Vec<StatutoryRuleMeta> {
    vec![
        StatutoryRuleMeta {
            id: "patent_invalid_supplement_1m".into(),
            label: "专利无效｜请求人补充理由/证据（1个月）".into(),
            unit: "months".into(),
            default_amount: 1,
            postal_grace_days: 0,
            basis: "《专利法实施细则》（2023修订）第71条：请求人自提出无效请求之日起1个月内可增加理由或补充证据；按相应日届满，无相应日取月末，遇节假日顺延。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "patent_invalid_response_1m".into(),
            label: "专利无效｜收到转送文件通知答复期（1个月）".into(),
            unit: "months".into(),
            default_amount: 1,
            postal_grace_days: 0,
            basis: "《专利法实施细则》第5条、第72条及国知局转文通知：自收到通知之日起按指定期间（通常1个月）答复，无效程序指定期限不得延长。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "patent_invalid_admin_sue_3m".into(),
            label: "专利行政诉讼｜收到无效决定起诉期（3个月）".into(),
            unit: "months".into(),
            default_amount: 3,
            postal_grace_days: 0,
            basis: "《专利法》（2020修正）第46条：对无效决定不服的，自收到通知之日起3个月内向北京知识产权法院起诉。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "civil_defense_15d".into(),
            label: "民事/行政一审｜境内普通被告答辩期（15日）".into(),
            unit: "days".into(),
            default_amount: 15,
            postal_grace_days: 0,
            basis: "《民事诉讼法》（2023修正）第128条 / 《行政诉讼法》第67条：收到起诉状副本之日起15日内提出答辩状。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "civil_defense_foreign_30d".into(),
            label: "民事一审｜在境内无住所涉外被告答辩期（30日）".into(),
            unit: "days".into(),
            default_amount: 30,
            postal_grace_days: 0,
            basis: "《民事诉讼法》（2023修正）第285条：在中华人民共和国领域内没有住所的当事人，答辩期及上诉期均为30日。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "appeal_judgment_15d".into(),
            label: "诉讼二审｜境内一审判决上诉期（15日）".into(),
            unit: "days".into(),
            default_amount: 15,
            postal_grace_days: 0,
            basis: "《民事诉讼法》第171条 / 《行政诉讼法》第85条：不服地方人民法院第一审判决的，自判决书送达之日起15日内上诉。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "appeal_judgment_foreign_30d".into(),
            label: "诉讼二审｜在境内无住所涉外当事人上诉期（30日）".into(),
            unit: "days".into(),
            default_amount: 30,
            postal_grace_days: 0,
            basis: "《民事诉讼法》（2023修正）第285条 / 《行政诉讼法》第101条：在中华人民共和国领域内没有住所的当事人，不服一审裁判的上诉期间为30日。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "appeal_ruling_10d".into(),
            label: "诉讼二审｜境内一审裁定上诉期（10日）".into(),
            unit: "days".into(),
            default_amount: 10,
            postal_grace_days: 0,
            basis: "《民事诉讼法》第171条 / 《行政诉讼法》第85条：不服一审裁定的，自裁定书送达之日起10日内上诉。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "admin_ruling_defense_15d".into(),
            label: "专利行政裁决｜被请求人答辩与举证期（15日）".into(),
            unit: "days".into(),
            default_amount: 15,
            postal_grace_days: 0,
            basis: "《专利侵权纠纷行政裁决和调解办法》相关规定：被请求人应当自收到请求书副本之日起15日内提交答辩书并举证。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "admin_ruling_sue_15d".into(),
            label: "专利行政裁决｜不服侵权处理决定起诉期（15日）".into(),
            unit: "days".into(),
            default_amount: 15,
            postal_grace_days: 0,
            basis: "《专利法》（2020修正）第70条：当事人对管理专利工作的部门作出的处理决定不服的，自收到处理通知之日起15日内向法院起诉（区别于专利无效决定3个月起诉期）。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "cnipa_oa1_electronic_4m".into(),
            label: "专利审查｜国知局一通答复（电子送达 4个月·无15日邮路）".into(),
            unit: "months".into(),
            default_amount: 4,
            postal_grace_days: 0,
            basis: "《专利法实施细则》（2023修订）第4条：以电子方式送达的，文件进入当事人电子系统之日为送达日，不适用15日邮路推定送达；一通通常指定4个月答复。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "cnipa_oa1_postal_4m".into(),
            label: "专利审查｜国知局一通答复（纸质邮寄 +15日邮路 + 4个月）".into(),
            unit: "months".into(),
            default_amount: 4,
            postal_grace_days: 15,
            basis: "《专利法实施细则》（2023修订）第4条第3款：邮寄送达的，自文件发出之日起满15日推定为收到之日，再起算4个月答复期限，届满日遇节假日顺延。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "cnipa_oa_subsequent_2m".into(),
            label: "专利审查｜国知局二通/后续OA答复（电子送达 2个月）".into(),
            unit: "months".into(),
            default_amount: 2,
            postal_grace_days: 0,
            basis: "《专利审查指南》及《专利法实施细则》第4条：后续审查意见通知书一般指定2个月答复，电子送达不适用15日邮路，届满日遇节假日顺延。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "cnipa_reexam_3m".into(),
            label: "专利复审｜收到驳回决定请求复审（3个月）".into(),
            unit: "months".into(),
            default_amount: 3,
            postal_grace_days: 0,
            basis: "《专利法》第41条及《专利法实施细则》第4条：对驳回决定不服的，自收到通知之日起3个月内向国知局请求复审。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "cnipa_oa_custom_months".into(),
            label: "专利审查｜国知局指定答复月数（自定义月数）".into(),
            unit: "months".into(),
            default_amount: 4,
            postal_grace_days: 0,
            basis: "《专利法实施细则》第4条、第5条：按通知书指定月数与送达方式核定答复届满日。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "civil_jurisdiction_objection_15d".into(),
            label: "民事/行政一审｜境内当事人管辖权异议期（15日）".into(),
            unit: "days".into(),
            default_amount: 15,
            postal_grace_days: 0,
            basis: "《民事诉讼法》（2023修正）第130条：当事人对管辖权有异议的，应当在提交答辩状期间（15日）提出。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "civil_jurisdiction_foreign_30d".into(),
            label: "民事/行政一审｜涉外无住所当事人管辖权异议期（30日）".into(),
            unit: "days".into(),
            default_amount: 30,
            postal_grace_days: 0,
            basis: "《民事诉讼法》（2023修正）第130条、第285条：在境内无住所当事人答辩期内（30日）提出管辖权异议。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "appeal_ruling_foreign_30d".into(),
            label: "诉讼二审｜涉外无住所当事人不服一审裁定上诉期（30日）".into(),
            unit: "days".into(),
            default_amount: 30,
            postal_grace_days: 0,
            basis: "《民事诉讼法》（2023修正）第285条 / 《行政诉讼法》第101条：在境内无住所当事人对一审裁定上诉期为30日（区别于境内10日）。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "preservation_reconsideration_5d".into(),
            label: "民事诉讼｜行为保全/财产保全裁定申请复议期（5日）".into(),
            unit: "days".into(),
            default_amount: 5,
            postal_grace_days: 0,
            basis: "《民事诉讼法》（2023修正）第111条：当事人对保全或者先予执行裁定不服的，可以自收到裁定书之日起5日内申请复议一次。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "cnipa_invalid_hearing_receipt_7d".into(),
            label: "专利无效｜收到口头审理通知书提交回执期限（7日）".into(),
            unit: "days".into(),
            default_amount: 7,
            postal_grace_days: 0,
            basis: "《专利审查指南》第四部分第三章：当事人应当自收到口头审理通知书之日起7日内向专利局提交口头审理通知书回执（列明不超过4名出庭人员及实物演示申请）。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "admin_ruling_filing_5wd".into(),
            label: "专利行政裁决｜地方知产局立案审查期限（5个工作日）".into(),
            unit: "workdays".into(),
            default_amount: 5,
            postal_grace_days: 0,
            basis: "《专利侵权纠纷行政裁决和调解办法》相关规定：管理专利工作的部门自收到请求书之日起5个工作日内审查决定是否立案。".into(),
            default_node_kind: "内部里程碑".into(),
        },
        StatutoryRuleMeta {
            id: "admin_ruling_trial_limit_3m".into(),
            label: "专利行政裁决｜自立案起法定审结期限（3个月）".into(),
            unit: "months".into(),
            default_amount: 3,
            postal_grace_days: 0,
            basis: "《专利侵权纠纷行政裁决和调解办法》相关规定：自立案之日起3个月内结案；案情特别复杂经批准可延长1个月。".into(),
            default_node_kind: "法定期限".into(),
        },
        StatutoryRuleMeta {
            id: "custom_days".into(),
            label: "自定义天数期限（如收到通知起30日）".into(),
            unit: "days".into(),
            default_amount: 30,
            postal_grace_days: 0,
            basis: "自起算日次日起算指定自然日，末日遇法定节假日或非调休周末顺延至首个工作日。".into(),
            default_node_kind: "法定期限".into(),
        },
    ]
}

pub fn calculate_deadline(
    rule_id: &str,
    base_date_str: &str,
    custom_amount: Option<u32>,
) -> anyhow::Result<DeadlineResult> {
    let base = NaiveDate::parse_from_str(base_date_str.trim(), "%Y-%m-%d")
        .map_err(|e| anyhow::anyhow!("起算日期格式应为 YYYY-MM-DD ({base_date_str}): {e}"))?;

    let rule = list_statutory_rules()
        .into_iter()
        .find(|r| r.id == rule_id)
        .ok_or_else(|| anyhow::anyhow!("未知期限规则: {rule_id}"))?;

    let cal = HolidayCalendar::builtin();
    let amount = custom_amount.unwrap_or(rule.default_amount);
    let effective_base = if rule.postal_grace_days > 0 {
        base + Duration::days(rule.postal_grace_days as i64)
    } else {
        base
    };
    let raw_due = if rule.unit == "months" {
        add_months(effective_base, amount)
    } else if rule.unit == "workdays" {
        cal.add_workdays(effective_base, amount as i32)
    } else {
        effective_base + Duration::days(amount as i64)
    };

    let (final_due, extended_reasons) = cal.extend_to_workday(raw_due);
    let holiday_verified = cal.covers_year(final_due.year());
    let warning = if !holiday_verified {
        Some(format!(
            "[待核对] {} 年国务院法定节假日及调休安排尚未导入，顺延结果暂按常规周末推算，请复核官方通知。",
            final_due.year()
        ))
    } else {
        None
    };

    let internal_draft_start = cal.add_workdays(final_due, -10);
    let internal_review_date = cal.add_workdays(final_due, -5);
    let send_client_date = cal.add_workdays(final_due, -3);

    Ok(DeadlineResult {
        rule_id: rule.id,
        rule_label: rule.label,
        base_date: base.format("%Y-%m-%d").to_string(),
        effective_base_date: effective_base.format("%Y-%m-%d").to_string(),
        postal_grace_days: rule.postal_grace_days,
        raw_due_date: raw_due.format("%Y-%m-%d").to_string(),
        final_due_date: final_due.format("%Y-%m-%d").to_string(),
        extended_reasons,
        holiday_verified,
        warning,
        basis: rule.basis,
        default_node_kind: rule.default_node_kind,
        internal_draft_start: internal_draft_start.format("%Y-%m-%d").to_string(),
        internal_review_date: internal_review_date.format("%Y-%m-%d").to_string(),
        send_client_date: send_client_date.format("%Y-%m-%d").to_string(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarDayMark {
    pub date: String,
    /// "holiday" | "makeup_workday" | "weekend"
    pub kind: String,
    pub label: String,
    pub is_workday: bool,
}

/// Returns statutory holidays, makeup workdays, and weekends in [from_ymd, to_ymd] (max 400 days).
pub fn list_calendar_marks(from_ymd: &str, to_ymd: &str) -> Result<Vec<CalendarDayMark>, String> {
    let start = NaiveDate::parse_from_str(from_ymd.trim(), "%Y-%m-%d")
        .map_err(|e| format!("起始日期格式应为 YYYY-MM-DD ({from_ymd}): {e}"))?;
    let end = NaiveDate::parse_from_str(to_ymd.trim(), "%Y-%m-%d")
        .map_err(|e| format!("结束日期格式应为 YYYY-MM-DD ({to_ymd}): {e}"))?;
    if end < start {
        return Ok(Vec::new());
    }
    let span = (end - start).num_days().min(400);
    let cal = HolidayCalendar::builtin();
    let mut marks = Vec::new();
    for offset in 0..=span {
        let d = start + Duration::days(offset);
        let (is_workday, label_opt, kind) = cal.day_status(d);
        if kind != "workday" {
            marks.push(CalendarDayMark {
                date: d.format("%Y-%m-%d").to_string(),
                kind: kind.to_string(),
                label: label_opt.unwrap_or("").to_string(),
                is_workday,
            });
        }
    }
    Ok(marks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_2025_national_day_extension_and_makeup_workday() {
        let cal = HolidayCalendar::builtin();
        let d_1008 = NaiveDate::from_ymd_opt(2025, 10, 8).unwrap();
        assert!(!cal.is_workday(d_1008));
        let (ext, reasons) = cal.extend_to_workday(d_1008);
        assert_eq!(ext, NaiveDate::from_ymd_opt(2025, 10, 9).unwrap());
        assert!(!reasons.is_empty());

        let d_1011 = NaiveDate::from_ymd_opt(2025, 10, 11).unwrap();
        let (is_work, _, kind) = cal.day_status(d_1011);
        assert!(is_work);
        assert_eq!(kind, "makeup_workday");
    }

    #[test]
    fn test_2026_spring_festival_extension() {
        let cal = HolidayCalendar::builtin();
        let d_0215 = NaiveDate::from_ymd_opt(2026, 2, 15).unwrap();
        let (ext, reasons) = cal.extend_to_workday(d_0215);
        assert_eq!(ext, NaiveDate::from_ymd_opt(2026, 2, 24).unwrap());
        assert_eq!(reasons.len(), 9);
    }

    #[test]
    fn test_invalid_response_1m_2026() {
        let res = calculate_deadline("patent_invalid_response_1m", "2026-11-17", None).unwrap();
        assert_eq!(res.final_due_date, "2026-12-17");
        assert!(res.holiday_verified);
        assert!(res.warning.is_none());
    }

    #[test]
    fn test_2027_unverified_guard() {
        let res = calculate_deadline("patent_invalid_admin_sue_3m", "2026-11-26", None).unwrap();
        assert_eq!(res.final_due_date, "2027-02-26");
        assert!(!res.holiday_verified);
        assert!(res.warning.unwrap().contains("[待核对]"));
    }

    #[test]
    fn test_electronic_vs_postal_oa1_service_2024_rules() {
        let elec = calculate_deadline("cnipa_oa1_electronic_4m", "2026-03-02", None).unwrap();
        assert_eq!(elec.postal_grace_days, 0);
        assert_eq!(elec.effective_base_date, "2026-03-02");
        assert_eq!(elec.final_due_date, "2026-07-02");

        let post = calculate_deadline("cnipa_oa1_postal_4m", "2026-03-02", None).unwrap();
        assert_eq!(post.postal_grace_days, 15);
        assert_eq!(post.effective_base_date, "2026-03-17");
        assert_eq!(post.final_due_date, "2026-07-17");
    }

    #[test]
    fn test_domestic_vs_foreign_appeal_and_admin_ruling_sue_period() {
        let domestic = calculate_deadline("appeal_judgment_15d", "2026-06-01", None).unwrap();
        let foreign = calculate_deadline("appeal_judgment_foreign_30d", "2026-06-01", None).unwrap();
        assert_eq!(domestic.final_due_date, "2026-06-16");
        assert_eq!(foreign.final_due_date, "2026-07-01");

        let admin_sue = calculate_deadline("admin_ruling_sue_15d", "2026-06-01", None).unwrap();
        let invalid_sue = calculate_deadline("patent_invalid_admin_sue_3m", "2026-06-01", None).unwrap();
        assert_eq!(admin_sue.final_due_date, "2026-06-16");
        assert_eq!(invalid_sue.final_due_date, "2026-09-01");
    }

    #[test]
    fn test_new_statutory_rules_workdays_and_hearing_receipt_7d() {
        // 5 workdays from 2026-09-30 crosses National Day holiday (10-01..10-07) and includes makeup workday 10-10!
        let filing = calculate_deadline("admin_ruling_filing_5wd", "2026-09-30", None).unwrap();
        assert_eq!(filing.final_due_date, "2026-10-13");

        let receipt = calculate_deadline("cnipa_invalid_hearing_receipt_7d", "2026-12-03", None).unwrap();
        assert_eq!(receipt.final_due_date, "2026-12-10");

        let preserve = calculate_deadline("preservation_reconsideration_5d", "2026-12-01", None).unwrap();
        assert_eq!(preserve.final_due_date, "2026-12-07"); // Dec 6 is Sunday -> extends to Monday Dec 7

        let foreign_ruling = calculate_deadline("appeal_ruling_foreign_30d", "2026-06-01", None).unwrap();
        assert_eq!(foreign_ruling.final_due_date, "2026-07-01");

        let ruling_3m = calculate_deadline("admin_ruling_trial_limit_3m", "2026-12-03", None).unwrap();
        assert_eq!(ruling_3m.final_due_date, "2027-03-03");
        assert!(!ruling_3m.holiday_verified);
    }

    #[test]
    fn test_list_calendar_marks_covers_2026_holidays_and_makeup() {
        let marks = list_calendar_marks("2026-09-19", "2026-10-12").unwrap();
        let makeup = marks.iter().find(|m| m.date == "2026-09-20").unwrap();
        assert_eq!(makeup.kind, "makeup_workday");
        assert!(makeup.is_workday);
        let oct1 = marks.iter().find(|m| m.date == "2026-10-01").unwrap();
        assert_eq!(oct1.kind, "holiday");
        assert_eq!(oct1.label, "国庆节");
        assert!(!oct1.is_workday);
    }
}
