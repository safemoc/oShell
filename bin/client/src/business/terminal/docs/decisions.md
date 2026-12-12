# 终端业务架构设计与技术选型

为每个会话保留独立 PTY 及事件订阅。业务层负责会话标签、交互连接结果和认证弹窗，桌面层负责页面组装。

右侧面板展示 CPU、内存、系统盘用量和聚合收发速率。CPU 累计计数和网络字节差分需要两次样本；采集失败时显示提示和缺失值，不回退到本机或显示假数据。

沿用主机库的 12 px 曲率路径。终端组件自身绘制的矩形背景位于 8 px 内边距内，轮廓外保留透明区域，可显示窗口左上方的渐变。

监控展示参考 iShell，但只显示当前采集器已提供的指标。概览展示 CPU、内存、聚合网速和系统盘；网络视图展示聚合上下行走势、峰值和累计字节。不显示未采集的进程、分网卡、挂载点或磁盘
I/O。趋势在客户端按当前会话保留最多 150 个采样点，缺失断线、切换清空。

扩展版已接入 Linux 进程、挂载盘及分接口；尚未接入磁盘 I/O。不支持相应细节的平台不显示推测值。

首版只在本地 Bash 5+ 且启用带标记粘贴时显示补全。检验光标前的终端回显与已知前缀一致后，Tab 或鼠标仅粘贴剩余可打印字符，不提交命令。游标编辑、交互进程和非标准提示符不做猜测。最近使用仅在应用内记录命令名或已识别的 Docker 指令路径，不保留参数、不读取现有 Shell 历史。Docker 常用子命令参考 [Docker CLI](https://docs.docker.com/reference/cli/docker/)、[image](https://docs.docker.com/reference/cli/docker/image/)、[compose](https://docs.docker.com/reference/cli/docker/compose/)。

APT 语义参见 Debian [apt(8)](https://manpages.debian.org/stable/apt/apt.8.en.html) 和 [apt-cache(8)](https://manpages.debian.org/stable/apt/apt-cache.8.en.html)；变更系统的模板不含自动确认参数。

- 监控抽屉共享桌面 16 ms 帧时钟，并使用与主机详情相同的弹簧响应（阻尼比 1）。绘制进度和采样开关分开处理。

- 主键拖动超过阈值后显示插入位置，仅在标签栏内释放时改变顺序；低于阈值的是正常点击。中键走现有关闭消息。
