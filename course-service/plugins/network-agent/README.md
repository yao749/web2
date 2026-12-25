# 上网控制设备接入（v1）

> 本文为 v1 接口设计/接入说明。部署时以当前 API DTO、授权规则和设备 Agent 实现为准；示例 IP/姓名仅为文档样例，不要复制真实个人数据。设备密钥只在创建/轮换时展示一次，必须安全保管。

平台只负责保存“谁可以上网、谁不可以上网”的规则；真正的 ACL 由部署在交换机/路由器侧的轻量 Agent 拉取后执行。

这样做的原因：

- 不需要把交换机/路由器的管理口令交给平台；
- 平台不需要访问 192.168.x.x 等内网管理地址，避免 SSRF；
- 任何支持 HTTP 的设备（OpenWrt、爱快、H3C、华为、Cisco、ROS 等）都能接，只要写一个很小的轮询程序；
- 设备离线时规则不会丢，恢复后下一轮拉取自动补齐。

## 1. 教师侧：配置与下发

以下接口需要教师登录后的 `Authorization: Bearer <token>`。

### 查看配置

```http
GET /api/teacher/network/overview
```

返回配置、规则和当前生效数量。首次使用时 `device_key` 为空、`enabled=false`。

### 保存配置 / 生成设备密钥

```http
PUT /api/teacher/network/config
Content-Type: application/json

{
  "enabled": true,
  "device_name": "教学楼三层交换机",
  "poll_interval_sec": 10,
  "default_allow": true
}
```

首次保存会自动生成 32 位 `device_key`，**只在这次响应里返回一次**。后续 `GET config` 不再返回明文密钥，只返回 `has_device_key=true`。数据库只存 SHA-256 指纹，不存明文。

后续保存不传 `device_key` 会沿用旧密钥；传新值即轮换密钥（旧密钥立即失效，设备侧要同步改）。轮换时新密钥也只返回一次。

- `default_allow=true`：没有命中规则的目标默认能上网，规则只用于封禁/临时放行；
- `default_allow=false`：默认不能上网，只放行规则里的目标。适合“只允许白名单”的场景。

### 下发规则

```http
POST /api/teacher/network/rules
Content-Type: application/json

{
  "targets": [
    { "target_type": "ip",  "target": "192.168.1.99", "label": "张三" },
    { "target_type": "mac", "target": "AA:BB:CC:DD:EE:FF", "label": "李四" }
  ],
  "allow": false,
  "duration_min": 45,
  "reason": "课堂练习期间禁止访问外网"
}
```

- `allow=false` 禁止上网；`allow=true` 放行；
- `duration_min` 1~1440，到期自动失效；
- 同一 MAC/IP 已有生效规则时返回 `409`，必须先撤销再下发；并发下发由数据库唯一索引兜底，不会出现两条生效规则；
- 单次最多 100 个目标。

### 查看与撤销

```http
GET  /api/teacher/network/rules
POST /api/teacher/network/rules/:id/revoke
```

撤销后设备下一轮拉取就会拿到不含该规则的新策略（默认放行下即恢复上网）。

## 2. 设备侧：轮询策略

设备 Agent 只需要一个只读接口：

```http
GET /api/network/policy
X-Network-Key: <device_key>
```

兼容只支持 URL 的简易设备：`GET /api/network/policy?key=<device_key>`。**不推荐**，因为密钥会进代理/访问日志。

响应示例：

```json
{
  "enabled": true,
  "device_name": "教学楼三层交换机",
  "default_allow": true,
  "poll_interval_sec": 10,
  "generated_at": "2026-11-26T08:42:34Z",
  "rules": [
    {
      "id": "3afc4a5f128b4beeb9d1d0fc7424837a",
      "target_type": "ip",
      "target": "192.168.1.99",
      "label": "张三",
      "allow": false,
      "reason": "课堂练习期间禁止访问外网",
      "expires_at": "2026-11-26T08:46:47Z",
      "created_at": "2026-11-26T08:41:47Z",
      "revoked_at": null,
      "active": true
    }
  ]
}
```

设备侧执行逻辑：

1. 每 `poll_interval_sec` 秒拉一次；网络失败就沿用上一份策略，不要清空 ACL；
2. 先按目标匹配 MAC/IP；命中规则取 `allow`，没有命中取 `default_allow`；
3. 同一目标只应有一条生效规则（平台已拦截冲突）；
4. 规则到期/撤销后，从下一次拉取结果里消失，设备要恢复为 `default_allow`；
5. **`enabled=false` 表示教师关闭了上网控制**：设备应清掉所有由平台下发的 ACL/集合，恢复默认网络；
6. 只信任 `X-Network-Key`，不要把这个接口暴露到公网；设备与平台之间建议走 HTTPS 9001 或校园内网 VLAN。

## 3. 设备侧参考流程（伪代码）

```text
loop every poll_interval:
    resp = HTTPS GET /api/network/policy with X-Network-Key
    if resp.status != 200:
        keep current ACL
        sleep and continue

    if resp.enabled == false:
        clear_platform_acl()
        sleep and continue

    desired_block = targets where rule.allow == false
    desired_allow = targets where rule.allow == true
    if default_allow:
        block(desired_block); unblock(desired_allow)
    else:
        allow(desired_allow); block(everyone else)

    apply_to_device(desired_block, desired_allow)
```

`apply_to_device` 由设备厂商适配：

- OpenWrt / Linux 路由器：把 MAC/IP 写入 nftables/iptables 或 firewall4 的集合；
- 爱快 / ROS：调用其 ACL 或防火墙 API；
- H3C / 华为 / Cisco：通过 NETCONF、SSH 或厂商控制器下发 ACL；
- 支持 802.1X 的交换机：也可以把规则映射为 RADIUS/准入策略，而不是直接封 IP。

平台不内置任何厂商命令，避免把不同型号的设备写死。新增一种设备时，只增加一个 `apply_to_device` 适配器，平台接口不变。

## 4. 联调命令

```bash
# 1. 教师登录拿 token
curl -s http://127.0.0.1:9000/api/auth/login \
  -H 'Content-Type: application/json' \
  -d '{"user_id":"teacher1","password":"***","role":"TEACHER"}'

# 2. 启用并拿 device_key
curl -s -X PUT http://127.0.0.1:9000/api/teacher/network/config \
  -H "Authorization: Bearer $TOKEN" \
  -H 'Content-Type: application/json' \
  -d '{"enabled":true,"device_name":"测试交换机","default_allow":true}'

# 3. 设备侧拉取
curl -s http://127.0.0.1:9000/api/network/policy \
  -H "X-Network-Key: $DEVICE_KEY"
```

## 5. 安全边界

- 设备密钥只存 SHA-256 指纹，不存明文；新建/轮换时返回一次，之后接口不再回显；轮换后旧密钥立即失效。
- `/api/network/policy` 不返回学生姓名、学号等业务数据，只返回 MAC/IP、备注和原因。
- 平台不主动访问设备地址，因此教师配置里没有“设备 URL”字段，不存在 SSRF。
- 规则只接受合法 MAC/IP，拒绝任意字符串，避免把注入内容下发给设备。
- 建议给设备单独建一个只读账号/API token，限制它只能拉取策略，不能反向调用教师接口。
