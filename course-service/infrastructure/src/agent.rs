//! 教师本地 Agent Bridge 客户端。
//! Bridge 运行在教师电脑上，默认只监听 127.0.0.1；课程服务通过回环地址访问。
use async_trait::async_trait;
use domain::ai::{AgentManifest, AgentRunResult, LocalAgentClient, TeacherAiConfig};
use domain::error::{DomainError, DomainResult};
use serde_json::{json, Value};

use crate::security::SafeDnsResolver;

pub struct HttpLocalAgent {
    client: reqwest::Client,
}

impl HttpLocalAgent {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(120))
            .connect_timeout(std::time::Duration::from_secs(5))
            .redirect(reqwest::redirect::Policy::none())
            .dns_resolver(SafeDnsResolver::shared())
            .build()
            .expect("reqwest client");
        Self { client }
    }

    fn url(cfg: &TeacherAiConfig, path: &str) -> String {
        format!("{}{}", cfg.agent_url.trim().trim_end_matches('/'), path)
    }

    fn req(
        &self,
        cfg: &TeacherAiConfig,
        method: reqwest::Method,
        path: &str,
    ) -> reqwest::RequestBuilder {
        let mut req = self.client.request(method, Self::url(cfg, path));
        if !cfg.agent_token.trim().is_empty() {
            req = req.bearer_auth(cfg.agent_token.trim());
        }
        req
    }

    async fn parse_error(resp: reqwest::Response) -> DomainError {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        let snippet: String = text.chars().take(160).collect();
        match status.as_u16() {
            401 | 403 => DomainError::internal("本地 Agent 令牌无效或没有权限"),
            404 => DomainError::internal("本地 Agent 接口不存在（404），请检查地址和版本"),
            429 => DomainError::internal("本地 Agent 触发限流，请稍后重试"),
            _ => DomainError::internal(format!("本地 Agent 返回 {status}：{snippet}")),
        }
    }
}

impl Default for HttpLocalAgent {
    fn default() -> Self {
        Self::new()
    }
}

#[async_trait]
impl LocalAgentClient for HttpLocalAgent {
    async fn manifest(&self, cfg: &TeacherAiConfig) -> DomainResult<AgentManifest> {
        let resp = self
            .req(cfg, reqwest::Method::GET, "/v1/manifest")
            .timeout(std::time::Duration::from_secs(8))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    DomainError::internal("本地 Agent 连接超时，请确认 Bridge 已启动")
                } else if e.is_connect() {
                    DomainError::internal("无法连接本地 Agent，请先在教师电脑启动 Bridge")
                } else {
                    DomainError::internal(format!("本地 Agent 请求失败：{e}"))
                }
            })?;
        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }
        let text = resp
            .text()
            .await
            .map_err(|e| DomainError::internal(e.to_string()))?;
        serde_json::from_str::<AgentManifest>(&text)
            .map_err(|_| DomainError::internal("本地 Agent 的 manifest 不是合法 JSON"))
    }

    async fn run(
        &self,
        cfg: &TeacherAiConfig,
        skill: &str,
        input_json: &str,
    ) -> DomainResult<AgentRunResult> {
        let input: Value = serde_json::from_str(input_json)
            .map_err(|_| DomainError::invalid("AI 助手上下文不是合法 JSON"))?;
        let path = format!("/v1/skills/{}/run", skill.trim());
        let resp = self
            .req(cfg, reqwest::Method::POST, &path)
            .json(&json!({ "input": input }))
            .send()
            .await
            .map_err(|e| {
                if e.is_timeout() {
                    DomainError::internal("本地 Agent 执行超时（120s）")
                } else if e.is_connect() {
                    DomainError::internal("无法连接本地 Agent，请确认 Bridge 已启动")
                } else {
                    DomainError::internal(format!("本地 Agent 请求失败：{e}"))
                }
            })?;
        if !resp.status().is_success() {
            return Err(Self::parse_error(resp).await);
        }
        let text = resp
            .text()
            .await
            .map_err(|e| DomainError::internal(e.to_string()))?;
        let v: Value = serde_json::from_str(&text)
            .map_err(|_| DomainError::internal("本地 Agent 返回了无法解析的内容"))?;
        let out = v
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if out.is_empty() && v.get("patch").is_none() {
            return Err(DomainError::internal("本地 Agent 没有返回内容"));
        }
        let patch_json = v.get("patch").and_then(|p| {
            if p.is_null() {
                None
            } else if p.is_string() {
                p.as_str().map(str::to_string)
            } else {
                serde_json::to_string(p).ok()
            }
        });
        Ok(AgentRunResult {
            text: out.chars().take(12_000).collect(),
            patch_json,
        })
    }
}
