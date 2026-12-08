# 设置模块代码架构

设置页位于 `business/settings`，由桌面导航打开。左侧选择基础、终端、快捷键、安全、账号、云同步和关于，右侧随分类切换。基础分类按主题与语言、启动与界面、字体与配置、自定义背景展示选项入口。分类和选项在 `mod.rs` 中由同一份目录定义，搜索与页面渲染共用该目录。

```mermaid
flowchart TB
    Nav["桌面导航"] --> Settings["设置页"]
    Settings --> Category["分类与选项目录"]
    Settings --> Search["设置搜索"]
    Category --> Entry["选项入口"]
    Search --> Entry
```

选项入口显示对应名称和待接入状态。当前模块的内存状态只用于记录分类、搜索词和打开的选项。
