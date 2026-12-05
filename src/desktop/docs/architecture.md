# 桌面模块代码架构

## 模块结构

`src/main.rs` 启动 Iced。`src/desktop/mod.rs` 管理窗口布局、面板和终端标签，`src/desktop/terminal.rs` 负责创建本地 Shell 和系统 OpenSSH 的 PTY 并适配 `iced_term`。每个标签有独立的终端对象，使用单调递增的 ID 路由消息。切换标签时只绘制当前终端，后台标签仍接收 PTY 事件。

```mermaid
flowchart TB
    Window["Iced 窗口"] --> Sidebar["主机库与监控面板"]
    Window --> Tabs["会话标签状态"]
    Tabs --> Active["当前终端视图"]
    Tabs --> Events["所有会话的事件订阅"]
    Active <--> Backend["iced_term / Alacritty"]
    Backend --> Events
    Backend <--> PTY["Shell / SSH PTY"]
```

初始窗口显示主机库。点击本地终端或 SSH 连接时打开对应 PTY。关闭标签或收到退出事件时，移除对应终端并交由 PTY 后端释放资源。关闭当前标签时优先选中右侧标签，其次选中左侧标签。测试连接结束或 SSH 登录失败时回到主机库。

终端视图按会话 ID 监听显示事件。新建或切回标签时，用实际工作区尺寸同步对应 PTY。窗口和面板的尺寸变化也会同步到当前终端。

主机库由独立 `hosts` 模块负责。SSH 会话建立期间读取本次客户端诊断，获取认证结果后交由主机库记录。

`chrome.rs` 渲染应用内标题栏、窗口按钮和工作区导航，用 Iced 窗口任务响应操作。标题栏采用无装饰窗口，按钮和拖动区域将操作交给 Iced。设置页与主机库、终端页共用外层布局，切换页面时后台会话继续接收 PTY 事件。`style.rs` 提供这些页面共用的配色和图标。

工作区导航位于窗口左侧。`Desktop` 管理当前窗口中的展开状态，`chrome.rs` 用同一组导航项渲染折叠图标和展开后的图标与文字。空间不足时主导航可滚动，运行任务、设置和侧边栏开关固定在底部。

OpenSSH askpass 调用应用的辅助入口，使用带随机令牌的本机回环连接与 SSH 会话通信。桌面收到首次主机指纹时弹窗确认，用户信任后交回该指纹，由 OpenSSH 写入已知主机。拒绝即取消当前尝试，原有主机状态保留。
