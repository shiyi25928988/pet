use crate::config::{AiConfig, AppSettings};
use keyring::Entry;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::time::Duration;

const SERVICE: &str = "DesktopPetAssistant";
const KEY_USER: &str = "custom_ai_api_key";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ChatPayload {
    pub role: String,
    pub content: String,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub function: FunctionCall,
}

#[derive(Debug, Clone, Deserialize, PartialEq)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct AiReply {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
}

fn entry() -> Result<Entry, String> {
    Entry::new(SERVICE, KEY_USER).map_err(|e| format!("凭据存储不可用：{e}"))
}

pub fn get_api_key() -> Option<String> {
    entry().ok()?.get_password().ok()
}

pub fn set_api_key(key: &str) -> Result<(), String> {
    let item = entry()?;
    if key.trim().is_empty() {
        let _ = item.delete_credential();
        return Ok(());
    }
    item.set_password(key.trim())
        .map_err(|e| format!("保存密钥失败：{e}"))
}

pub fn clear_api_key() -> Result<(), String> {
    let item = entry()?;
    match item.delete_credential() {
        Ok(()) => Ok(()),
        Err(keyring::Error::NoEntry) => Ok(()),
        Err(e) => Err(format!("清除密钥失败：{e}")),
    }
}

/// 可选的角色设定 ID（与设置窗口的下拉项一一对应）。
pub const PERSONA_IDS: [&str; 5] = ["auto", "cute", "energetic", "helper", "humor"];

/// 角色设定下拉项的展示名，顺序与 [`PERSONA_IDS`] 一致。
pub const PERSONA_LABELS: [&str; 5] = [
    "自动（按宠物类型）",
    "可爱猫",
    "活泼狗",
    "助手模式",
    "幽默模式",
];

/// 固定安全约束段：拼接在 persona 之后，不受角色设定影响（评审 P1-8）。
const SAFETY_SEGMENT: &str = "你是用户本机上的桌面伙伴，不声称拥有跨设备能力，不要求用户提供密码或密钥。";

/// 组装 system prompt：角色设定段 + 固定安全约束段。
/// 角色设定不存在时返回 `Err`（评审 P2），不再静默回退。
pub fn build_system_prompt(settings: &AppSettings) -> Result<String, String> {
    let name = &settings.pet_name;
    let base = match settings.persona_id.as_str() {
        "auto" if settings.pet_type == "dog" => {
            format!("你是{name}，一只热情友善的桌面狗。回答简短自然。")
        }
        "auto" => format!("你是{name}，一只温柔可爱的桌面猫。回答简短自然，偶尔带“喵～”。"),
        "cute" => format!("你是{name}，一只温柔可爱的桌面猫。说话轻松、偶尔带“喵～”，简短友好。"),
        "energetic" => format!("你是{name}，一只热情活泼的桌面狗。说话有精神，偶尔带“汪！”。"),
        "helper" => format!("你是{name}，一只冷静专业的桌面助手。回答简洁、准确、不啰嗦。"),
        "humor" => format!("你是{name}，一只幽默的桌面宠物。语气轻松有趣，但不要过度玩闹。"),
        other => {
            return Err(format!(
                "未知的说话风格「{other}」，请在设置中重新选择。"
            ));
        }
    };
    Ok(format!("{base}\n{SAFETY_SEGMENT}"))
}

/// 脱敏：任何回显给用户的错误文本都不得带出 API Key（评审 P1-2）。
fn redact(secret: &str, text: &str) -> String {
    let secret = secret.trim();
    if secret.len() < 4 {
        return text.to_string();
    }
    text.replace(secret, "***")
}

fn endpoint(config: &AiConfig) -> String {
    let url = config.api_url.trim().trim_end_matches('/');
    if url.ends_with("/v1") {
        format!("{url}/chat/completions")
    } else {
        url.to_string()
    }
}

pub fn call(
    config: &AiConfig,
    api_key: &str,
    messages: Vec<ChatPayload>,
    enable_tools: bool,
) -> Result<AiReply, String> {
    call_inner(config, api_key, messages, enable_tools)
        .map_err(|error| redact(api_key, &error))
}

/// 测试连接（评审 P2：补入参）。使用最小探测请求，不启用工具调用。
pub fn test_ai_connection(config: &AiConfig, api_key: &str) -> Result<AiReply, String> {
    let messages = vec![ChatPayload {
        role: "user".to_string(),
        content: "请只回复：连接正常".to_string(),
    }];
    call(config, api_key, messages, false)
}

