# 工作台与加密通道

`web/src/bridge.ts` 导出以下 Vue 响应状态和函数。启动时调用一次 `init()`，自动恢复登录和通道。UI 通过 phase 选择界面，并展示 error。初始化入口从 #setup=... 自动提取，也允许手动填。过期、审批、更新等时间为毫秒时间戳，0 为永久。错误以 Error 抛出，权限与列表自动刷新。

```ts
interface Host { id:string; name:string; pending:boolean; online:boolean; ready:boolean; key:string; fingerprint:string; error?:string; latency?:number; version:string; expires:number }
interface Browser { id:string; name:string; username?:string; key:string; signer:string; fingerprint:string; status:'pending'|'trusted'; hosts:string[]; expires:number; created:number }
interface Update { current:string; available:boolean; version?:string; source?:string; note?:string; docker?:boolean; command?:string; auto?:boolean }
const state = reactive({
 phase: 'loading'|'setup'|'login'|'pending'|'ready', setupToken:'', error:'',
 id:'', peer:'', fingerprint:'', version:'', hosts:Host[], browsers:Browser[], connected:false, admin:false, offlineAt:0,
 username:'', twoFactor:undefined as boolean|undefined, pushSupported:false, pushKinds:string[], serverUpdate:null as Update|null,
})
async function init():Promise<void>
async function setup(password:string, name:string, token?:string, username?:string):Promise<void>
async function login(password:string, name:string, code?:string, username?:string):Promise<void>
async function createUser(username:string, password:string):Promise<void>
async function startTwoFactor(password:string):Promise<{secret:string,uri:string,expires:number}>
async function enableTwoFactor(code:string):Promise<string[]>
async function disableTwoFactor(password:string, code:string):Promise<void>
async function logout():Promise<void>
async function refresh():Promise<void>
async function pair():Promise<{code:string; command:string; expires:number}> // 新主机出现后 UI 请对照 fingerprint 并点 confirmHost
async function confirmHost(hostId:string):Promise<void>
async function approve(browserId:string, hostIds:string[], hours?:number, replace?:boolean):Promise<void>
async function revoke(id:string):Promise<void> // 主机/浏览器
async function rename(id:string, name:string):Promise<void>
async function push(kinds:string[]):Promise<void> // approval question complete error offline 为空表示关闭
async function checkUpdate(hostId?:string):Promise<Update> // 省略为服务端
async function installUpdate(hostId?:string):Promise<void>
async function autoUpdate(enabled:boolean, hostId?:string):Promise<void> // 自动检测
async function rpc<T=any>(hostId:string, method:string, params?:Record<string,any>):Promise<T>
function onEvent(fn:(hostId:string,event:any)=>void):()=>void // 返回取消函数，事件含 {type:'ready'} 重连需重拉 session 列表和打开会话详情
async function cache(key:string,value:any):Promise<void> // 浏览器加密缓存，value=null 删除
async function cached<T=any>(key:string):Promise<T|null>
```

初始化和登录默认使用 `admin`。不同账号使用独立的浏览器配置。只有管理员设备可以调用 `createUser`，新账号的浏览器仍需单独授权。授权前请核对 `browser.username` 和指纹。

匿名状态不返回 `twoFactor`。登录密码正确且缺少验证码时，接口返回 HTTP 400 和 `twoFactorRequired: true`，`login` 抛出 `TwoFactorRequired`。页面保留密码并提示输入动态验证码或恢复码，再调用 `login`。旧服务端仍使用匿名状态中的 `twoFactor` 开关。

已登录时，`state.username` 和 `state.twoFactor` 属于当前账号。`state.admin` 表示当前浏览器拥有管理权限。双重验证操作无需指定账号。开启或关闭后，仅当前账号的其他登录会话失效。

`host.pending` 为 true 时需要核对主机指纹。`state.peer` 是当前标签控制连接 ID，重连时可能更新。调整已有浏览器的主机范围时传 `replace=true`，使用 `hours=-1` 保留原截止时间，`0` 表示长期有效。

`rpc(id,'host.info')` 返回 [HostInfo](../web/src/groups.ts)，包括平台、版本、授权根、Shell 开关、资源占用、索引数、缓存大小和诊断。CPU 单位为百分比，容量单位为字节，运行时长单位为秒。根目录和 Shell 在本机配置。其余 RPC 见 [会话](agents.md#rpc-约定) 和 [工作区](workspace.md#rpc-约定)。
