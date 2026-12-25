//! 邮件发送适配器：配置了 SMTP 走真实发送；未配置时拒绝发信，避免静默丢失验证码。
use async_trait::async_trait;
use domain::error::{DomainError, DomainResult};
use domain::ports::Mailer;
use std::pin::Pin;
use std::task::{Context, Poll};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::TcpStream;

/// 未配置 SMTP 时明确失败；不记录收件地址、主题或正文，防止验证码泄露到日志。
pub struct DevMailer;

#[async_trait]
impl Mailer for DevMailer {
    async fn send(&self, _to: &str, _subject: &str, _body: &str) -> DomainResult<()> {
        tracing::error!("邮件服务未配置 SMTP，已拒绝发送；请配置加密的 SMTP 中继");
        Err(DomainError::internal("邮件服务未配置，请联系管理员"))
    }
}

/// 极简 SMTP 客户端（AUTH LOGIN），支持三种连接方式：
/// - `secure`：隐式 TLS（SMTPS，常见 465 端口）；
/// - `starttls`：先明文建连再升级 TLS（常见 587 端口）；
/// - 两者都不开：仅允许 loopback 中继或无需认证的远程中继，禁止远程明文发送凭据。
pub struct SmtpMailer {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub from: String,
    pub secure: bool,
    pub starttls: bool,
}

enum Stream {
    Plain(TcpStream),
    Tls(Box<tokio_native_tls::TlsStream<TcpStream>>),
}

impl AsyncRead for Stream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Stream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_flush(cx),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Stream::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Stream::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

async fn read_reply<S: AsyncRead + Unpin>(rd: &mut BufReader<S>) -> DomainResult<String> {
    let mut line = String::new();
    // 多行回复（250-...）读到最后一行（250 ...）为止
    loop {
        line.clear();
        let n = rd.read_line(&mut line).await.map_err(io_err)?;
        if n == 0 {
            return Err(DomainError::invalid("SMTP 连接被对方关闭"));
        }
        if line.len() >= 4 && line.as_bytes()[3] == b' ' {
            return Ok(line.trim_end().to_string());
        }
        if line.len() < 4 {
            return Ok(line.trim_end().to_string());
        }
    }
}

fn io_err(e: std::io::Error) -> DomainError {
    DomainError::invalid(format!("SMTP IO 错误：{e}"))
}

/// 未启用 TLS 时，凭据只允许发往显式信任的 loopback 中继。
fn validate_smtp_target(host: &str, user: &str, secure: bool, starttls: bool) -> DomainResult<()> {
    if secure || starttls {
        return Ok(());
    }
    let host = host.trim();
    if host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1" {
        return Ok(());
    }
    if user.is_empty() {
        return Ok(());
    }
    Err(DomainError::internal(
        "SMTP 未启用加密：请设置 SMTP_SECURE=true（465）或 SMTP_STARTTLS=true（587），禁止远程明文发送凭据",
    ))
}

fn expect(reply: &str, codes: &[&str]) -> DomainResult<()> {
    if codes.iter().any(|c| reply.starts_with(c)) {
        Ok(())
    } else {
        Err(DomainError::invalid(format!("SMTP 拒绝：{reply}")))
    }
}

async fn tls_connect(stream: TcpStream, host: &str) -> DomainResult<Stream> {
    let connector = native_tls::TlsConnector::builder()
        .build()
        .map_err(|e| DomainError::internal(format!("SMTP TLS 初始化失败：{e}")))?;
    let connector = tokio_native_tls::TlsConnector::from(connector);
    let tls = connector
        .connect(host.trim(), stream)
        .await
        .map_err(|e| DomainError::internal(format!("SMTP TLS 握手失败（{host}）：{e}")))?;
    Ok(Stream::Tls(Box::new(tls)))
}

async fn wr<S: AsyncRead + AsyncWrite + Unpin>(
    rd: &mut BufReader<S>,
    data: &[u8],
) -> DomainResult<()> {
    rd.get_mut().write_all(data).await.map_err(io_err)?;
    rd.get_mut().flush().await.map_err(io_err)?;
    Ok(())
}

