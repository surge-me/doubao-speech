//! 最小 multipart/form-data 解析（axum 不启用 multipart feature，自行解析）。
//!
//! 只保留 `name` 与分段原始字节；`filename`、`Content-Type` 等分段头忽略。

use std::fmt;

/// multipart 解析失败原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MultipartError {
    /// `Content-Type` 不是 `multipart/form-data`。
    NotMultipart,
    /// `Content-Type` 缺少 `boundary` 参数。
    MissingBoundary,
    /// 请求体结构非法（缺边界、缺头部结束标记等）。
    Malformed(String),
}

impl fmt::Display for MultipartError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            MultipartError::NotMultipart => f.write_str("Content-Type is not multipart/form-data"),
            MultipartError::MissingBoundary => f.write_str("multipart boundary is missing"),
            MultipartError::Malformed(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for MultipartError {}

/// 一个表单分段（只保留字段名与数据）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    pub name: String,
    pub data: Vec<u8>,
}

/// 解析后的表单（同名分段以最后一个为准）。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MultipartForm {
    parts: Vec<Part>,
}

impl MultipartForm {
    /// 取名为 `name` 的最后一个分段。
    pub fn part(&self, name: &str) -> Option<&Part> {
        self.parts.iter().rev().find(|p| p.name == name)
    }

    /// 取文本字段（按 UTF-8 宽松解码并去掉首尾空白）；不存在返回 `None`。
    pub fn field(&self, name: &str) -> Option<String> {
        self.part(name)
            .map(|p| String::from_utf8_lossy(&p.data).trim().to_string())
    }

    /// `file` 分段。
    pub fn file(&self) -> Option<&Part> {
        self.part("file")
    }
}

/// 解析 `Content-Type: multipart/form-data; boundary=...` 与请求体。
pub fn parse_multipart(content_type: &str, body: &[u8]) -> Result<MultipartForm, MultipartError> {
    let boundary = extract_boundary(content_type)?;
    let delim = format!("--{boundary}");
    let delim = delim.as_bytes();

    let mut pos = match find_delimiter(body, delim, 0) {
        Some(i) => i,
        None => {
            return Err(MultipartError::Malformed(
                "找不到 multipart 边界".to_string(),
            ));
        }
    };

    let mut parts = Vec::new();
    loop {
        pos += delim.len();
        // 结束边界：`--boundary--`
        if body[pos..].starts_with(b"--") {
            break;
        }
        // 边界后可跟可选空白（transport padding），再跟换行
        while pos < body.len() && (body[pos] == b' ' || body[pos] == b'\t') {
            pos += 1;
        }
        if body[pos..].starts_with(b"\r\n") {
            pos += 2;
        } else if body[pos..].starts_with(b"\n") {
            pos += 1;
        } else {
            return Err(MultipartError::Malformed(
                "multipart 边界后缺少换行".to_string(),
            ));
        }

        // 分段头：直到空行
        let (head_end, head_sep) = find_header_end(body, pos).ok_or_else(|| {
            MultipartError::Malformed("multipart 分段缺少头部结束标记".to_string())
        })?;
        let head = &body[pos..head_end];
        let data_start = head_end + head_sep;

        // 分段数据：直到 `\r\n--boundary` 或 `\n--boundary`
        let (data_end, next_pos) = find_part_end(body, data_start, delim)
            .ok_or_else(|| MultipartError::Malformed("multipart 分段缺少结束边界".to_string()))?;
        let data = body[data_start..data_end].to_vec();

        if let Some(name) = parse_part_name(head) {
            parts.push(Part { name, data });
        }
        pos = next_pos;
    }

    Ok(MultipartForm { parts })
}