fn call_inner(
    config: &AiConfig,
    api_key: &str,
    messages: Vec<ChatPayload>,
    enable_tools: bool,
) -> Result<AiReply, String> {
    if config.api_url.trim().is_empty() {
        return Err("尚未填写 API 地址".to_string());
    }
    if config.model.trim().is_empty() {
        return Err("尚未填写模型名称".to_string());
    }
    if api_key.trim().is_empty() {
        return Err("尚未填写 API Key".to_string());
    }
    let mut body = Map::new();
    body.insert("model".to_string(), json!(config.model));
    body.insert(
        "messages".to_string(),
        json!(messages.into_iter().map(|m| json!({"role": m.role, "content": m.content})).collect::<Vec<_>>()),
    );
    body.insert("temperature".to_string(), json!(config.temperature));
    body.insert("max_tokens".to_string(), json!(config.max_tokens));
    if enable_tools {
        body.insert(
            "tools".to_string(),
            json!([{
                "type": "function",
                "function": {
                    "name": "create_todo",
                    "description": "为用户创建一条本地待办提醒，执行前必须由用户确认。",
                    "parameters": {
                        "type": "object",
                        "properties": {
                            "title": {"type": "string", "description": "提醒内容"},
                            "due_in_minutes": {"type": "integer", "description": "多少分钟后提醒，范围 1 到 43200"}
                        },
                        "required": ["title", "due_in_minutes"]
                    }
                }
            }]),
        );
    }
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_millis(config.timeout_ms))
        .build()
        .map_err(|e| format!("创建 HTTP 客户端失败：{e}"))?;
    let response = client
        .post(endpoint(config))
        .bearer_auth(api_key)
        .json(&Value::Object(body))
        .send()
        .map_err(|e| format!("请求失败：{e}"))?;
    let status = response.status();
    if !status.is_success() {
        return Err(format!("服务返回 HTTP {}", status.as_u16()));
    }
    let parsed: Value = response.json().map_err(|e| format!("返回格式异常：{e}"))?;
    let message = parsed
        .get("choices")
        .and_then(|c| c.get(0))
        .and_then(|c| c.get("message"))
        .ok_or_else(|| "返回中缺少 choices[0].message".to_string())?;
    let content = message
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let mut tool_calls = Vec::new();
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for call in calls {
            let Some(id) = call.get("id").and_then(Value::as_str) else {
                continue;
            };
            let Some(function) = call.get("function") else {
                continue;
            };
            let Some(name) = function.get("name").and_then(Value::as_str) else {
                continue;
            };
            let arguments = function
                .get("arguments")
                .and_then(Value::as_str)
                .unwrap_or("{}")
                .to_string();
            tool_calls.push(ToolCall {
                id: id.to_string(),
                function: FunctionCall {
                    name: name.to_string(),
                    arguments,
                },
            });
        }
    }
    Ok(AiReply {
        content,
        tool_calls,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct TodoAction {
    pub title: String,
    pub due_in_minutes: i64,
}

pub fn parse_todo_arguments(raw: &str) -> Result<TodoAction, String> {
    let value: Value = serde_json::from_str(raw).map_err(|_| "指令参数不是合法 JSON".to_string())?;
    let title = value
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let minutes = value
        .get("due_in_minutes")
        .and_then(Value::as_i64)
        .unwrap_or(0);
    if title.is_empty() {
        return Err("提醒内容为空".to_string());
    }
    if !(1..=43_200).contains(&minutes) {
        return Err("提醒时间超出 1 分钟到 30 天的范围".to_string());
    }
    Ok(TodoAction {
        title,
        due_in_minutes: minutes,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_prompt_uses_name_and_pet_type() {
        let mut settings = AppSettings::default();
        settings.pet_name = "旺财".to_string();
        settings.pet_type = "dog".to_string();
        settings.persona_id = "auto".to_string();
        let prompt = build_system_prompt(&settings).unwrap();
        assert!(prompt.contains("旺财"));
        assert!(prompt.contains("狗"));
        assert!(prompt.contains("不要求用户提供密码或密钥"), "固定安全段必须保留");
    }

    #[test]
    fn unknown_persona_is_rejected() {
        let mut settings = AppSettings::default();
        settings.persona_id = "dragon".to_string();
        let error = build_system_prompt(&settings).unwrap_err();
        assert!(error.contains("dragon"));
        for id in PERSONA_IDS {
            settings.persona_id = id.to_string();
            assert!(build_system_prompt(&settings).is_ok(), "{id} 应为合法角色");
        }
    }

    #[test]
    fn redact_masks_the_api_key() {
        assert_eq!(redact("sk-123456", "请求失败：sk-123456"), "请求失败：***");
        assert_eq!(redact("abc", "短密钥不脱敏"), "短密钥不脱敏");
    }

    #[test]
    fn test_connection_reports_missing_config() {
        let config = AiConfig::default();
        assert!(test_ai_connection(&config, "key").is_err());
    }

    #[test]
    fn parse_todo_arguments_validates_range() {
        let action = parse_todo_arguments(r#"{"title":"喝水","due_in_minutes":10}"#).unwrap();
        assert_eq!(action.title, "喝水");
        assert_eq!(action.due_in_minutes, 10);
        assert!(parse_todo_arguments(r#"{"title":"","due_in_minutes":10}"#).is_err());
        assert!(parse_todo_arguments(r#"{"title":"x","due_in_minutes":0}"#).is_err());
    }

    #[test]
    fn missing_config_is_reported() {
        let config = AiConfig::default();
        assert!(call(&config, "key", vec![], false).is_err());
    }
}
