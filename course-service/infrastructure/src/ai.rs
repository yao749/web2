//! OpenAI 兼容接口适配器：`POST {base_url}/chat/completions`。
//! 兼容 OpenAI / DeepSeek / 通义 / 本地 Ollama 等所有走同一协议的服务。
use async_trait::async_trait;
use domain::ai::{AiAnalyzer, AiConfig, AiTextCompleter, AnalysisInput};
use domain::error::{DomainError, DomainResult};
use serde_json::{json, Value};

use crate::security::SafeDnsResolver;

pub struct OpenAiAnalyzer {
    client: reqwest::Client,
}

impl OpenAiAnalyzer {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(60))
            .connect_timeout(std::time::Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            // 保存时的 URL 白名单之外再按 DNS 结果过滤，挡住域名解析到内网的 SSRF。
            .dns_resolver(SafeDnsResolver::shared())
            .build()
            .expect("reqwest client");
        Self { client }
    }

    fn endpoint(cfg: &AiConfig) -> String {
        format!(
            "{}/chat/completions",
            cfg.base_url.trim().trim_end_matches('/')
        )
    }

    async fn chat(&self, cfg: &AiConfig, messages: Value, max_tokens: u32) -> DomainResult<String> {
        self.chat_with(&self.client, cfg, messages, max_tokens)
            .await
    }

    /// 客户端可注入仅用于测试；生产入口固定使用带安全 DNS 解析器的 client。
    async fn chat_with(
        &self,
        client: &reqwest::Client,
        cfg: &AiConfig,
        messages: Value,
        max_tokens: u32,
    ) -> DomainResult<String> {
        let mut req = client
            .post(Self::endpoint(cfg))
            .header("Content-Type", "application/json");
        if !cfg.api_key.trim().is_empty() {
            req = req.bearer_auth(cfg.api_key.trim());
        }
        let body = json!({
            "model": cfg.model.trim(),
            "messages": messages,
            "temperature": 0.4,
            "max_tokens": max_tokens,
        });
        let resp = req.json(&body).send().await.map_err(|e| {
            if e.is_timeout() {
                DomainError::internal("AI 服务响应超时，请稍后重试")
            } else if e.is_connect() {
                DomainError::internal("无法连接 AI 接口地址，请管理员检查配置")
            } else {
                DomainError::internal(format!("AI 请求失败：{e}"))
            }
        })?;

        let status = resp.status();
        if !status.is_success() {
            // 错误正文可能含上游请求标识、账号信息或密钥片段，只返回固定语义。
            let msg = match status.as_u16() {
                401 | 403 => "API Key 无效或无权限".to_string(),
                404 => "接口地址或模型名称不正确（404）".to_string(),
                429 => "AI 接口触发限流，请稍后重试".to_string(),
                500..=599 => format!("AI 服务暂时不可用（{status}），请稍后重试"),
                _ => format!("AI 接口返回异常状态（{status}），请联系管理员"),
            };
            return Err(DomainError::internal(msg));
        }

        let text = resp
            .text()
            .await
            .map_err(|e| DomainError::internal(format!("读取 AI 响应失败：{e}")))?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| DomainError::internal("AI 接口返回了无法解析的内容"))?;
        let content = v
            .get("choices")
            .and_then(|c| c.get(0))
            .and_then(|c| c.get("message"))
            .and_then(|m| m.get("content"))
            .and_then(|c| c.as_str())
            .unwrap_or("")
            .trim()
            .to_string();
        if content.is_empty() {
            return Err(DomainError::internal("AI 没有返回有效分析内容"));
        }
        Ok(content)
    }
}

