# 工作台与加密通道

`web/src/bridge.ts` 导出以下 Vue 响应状态和函数。启动时调用一次 `init()`，自动恢复登录和通道。UI 通过 phase 选择界面，并展示 error。初始化入口从 #setup=... 自动提取，也允许手动填。过期、审批、更新等时间为毫秒时间戳，0 为永久。错误以 Error 抛出，权限与列表自动刷新。

```ts
interface Host { id:string; name:string; pending:boolean; online:boolean; ready:boolean; key:string; fingerprint:string; error?:string; latency?:number; version:string; expires:number; upgradeRequired?:boolean }
interface Browser { id:string; name:string; username?:string; admin?:boolean; accountId?:string; disabled?:boolean; loggedIn?:boolean; key:string; signer:string; fingerprint:string; status:'pending'|'trusted'|'unverified'; hosts:string[]; expires:number; created:number }
interface Policy { name:string; welcome:string; announcement:string; loginDays:number; pairMinutes:number; pendingHours:number; grantHours:number; allowPermanent:boolean; autoCheck:boolean }
interface Account { id:string; username:string; admin:boolean; disabled:boolean; twoFactor:boolean }
interface LoginDevice { id:string; name:string; current:boolean; expires:number; loggedIn:boolean }
interface Deployment { listen:string; origin:string; tls:boolean; dataDir:string }
interface QuietHours { start:number; end:number; offset:number }
interface Update { current:string; available:boolean; version?:string; source?:string; note?:string; docker?:boolean; command?:string; auto?:boolean }
const state = reactive({
 phase: 'loading'|'setup'|'login'|'twoFactorSetup'|'pending'|'ready', setupToken:'', error:'',
 id:'', peer:'', fingerprint:'', version:'', hosts:Host[], browsers:Browser[], connected:false, admin:false, offlineAt:0,
 site:{ name:'Vibe Remote', welcome:'', announcement:'' }, policy:null as Policy|null, deployment:null as Deployment|null,
 accountId:'', preferences:{} as Record<string,unknown>, accounts:Account[], loginDevices:LoginDevice[],
 pushQuiet:null as QuietHours|null, pushSilent:undefined as boolean|undefined,
 username:'', adminAccount:false, twoFactor:undefined as boolean|undefined, pushSupported:false, pushKinds:string[], serverUpdate:null as Update|null,
})
async function init():Promise<void>
async function setup(password:string, name:string, token?:string, username?:string):Promise<void>
async function login(password:string, name:string, code?:string, username?:string):Promise<void>
function createUser(username:string, password:string):Promise<void>
function modifyUser(user:Account, op:'enable'|'disable'|'logout'|'reset', password?:string):Promise<void>
function changeUsername(currentPassword:string, username:string, previous:string):Promise<void>
function changePassword(currentPassword:string, password:string):Promise<void>
function logoutDevice(id:string):Promise<void>
function savePolicy(policy:Policy, previous:Policy):Promise<void>
async function updatePreferences(accountId:string, preferences:Record<string,unknown>):Promise<void>
async function startTwoFactor(password:string):Promise<{secret:string,uri:string,expires:number}>
async function startReplacement(password:string, code:string):ReturnType<typeof startTwoFactor>
async function enableTwoFactor(code:string):Promise<string[]>
async function finishTwoFactor():Promise<void>
async function disableTwoFactor(password:string, code:string):Promise<void>
async function logout():Promise<void>
async function refresh():Promise<void>
async function pair():Promise<{code:string; command:string; expires:number; siteFingerprint:string}>
async function confirmHost(hostId:string):Promise<void>
async function approve(browserId:string, hostIds:string[], hours?:number, replace?:boolean):Promise<void>
async function revoke(id:string):Promise<void> // 主机/浏览器
async function rename(id:string, name:string):Promise<void>
async function push(kinds:string[], quiet?:QuietHours|null, silent?:boolean):Promise<void> // approval question complete error offline 为空表示关闭
async function checkUpdate(hostId?:string):Promise<Update> // 省略为服务端
async function installUpdate(hostId?:string):Promise<void>
async function autoUpdate(enabled:boolean, hostId?:string):Promise<void> // 自动检测
async function rpc<T=any>(hostId:string, method:string, params?:Record<string,any>):Promise<T>
function onEvent(fn:(hostId:string,event:any)=>void):()=>void // 返回取消函数，事件含 {type:'ready'} 重连需重拉 session 列表和打开会话详情
async function cache(key:string,value:any):Promise<void> // 浏览器加密缓存，value=null 删除
async function cached<T=any>(key:string):Promise<T|null>
```