#[async_trait]
impl Mailer for SmtpMailer {
    async fn send(&self, to: &str, subject: &str, body: &str) -> DomainResult<()> {
        if self.secure && self.starttls {
            return Err(DomainError::invalid(
                "SMTP 配置错误：SMTP_SECURE 与 SMTP_STARTTLS 不能同时为 true",
            ));
        }
        validate_smtp_target(&self.host, &self.user, self.secure, self.starttls)?;
        let tcp = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(io_err)?;
        let stream = if self.secure {
            tls_connect(tcp, &self.host).await?
        } else {
            Stream::Plain(tcp)
        };
        let mut rd = BufReader::new(stream);
        expect(&read_reply(&mut rd).await?, &["220"])?;
        wr(&mut rd, b"EHLO course-service\r\n").await?;
        expect(&read_reply(&mut rd).await?, &["250"])?;

        if self.starttls {
            wr(&mut rd, b"STARTTLS\r\n").await?;
            expect(&read_reply(&mut rd).await?, &["220"])?;
            let raw = match rd.into_inner() {
                Stream::Plain(s) => s,
                Stream::Tls(_) => {
                    return Err(DomainError::internal("SMTP STARTTLS 状态异常"));
                }
            };
            let tls = tls_connect(raw, &self.host).await?;
            rd = BufReader::new(tls);
            wr(&mut rd, b"EHLO course-service\r\n").await?;
            expect(&read_reply(&mut rd).await?, &["250"])?;
        }

        if !self.user.is_empty() {
            use base64::Engine;
            let b64 = base64::engine::general_purpose::STANDARD;
            wr(&mut rd, b"AUTH LOGIN\r\n").await?;
            expect(&read_reply(&mut rd).await?, &["334"])?;
            wr(
                &mut rd,
                format!("{}\r\n", b64.encode(&self.user)).as_bytes(),
            )
            .await?;
            expect(&read_reply(&mut rd).await?, &["334"])?;
            wr(
                &mut rd,
                format!("{}\r\n", b64.encode(&self.pass)).as_bytes(),
            )
            .await?;
            expect(&read_reply(&mut rd).await?, &["235"])?;
        }
        wr(&mut rd, format!("MAIL FROM:<{}>\r\n", self.from).as_bytes()).await?;
        expect(&read_reply(&mut rd).await?, &["250"])?;
        wr(&mut rd, format!("RCPT TO:<{to}>\r\n").as_bytes()).await?;
        expect(&read_reply(&mut rd).await?, &["250", "251"])?;
        wr(&mut rd, b"DATA\r\n").await?;
        expect(&read_reply(&mut rd).await?, &["354"])?;
        let msg = format!(
            "From: {from}\r\nTo: {to}\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{body}\r\n.\r\n",
            from = self.from
        );
        wr(&mut rd, msg.as_bytes()).await?;
        expect(&read_reply(&mut rd).await?, &["250"])?;
        wr(&mut rd, b"QUIT\r\n").await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_plaintext_credentials_are_rejected() {
        assert!(validate_smtp_target("smtp.example.test", "user", false, false).is_err());
    }

    #[test]
    fn tls_modes_and_loopback_relay_are_allowed() {
        assert!(validate_smtp_target("smtp.example.test", "user", true, false).is_ok());
        assert!(validate_smtp_target("smtp.example.test", "user", false, true).is_ok());
        assert!(validate_smtp_target("127.0.0.1", "user", false, false).is_ok());
        assert!(validate_smtp_target("localhost", "user", false, false).is_ok());
        assert!(validate_smtp_target("::1", "user", false, false).is_ok());
        assert!(validate_smtp_target("smtp.example.test", "", false, false).is_ok());
    }

    #[tokio::test]
    async fn missing_mail_configuration_fails_without_echoing_message() {
        let result = DevMailer
            .send("user@example.test", "verify", "123456")
            .await;
        let error = result.expect_err("missing SMTP must not silently succeed");
        assert!(!format!("{error:?}").contains("123456"));
        assert!(!format!("{error:?}").contains("user@example.test"));
    }
}