impl Default for OpenAiAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl AiAnalyzer for OpenAiAnalyzer {
    async fn analyze(&self, cfg: &AiConfig, input: &AnalysisInput) -> DomainResult<String> {
        let system = if cfg.system_prompt.trim().is_empty() {
            domain::ai::DEFAULT_SYSTEM_PROMPT
        } else {
            cfg.system_prompt.trim()
        };
        let messages = json!([
            { "role": "system", "content": system },
            { "role": "user", "content": input.prompt() },
        ]);
        let text = self.chat(cfg, messages, 1200).await?;
        Ok(text.chars().take(6000).collect())
    }

    async fn test(&self, cfg: &AiConfig) -> DomainResult<()> {
        let messages = json!([
            { "role": "user", "content": "连通性测试，请只回复：OK" },
        ]);
        self.chat(cfg, messages, 16).await?;
        Ok(())
    }

    async fn vision_questions(
        &self,
        cfg: &AiConfig,
        image: &[u8],
        mime: &str,
    ) -> DomainResult<String> {
        use base64::Engine;
        let image_b64 = base64::engine::general_purpose::STANDARD.encode(image);
        let messages = json!([
            { "role": "user", "content": [
                { "type": "text", "text": domain::ai::EXAM_VISION_PROMPT },
                { "type": "image_url", "image_url": { "url": format!("data:{mime};base64,{image_b64}") } },
            ]},
        ]);
        let text = self.chat(cfg, messages, 4000).await?;
        Ok(text.chars().take(60_000).collect())
    }
}

impl OpenAiAnalyzer {
    async fn complete_messages_with(
        &self,
        client: &reqwest::Client,
        cfg: &AiConfig,
        system_prompt: &str,
        messages: &[(String, String)],
        max_tokens: u32,
    ) -> DomainResult<String> {
        let mut wire: Vec<Value> = vec![json!({
            "role": "system",
            "content": system_prompt
        })];
        for (role, content) in messages {
            let role = match role.as_str() {
                "user" => "user",
                "assistant" => "assistant",
                _ => return Err(DomainError::invalid("对话消息角色不合法")),
            };
            wire.push(json!({ "role": role, "content": content }));
        }
        let text = self
            .chat_with(client, cfg, Value::Array(wire), max_tokens)
            .await?;
        Ok(text.chars().take(12_000).collect())
    }
}

#[async_trait]
impl AiTextCompleter for OpenAiAnalyzer {
    async fn complete(
        &self,
        cfg: &AiConfig,
        system_prompt: &str,
        user_prompt: &str,
        max_tokens: u32,
    ) -> DomainResult<String> {
        let messages = json!([
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": user_prompt },
        ]);
        let text = self.chat(cfg, messages, max_tokens).await?;
        Ok(text.chars().take(12_000).collect())
    }