初始化和登录默认填入 `admin`，管理员身份由账号记录决定。不同账号使用独立的浏览器配置。只有通过双重验证的管理员可以调用 `createUser`。普通账号逐个浏览器授权，授权前核对 `browser.username` 和指纹。

匿名状态不返回 `twoFactor`。已绑定验证器的账号提交正确密码且缺少验证码时，接口返回 HTTP 400 和 `twoFactorRequired: true`，`login` 抛出 `TwoFactorRequired`。页面保留密码并提示输入动态验证码或恢复码，再调用 `login`。

已登录时，`state.username`、`state.adminAccount` 和 `state.twoFactor` 分别表示当前账号的用户名、管理员身份和双重验证状态。仅当 `state.admin` 为真时才可执行管理操作。管理员首次绑定时进入 `twoFactorSetup`，不能管理或访问主机。调用 `startTwoFactor` 发起绑定，`enableTwoFactor` 确认并返回一次性恢复码。用户保存后调用 `finishTwoFactor` 进入工作台。

管理员更换验证器时，`startReplacement` 验证密码并消耗旧动态码或恢复码，`enableTwoFactor` 验证新动态码后才替换原验证器及恢复码。仅普通账号可调用 `disableTwoFactor`。开启、更换或关闭后，仅当前账号的其他登录会话失效。

`state.version` 是服务端产品版本，`host.version` 是该主机的接入端产品版本，二者可以不同。更新检查只比较目标端的当前版本和该端可用版本。不要通过比较两端产品版本推断 `host.upgradeRequired` 或功能支持情况；Agent 功能以 `agent.list` 返回的能力为准。见[独立发版与异步升级设计](adr/0001-independent-releases.md)。

网页、接入端和服务端使用协议 2。`pair` 的 `siteFingerprint` 对应命令中 `--verify` 指定的站点公钥指纹。`host.pending` 为真时核对主机指纹，再调用 `confirmHost`。`host.upgradeRequired` 表示接入端需升级并重连。`state.peer` 是当前标签控制连接 ID，重连时可能更新。

管理员浏览器无需授权。状态为 `unverified` 的管理员浏览器须重新登录并完成双重验证。普通账号的浏览器处于 `pending` 时可用 `approve` 授权。新授权按站点默认值传入 `state.policy.grantHours`。调整已有授权时传 `replace=true`，`hours=-1` 可保留原截止时间。仅当站点允许长期授权时才能传 `0`。

`changeUsername` 仅修改当前已授权账号的用户名。传入当前密码、新用户名和开始编辑时的用户名 `previous`。改名保留账号 ID、已有登录及授权，取消尚未完成的验证器绑定或更换。若其他设备已经改名，需重新核对最新用户名。

`state.site` 公开可读，`policy`、`deployment` 和 `accounts` 仅管理员可见。`savePolicy` 同时提交新值和编辑前的完整策略，服务端发现冲突时需重新载入。`modifyUser` 传入管理员确认时的普通账号对象，服务端会核对账号 ID 和原用户名，重置密码时另传新密码。`logoutDevice` 仅退出当前账号的其他浏览器，保留主机授权。

`updatePreferences` 只传当前账号 ID 和改动的[账号偏好](workbench.md#偏好设置)。`push` 按浏览器单独保存订阅。免打扰时段从 `quiet.start` 开始，到 `quiet.end` 恢复推送，两者均为本地零点起的分钟数，支持跨午夜。`offset` 为保存时本地相对 UTC 的分钟偏移，东八区为 480。开启 `silent` 后，Service Worker 在显示通知时请求静音。旧版服务端未返回 `pushSilent` 时仅提供事件选择。

`rpc(id,'host.info')` 返回 [HostInfo](../web/src/groups.ts)，包括平台、版本、授权根、Shell 开关、资源占用、索引数、缓存大小和诊断。CPU 单位为百分比，容量单位为字节，运行时长单位为秒。根目录和 Shell 在本机配置。其余 RPC 见 [会话](agents.md#rpc-约定) 和 [工作区](workspace.md#rpc-约定)。
