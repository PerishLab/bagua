# Bagua

开工、交付与关闭 Issue 前阅读 [PerishLab delivery governance](https://github.com/PerishLab/.github/blob/main/GOVERNANCE.md)。组织级 Issue、拉取请求、验收、版本与发布政策以它为准；本文件只保留 Bagua 封域章程与硬约束，禁止复写组织法源。

## Question

如何把 tmux 已成熟的 session / process / terminal / client 模型收成一份显式所有权的持久终端工作区，同时不把上游文件翻译成产品、不把能力选择与可执行契约混进宿主平台？此前这些成本落在 tmux 运维与脚本、以及各产品会话各自重建的 PTY、几何与控制面上。Bagua 用 Plectron 式能力选择、可执行契约与成批实质能力承接该边界：成熟模型先划权责与依赖，实验只挑战剩余选择；已声明的消费者行为必须保留；受支持子集、故意排除与未核验行为必须分开。Issue #6 确立 Linux 源码边界、#5 跟踪首次 Linux 产品闭合；Issue #14 确立 Windows x86_64 原生源码边界、#86 跟踪首次声明的 Windows x86_64 发布与安装。

## Responsibility

依赖方向自 CLI 与组合指向 protocol、模型与引擎。直接消费者点名拥有契约；内部 crate 不是独立发布的 SDK。终端语义与工作区策略属 Bagua；共享机制交回既有域主人。Linux x86_64 与 Windows x86_64（`x86_64-pc-windows-msvc`）拥有持久本地 host、机器控制 CLI 与交互 client，并在 `plumb.toml` 中同为声明发布目标。Wharf 拥有 `releases.bagua.perish.uk` 上的归档、管理器、身份绑定与完整分发。Plumb 拥有仓库治理与 Guard。

核心对象与 crate：

- `terminal`：VT 解释、screen 状态、mode、history、input encoding 与 snapshot；不拥有 workspace、client 或 OS 进程。
- `pty`：原生伪终端、进程关联、字节、resize、退出观察与回收；不解释 VT，不拥有 session。
- `workspace`：session / window / pane 身份、唯一所有权、layout 与状态迁移；不做原生 IO 或绘制。
- `protocol`：request、result、event、subscription 与同步；不执行命令，不持有原生资源。
- `client`：本地输入、终端能力、viewport、selection、copy 与呈现；不拥有被托管进程。
- `lib`（`bagua`）：组合持久 host 及其有界执行。
- `cli`：命令语法、启动与结果呈现；交互与机器 client 消费同一命令语义。

World 拥有权威对象树与 ID 分配。session 几何与 terminal 屏幕范围是不同所有者类型，在组合处映射。Codex 是普通消费者，无 agent loop 或核心特例。

## Invariants

### 身份、几何与生命周期

修订属于一条连接内的 target；client 改连另一 host 必须从新的同步游标开始。缺失增量历史必须给完整 snapshot。过期或异 target 更新不得替换已安装状态。这些契约在真实传输资格之前不冻结 wire encoding。

Snapshot 是只读副本，不是第二份可写权威。window / pane 所有权唯一；同一 World 内 ID 不复用。关闭最后 pane 移除其 window；移除最后 window 移除 session。受信原生结果走 World 观察，不走 client 命令。成功启动的 pane 在 exit、PTY EOF、输入完成与原生回收之后由 host 自动退役。exit code 与 signal 不保留普通 pane。启动失败与原生故障必须可诊断。session 退役结束已附着 client，不停 host 或其他应用。已退役 ID 不得被迟到结果重建。模型退役返回精确 cleanup intent；host 在真实原生完成前保留资源保管。

client 断开或崩溃不得关闭持久 host 或其应用进程。host 退出、进程退出、pane 关闭与 session 销毁是彼此独立的迁移。保留任意进程并在 host 重启后恢复终端状态，不在第一份契约内。名称是校验过的元数据；World 独占身份分配与原子 entry。显示序号由当前 window 顺序派生，永不替代 ID。具名 entry 是有别于 v0.1.0 的源码契约。

### 观察与控制

加入永不取得控制。观察者 viewport 报告只更新本连接状态。取得与转移在改变自动几何前必须校验接收方 viewport。显式固定取得可从对现有 layout 过小的 viewport 回收控制。layout 使用 1 个分隔单元格、每 pane 最少 2 列 1 行；比例、上限与失败原子性属 workspace 模型。

每个 session 恰好一个 control client。其余连接观察，且不得隐式取得控制。对称窗格锁让 controller 当前焦点 pane 对外来 `--manage` 管理方 Quick-Fail `Busy`；显式 `Lease` 带单调 fencing `generation`，连接断开释放无截止租约，TTL 由 host `tick` 到期回收。`bagua --manage <session> [--lease <generation>]`、`bagua lock <pane> [--ttl <secs>]` 与 `bagua unlock <pane> [--force]` 是非阻塞失败；仅 controller 可用 `--force` 解除他人租约，普通观察者仍只读。显式接管比较期望的当前所有者，校验已加入的接收方与 viewport，再原子改控制并移除被挤出的成员。模型应用前失败则保留旧 controller。被挤出的交互 client 离开并恢复 TTY；不得随之退役 host 或应用。未知已应用结果沿用既有 no-replay。普通占用 entry 提供 Take / Observe / Cancel；`--take` 显式，`--observe` 永不请求控制。转移显式；所有者断开释放控制。自动几何来自 control client；观察者有独立 viewport。固定几何必须显式。header 偏好单独不授予权威；controller 经显式操作采纳，观察者跟随实际 session inset。观察者偏好不授予几何权威。本地拖选不授予控制。键盘绑定是有界 client 偏好，不是程序执行或控制权威。原生 PTY foreground context 是观察，不是 workspace 权威，也不是检查任意进程的许可。

### 协议、事件与订阅

操作与终端输入契约经同一 protocol request envelope 消费。纯求值器报告已应用模型状态或已接受原生 intent；二者都不是已完成原生效果的证据。completion、process 与 presentation 事件保持分离。replica 在提交状态或游标前绑定 target、baseline 与 payload 内部 revision。Latest 是单一待呈现槽；可靠事件与 PTY 字节不得走该可丢弃通道。subscription 绑定 host 连接，要求 target-session 成员资格，最多保留 64 个互异精确 target；`Target::Session` 订阅对全 session 交付 `Catalog` 与 `Message::Process`，并将 `Screen`/`Patch` 视图呈现限定在当前选中 window（显式 `Target::Window` 与 `Target::Pane` 订阅继续交付对应目标视图）。target 退役后取消仍有意义。resume revision 不构成保留历史；baseline 不可用时 host 必须给完整 snapshot，并核验真实 subscription、传输与字节预算执行。

host 拥有权威终端状态，client 绘制。不得为迁就慢 client 丢弃 PTY 字节。视图更新可在显式 revision 下合并，几何、窗格拓扑或选中 window 变更时 `Message::Catalog` 始终先于新视图呈现发布，其余常规修订与视图保持有界轮转防饿死；主屏 pane 在尺寸变更后 500 ms 窗口内若未见原生 DEC `?2026` 同步帧却发生整屏/历史擦除或 `RIS`，host 对呈现施加滑动 45 ms 静默（伴随历史滚入突发时扩展至 200 ms 并在同一硬上限内续持滚入突发）且硬上限 2500 ms 的有界重放暂留（立即响应 `Command::Inspect`，并在静默到期、上限到达、用户准入输入、切入副屏、激活 `?2026`、EOF/退出/退役或新尺寸变更时即刻释放），未触发擦除的普通缩放保持零额外延迟；实时呈现与暂留快照仅采集可见屏帧而不克隆 `History` 索引，历史分页按需读取；可靠控制、进程结果与呈现仍是不同事实。裁剪与有界工作不得依赖未检查的无符号减法，也不得依赖对端及时排空输出。连接使用递增 request ID 与显式输出准入。仅 presentation 合并，并带有界轮转序列化。重连启动新的 actor/cursor，不授权 replay。`inspect` 在结束前返回完整 screen 与 process 事实（`inspect --text` 渲染可读摘要与可见行，与 `--json` 互斥）。事件只接纳 enum code 与数值事实；用户文本、argv/environment/cwd、终端输入输出/剪贴板与原始错误信息不得进入。源码追踪停在函数声明，远离 per-key / frame / poll 路径。client request ID 属于带入 TUI 的实际连接 Context。host 原生 ID 留在其自身 run；附着已有 host 不得发明跨进程身份或因果。wire 身份与 context 是 protocol 数据；原生 `PathBuf` / 进程访问留在 PTY adapter。

wire14 采用 `0x8E` 二进制分帧（保留 JSON 读取回退以兼容旧 host 排空升级），为热路径呈现引入基于 `Replica::Delta` 的行段增量 `Message::Patch`（baseline 缺失、几何变更或超半屏脏单元自动回退完整 `Message::Screen`，`Command::Inspect` 始终交付完整 `Message::Screen` 与 `Message::Process`，订阅呈现对未变 `Message::Process` 去重），并承接 `Command::Shell { pane, cwd }`、显式 header 边、automatic-name 标志、每次运行的 host `instance` nonce、`CompatibilityWitness`（`schema`、`min`、`release`）、分平台 `Upgrade` 能力、可靠 `Message::Lifecycle`、`Command::Status` 与 `Command::Drain`。Windows host 在 `Hello` 与 `Status` 依据自身会话报告 `isolated`，Session 0 为 true。客户端状态栏显示 `[session-0]`，模板字段 `host.isolated` 在隔离时为 `1`，其余为空。默认 `enter` 附着在 OS peer 认证与 `CompatibilityWitness` 匹配时允许跨二进制 attach，并露出 `[host-drift]`；`--strict-image` 强制精确可执行文件身份，缺失或不匹配 witness 闭失败。

`status` 的 `Diagnostics.telemetry` 报告 host、PTY 传输、terminal（含已应用尺寸变更、纯垂直变更、主屏历史滚入行数、整屏/历史擦除与首次历史浏览打开计数）与 IPC 的进程内数值计数和延迟直方图，`Diagnostics.transitions` 保留最近最多 16 条纯数值窗格尺寸迁移及缩扩后有界窗口内的 PTY 突发与呈现帧摘要。启用 `[locus]` 后，host 和交互 client（含原始尺寸通知、已上报尺寸请求、临时尺寸投影帧与历史读取计数，以及离散 `resize` 请求收据）在 15 秒活动窗口及正常退出时提交数值计数与分位数，空闲窗口不提交指标。Linux 由文件描述符与工作截止时间唤醒，Windows 等待全部活跃原生事件。keeper Describe 在 host 上有界异步完成。

### 终端、PTY、历史与平台

`PROFILE`、`EXCLUDED`、资源常量与可执行测试拥有精确 VT 范围。依赖关闭增长中的 OSC buffer；未经资源契约再资格不得传递启用该 feature。受限 `OSC 8` 超链接旁路仅接纳 `<= 2048` 字节、纯可打印 ASCII（排除空白、控制字节、`\x1b` 与 `\`）的 `http://` 与 `https://` URI，按每屏最多 `64` 条去重并在未引用槽回收后再拒绝超限链接。隔离 callback adapter 只保留上游 trait 签名；event 与 query 策略留在该 Ectropy 边界外的 Bagua 源码。完整 grapheme shaping、history reflow、DECAWM 切换以及超出已声明 flag-1 子集的键盘增强不在当前 profile 内；保留显式不支持报告与拒绝，不得声称完整 VT 覆盖。

terminal 与 PTY 托管于 Linux x86_64（Unix PTY）与 Windows x86_64（ConPTY over overlapped pipes），使用显式启动数据、有界非阻塞 IO 与直接子进程退役/回收。EOF、exit 与 closure 是独立事实。退役关闭 PTY handle 并 signal 或终止所拥有的直接子进程，不承诺任意后代回收。host 必须在退役后继续驱动观察，并在 backpressure 下保留未写入字节。host 相对 live 与 retiring 资源预算预演模型变异。已接受输入在断开后保留未写入后缀。完成跟随真实字节写入或原生回收；模型应用是另一事实。

运行时历史有独立的行 / 每 pane / 合计字节预算、仅主屏物理行、以及绑定 context 的分页读取。v0.1.0 零 scrollback；更新的运行时历史需要已资格的包含发布。history 不回流、不把行恢复进 application grid。client 保留一页冻结页；live frame 永不包含全部历史。host context 在原生服务边界新鲜创建；纯模型调用方提供自己的显式 context。geometry / reset epoch 使旧 read cursor 失效。

ConPTY 不被假定复现 Unix signal 或进程组语义。Windows `Process::context()` 只读、同用户 Toolhelp32 与 64-bit PEB 检查（活动非 consolehost 后代或直接子命令、启动寿命与 PEB 当前目录，并做 PID/start-time 再核），同时校验同用户 Token SID。`workspace.cwd` 仍默认 `"launch"`，因为 PowerShell `Set-Location` 不改 Win32 PEB 当前目录。cwd 查找保留队列顺序，缺失原生事实时在 layout 变异前拒绝。随后的启动竞争仍是可观察的失败 pane。

### 套接字、配置、环境与观测

socket 位于显式提供的规范私有用户目录。peer 身份来自 OS：Linux 为内核 peer UID；Windows Named Pipe 为创建时仅所有者 DACL、`FILE_FLAG_FIRST_PIPE_INSTANCE`、`PIPE_REJECT_REMOTE_CLIENTS`、以及 client/server 进程 Token SID 校验，并配合独占 `CREATE_NEW | FILE_FLAG_DELETE_ON_CLOSE` marker 文件。永不替换未知的已有 endpoint。默认发现序：`--socket` > 显式 `--config` 的 `host.socket` > `BAGUA_SOCKET` > 已发现配置的 `host.socket` > 平台默认 `host.sock`（host 与 remote 命令）；`capabilities` 保持本地，除非供给 `--socket`。

自启动使用正在运行的可执行文件（Linux `/proc/self/exe`；Windows `current_exe()`），并在 workspace 命令前核验原生文件身份（Linux `dev`/`ino`；Windows `GetFileInformationByHandle` 的 volume/file index）。Windows 非 Session 0 调用方使用分离 console 创建标志直接启动；若当前进程所在 Job Object 拒绝 `CREATE_BREAKAWAY_FROM_JOB`（`ERROR_ACCESS_DENIED`），则在账户匹配非零活动或断开会话时改经 Task Scheduler。Session 0 调用方依据进程 Token SID 解出的域和用户名匹配非零的活动或断开会话。匹配时经 Task Scheduler `ITaskService` 以该账户的 `InteractiveToken` 和最低权限启动，任务沿用显式配置与 socket 参数，启动后删除临时任务定义。没有匹配会话时直接在 Session 0 冷启动。

锚库经已发布 Radicula 配置能力拥有配置 schema。CLI 拥有 `bagua.toml` 发现与启动组合。只有 `main` 捕获进程环境、显式 endpoint、parent 与持久状态输入。配置选择 client 偏好与显式启动数据，不授予 host 权威。client prefix、Escape delay 与 typed binding 表可在完整校验后 reload。启动 socket、shell、program 与 history 段需要新调用；reload 永不重启 host 或改已有 program。未知字段与未来能力段拒绝，不得暗示已实现行为。可选 `[locus]` 是核心 schema 中的不透明观察输入；CLI 组合经正式 Plumb Settings 校验完整 snapshot。观察的 type/unknown-field、parent、state 与 setup 失败是诊断，业务输出与退出码保留。其他未知业务段仍拒绝。观察者使用共享 Run/Hook/reporter/spool。有界不可变调用 Context 附加已核验的绑定发布身份；缺身份保持 unknown。自启动只传递实际 parent 控制。用户程序保留显式启动环境；host 向每个派生 pane 注入权威 `BAGUA_SOCKET`（已绑定时）、`BAGUA_SESSION`、`BAGUA_WINDOW` 与 `BAGUA_PANE`，保留其余用户启动变量，并在 split 与 window 间更新。TTY Hook 诊断保留有界计数直至确认恢复；未知恢复抑制它们。孤儿 stderr 不是持久诊断通道。持久私有观察状态独立于 socket/session 清理。`[locus]` 需要新调用；reload 保留活动 Hook。公开配置诊断点名字段与来源，不打印 program argument 或环境值。用户目录与显式配置路径是输入；工作目录文件永不被隐式发现。program、argv、工作目录与环境显式；需要 shell 解释时才显式调用 shell。显式 program 经 `Command::Start` 运行。默认 `enter`、交互开窗与分屏、Pending pane 重启和升级恢复经 `Command::Shell` 请求 host 的 `[shell]` 或平台默认 shell。新会话 entry 提供初始目录。host 按显式目录、已保存 pane 目录、`workspace.cwd = "launch"` 下的会话初始目录、host shell 默认目录的顺序解析。直接启动和 host shell 基线保留用户工具链与 `SSH_AUTH_SOCK`，清除外层 `BAGUA_*`、`LOCUS_PARENT`、SSH 连接标记、终端模拟器或复用器标记及外层终端颜色覆盖变量，并设置 `TERM=xterm-256color`。Task Scheduler 启动使用目标账户的交互环境和显式配置，host 再净化默认 shell 基线。

### 客户端呈现、输入、绘制与模板

交互 client 经同一本地 protocol 消费 typed 完整 snapshot。replica 在安装前校验 target、dimensions、cells、受限 `links` 表与 revision。pane 退役永不复活显示。selection 冻结本地副本，永不写 host 状态。本地 copy buffer 不是 OS clipboard 主张。client 输出由 typed cell/style 生成，并以检查过的边界裁剪；行级 `OSC 8` 绘制仅对已校验 `http`/`https` 槽发出配对超链接，并在无链接单元格、分屏边框、浮层与行尾无条件闭合。原始 PTY 数据与未清洗 host escape 字符串永不穿到外层终端。input、pending request 与 output 各自独立有界；仅 presentation 合并；相邻未发送文本可批量但不改字节序。交互 client 禁报外层 focus 并在输入端静默忽略未请求的外层 focus 报告；正常/错误清理恢复终端 mode，Windows 上同时在进入时设置静态标题并在退出时恢复原控制台标题。client 死亡不得退役被托管进程。外层终端选用普通现代 UTF-8 VT/SGR-mouse；不资格每一个模拟器、扩展键协议或不受支持的 shaping。其他原生平台需要各自证据。

prefix 字面发送、release、paste 与畸形输入有不同状态迁移。terminal 拥有每 pane 键盘 mode、独立有界 primary/alternate 栈，以及对 typed key 的新鲜编码。push/set 只采纳受支持的 flag-1 mask（含组合）；query 报告实际 flags；含未知位的请求仍算不受支持。对该 mask 适用有效 replace/set/clear；畸形形式保持状态不变。flag-1 支持不得声称其他 enhancement flag 或未检查的 raw transport。内部应用协商只对其拥有的 PTY 产生回复。交互 client 独立 push/pop 外层终端 mode；被托管 escape 字符串永不穿越该边界。自动焦点更新在无需清除暂停 history 或 selection 时保留无关 client 反馈。

layout/focus 意图仅在可靠完成、已校验 catalog 中的 applied revision、以及任何新建 pane 的 start 结果之后绑定后续输入。延迟的 client 手势是有界 FIFO 数据，不是第二份 World 或 replay 日志。retire 在原生清理完成前携带已应用模型变更。已知拒绝丢弃受影响的延迟意图链与不完整输入分帧，然后接受新意图且不发 Escape 确认。无效本地导航与空操作焦点变更不产生 layout 依赖。未知结果阻塞路由，直到未完成原生工作之后的新鲜显式 catalog 读取完成。恢复有有界、仅 client 的退出。Escape 永不确认未知结果。已准入命令保留精确 target 与字节保管。viewport 报告保留焦点。指针坐标不得越过更早的键盘意图，也不得被静默重绑到已变 layout。

外层鼠标报告跟随 client 处理需要：默认按钮按住移动；全移动要求可见、能接收的 live 应用。禁用处理即禁用报告。唯一 presentation writer 相对已提交 frame baseline 序列化 mode 迁移，即使无 cell 变化。本地捕获、冻结 pane、隐藏 window、观察者与恢复不得独立请求 idle motion。到来的应用事件保持有序输入，不是合并的 presentation 流。鼠标捕获绑定 pane 矩形或精确模型 divider，并在几何失效、退役或本地准入拒绝时取消。divider 调整在 World 中原子校验先前 split 与几何；释放提交一条命令。应用跟踪与本地选择路由分离，由可配置 `[mouse] modifier`（Windows 默认 `alt`、Linux 默认 `shift`）做本地选择。

Live Escape 属于应用。Prefix Escape 只取消 prefix。Copy Escape 回到 Live。成功的显式 copy 与 copy-on-release 也回到 Live；失败 copy 保留 selection 与先前 buffer。显式 history 浏览保持冻结直至退出，独立于新输出。mode、观察角色与连接恢复与瞬时 notice 分开可见。notice 两秒后过期且不消费输入。窄 viewport 优先 mode 与可操作反馈，再装饰。client copy 上限独立于 host paste 预算。溢出保留先前 buffer。只有显式用户选择可在 client 配置下入队外层 OSC52 效果。应用 OSC 字符串永不穿透。copy 效果与合并 frame 分开，保留有界 FIFO 保管；一个 TTY writer 先完成活动 frame 再开始效果。reload 管未来效果，不取消已准入效果。清理在界内排空活动输出与可靠效果，把不完整输出报为 unknown，并尝试恢复终端。发送 OSC52 永不证明 OS clipboard。

`Prefix+l`（可绑定的 `links`）打开焦点 pane 内的链接选择器。客户端从可见画面（含冻结历史）提取被引用的 OSC 8 URI 和可见 HTTP(S) 文本，按逆视觉顺序最多保留 32 个去重候选，单条最多 2048 字节。文本扫描连接软换行，以及接近右边界、下一行缩进一致的硬换行。ConPTY 可把右边界的空单元格绘制为显式空格，下一行须由查询或路径分隔符开始，才能跨越这样的边界填充。选择器接管键盘和鼠标，显式复制沿用剪贴板预算与 OSC52 队列。显式打开仅由桌面客户端调用默认浏览器，SSH、无桌面或无法启动时回退为复制。

World 拥有作为 session layout 状态的 header inset。placement 区分外框与应用内容矩形；layout 准入对全部 window 原子校验同一权威画布及保留 pane 单元容量，host 即时同步当前选中或显式暴露 pane 的 terminal grid 与 PTY，并在切窗、显式观察（`Inspect`/`History`/`Subscribe`）、输入或启动时按需对齐未选中 pane（`Policy::Retain` 的 `restore` 重附着沿用同一策略：即时对齐已暴露 live keeper，未选中 live keeper 推迟至切窗、显式观察、输入或启动时再同步；后台几何往返后重新对齐时推进该 pane 修订与全量呈现基线，无需对未变尺寸的 PTY 补发冗余缩放），client replica 与其消费同一权威画布。被拒绝的预留永不把 header 画到应用 cell 上。显示元数据经既有原生 context 契约做有界可见 pane 读取，带观察年龄与 unavailable/expired 状态；永不喂给启动 cwd，也不授予进程权威。metadata job 占 client job 的一小份额，跟随输入优先级，后台拒绝时不擦除用户反馈。prefix waiting 是独立呈现事实。

paint 含完整 typed 行与 cursor 状态。diff 只与上一幅完全写出的 paint 比较；offered 或已合并 paint 不得作 baseline。copy 效果夹在完整 frame 之间并保留该 baseline。几何变化刷新整屏。pane 等待新 screen 时，上一幅已准入 screen 可画在当前内容矩形内。client 在每次终端尺寸变化时更新 viewport，并在尺寸稳定期间向 host 合并报告（列数不变的纯高度变化使用扩展稳定窗口并省略与当前已报告 viewport 一致的空操作报告）。Windows 上稳定后第一次仅高度 viewport 变化可立即绘制；后续变化与普通更新保持正常 frame 节奏。controller 垂直缩放单 pane 视图时，临时 frame 使用未来 pane 边界；若当前焦点为已就绪主屏且列数不变、高度较会话收缩，client 持续以本地投影承接视口并暂缓向 host 上报 `Operation::Resize`（恢复原高度零上报；切入副屏、改变列宽、高度超出原会话、进入历史、分屏或触发滚轮时按需立即同步）。更短 pane 相对旧应用 cursor 及其下方可同屏容纳的非空行裁剪保留行，跟随 terminal 引擎的 shrink 规则；高度增长在底部展开空行，不向顶部拼接历史空行且不改动 `History`。投影 cursor 跟随已显示行。进入时保存终端光标模式并请求常亮，退出时恢复，应用控制可见性。只有实际可见性变化才发送 cursor show/hide。焦点输入获准后 120 ms 内，新画面、光标移动或显隐变化、光标所在行补丁以及隐藏光标下的非空行补丁可即时呈现，不再施加额外的提前绘制间隔；无关行与空补丁不得提前消耗机会或标记无视觉变化的脏帧，不预测回显。鼠标事件与 history 读取继续要求权威坐标。未变画面不发字节；时间/元数据刷新跟随已声明有界间隔。

呈现两层：有界 bar 放置与纯编译模板。World 拥有 pane-header 边与应用矩形；原子 Decorate 在改变预留或边之前校验全部 window。client status 行可在 body viewport 之前或之后；绘制、cursor 与鼠标坐标共享同一预留行数。模板引擎属 client，消费已安装不可变状态，不做 IO、环境查找、shell 执行或动态数据再解析。它接纳 named field、有界 condition/window 列表与 typed style role；未知语法与耗尽的源预算拒绝完整配置。显式遗留组件保留其 formatter；与新模板混用拒绝。产品默认编译为模板；裸 App fallback 在偏好安装前保持最小。reload 在应用前编译并校验整份替换。原生 layout 采纳可独立失败，且不得把期望 header 画到实际应用内容上。第一条 status 行在全局 mode、观察角色、prefix 或 notice 需要时是系统反馈区，即使用户模板为空；启用会话 header 时，窗格局部 `History`/`Copy` 状态作为右对齐徽标归位到对应 pane header（同步提供 `pane.scroll` 模板字段），关闭 header 时自动回退到第一条 status 行。其余行保留导航。模板输出有独立字节与显示列预算；window 迭代把选中项留在可见范围。status 模板请求元数据时，显示元数据做有界可见 pane 采样，外加对 automatic-title window 焦点 pane 的有界低频采样；缺失/过期值为空，无渲染时 IO。自动 window 标题使用可用的焦点程序元数据；已显式改名的 window 保留其名。未知或过期元数据回退到实际 window 名，不发明当前进程。

### 实时升级与 keeper

keeper/v1 的 Hello.receipt 缺省为 false。协商成功后每个 pane 同时只发一个 Write 块，按原生 PTY 实际写入的 Written 字节推进用户输入或终端应答。断链时未确认部分结果未知，原请求失败，重连不重放也不承接旧回执。旧 keeper 沿用 Input，仅在 host 管道排空后记账。公开控制协议保持 Wire 14。Locus 活动窗口单独统计峰值，status 保留进程累计值。`status` 经 `Diagnostics.orphans` 报告未拥有 keeper 数量。`bagua reap`（`Command::Reap`）只由运行中的 Host 终止未拥有 live keeper 并删除陈旧 `keepers/pane-*.sock`，永不连接已拥有实例。

`bagua upgrade`（及 `bagua upgrade --restart`）在 `Command::Drain` 前核验替换可执行文件为普通文件，并在 Windows Session 0 或 Job breakaway 被拒时无副作用核验 Task Scheduler 会话前提，失败则不排空运行中的 host。升级经解耦的每 pane keeper（`bagua keeper`，在所有者私有本地 IPC 上说版本化 `keeper/v1`；`Capability.binary` 协商 `0x8E` 原始字节 `Output`/`Input` 通道，重附着旧 keeper 时自动回退 JSON）编排无损 live host 升级。每个 live pane 的 OS PTY / Windows ConPTY（`HPCON`）与子进程活在薄 keeper 进程及其有界 raw-byte reconnect ring 中，永不进入 `bagua host`。`Command::Drain { manifest: Some(Policy::Retain) }` 期间，host 从 live keeper 分离且不终止它们，持久化无秘密、所有者私有、TTL 绑定的 `SessionManifest`（消费即删；不持久化 pane 环境），携带会话初始目录，以及各 pane 的 keeper endpoint 与 instance nonce，退出前释放自身 endpoint；CLI 再绑定新 host 实例，直接以 `State::Running` 重附着 live keeper（仅当 keeper 已消失才回退 `State::Pending`）。keeper 经连续 output frame 重放有界原始输出，随后是后续 PTY 输出。显式 `bagua shutdown` 与 pane `close` 仍发送 `keeper/v1` `Terminate` 以回收 keeper 与子进程树。交互 client 在 host 重启时进入独立 `Reconnecting` 状态，丢弃 pending intent 且不 replay，在新 host `instance` 上重置 cursor/catalog，以 Observer 加入兼容 host。保留升级可通过可选恢复报告核对前代实例、会话和原控制者，未有竞争时只用一次性 `Resume` 执行普通 Acquire。其他情况保留 Observer 并按当前绑定提示。仅当启动时验证过的入口指向新 host 的可执行文件时才自动切换 client 程序。升级回报每个 pane 的 keeper 附着与写回执能力，不替换运行中的 keeper。wire14 升级命令接受带已知 instance、restart、keeper handoff 与 manifest 支持的已见证 Wire 10、11、12 或 13 host；其对旧 host 的唯一请求是以旧版 JSON 分帧发送的保留 drain。替换实例上的全部流量使用 Wire 14。正式资格与已安装消费属发布父级与独立 Seatrial Scene。

### Linux 只读 mount

Linux 只读 mount 属于一台 host 实例上的运行 pane。session controller 原子选择显式 origin 与已配置 provider，并带期望 generation。root 确认、错误与 page 读取属于该选择内的各个 provider。已加入 reader 消费有界 provider page。root 确认属 host；page 栈与选择属各 client。clear、rebind、退役与 host 替换使旧读取失效。只有固定 host 配置供给可执行路径与参数。Linux controller 可跟随 pane 前台进程提供的专用本地 Codex frontend；其连接与 grant generation 限定 status 行采样。变更或过期的 thread 使全部 domain page 一并失效。last-seen 时间属 frontend 样本；确认时间属各 provider。共享 app-server 使用手动选择。

### 发布与证据分层

声明发布目标为 `plumb.toml` 中的 Linux x86_64 GNU（`x86_64-unknown-linux-gnu`）与 Windows x86_64 MSVC（`x86_64-pc-windows-msvc`），交付单一 `bagua` 可执行文件（Windows 为 `bagua.exe`）。内部 crate 保持未发布。源码构建版本恒为 `0.0.0`。产品源码不携带生成的安装器或发布工作流。`plumb.toml` 中要求的 Windtun case 名是 Seatrial #66、#83、#111 的消费者契约。声明有效不证明那些 scene 已发布、已执行或已资格，也不证明一次发布已分发或已安装。可执行能力输出区分模型与可用行为；编译通过的接口或不可用操作拒绝都不证明终端执行。开发期用聚焦测试；连贯交付边界跑完整适用 Guard。模型与自包含行为留在本仓，可执行冒烟保持薄。正式分发制品的多进程资格属独立 Seatrial scene，只使用公共接口与隔离资源。运行时源码不携带 testing mode。CLI 暴露 `capabilities`、显式本地机器控制与结构化拒绝。源码组合/冒烟证据与正式分发制品的 host/client scene 及已安装产品资格保持分离。正式组合资格、发布/安装与人类验收保持分离。

## Non-goals

不兼容 tmux 命令语法、缩写与 target 表达式；不提供可脚本的 `.tmux.conf`、tmux format 表达式与 shell 求值 status；不提供 plugin / hook 兼容、非 UTF-8 与古代终端特化、广泛历史 Unix 可移植性、完整隐式 options 继承、或服务端按 client 渲染。第一份产品也不提供跨 session 共享 window、session group、同时写者、plugin VM 或内建远程网络服务。不在 host 重启后保留任意进程或恢复终端状态。不把内部 crate 当独立 SDK 发布。不在产品源码中生成安装器或发布工作流。不把工作目录文件当隐式配置输入。不把 OSC52 发送当作 OS clipboard 证明。不承诺任意后代进程回收。不为 Codex 提供 agent loop 或核心特例。不把 ConPTY 当作 Unix signal / 进程组语义。不把声明发布或 Windtun case 名当作已执行资格。macOS 及其他未声明原生平台不在当前产品端点内。完整 grapheme shaping、history reflow、DECAWM 切换以及超出 flag-1 的键盘增强不在当前 VT profile 内。这些排除不改变应用使用其自身 shell 的方式。

## Authorities

- 组织治理：[PerishLab delivery governance](https://github.com/PerishLab/.github/blob/main/GOVERNANCE.md)；封域骨架见 [governance/bailiwick.md](https://github.com/PerishLab/.github/blob/main/governance/bailiwick.md)。
- 原生记录：本仓 GitHub Issue / PR 时间线（含 #5、#6、#14、#86 及 Seatrial 关联 #66、#83、#111）。
- 仓库形状与发布：根级 `plumb.toml`（`[identity]`、`[release]`、`[windtun]`、`[layout]`、`[ectropy]`）；工作区 `Cargo.toml` / `Cargo.lock`；示例配置 `bagua.toml`。
- 源码面：`crates/terminal`、`crates/pty`、`crates/workspace`、`crates/protocol`、`crates/client`、`crates/lib`、`crates/cli`。`PROFILE` / `EXCLUDED` 与终端测试拥有 VT 范围；`crates/terminal/src/callback.rs` 仅保留上游 callback 签名。
- CLI / API：`bagua --help` 与子命令（`enter`、`--take`、`--observe`、`inspect`、`upgrade`、`shutdown`、`keeper`、`capabilities`、`config`、mount follow/show）；`--socket`、`--config`、`--strict-image`。
- 运行时与 IPC：Unix socket 与 Windows Named Pipe；`keeper/v1`；pane 环境 `BAGUA_SOCKET` / `BAGUA_SESSION` / `BAGUA_WINDOW` / `BAGUA_PANE`。
- 分发：Wharf 权威 `https://releases.bagua.perish.uk`。Windtun / Seatrial 场景权威见 `plumb.toml` 的 `[windtun]`。

### Gaps

macOS 仍缺独立原生资格。ConPTY 不复现 Unix signal / 进程组语义；Windows 上 PowerShell `Set-Location` 不更新 PEB，故 `workspace.cwd` 默认 `"launch"`。当前 VT profile 在首次 Linux 闭合前可被真实应用需求挑战。Windtun / Seatrial 声明不等于已发布、已执行或已安装资格。无根级 `DESIGN.md`。

## Verification

变更章程或仓库形状后先核对 `AGENTS.md` 骨架：第 1 行唯一 H1 `# Bagua`，随后恰好七个有序 H2（`Question`、`Responsibility`、`Invariants`、`Non-goals`、`Authorities`、`Verification`、`Exit`），各段非空。再跑：

```sh
plumb doctor .
plumb guard .
```

`plumb doctor .` 须零 `document.charter-skeleton`、零 `document.unstructured-whitelist`、零 `unknown to the skeleton`。既有 first-party crate `[deps]` 滞后项属范围外观察。开发期聚焦 `cargo test --locked` 与相关 crate 测试；连贯交付边界跑完整适用 Guard。`ectropy .` 在源码结构/词汇变更时作为错误唯一检查。正式 host/client 多进程资格只跑已发布 Seatrial scene 与公共接口。声明 `plumb.toml` Windtun case 名不构成那些 scene 已执行的证据。运行时源码不携带 testing mode。

## Exit

**Split**：当 protocol/wire、原生 PTY 或 client 呈现形成独立可交付封域，且已具备自身 Charter、Promise、原生记录与验证路径时拆分；在此之前禁止把内部 crate 当独立 SDK 发布。概念熵超出 [封域章程](https://github.com/PerishLab/.github/blob/main/governance/bailiwick.md#boundary-change) 预算时亦评估拆分。

**Fuse**：若另一 PerishLab 封域与 Bagua 争夺同一 session / process / client 所有权，或两套 Charter 对同一概念锁步共变，则收敛为唯一公开接口与权责方。

**Handoff**：macOS 原生资格、Windows 安装闭合与 Seatrial 场景执行交回对应 Issue，并保留本仓契约不变量。keeper 实时升级的正式资格与已安装消费交发布父级与独立 Seatrial Scene。

**Retire**：当持久终端工作区被宿主平台或后继产品以等价契约完全吸收，且发布权威、Windtun/Seatrial 谱系与已安装事实可追溯归档时，按 Plumb / Wharf 流程退役。
