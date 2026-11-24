# bridge-mqtt

对等 MQTT 物理 SIM 桥接项目。所有节点运行同一程序、同一协议：
启动时只声明**能力**，不指定"服务端/客户端"角色；某个会话由谁供卡、谁用卡，
完全由协议动态协商。

## 设计（精简版）

- **整个 MQTT 部署是一个信任域**：没有 region、没有应用层签名。安全由
  broker 账号 + TLS 承担。topic 固定为
  `bridge/v1/announce`、`bridge/v1/broadcast`、`bridge/v1/node/{id}/in`，
  回复直接按 `node_id` 寻址。
- **会话**：`Discover → Offer → SessionOpen → SessionAccept` 建链，
  `ApduReq/Resp` 与 `ControlReq/Resp` 带 `session_id + seq`，QoS 1 投递，
  接收端按消息 id 去重；`SessionClose` 释放。
- **物理卡**：纯 Rust `rm-qmi`（`features = ["qrtr"]`）+ `rm-client-core`，
  不调用 `qmicli`，不依赖外部二进制或动态库。

## 连接信息

Broker：

- host：`e8313533.ala.cn-shenzhen.emqxsl.cn`
- MQTT over TLS：`8883`（WebSocket over TLS：`8084`）

客户端账号见 `docs/mqtt-info/auth.csv`。运行时注入：

```bash
export MQTT_USERNAME='local-test'
export MQTT_PASSWORD='...'
```

## 构建与运行

```bash
cargo test
cargo build --release
cargo run -p bridge-mqtt -- --config apps/bridge-mqtt/config.toml
```

每个节点复制 `apps/bridge-mqtt/config.toml`，改 `node_id`、capabilities 和卡配置。

**卡提供者**：`capabilities = ["card_provider", "controller"]` + `[card]`
（`kind = "qmi"` 用 `rm-qmi`，`kind = "mock"` 为内存卡）。
**卡消费者**：`capabilities = ["uim_consumer", "controller"]`，不配 `[card]`，
`auto_bind = true` 会自动发现并建立会话。

## 控制台命令

| 命令 | 说明 |
| --- | --- |
| `discover` | 广播发现请求 |
| `offers` | 查看收到的卡 offer |
| `open <peer> <offer_id>` | 与指定节点建立会话 |
| `sessions` | 查看当前会话 |
| `apdu <session> <hex>` | 发送 APDU |
| `ctrl <session> <action>` | reset/power_on/power_off/connect/disconnect/atr/status |
| `close <session> [reason]` | 关闭会话 |
| `quit` | 退出 |

## 与现有 AIDL 前端集成

`bridge-mqtt-node` 提供 `CardBackend` / `UimFrontend` trait。把 `client-rs` 的 AIDL
回调实现为 `UimFrontend`（在 `on_apdu_response` 调 `uimRemoteServiceClientApduReq`），
或把 `CardBackend` 换成 `RmQmiCardBackend` 直接读物理卡。
