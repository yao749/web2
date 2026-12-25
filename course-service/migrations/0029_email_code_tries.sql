-- 0029: 邮箱验证码错误次数上限（防 6 位码爆破）
-- 错 5 次该码即烧毁（used=1）；配合 10 分钟有效期与 IP 限流。
ALTER TABLE email_code
  ADD COLUMN tries INT NOT NULL DEFAULT 0 AFTER used;