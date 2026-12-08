# 桌面模块代码架构

## 模块结构

`bin/client/src/main.rs` 启动桌面应用。`desktop/mod.rs` 管理窗口布局、主题和当前页面，通过业务模块组装主机库、设置和终端工作区。`business/terminal` 管理终端标签和 SSH 认证弹窗，并通过系统层打开会话。

```mermaid
flowchart TB
    Main["main · 程序入口"] --> Window["desktop · Iced 窗口及导航"]
    Window --> Hosts["business/hosts · 主机库"]
    Window --> Settings["business/settings · 设置"]
    Window --> Terminal["business/terminal · 终端标签"]
    Hosts --> Storage["system/storage · SQLite"]
    Terminal --> SSH["system/ssh · OpenSSH"]
    Terminal --> PTY["system/terminal · PTY"]
```

初始窗口显示主机库。点击本地终端或 SSH 连接时打开对应 PTY。关闭标签或收到退出事件时，移除对应终端并交由 PTY 后端释放资源。关闭当前标签时优先选中右侧标签，其次选中左侧标签。测试连接结束或 SSH 登录失败时回到主机库。

终端视图按会话 ID 监听显示事件。新建或切回标签时，用实际工作区尺寸同步对应 PTY。窗口和面板的尺寸变化也会同步到当前终端。

主机库发起连接时，桌面将连接请求交给终端业务。终端业务读取认证结果并交由主机库记录。桌面根据终端业务返回的导航操作选择会话或主机库页面。

`chrome.rs` 渲染应用内标题栏、窗口按钮和工作区导航，用 Iced 窗口任务响应操作。标题栏采用无装饰窗口，按钮和拖动区域将操作交给 Iced。设置页与主机库、终端页共用外层布局，切换页面时后台会话继续接收 PTY 事件。源码根目录的 `style.rs` 提供各页面共用的配色和图标。

工作区导航位于窗口左侧。`Desktop` 管理展开目标和动画进度，仅在过渡期间订阅动画时钟。`chrome.rs` 用该进度调整导航宽度、按钮尺寸和行间距，展开到位后显示文字与快速打开。空间不足时主导航可滚动，运行任务、设置和侧边栏开关固定在底部。

桌面根据当前页面选择业务模块的视图，并更新导航选中状态。文件管理、命令库、笔记、SQL 管理、AI 助手、工具和运行任务的内容区由对应模块提供。`工具` 打开 `business/plugins` 页面。这七个模块目前各自返回空白视图。

`Desktop` 管理当前窗口的 Iced 主题。状态栏灯泡切换深浅配色，`style.rs` 按所选主题解析桌面、主机库和设置共享的颜色。终端业务同步更新现有终端的显示配色。

OpenSSH 会通过同一程序的 `system/ssh` 辅助入口请求认证输入。桌面负责在当前页面之上展示终端业务的认证弹窗。
