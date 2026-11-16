//! B1 统一错误码（已覆盖：tasks / calendar / inbox；cases 起步）
//!
//! 格式：`CAS-<域名缩写><序号>|<人话消息>`
//! - 前端 tauriBridge 原样透传 error 字符串，UI 展示 `|` 后的人话部分即可
//! - 支持侧按 `CAS-` 前缀聚合定位；升级为结构化错误对象后本模块成为映射表
//! - 序号分段规划：1xxx=tasks 2xxx=calendar 3xxx=inbox 4xxx=cases/projects 5xxx=sync/integrations 8xxx=settings

// 部分常量为预留分段（后续域接入时启用）
#![allow(dead_code)]

pub mod codes {
    // 1xxx tasks
    pub const TASK_NOT_FOUND: &str = "CAS-1001";
    pub const TASK_INVALID_STATE: &str = "CAS-1002";
    pub const AREA_NAME_REQUIRED: &str = "CAS-1100"; // areas 隶属 GTD 1xxx 段
                                                     // 2xxx calendar
    pub const CALENDAR_NOT_FOUND: &str = "CAS-2001";
    pub const CALENDAR_INVALID_RANGE: &str = "CAS-2002";
    // 3xxx inbox
    pub const INBOX_NOT_FOUND: &str = "CAS-3001";
    pub const INBOX_INVALID_STATE: &str = "CAS-3002";
    /// 另存目标字段不合法（缺标题/缺日期/缺案件…）
    pub const INBOX_EXPORT_TARGET_INVALID: &str = "CAS-3003";
    /// 同一 operationId 已被不同参数用过：重试冲突，不是"再存一份"
    pub const INBOX_EXPORT_CONFLICT: &str = "CAS-3004";
    /// 另存过程已做的文件/资产副作用补偿失败（需人工介入，不能当成功）
    pub const INBOX_EXPORT_COMPENSATION_FAILED: &str = "CAS-3005";
    /// 便签不存在或已归档（读/改/归档/打开窗口都可能撞上）
    pub const STICKY_NOT_FOUND: &str = "CAS-3006";
    /// 便签输入不合法（颜色不在白名单、缺日程日期、投递目标不认识…）
    pub const STICKY_INVALID_INPUT: &str = "CAS-3007";
    /// 便签 CAS 冲突：同一 operationId 已用于不同参数，或版本号对不上
    pub const STICKY_CONFLICT: &str = "CAS-3008";
    /// 捕获资产不存在或文件缺失（标注原图、贴屏目标、OCR 目标都可能撞上）
    pub const CAPTURE_ASSET_MISSING: &str = "CAS-3009";
    /// OCR 引擎不合法（只接受 local / api；没有默认值）
    pub const CAPTURE_OCR_ENGINE_INVALID: &str = "CAS-3010";
    /// OCR 服务未配置（选了外部 provider 但没地址/没密钥）
    pub const CAPTURE_OCR_NOT_CONFIGURED: &str = "CAS-3011";
    // 4xxx cases/projects
    pub const CASE_NOT_FOUND: &str = "CAS-4001";
    pub const CASE_RELATION_INVALID: &str = "CAS-4006";
    pub const CASE_RELATION_DUPLICATE: &str = "CAS-4007";
    /// 枚举列越界（track / case_level / procedure_type / case_route / 三轨状态…）
    pub const CASE_ENUM_INVALID: &str = "CAS-4008";
    /// 日期列格式非法（非 YYYY-MM-DD）
    pub const CASE_DATE_INVALID: &str = "CAS-4009";
    pub const PROJECT_NOT_FOUND: &str = "CAS-4002";
    pub const PROJECT_HAS_ACTIVE_TASKS: &str = "CAS-4003";
    pub const PROJECT_NAME_REQUIRED: &str = "CAS-4004";
    pub const PROJECT_LEGAL_READONLY: &str = "CAS-4005";
    // 5xxx sync/integrations
    pub const SYNC_MATCH_FIELD_MISSING: &str = "CAS-5001";
    // 8xxx settings
    pub const SETTINGS_MISSING_FIELD: &str = "CAS-8001";
    pub const CALDAV_NOT_CONFIGURED: &str = "CAS-5002";
}

/// 组装带码错误串（供既有 `Result<T, String>` 命令签名直接返回）
pub fn err(code: &str, message: impl Into<String>) -> String {
    format!("{code}|{}", message.into())
}
