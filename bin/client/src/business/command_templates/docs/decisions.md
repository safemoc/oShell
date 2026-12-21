# 命令模板架构设计与技术选型

命令模板负责编辑和参数填充，运行由终端或任务模块接手。

页面沿用 Iced 与应用配色，内置模板用静态示例，个人片段、收藏和分组保存在本机 SQLite。剪贴板用于复制预览结果；选定空闲本地 Bash 后可填入，执行须再次确认，不向远程会话或交互程序注入。

APT 语义参见 Debian [apt(8)](https://manpages.debian.org/stable/apt/apt.8.en.html) 和 [apt-cache(8)](https://manpages.debian.org/stable/apt/apt-cache.8.en.html)；变更系统的模板不含自动确认参数。