    async fn complete_messages(
        &self,
        cfg: &AiConfig,
        system_prompt: &str,
        messages: &[(String, String)],
        max_tokens: u32,
    ) -> DomainResult<String> {
        self.complete_messages_with(&self.client, cfg, system_prompt, messages, max_tokens)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    struct MockResponse {
        status: &'static str,
        body: String,
    }

    async fn serve_once(
        response: MockResponse,
    ) -> (String, tokio::task::JoinHandle<(String, String, String)>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buf = [0_u8; 4096];
            let header_end = loop {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0, "客户端在请求头完成前断开");
                raw.extend_from_slice(&buf[..n]);
                if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
            };
            let headers = String::from_utf8_lossy(&raw[..header_end]).to_string();
            let content_length = headers
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap();
            while raw.len() < header_end + content_length {
                let n = socket.read(&mut buf).await.unwrap();
                assert!(n > 0, "客户端在请求体完成前断开");
                raw.extend_from_slice(&buf[..n]);
            }
            let body =
                String::from_utf8_lossy(&raw[header_end..header_end + content_length]).into_owned();
            let response = format!(
                "HTTP/1.1 {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                response.status,
                response.body.len(),
                response.body
            );
            socket.write_all(response.as_bytes()).await.unwrap();
            (headers, body, addr.to_string())
        });
        (format!("http://{}", addr), handle)
    }

    fn mock_config(base_url: String) -> AiConfig {
        AiConfig {
            enabled: true,
            base_url,
            api_key: "sk-local-mock-secret".to_string(),
            model: "mock-model".to_string(),
            system_prompt: "mock-system".to_string(),
            fallback_base_url: String::new(),
            fallback_api_key: String::new(),
            fallback_model: String::new(),
        }
    }

    fn success() -> MockResponse {
        MockResponse {
            status: "200 OK",
            body: r#"{"choices":[{"message":{"content":"  OK  "}}]}"#.to_string(),
        }
    }

    #[tokio::test]
    async fn mock_openai_protocol_checks_auth_messages_and_response() {
        let (base_url, server) = serve_once(success()).await;
        let analyzer = OpenAiAnalyzer::new();
        // 仅测试专用客户端绕过生产 SSRF DNS 策略；不改变生产 reqwest client。
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let cfg = mock_config(base_url.clone());
        let text = analyzer
            .chat_with(
                &client,
                &cfg,
                json!([
                    {"role":"system","content":"mock-system"},
                    {"role":"user","content":"请只回复 OK"}
                ]),
                16,
            )
            .await
            .unwrap();
        assert_eq!(text, "OK");
        let (headers, body, addr) = server.await.unwrap();
        assert_eq!(addr, base_url.trim_start_matches("http://"));
        assert!(headers
            .to_ascii_lowercase()
            .contains("authorization: bearer sk-local-mock-secret"));
        assert!(headers
            .to_ascii_lowercase()
            .contains("content-type: application/json"));
        let request: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(request["model"], "mock-model");
        assert_eq!(request["messages"][0]["role"], "system");
        assert_eq!(request["messages"][1]["content"], "请只回复 OK");
        assert_eq!(request["max_tokens"], 16);
        assert_eq!(request["temperature"], 0.4);
        assert!(
            request.get("api_key").is_none(),
            "Key 只能放认证头，不能进请求体"
        );
    }

    #[tokio::test]
    async fn mock_openai_protocol_rejects_auth_errors() {
        let (base_url, server) = serve_once(MockResponse {
            status: "401 Unauthorized",
            body: r#"{"error":{"message":"do-not-leak-secret"}}"#.to_string(),
        })
        .await;
        let analyzer = OpenAiAnalyzer::new();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let err = analyzer
            .chat_with(&client, &mock_config(base_url), json!([]), 16)
            .await
            .unwrap_err();
        assert!(err.to_string().contains("API Key 无效或无权限"), "{err}");
        assert!(!err.to_string().contains("do-not-leak-secret"));
        server.await.unwrap();
    }

    #[tokio::test]
    async fn mock_openai_protocol_rejects_malformed_and_empty_content() {
        for response in [
            MockResponse {
                status: "200 OK",
                body: "not-json".to_string(),
            },
            MockResponse {
                status: "200 OK",
                body: r#"{"choices":[]}"#.to_string(),
            },
            MockResponse {
                status: "200 OK",
                body: r#"{"choices":[{"message":{"content":"  "}}]}"#.to_string(),
            },
        ] {
            let (base_url, server) = serve_once(response).await;
            let analyzer = OpenAiAnalyzer::new();
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            assert!(analyzer
                .chat_with(&client, &mock_config(base_url), json!([]), 16)
                .await
                .is_err());
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn mock_openai_protocol_maps_upstream_errors_without_leaking_body() {
        for (status, expected) in [
            ("403 Forbidden", "API Key 无效或无权限"),
            ("404 Not Found", "接口地址或模型名称不正确"),
            ("429 Too Many Requests", "触发限流"),
            ("500 Internal Server Error", "AI 服务暂时不可用"),
            ("502 Bad Gateway", "AI 服务暂时不可用"),
            ("503 Service Unavailable", "AI 服务暂时不可用"),
            ("418 I'm a teapot", "异常状态"),
        ] {
            let (base_url, server) = serve_once(MockResponse {
                status,
                body: r#"{"error":{"message":"do-not-leak-secret"}}"#.to_string(),
            })
            .await;
            let analyzer = OpenAiAnalyzer::new();
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let err = analyzer
                .chat_with(&client, &mock_config(base_url), json!([]), 16)
                .await
                .unwrap_err();
            assert!(err.to_string().contains(expected), "{status}: {err}");
            assert!(
                !err.to_string().contains("do-not-leak-secret"),
                "{status}: {err}"
            );
            server.await.unwrap();
        }
    }

    #[tokio::test]
    async fn mock_openai_protocol_maps_timeout_and_connect_errors() {
        let analyzer = OpenAiAnalyzer::new();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (_socket, _) = listener.accept().await.unwrap();
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        });
        let client = reqwest::Client::builder()
            .no_proxy()
            .timeout(std::time::Duration::from_millis(20))
            .build()
            .unwrap();
        let err = analyzer
            .chat_with(
                &client,
                &mock_config(format!("http://{addr}")),
                json!([]),
                16,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("响应超时"), "{err}");
        server.await.unwrap();

        // 先取得回环地址再释放监听，确保请求命中本机关闭端口。
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        drop(listener);
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let err = analyzer
            .chat_with(
                &client,
                &mock_config(format!("http://{addr}")),
                json!([]),
                16,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("无法连接 AI 接口地址"), "{err}");
    }

    #[tokio::test]
    async fn mock_openai_protocol_maps_truncated_response_body() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0_u8; 4096];
            let _ = socket.read(&mut buf).await.unwrap();
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 100\r\nConnection: close\r\n\r\n{}",
                )
                .await
                .unwrap();
        });
        let analyzer = OpenAiAnalyzer::new();
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let err = analyzer
            .chat_with(
                &client,
                &mock_config(format!("http://{addr}")),
                json!([]),
                16,
            )
            .await
            .unwrap_err();
        assert!(err.to_string().contains("读取 AI 响应失败"), "{err}");
        assert!(!err.to_string().contains("do-not-leak-secret"), "{err}");
        server.await.unwrap();
    }

    #[test]
    fn production_loopback_policy_is_not_weakened_by_mock() {
        assert!(domain::net_guard::validate_external_ai_url("http://127.0.0.1:18080/v1").is_err());
        assert!(domain::net_guard::validate_external_ai_url("http://127.0.0.1:11434/v1").is_ok());
        assert!(domain::net_guard::validate_external_ai_url("http://127.0.0.1:23456/v1").is_ok());
        assert!(domain::net_guard::validate_external_ai_url("http://127.0.0.1:23457/v1").is_err());
    }

    #[tokio::test]
    async fn mock_openai_protocol_preserves_multi_turn_messages() {
        let (base_url, server) = serve_once(success()).await;
        let analyzer = OpenAiAnalyzer::new();
        let cfg = mock_config(base_url.clone());
        // 生产 client 带安全 DNS 策略；这里使用可测试的本地请求客户端验证协议。
        let text = analyzer
            .complete_messages_with(
                &reqwest::Client::builder().no_proxy().build().unwrap(),
                &cfg,
                "课件助手",
                &[
                    ("user".to_string(), "做一份人工智能课件".to_string()),
                    ("assistant".to_string(), "已生成 6 页".to_string()),
                    ("user".to_string(), "第二页加练习".to_string()),
                ],
                128,
            )
            .await
            .unwrap();
        assert_eq!(text, "OK");
        let (_headers, body, _addr) = server.await.unwrap();
        let request: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(request["messages"][0]["role"], "system");
        assert_eq!(request["messages"][1]["content"], "做一份人工智能课件");
        assert_eq!(request["messages"][2]["role"], "assistant");
        assert_eq!(request["messages"][3]["content"], "第二页加练习");
        assert_eq!(request["messages"].as_array().unwrap().len(), 4);
    }
}
