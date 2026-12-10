# 设置模块代码架构

设置页位于 `business/settings`，由桌面导航打开。左侧选择基础、终端、快捷键、安全、账号、云同步和关于，右侧随分类切换。基础分类按主题与语言、启动与界面、字体与配置、自定义背景展示选项入口。分类和选项在
`mod.rs` 中由同一份目录定义，搜索与页面渲染共用该目录。

```mermaid
flowchart TB
    Nav["桌面导航"] --> Settings["设置页"]
    Settings --> Category["分类与选项目录"]
    Settings --> Search["设置搜索"]
    Category --> Entry["选项入口"]
    Search --> Entry
```

未实现的选项入口显示待接入状态，已实现的外观选项由 `appearance.rs` 管理草稿、校验和保存反馈。

应用主题和强调色保存在客户端 TOML 的 `[appearance]`，桌面与页脚灯泡共用同一状态，并实时更新界面。字体详情编辑既有的 `[font]`，因字体注册在启动时完成，明确提示重启后生效。
