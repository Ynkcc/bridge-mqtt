# bridge-mqtt

对等 MQTT 物理 SIM 桥接项目。所有节点运行同一程序、同一协议：
启动时只声明**能力**，不指定"服务端/客户端"角色；某个会话由谁供卡、谁用卡，
完全由协议动态协商。

## 设计（精简版）

- **整个 MQTT 部署是一个信任域**：没有 region、没有应用层签名。安全由
  broker 账号 + TLS 承担。topic 由可配置前缀与协议版本生成，并按用途分层；
  所有 `node_id` / `session_id` 都做合法性校验，`Envelope` 寻址必须与 topic 一致。
- **按卡请求**：一个节点可通过 `[[cards]]` 提供多张卡，每张卡有独立 `card_id`。
  `Discover` 可按 `card_id` / `aid` 过滤；提供者每张匹配的卡回一个 `Offer`；
  `SessionOpen` 绑定具体 `card_id`，后续 APDU/控制消息按会话路由到该卡的后端。
- **会话**：`Discover → Offer → SessionOpen → SessionAccept` 建链，
  `ApduReq/Resp` 与 `ControlReq/Resp` 带 `session_id + seq`，QoS 1 投递，
  接收端按消息 id 去重；`SessionClose` 释放。
- **物理卡**：纯 Rust `rm-qmi`（`features = ["qrtr"]`）+ `rm-client-core`，
  不调用 `qmicli`，不依赖外部二进制或动态库。

## Topic 设计

设 `{prefix}` 为配置项 `topic_prefix`（默认 `bridge`）。v2 布局按用途拆开：

| Topic | 方向 | retain | 用途 |
| --- | --- | --- | --- |
| `{prefix}/v2/presence/{node_id}` | 发布 | 是 | 节点能力/卡列表；空 payload 表示离线（LWT） |
| `{prefix}/v2/discover` | 广播 | 否 | `Discover` 请求 |
| `{prefix}/v2/node/{node_id}/inbox` | 定向 | 否 | 无会话消息，例如 `Offer` |
| `{prefix}/v2/node/{node_id}/session/{session_id}/in` | 定向 | 否 | `SessionOpen` / APDU / 控制 / 心跳 / 关闭 |

节点订阅 `presence/+`、`discover`、自身 `inbox` 和
`node/{self}/session/+/in`。`session_id` 进入 topic 后，broker 可以按会话做
ACL，运维也可以只订阅单个会话做排障；全局审计订阅 `{prefix}/#`。

所有消息都是 QoS 1，接收端按 `Envelope.id` 去重。topic 解析后会校验：
广播消息必须 `to = "*"`，定向消息必须 `to` 与 topic 中的目标节点一致，
会话 topic 还必须与 payload 的 `session_id` 一致；不一致直接丢弃并告警。
`node_id` / `session_id` 不允许 `/`、`+`、`#`、空白或控制字符，防止越权订阅。

这是破坏性升级：所有节点需同时切换到 v2。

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

主进程与 CLI 是两个独立二进制：

```bash
cargo test
cargo build --release
# 主进程（无 stdin，适合 nohup）
nohup ./target/release/bridge-mqtt --config apps/bridge-mqtt/config.toml \
  > bridge.log 2>&1 &
# 控制端（单独进程，只连接主进程的本地 socket）
./target/release/bridge-mqtt-cli discover lmi-usim   # 按 card_id 发现
./target/release/bridge-mqtt-cli offers
./target/release/bridge-mqtt-cli open <offer_id>
./target/release/bridge-mqtt-cli apdu <session> <hex>
# 不带命令则进入交互模式
./target/release/bridge-mqtt-cli
```

CLI 只连接主进程的本地 Unix socket（`control_socket`），本身不连 MQTT、不参与协议；
所有 MQTT 操作都由主进程用自身的会话状态执行。因此多次 CLI 调用之间会话仍然有效。
CLI 默认 socket 为 `/tmp/bridge-mqtt.sock`，可用 `--socket` 覆盖（需与主进程配置一致）。

每个节点复制 `apps/bridge-mqtt/config.toml`，改 `node_id`、capabilities 和 `[[cards]]`。

**卡提供者**：`capabilities = ["card_provider", "controller"]` + 一个或多个 `[[cards]]`
（`kind = "qmi"` 用 `rm-qmi`，`kind = "mock"` 为内存卡），每个 `id` 即协议里的 `card_id`。
**卡消费者**：`capabilities = ["uim_consumer", "controller"]`，不配 `[[cards]]`，
`auto_bind = true` 会自动发现并建立会话。

## 控制台命令

| 命令 | 说明 |
| --- | --- |
| `cards` | 查看本节点提供的卡 |
| `discover [card_id|-] [aid|-]` | 按 card_id / AID 过滤广播（`-` 不过滤） |
| `offers` | 查看收到的卡 offer（含 card_id） |
| `sessions` | 查看主进程的会话及绑定卡 |
| `open <offer_id>` | 绑定到该 offer 的卡 |
| `apdu <session> <hex>` | 向会话绑定的卡发 APDU |
| `ctrl <session> <action>` | reset/power_on/power_off/connect/disconnect/atr/status |
| `close <session> [reason]` | 关闭会话 |
| `quit` | 退出 |

## UIM Remote 前端

`[frontend] kind` 可选 `log`（旧行为）、`aidl`、`hidl`：

- `crates/uim-frontend-common`：卡发现/会话绑定、APDU 排队与 `seq` 关联、
  `CONN_AVAILABLE → CARD_INSERTED → CARD_RESET+ATR` 推卡时序。
- `crates/uim-frontend-aidl`：`rsbinder` + vendored QTI AIDL，直连
  `IUimRemoteServiceClient/uimRemoteClient0|1`，不依赖 `libbinder_ndk.so`。
- `crates/uim-frontend-hidl`：HIDL 1.0 通过 `native/` 的 C++ hwbinder shim 接入。
  真机构建（含 AIDL，产物在 `target/aarch64-linux-android/release/`）：
  ```bash
  AOSP_ROOT=/home/ynk/Projects/aosp \
  SOFTSIM_ROOT=/home/ynk/Projects/cloud_sim/softsim \
  cargo ndk -t aarch64-linux-android --platform 35 build --release \
    -p bridge-mqtt --features bridge-mqtt/hidl
  ```
  宿主类型检查可用 `UIM_HIDL_SKIP_LINK=1`；不启用 `hidl` feature 时交叉编译
  只含 AIDL/`log` 前端。

厂商特有逻辑（如一加 ColorOS 的 vSIM 标记）不在这些通用前端内。
