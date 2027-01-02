# Agent、终端与会话恢复

## 接入和恢复

在接入端使用的系统用户下安装原版 CLI，通过本机登录或已有模型服务确认能正常对话。选择主机和项目，确认实际目录、Agent 与权限，再新建会话。聊天在首次发送时启动会话进程，终端在创建时启动。

接入端继承本机环境，由原版 CLI 加载认证、模型服务、Skills、MCP 和 Hooks。更改、同步或导入[工作台偏好](workbench.md#偏好设置)不会改写 CLI 的登录信息、用户配置或项目配置。首次新建聊天时，模型、思考强度、权限和沙箱默认沿用本机设置。再次新建时，工作台会按[上次成功创建的配置](workbench.md#偏好设置)预填。确认后的选项保存在当前会话中，接入端在进程启动或每轮发送时传给 CLI。

**原生操作会产生实际改动。** 聊天、续聊和复制可由 CLI 创建或更新原生历史。「回退对话」会改变原生历史，工作目录中的文件保留。单独确认的 `history.delete` 会删除支持该操作的 Codex 原生记录。「删除网页记录」、关闭历史发现和清理缓存均保留原生历史。Agent 执行的任务、项目 Hooks 和用户在终端输入的命令仍可按各自权限修改文件。

从 `v0.1.1` 开始，接入端在项目目录中执行已登记的 `codex --version`，用原生交互终端的名称 `codex-tui` 和实际 CLI 版本初始化 `codex app-server`。版本识别失败时会提示错误。Claude Code 聊天沿用 `claude -p`。两者都由原版 CLI 生成模型请求的 `User-Agent`。续聊旧记录时，Codex 还可能在独立的 `originator` 字段中保留创建会话时的来源。[请求头实测](acceptance.md#模型请求标识)

| 操作 | Codex | Claude Code |
|---|---|---|
| 结构化聊天 | 每个活动聊天独立启动一个 `codex app-server`，通过标准输入输出交换 JSONL | `claude -p` 双向 `stream-json`，权限回调走 `--permission-prompt-tool stdio` |
| 运行中发消息 | 可用时用 `turn/steer` 指定当前回合，原生回合变化则转入队列 | 排入下一轮。停止并发送会先请求中断，等待原生结果 |
| 调整模型与思考强度 | 在下一轮 `turn/start` 传入新选项，当前回合继续执行 | 空闲时释放进程，下次发送时通过 `--resume` 沿用原生会话 |
| 复制会话 | 调用 `thread/fork`，收到独立线程 ID 后才能续聊 | 记录原生会话和末条消息的编号。首次发送时通过 `--resume`、`--fork-session`、`--resume-session-at` 和新的 `--session-id` 建立副本 |
| 原生历史 | 按授权目录过滤 `thread/list`，打开时分页读取最近回合，按线程 ID 恢复 | 只读检索 `CLAUDE_CONFIG_DIR/projects` 或默认用户目录下的 `.claude/projects`，按会话 ID 恢复 |
| 外部会话 | 核对目录、线程状态、最近回合和可访问的原生守护进程。独立前台进程的空闲状态可能对其它进程不可见，续聊前应先退出原前台会话 | 通过 `claude agents --json` 检查写入归属。可识别的后台实例提供 `claude attach` 终端。活动前台会话可查看历史，发送需先结束原进程 |
| 切换终端 | 已有原生 ID 时通过 `codex resume` 继续。直接启动的新 TUI 由 CLI 生成 ID，结束终端后从历史中选择该记录 | 已有原生 ID 时用 `--resume`。检测到会话恢复能力后，新建终端使用 `--session-id`，完成一轮并产生持久记录后可切回聊天。仅支持终端的旧版由 CLI 自行分配 ID |

在另一台设备点「接管」可以操作同一进程。聊天切到原生终端需要先结束当前回合、后台任务并清空队列。切回聊天先结束终端，接入端按原生 ID 重新读取最近记录。临时 Shell、子任务及进程内状态随原进程结束。若在 TUI 中主动切换到其他会话，请从历史按目标记录继续。

外部 Claude 后台会话可在原生历史中选择「接入终端」。接入端按完整会话 ID 定位后台记录，再用对应短 ID 启动 `claude attach`。结束这个终端只会断开附着，原后台实例由 Claude Code 管理。需要继续操作时，在原生历史中刷新并再次接入。要改用结构化聊天，应先通过原版 CLI 停止对应的后台实例。

原生能力以当前主机检测结果为准。接入端读取版本、帮助以及本机 Codex 临时导出的协议声明。手动重新检测会重查全部接口。当前结构化适配按等级 2 报告，等级 1 提供终端，等级 0 表示程序不可用。模型、Skills、MCP 和命令清单来自运行时实际返回的字段。原生回退仅影响对话，磁盘变化请在 Git 页核对。

### Pi

先在开发主机运行 `pi` 并确认能正常对话，再到「偏好设置 → 智能体」点「重新检测」。在「新建会话」里选择 Pi，也可在「偏好设置 → 通用」里将它设为默认智能体。若只能选择「原生终端」，请核对接入端使用的 PATH 和 Pi 版本。接入端确认 RPC 和会话接口可用后才开放聊天。

**Pi 默认按主机当前用户的权限执行命令和修改文件，不逐次请求审批。** 请先核对项目和本机扩展。网页可以处理扩展主动发出的确认、选择和文本输入请求。需要完整交互界面时请使用原生终端。

- **聊天**　每个活动聊天独立启动 `pi --mode rpc`，通过标准输入输出收发消息。支持流式回复、图片、停止任务和压缩上下文。任务运行中发送的新消息排入下一轮。模型和思考强度通过 `--model`、`--thinking` 传给当前进程。
- **历史**　在「原生会话历史」中选择 Pi。接入端只读检索原生 JSONL 文件，默认位于 `~/.pi/agent/sessions`，也会读取 `PI_CODING_AGENT_DIR`、`PI_CODING_AGENT_SESSION_DIR` 及设置中的 `sessionDir`。项目自定义的目录需先信任项目，再按「当前项目」查找。打开时只显示当前分支的最近消息。管理员可在「主机管理」关闭「发现 Pi 历史」，保留原生文件和已经导入的会话。
- **续聊与复制**　Pi 无法可靠报告其他进程是否还在写入同一会话。**续聊或复制前，请先退出使用这条记录的其他 Pi 进程。** 接入端核对完整会话 ID 和工作目录，用 `--session` 指定原文件。支持 `--fork` 的版本可从已保存的记录创建独立副本。
- **切换终端**　已有记录通过 `--session` 恢复。支持恢复的新建终端通过 `--session-id` 指定会话 ID。请先完成一轮对话并确认 Pi 已保存记录，再结束终端切回聊天。

### OpenCode

先用运行接入端的系统用户确认 `opencode` 能正常对话。更新接入端和工作台后，在「偏好设置 → 智能体」点「重新检测」，再到「新建会话」选择 OpenCode。接入端优先从 PATH 查找，也会检查 `~/.opencode/bin`。无法完成 ACP 握手的版本只提供原生终端。

- **聊天与权限**　每个聊天独占一个 `opencode acp` 进程，使用标准输入输出，不需要在主机暴露服务端口。支持流式文本、思考过程、工具调用、停止、排队和原生声明的图片输入。工具是否请求审批由 OpenCode 决定。网页只接受单次授权，不会传入 `--auto` 或选择始终允许。未提供单次允许选项的请求会被拒绝。
- **模型**　模型列表来自 `opencode models`，也可手动输入 `服务商/模型 ID`。在空闲时修改选项，下一次发送前通过 ACP 应用。思考强度需要对应模型和 ACP 版本支持。不指定选项时新聊天使用本机配置，续聊沿用原生记录，未必会重置为全局默认值。
- **历史与续聊**　只读查询本机 SQLite 里的顶层、未归档会话。默认文件为 `~/.local/share/opencode/opencode.db`，支持 `XDG_DATA_HOME` 和 `OPENCODE_DB`。可在「主机管理」关闭「发现 OpenCode 历史」。恢复前核对会话 ID 和工作目录，拒绝数据库中标记为忙的记录。并非所有版本都能报告跨进程占用，**续聊或复制前请先退出使用同一会话的其他进程**。复制需要 ACP 声明 `session/fork`。
- **切换终端**　已有原生 ID 的聊天通过 `opencode --session` 恢复，结束终端后可切回聊天。直接新建终端时 ID 由 OpenCode 分配，完成首轮对话后从「原生会话历史」选择记录继续。

## 状态和容量

- 每次接管或释放控制权都会更新 `epoch`。断开连接时只收回控制权，原生进程与审批按 CLI 的取消和超时规则继续。接入端重启时会清除旧审批、进程和控制权，将仍在执行或有排队消息的记录标为中断。原有队列保留供用户核对。
- 默认最多同时运行 8 个任务。可按原生 ID 恢复的空闲聊天默认在 30 分钟后回收，每 20 秒检查一次。常驻会话、待处理请求、已报告的后台工作、排队消息和交互终端会阻止自动回收。删除工作树仍要求其中没有占用资源的会话。桌面版校验更新包后，跳过空闲计时，立即回收可安全续聊的空闲聊天；复制中的源会话及其他受保护的会话仍会阻止重启。
- 历史索引缓存 20 秒，每次列表最多返回 2,000 条。打开原生记录时读取最近约 1 MiB 消息。网页会话快照最多返回最近 1,024 条、合计 1.5 MiB 消息。每个终端保留最多 512 KiB 内存回放，重启后清空。清理缓存会移除索引和已结束终端的回放。
- 每条输入最多 96 KiB 文本、16 个附件，图片合计最多 16 MiB。图片通过原生图片接口传递，普通附件按本机路径引用。待发送队列上限 32 条。接入端在出队时重新校验项目信任和附件路径。
- 审批卡使用原生请求标识关联本回合的命令或补丁。目标路径或详情尚未到达时显示提示，收到差异后更新同一张卡片。接入端拒绝无法识别的请求及超过 80 KiB 的审批详情。原生取消、回合结束或已答复的请求失效。

## RPC 约定

参数和返回值采用 JSON。时间戳为 Unix 毫秒，主机由外层路由，路径使用主机绝对路径。会话级写操作需要当前连接持有控制权及对应 epoch。获取控制权、标记已读和只读操作除外。

## 主要类型

~~~ts
type Options = { model?: string, effort?: string, permission?: string, sandbox?: string }
type ModelCatalog = {
  models: {model:string, efforts:string[]|null, defaultEffort?:string}[],
  defaultModel: string|null, defaultEffort: string|null
}
type Agent = {
  id: string, name: string, version: string, level: number, available: boolean,
  capabilities: string[], error?: string
}
type Question = { id: string, text: string, options: string[], multi: boolean }
type Approval = { id: string, title: string, detail: string, questions: Question[] }
type Session = {
  id: string, title: string, cwd: string, agent: string, mode: 'chat'|'terminal',
  nativeId: string|null, updatedAt: number, archived: boolean, pinned: boolean,
  forkPending?: boolean, claudeFork?: [string, string],
  unread: boolean, controller: string|null, epoch: number, revision: number, seq: number, options: Options,
  status: 'idle'|'running'|'approval'|'question'|'error'|'interrupted'|'ended',
  approvals: Approval[], queue: {id:string,text:string,attachments:string[]}[],
  usage: {input:number,output:number,total:number,context?:number|null}|null, pid: number|null,
  features?: {models?:string[],commands?:string[],skills?:string[],mcp?:string[]}
}
type Message = {
  id: string, role: 'user'|'assistant'|'reasoning'|'tool'|'system', text: string,
  createdAt: number, title?: string
}
type History = {
  nativeId: string, agent: string, title: string, cwd: string,
  updatedAt: number, active: boolean, sessionId?: string, attachable?: boolean
}
type Settings = {idleMinutes:number,maxParallel:number,codexHistory:boolean,claudeHistory:boolean,piHistory?:boolean,opencodeHistory?:boolean}
~~~

## 方法

| 方法 | 参数 | 返回 |
|---|---|---|
| agent.list | {refresh?:boolean} | Agent[]，agent 为 codex、claude、pi、opencode、shell 或主机登记的名称 |
| agent.models | {agent,cwd?} | ModelCatalog，支持 codex、claude、pi 和 opencode。传入的 cwd 必须是已信任目录 |
| agent.settings | {} | Settings |
| agent.configure | Partial<Settings> | Settings |
| agent.clearCache | {} | {ok:true} |
| host.storage | {} | 脱敏后的接入端存储统计（`agents.sqlite3`、`host.sqlite3`、`workspace.sqlite3`、临时附件、内存缓存与可清理计数，不含路径与正文） |
| host.storage.maintain | {action,scope?} | 仅管理员。执行分项维护（`clearCache`、`clearAttachments`、`pruneSessions`、`clearCommands`、`restoreHiddenHistory`、`vacuum`）并返回结果摘要与最新存储快照 |
| session.list | {} | Session[]，含归档。v0.4.3 起可带临时字段 background（后台任务数）和 copyingFrom（复制中的源会话 ID）；重启时不会恢复这些运行状态 |
| session.get | {id} | {session:Session,messages:Message[],terminal:string,seq:number,turns:number,totalTurns?:number}，turns 为用户发起的轮数（不含 supplement），totalTurns 为 turns 加去重后的 assistant 消息数，均按接入端保存的完整历史统计。旧版不返回 totalTurns |
| session.create | {agent,cwd,mode,title?,options?,cols?,rows?} | Session，默认取得控制权。普通终端 agent=shell，mode=terminal |
| session.take | {id} | Session，控制权变更时 epoch 增加 |
| session.read | {id} | Session |
| session.send | {id,epoch,text,attachments?:string[],mode?:'steer'或'queue'或'interrupt'} | Session，默认 steer，附件传已上传到主机的路径 |
| session.stop | {id,epoch} | Session，停止当前回合 |
| session.end | {id,epoch} | Session，结束进程 |
| session.releaseIdle | {id,epoch} | Session，需 `releaseIdle` 能力。仅释放仍可续聊的空闲聊天进程；常驻、归档、审批、队列、后台任务或复制中的会话不处理。不可降级为 `session.end` |
| session.mode | {id,epoch,mode,cols?,rows?} | Session，空闲聊天可切终端，终端先 end 再切回 chat |
| session.update | {id,epoch,title?,pinned?,archived?,options?} | Session，传入 options 会替换整组选项。Codex 可在运行中单独调整模型与思考强度 |
| session.answer | {id,epoch,approvalId,allow:boolean,answers?:Record<string,string[]>} | Session，answers 为问题 ID 到答案的映射 |
| session.queue | {id,epoch,queueId,text?:string,remove?:boolean} | Session |
| session.delete | {id,epoch} | {ok:true}，清理已结束的网页记录，关联的原生历史在本接入端隐藏 |
| session.compact | {id,epoch} | Session，支持时压缩当前上下文 |
| session.fork | {id,epoch} | Session，复制已信任目录中的空闲聊天和选项。副本有独立的控制权、消息记录和队列，保留原工作目录 |
| session.rollback | {id,epoch,turns:number} 或 {id,epoch,messageId,seq} | Session，支持时回退 1 至 100 轮。按消息回退需匹配快照序号以及原生轮次起点，轮内补充不单独计数。返回表示已受理，以异步会话状态和新快照为准 |
| terminal.input | {id,epoch,data:string} | {ok:true}，原始终端字符串 |
| terminal.resize | {id,epoch,rows:number,cols:number} | {ok:true} |
| history.list | {cwd?,agent?,refresh?:boolean} | History[] |
| history.open | {agent,nativeId,cwd?} | Session，仅加载历史并建立索引，发送后恢复。建议传入列表中对应的 cwd，以便查找项目自定义的 Pi 历史目录 |
| history.attach | {agent,nativeId} | Session，仅 attachable 的原生活跃后台会话 |
| history.delete | {agent,nativeId,confirm:true} | {ok:true}，仅支持明确可删除的非活跃原生历史 |

Claude 权限模式支持 manual、plan、acceptEdits。Codex permission 可选 on-request、untrusted，sandbox 可选 read-only、workspace-write。Pi 和 OpenCode 的 permission 和 sandbox 必须省略或留空。空值表示继承原生设置。通用终端与 shell 仅支持 terminal 模式。

`agent.models` 由主机按需查询，不传目录时只查询用户级配置。Codex 合并 `config/read` 中的当前模型、同一服务商的配置档案与 `model/list` 返回的可见模型。Claude Code 用独立的非持久进程读取 `initialize` 和 `get_settings` 返回的模型。Pi 通过独立的离线 RPC 进程读取可用模型和当前模型的思考强度选项，查询时禁用扩展、MCP 和会话保存。模型列表只返回模型名、强度选项和默认值。`efforts` 为 null 表示 CLI 未报告支持范围，空数组表示该模型不支持调节强度。

已有原生记录可能沿用上一轮参数。除上述 OpenCode 行为外，清空显式选项时，接入端按需读取本机默认值用于续聊。如果无法确定需要恢复的值，保留原设置并提示手动选择。更改权限、沙箱、Claude Code、Pi 或 OpenCode 的会话选项前，需要等当前任务、后台任务和队列全部结束。

## 广播事件

~~~ts
{type:'session',session:Session}
{type:'removed',id:string}
{type:'message',id:string,message:Message,seq:number}
{type:'terminal',id:string,data:string,seq:number}
{type:'notify',id:string,kind:'approval'|'question'|'complete'|'error'}
~~~

message 以 message.id 覆盖同一消息。terminal 按顺序写入 xterm.js，data 是原始字符串。每条会话的 message 和 terminal 共享递增序号。接收方发现跳号或重连时以 session.get 快照为准，丢弃不大于快照 seq 的旧事件。session 事件是当前元数据，可用于刷新侧栏和审批卡片。

会话元数据采用独立的 revision。每次发布或重启恢复时递增，旧记录缺失时从 0 开始。网页合并列表、快照、命令结果和事件时优先比较 revision，这样同一毫秒内的旧响应也无法重新打开刚处理的审批。

## 验证记录

2026-12-30 在 macOS 27.3.1 arm64、Vibe Remote 0.1.0 上使用独立临时目录。下列接入端测试通过 Manager 接口模拟不同控制连接。

| 环境 | 观测结果 |
|---|---|
| Codex CLI 0.180.0，主机实际模型路由 | 只读沙箱触发写入审批，卡片含目标文件与待写入内容。断开 48 秒后进程与请求 ID 一致。第二个连接接管并拒绝，旧控制者及重复答复被拒，文件未创建。重新发现历史，按原 ID 续聊成功。另一次测试验证聊天切到原生终端产生输出，结束后按同一 ID 取回助手回复 |
| Claude Code 2.1.358，主机默认模型路由 | 结构化请求及直接执行原版 CLI 的最小请求均返回 HTTP 403。路由报告当前模型未包含在该提供方任一账号或密钥的模型允许列表中。默认模型真实对话和工具写入仍待该主机路由可用后复测 |
| Claude Code 2.1.358，原版 CLI 和本机环回模型夹具 | 隔离子进程使用临时配置及虚拟认证值，模型响应由本机测试服务生成。原版 CLI 发起 Write 审批并执行真实文件操作。分别断言允许后文件内容准确、拒绝后文件不存在。覆盖断线接管、重复答复、第二个接入端只读打开且发送被拒、原 ID 续聊、聊天与原生终端往返 |
| Claude 外部后台会话，原版 CLI 和环回夹具 | 在独立目录完成信任后通过 `claude --bg --permission-mode manual` 启动。按该目录查询历史，先只读打开，再通过 PTY 附着并读到首轮回复。第二个连接接管后通过 PTY 发出新消息。断开再附着能看到第二条回复。两次脱离后原后台 PID 和完整会话 ID 一致。原生记录中两条输入、两条回复各出现一次，迟到输入出现零次 |
| 空闲回收，三个独立 Claude 进程和环回夹具 | 设为空闲 1 分钟，经历约 80 秒的真实定时检查。普通空闲聊天释放进程，常驻聊天与待审批任务保留原 PID，审批 ID 和详情一致。已释放的聊天以新 PID 按原生 ID 续聊并取得预期回复 |
| 本机 Shell 与协议回归 | PTY 中文输出和调整尺寸、接管后旧输入及旧尺寸失效、进程回收条件、后台子任务状态、迟到的审批详情更新、会话元数据恢复和缓存清理通过 |

各类第三方 MCP、项目 Hooks、全部模型参数组合与原生回退的实际效果仍依赖本机安装环境，以上测试仅覆盖表中场景。

~~~sh
cargo test --locked -p vibe-agent -p vibe-agent-api -p vibe-agent-codex -p vibe-agent-claude -p vibe-terminal
cargo test --locked -p vibe-agent --test sessions -- --ignored real_codex_options real_claude_options
cargo test --locked -p vibe-agent --test sessions -- --ignored --exact codex_fixture::native_user_agent --nocapture
cargo test --locked -p vibe-agent --test sessions -- --ignored --exact claude_fixture::real_claude_control --nocapture
cargo test --locked -p vibe-agent --test sessions -- --ignored --exact claude_fixture::real_idle_cleanup --nocapture
~~~

以下测试会调用主机已配置的模型，使用临时项目触发写文件审批并拒绝，再按原 ID 续聊。可将 VIBE_TEST_AGENT 改为 claude 复核另一条路由。

~~~sh
VIBE_TEST_AGENT=codex VIBE_TEST_DISCONNECT_SECS=48 cargo test --locked -p vibe-agent --test sessions -- --ignored --exact live_native_chat --nocapture
~~~