/// 从 `Content-Type` 提取 boundary（支持带引号形式）。
fn extract_boundary(content_type: &str) -> Result<String, MultipartError> {
    let mut segments = content_type.split(';');
    let media = segments.next().unwrap_or("").trim();
    if !media.eq_ignore_ascii_case("multipart/form-data") {
        return Err(MultipartError::NotMultipart);
    }
    for seg in segments {
        let Some((key, value)) = seg.split_once('=') else {
            continue;
        };
        if !key.trim().eq_ignore_ascii_case("boundary") {
            continue;
        }
        let value = value.trim();
        let unquoted = if value.len() >= 2 && value.starts_with('"') && value.ends_with('"') {
            &value[1..value.len() - 1]
        } else {
            value
        };
        if unquoted.is_empty() {
            return Err(MultipartError::MissingBoundary);
        }
        return Ok(unquoted.to_string());
    }
    Err(MultipartError::MissingBoundary)
}

/// 在 `body[from..]` 中找 `needle`，且其后必须是合法边界结尾（`--` 或空白+换行）。
fn find_delimiter(body: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    let mut at = from;
    while let Some(i) = find_bytes(body, needle, at) {
        if is_boundary_follow(body, i + needle.len()) {
            return Some(i);
        }
        at = i + 1;
    }
    None
}

/// 边界之后的字节是否构成合法结尾（`--` 结束标记，或可选空白后换行）。
fn is_boundary_follow(body: &[u8], after: usize) -> bool {
    if body[after..].starts_with(b"--") {
        return true;
    }
    let mut i = after;
    while i < body.len() && (body[i] == b' ' || body[i] == b'\t') {
        i += 1;
    }
    body[i..].starts_with(b"\r\n") || body[i..].starts_with(b"\n")
}

/// 分段头结束位置：返回（头部结束下标, 分隔符长度）。
fn find_header_end(body: &[u8], from: usize) -> Option<(usize, usize)> {
    if let Some(i) = find_bytes(body, b"\r\n\r\n", from) {
        return Some((i, 4));
    }
    find_bytes(body, b"\n\n", from).map(|i| (i, 2))
}

/// 分段数据结束位置：返回（数据结束下标, 下一个边界起始下标）。
fn find_part_end(body: &[u8], from: usize, delim: &[u8]) -> Option<(usize, usize)> {
    let mut crlf_delim = Vec::with_capacity(delim.len() + 2);
    crlf_delim.extend_from_slice(b"\r\n");
    crlf_delim.extend_from_slice(delim);

    let mut at = from;
    while let Some(i) = find_bytes(body, &crlf_delim, at) {
        if is_boundary_follow(body, i + crlf_delim.len()) {
            return Some((i, i + 2));
        }
        at = i + 1;
    }

    let mut lf_delim = Vec::with_capacity(delim.len() + 1);
    lf_delim.extend_from_slice(b"\n");
    lf_delim.extend_from_slice(delim);
    let mut at = from;
    while let Some(i) = find_bytes(body, &lf_delim, at) {
        if is_boundary_follow(body, i + lf_delim.len()) {
            return Some((i, i + 1));
        }
        at = i + 1;
    }
    None
}

fn find_bytes(haystack: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || from >= haystack.len() {
        return None;
    }
    haystack[from..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|i| i + from)
}

/// 解析分段头里的 `Content-Disposition`，返回 `name` 参数。
fn parse_part_name(head: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(head);
    for line in text.split('\n') {
        let line = line.trim_end_matches('\r');
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim().eq_ignore_ascii_case("content-disposition") {
            return header_param(value, "name");
        }
    }
    None
}

/// 从 `Content-Disposition` 参数串取指定参数（值可带引号）。
fn header_param(value: &str, key: &str) -> Option<String> {
    for seg in value.split(';').skip(1) {
        let Some((k, v)) = seg.split_once('=') else {
            continue;
        };
        if !k.trim().eq_ignore_ascii_case(key) {
            continue;
        }
        let v = v.trim();
        let unquoted = if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
            unescape_quoted(&v[1..v.len() - 1])
        } else {
            v.to_string()
        };
        return Some(unquoted);
    }
    None
}

fn unescape_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some(next) => out.push(next),
                None => out.push(c),
            }
        } else {
            out.push(c);
        }
    }
    out
}
