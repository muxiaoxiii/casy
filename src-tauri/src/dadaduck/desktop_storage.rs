use crate::dadaduck::models::AndroidStorageMode;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PublishResult {
    pub content_uri: String,
    pub display_path: String,
    pub final_file_name: String,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickDirResult {
    pub cancelled: bool,
    pub tree_uri: Option<String>,
    pub display_name: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DocAccessResult {
    pub exists: bool,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, Default)]
pub struct AndroidStorageHandle;

pub fn guess_mime_type(file_name: &str) -> &'static str {
    let lower = file_name.to_ascii_lowercase();
    if lower.ends_with(".pdf") {
        "application/pdf"
    } else if lower.ends_with(".ofd") {
        "application/ofd"
    } else if lower.ends_with(".doc") {
        "application/msword"
    } else if lower.ends_with(".docx") {
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
    } else if lower.ends_with(".xls") {
        "application/vnd.ms-excel"
    } else if lower.ends_with(".xlsx") {
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
    } else if lower.ends_with(".ppt") {
        "application/vnd.ms-powerpoint"
    } else if lower.ends_with(".pptx") {
        "application/vnd.openxmlformats-officedocument.presentationml.presentation"
    } else if lower.ends_with(".wps") {
        "application/vnd.ms-works"
    } else if lower.ends_with(".rtf") {
        "application/rtf"
    } else if lower.ends_with(".txt") {
        "text/plain"
    } else if lower.ends_with(".zip") {
        "application/zip"
    } else if lower.ends_with(".rar") {
        "application/vnd.rar"
    } else if lower.ends_with(".7z") {
        "application/x-7z-compressed"
    } else if lower.ends_with(".jpg") || lower.ends_with(".jpeg") {
        "image/jpeg"
    } else if lower.ends_with(".png") {
        "image/png"
    } else if lower.ends_with(".gif") {
        "image/gif"
    } else if lower.ends_with(".tif") || lower.ends_with(".tiff") {
        "image/tiff"
    } else if lower.ends_with(".bmp") {
        "image/bmp"
    } else if lower.ends_with(".webp") {
        "image/webp"
    } else {
        "application/octet-stream"
    }
}

impl AndroidStorageHandle {
    pub fn is_available(&self) -> bool {
        false
    }

    pub async fn publish_file(
        &self,
        _temp_path: &str,
        _subdir_segments: Vec<String>,
        _file_name: &str,
        _mime_type: Option<&str>,
        _storage_mode: &AndroidStorageMode,
        _tree_uri: Option<&str>,
    ) -> Result<PublishResult, String> {
        Err("桌面端不启用 Android 存储发布接口".to_string())
    }

    pub async fn pick_directory(&self) -> Result<PickDirResult, String> {
        Err("仅 Android 支持目录授权选择".to_string())
    }

    pub async fn check_document_access(&self, location: &str) -> Result<DocAccessResult, String> {
        match std::fs::metadata(location) {
            Ok(meta) if meta.is_file() => Ok(DocAccessResult {
                exists: true,
                size_bytes: meta.len(),
            }),
            _ => Ok(DocAccessResult {
                exists: false,
                size_bytes: 0,
            }),
        }
    }

    pub async fn open_document(
        &self,
        _location: &str,
        _mime_type: Option<&str>,
    ) -> Result<(), String> {
        Err("桌面端请使用系统打开接口".to_string())
    }

    pub async fn share_document(
        &self,
        _location: &str,
        _mime_type: Option<&str>,
        _title: Option<&str>,
    ) -> Result<(), String> {
        Err("桌面端暂不支持移动分享面板".to_string())
    }

    pub async fn delete_document(&self, location: &str) -> Result<bool, String> {
        let p = std::path::Path::new(location);
        if !p.exists() {
            return Ok(true);
        }
        std::fs::remove_file(p)
            .map(|_| true)
            .map_err(|e| e.to_string())
    }

    pub async fn copy_sensitive_text(&self, _text: &str) -> Result<(), String> {
        Err("桌面端使用浏览器剪贴板接口".to_string())
    }

    pub async fn read_clipboard_text(&self) -> Result<String, String> {
        Err("桌面端使用浏览器剪贴板接口".to_string())
    }
}
