# 命令模板架构设计与技术选型

命令模板负责编辑和参数填充，运行由终端或任务模块接手。

原型沿用 Iced 与应用配色，内置模板用静态示例，个人片段、收藏和分组只保存在当前应用进程中。剪贴板可用于复制预览结果；填入和执行只走界面反馈，不触发终端或 SSH。

APT 语义参见 Debian [apt(8)](https://manpages.debian.org/stable/apt/apt.8.en.html) 和 [apt-cache(8)](https://manpages.debian.org/stable/apt/apt-cache.8.en.html)；变更系统的模板不含自动确认参数。
