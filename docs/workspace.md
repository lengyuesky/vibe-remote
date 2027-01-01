# 项目、文件与 Git

## 从浏览器操作

1. 在主机上用 `vibe-client status` 查看目录范围。配对时默认授权当前工作目录。要修改范围，停止接入端，执行 `vibe-client configure --root /work --root /data/repos`，再执行 `vibe-client run`。`configure` 会重新设置整组目录、普通终端开关和额外程序列表。
2. 在网页选择主机，点「添加项目」。可以打开已有目录、在选定目录下创建文件夹，或从 HTTPS、SSH、授权范围内的本地仓库克隆。仓库支持与普通文件夹共存。使用 Git 时请直接选择包含 `.git` 的工作区根。
3. 右栏提供「文件」「搜索」「Git」。手机从「文件与 Git」进入。文件菜单可把路径引用到聊天。编辑文本后按 ⌘S 或 Ctrl+S 保存，遇到外部修改时点击「查看磁盘版本」。可先下载编辑器中的版本保存副本，再点「重新加载」取回磁盘内容。
4. 首次在项目执行 Git 或启动 Agent 前核对主机和真实目录。项目级工具、Hooks、过滤器等可能以本机用户身份运行。文件接口的授权根只约束工作台文件操作。Agent 和普通 Shell 的执行权限分别由原生程序及系统控制。
5. 同一目录的所有会话共用一个工作区和暂存区。Git 页和差异标签默认在可见时约每四秒刷新一次。可在「偏好设置 → Git」改为手动刷新、切换行内或左右对比、开启暂存和取消暂存前确认。手动刷新时，打开 Git 面板和完成操作后仍会读取状态。选择文件查看差异，用加减按钮暂存或取消暂存，核对暂存清单后提交。
6. 需要隔离任务时，选择「Git → 新建工作树」，填写新分支、起点和授权范围内的空闲路径。默认起点为 `HEAD`，未提交的改动留在原目录。可在「工作树」列表打开已有工作树。主仓库与关联目录均应位于授权根内。

提交、推送和删除工作树始终需要确认。提交前接入端复查分支、HEAD 和暂存内容，推送前复查分支、提交和 `origin` 的唯一推送地址。网页推送使用确认过的提交对象和同名远端分支。

「移除项目」清除本机登记和信任，代码留在原路径。「删除工作树」会删除所选关联目录并保留分支。需在同仓库的另一个工作区发起，目标须未锁定、没有托管中的活跃任务，且没有未提交、未跟踪或被 Git 忽略的文件。主工作区、授权根和接入端数据目录受保护。

## RPC 约定

网页调用 `rpc(hostId, method, params)`。除 Git 的文件名列表外，路径采用接入端系统的 UTF-8 绝对路径。`host.info` 返回 `roots`。接入端解析真实路径、排除私有数据目录，创建目标时先校验已存在的父目录。目录原地替换后须重新确认信任。项目栏收到 `{type:'projects'}` 时重新拉取列表。

`Project` 包含 `path, name, trusted, missing`。`missing` 表示原路径已失效或指向发生变化。

| 方法 | 参数 | 结果 |
|---|---|---|
| `project.list` | `{}` | Project 数组，按登记时间倒序 |
| `project.add` | `{path}` | 登记并返回 Project，首次登记时尚待信任 |
| `project.trust` | `{path}` | 传真实目录，确认并返回 Project |
| `project.remove` | `{path}` | `null`，也可用于失效的登记 |
| `fs.list` | `{path,folders?,offset?}` | `{path,parent,entries,total}`，每页最多 500 项，条目含 `name,path,dir,link` |
| `fs.mkdir` | `{path}` | `{path}`，只创建最后一级目录 |
| `fs.search` | `{path,q,mode?,limit?}` | `{hits,truncated}`，默认搜索内容，`mode:'name'` 匹配相对路径。命中含 `path,relative,name,line?,preview?`，行号从 1 开始 |
| `fs.read` | `{path,offset?,version?}` | `{path,size,version,data}`，分片下载传首次读取的版本与已接收字节数 |
| `fs.upload` | 首片 `{path,version?,attachment?,name?,offset,data,done}`，后续 `{id,offset,data,done}` | 中间片返回 `{id}`，末片返回 `{path,version}` |
| `fs.cancel` | `{id}` | `null`，丢弃尚未提交的上传 |

读写每片最多 384 KiB 原始数据，`data` 使用标准 Base64，`offset` 从 0 开始。新建文件省略 `version`，同名时失败。修改文件时带上读取版本，接入端在同一目录写临时文件，最后一次检查版本和权限后替换目标。若其他进程已改动，工作台保留编辑缓冲。Git 检查与文件版本检查均采用乐观并发控制，外部进程可继续读写。单个接入端最多保留 32 个进行中的上传，收到下一次上传时回收已闲置十分钟的任务。

`attachment:true` 时传已信任的项目目录和独立的 `name`。附件写入接入端数据目录下的 `attachments/<id>/`，返回路径可交给 `session.send`。接入端启动或创建新附件时清理超过一天的附件目录。前端分片逻辑见 [files.ts](../web/src/workspace/files.ts)。

编辑器支持不超过 8 MiB 的 UTF-8 文本和常用图片预览，保留 UTF-8 BOM 及统一的 CRLF 换行。可直接下载更大的文件。全文搜索跳过大于 2 MiB 的文件、二进制、Git 排除项、`.git`、`node_modules`、`target` 和符号链接。每次搜索最多约五秒，默认 100 条，上限 300 条。

## Git RPC

除 `git.clone` 外都传已信任的工作区根 `path`。文件路径相对于该根。Git 通过本机可执行文件和当前用户的身份配置运行，禁止交互式终端口令输入。每次 Git 子命令等待上限 120 秒，输出上限 512 KiB。超时后先核对实际状态。

| 方法 | 参数 | 结果 |
|---|---|---|
| `git.clone` | `{url,path}` | `path` 为新的目标目录，返回 Project |
| `git.status` | `{path}` | `{repo,branch,head,origin,indexVersion,files,hidden}`，文件含 `file,index,work`。普通目录返回 `{repo:false,files:[]}` |
| `git.diff` | `{path,file,staged?}` | `{text}`，默认显示工作区与暂存区的差异 |
| `git.stage`、`git.unstage` | `{path,files}` | `null`，每次选择 1 至 500 个文件 |
| `git.commit` | `{path,branch,indexVersion,message,confirm:true}` | `null`，版本取自最近一次核对过的 `git.status` |
| `git.push` | `{path,branch,head,origin,confirm:true}` | `null`，目标信息取自核对过的 `git.status` |
| `git.branches` | `{path}` | 本地分支名称数组 |
| `git.switch` | `{path,branch,create?,confirm:true}` | `null`，`create:true` 从当前提交新建分支 |
| `git.worktree.list` | `{path}` | `{path,branch,main,locked}` 数组 |
| `git.worktree.add` | `{path,target,branch,base?}` | 新工作树的 Project |
| `git.worktree.remove` | `{path,target,confirm:true}` | `null`，删除关联工作树并移除登记 |

运行 `cargo test --locked -p vibe-workspace` 可在临时目录复核项目登记、权限、分片传输、外部改动、Git 暂存变更、分支占用、工作树移除和本地裸仓库推送。
