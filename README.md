# bridge-mqtt

区域互信的 MQTT 物理 SIM 桥接项目。所有节点运行同一套程序、同一套协议：
启动时只声明**能力**，不指定"服务端/客户端"角色；某个会话中由谁提供卡、
谁使用卡，完全由 MQTT 协议动态协商。

## 设计

- **统一节点**：`Node` 同时具备 announce / discover / offer / session / apdu /
  control 能力，角色是会话级的，不是进程级的。
- **区域互信**：每条消息都有基于区域共享密钥的 HMAC proof（`Envelope.proof`），
  接收方在解析业务内容前先验证；MQTT 凭证只负责传输层接入。
- **精确控制**：所有请求都带 `session_id` + `seq`，QoS 1 投递，接收端按消息 id
  去重；控制面与数据面分离（`ControlReq/Resp` 与 `ApduReq/Resp`）。
- **动态发现**：retained announce 广播节点能力；`Discover` → `Offer` →
  `SessionOpen` → `SessionAccept` 建立会话，`Heartbeat` 保活，`SessionClose` 释放。

Topic 布局（`bridge/v1/{region}/...`）：

| Topic | 用途 |
| --- | --- |
| `announce` | 节点能力公告（retained） |
| `broadcast` | 区域广播（Discover） |
| `node/{id}/in` | 节点专属收件箱（全部单播协议消息） |

## 连接信息

Broker（来自 `mqtt连接信息.md`）：

- host：`e8313533.ala.cn-shenzhen.emqxsl.cn`
- MQTT over TLS：8883
- WebSocket over TLS：8084

MQTT 客户端用户名/密码由环境注入（部署 API Key/Secret 仅用于 HTTP 管理 API，
不用于 MQTT 连接）：

```bash
export MQTT_USERNAME='...'
export MQTT_PASSWORD='...'
export MQTT_BRIDGE_SECRET='区域共享密钥'
```

## 构建与运行

```bash
cargo test
cargo build --release
cargo run -p bridge-mqtt -- --config apps/bridge-mqtt/config.toml
```

每个节点复制一份 `config.toml`，修改 `region` / `node_id` / `secret` /
`[broker]`。同一区域的节点必须使用相同 `secret`。

### 卡提供者节点

```toml
[frontend]
capabilities = ["card_provider", "controller"]
auto_bind = false

[card]
kind = "qmi"
qmicli = "/data/local/tmp/libqmi-android/bin/qmicli"
lib_path = "/data/local/tmp/libqmi-android/lib"
slot = 2
channel = 1
aid = "A0000000871002FF86FFFF89FFFFFFFF"
```

### 卡消费者节点

```toml
[frontend]
capabilities = ["uim_consumer", "controller"]
auto_bind = true
# 不配置 [card]
```

`auto_bind = true` 时节点会周期性 discover，收到 offer 后自动建立一条会话。
也可以关闭自动绑定，用控制台命令精确控制。

## 控制台命令

| 命令 | 说明 |
| --- | --- |
| `discover` | 广播发现请求 |
| `offers` | 查看已收到的卡 offer |
| `open <peer> <offer_id>` | 与指定节点建立会话 |
| `sessions` | 查看当前会话 |
| `apdu <session> <hex>` | 发送 APDU（返回 seq，用日志观察响应） |
| `ctrl <session> <action>` | 发送控制命令（reset/power_on/power_off/connect/disconnect/atr/status） |
| `close <session> [reason]` | 关闭会话 |
| `quit` | 退出 |

## 与现有 AIDL 前端集成

`bridge-mqtt-node` 提供 `CardBackend` 和 `UimFrontend` trait：

- 把现有 `client-rs` 的 AIDL 回调实现为 `UimFrontend`，在 `on_apdu_response`
  中调用 `uimRemoteServiceClientApduReq`。
- 把 QMI/TCP 物理卡访问实现为 `CardBackend`，内置了 `QmiCardBackend`；
  也可复用 `softsim/backends/bridge/client-rs` 的 `secure_channel` 做端到端加密。

当前版本先用 `LoggingFrontend` 和 `MockCardBackend`/`QmiCardBackend` 打通协议。
