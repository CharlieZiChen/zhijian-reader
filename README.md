# 纸间书架

纸间书架是一个 macOS 本地电子书阅读器。把 TXT 和 EPUB 导入书架，即可离线阅读、保存书签和续读。

## 功能

- **本地书架** · 批量导入书籍，在封面和列表视图之间切换，按书名或作者搜索。应用会保存一份书籍副本，移动原始文件后仍可阅读。
- **格式支持** · TXT 支持 UTF-8、带 BOM 的 UTF-16 和 GB18030。应用会尝试识别常见的中英文章节标题。无 DRM 的 EPUB 2/3 可显示目录、封面和书内插图。
- **书签和续读** · 应用自动保存阅读位置。重新打开时可从「最近阅读」继续，也可以用书签回到指定位置。
- **阅读排版** · 可调整字号、切换衬线或无衬线字体，并选择纸色、白色或夜间主题。
- **沉浸阅读** · 隐藏标题栏、侧栏和上下工具栏，只显示正文。
- **摸鱼模式** · 把正文变成可拖动、可调宽度的置顶单行悬浮条。用快捷键或滚轮手动逐行阅读。悬浮条可匹配正后方的底色，参考附近正文的字色和视觉字号，并在对比度不足时自动选择清晰的深色或浅色。
- **隐藏悬浮条** · 可按快捷键临时隐藏或切换持续隐藏。两种快捷键在摸鱼模式下都可从其他应用触发，悬浮条恢复时回到原来的位置。

## 下载和安装

当前版本为 **0.3.2**。公开安装包适用于搭载 **Apple 芯片（arm64）** 的 Mac，要求 **macOS 13 或更高版本**。悬浮条自动配色和字号适配要求 **macOS 14 或更高版本**。

1. 从 Release 下载 `Zhijian-Reader-v0.3.2-macos-arm64.zip` 并解压。
2. 将 `纸间书架.app` 拖入「应用程序」，然后打开。安装后也可从启动台搜索「纸间书架」。

[下载 v0.3.2（Apple 芯片版）](https://github.com/CharlieZiChen/zhijian-reader/releases/download/v0.3.2/Zhijian-Reader-v0.3.2-macos-arm64.zip) · [SHA-256 校验文件](https://github.com/CharlieZiChen/zhijian-reader/releases/download/v0.3.2/Zhijian-Reader-v0.3.2-macos-arm64.zip.sha256) · [所有版本](https://github.com/CharlieZiChen/zhijian-reader/releases)

此安装包使用临时签名（ad hoc），尚未经过 Apple 公证。macOS 可能在首次打开时提示安全检查。遇到提示时，请先确认下载来源和文件完整性，再按 Apple 的说明处理。 [Apple 支持 · 在 Mac 上安全地打开 App](https://support.apple.com/zh-cn/102445)

## 0.3.2 更新

- 修复 macOS 上用鼠标点选后录不进快捷键的问题。点选条目后可录入单键或组合键，单键需要确认，点击「保存设置」后生效。
- 改进摸鱼模式的录屏权限检查。每次进入时检查当前权限，授权有效时自动取色。悬浮条隐藏后恢复会从当前位置重新采样。

## 快捷键

打开「快捷键设置」可修改下列默认快捷键，也可调整临时隐藏的时长。可录入组合键或单键。设置单键时需要确认，摸鱼模式下的两个隐藏键还能从其他应用触发。

| 快捷键 | 操作 |
| --- | --- |
| `⌘O` | 导入书籍 |
| `⌘F` | 搜索本地书架 |
| `⌘,` | 打开快捷键设置 |
| `⌘B` | 添加书签 |
| `⌥F` | 切换沉浸阅读 |
| `⌥M` | 切换摸鱼模式 |
| `⌥←`、`⌥→` | 常规阅读时切换章节，摸鱼模式下逐行切换 |
| `⌘=`、`⌘−` | 在摸鱼模式下调整悬浮条宽度 |
| `⌥Esc` | 退出阅读模式或返回书架 |
| `⌥1` | 临时隐藏悬浮条，默认 10 秒 |
| `⌥2` | 隐藏悬浮条，再按一次恢复 |
| `⌘Q` | 退出应用 |

## 本地数据和取色权限

书籍副本、书签和进度保存在 `~/Library/Application Support/local.codex.zhijian-reader/library`。阅读功能可离线使用。需要备份时可复制整个 `library` 目录。

屏幕录制权限只用于摸鱼模式的外观适配。授权后，应用在本机采样悬浮条背后和附近的小块区域，估算底色、字色和视觉字号，随后释放图像数据。跳过授权时可以继续使用当前阅读主题。

首次使用自动配色时，在「系统设置 → 隐私与安全性」的屏幕录制设置中启用当前安装的「纸间书架」，随后完全退出并重开应用。公开安装包的临时签名随版本变化，升级后 macOS 可能要求为新版重新授权。可通过「阅读排版 → 录屏权限设置」打开系统设置。

## 从源码构建

项目使用 Vue 3、TypeScript、Tauri 2 和 Rust。在 Mac 上准备 Node.js 24、npm、Rust stable 和 Xcode Command Line Tools。构建取色功能需要包含 ScreenCaptureKit 截图接口的 macOS SDK，使用 macOS 15.2 SDK 构建已验证。 [Tauri macOS 开发环境](https://v2.tauri.app/start/prerequisites/#macos)

```bash
npm ci
npm run tauri dev
npm run tauri build -- --bundles app
```

默认的 `.app` 输出目录为 `src-tauri/target/release/bundle/macos/`。

临时签名会随构建变化，macOS 可能要求重新授权录屏。经常在同一台 Mac 上更新时，可以用同一个有效的代码签名身份签署后续构建。 [Apple 关于临时签名与录屏权限的说明](https://developer.apple.com/forums/thread/819406)

## 免责声明

- 本项目为独立开发的本地阅读器。书架和阅读界面的设计参考 Wenku8 Flutter。 [Wenku8 Flutter](https://github.com/mikufoxxx/Wenku8_Flutter)
- 书籍由读者自行导入。书籍及其插图、字体和封面的权利归相应权利人所有。请仅导入你有权使用的文件，并遵守相关法律与授权约定。
- 软件按现状提供。阅读效果和兼容性取决于文件结构与系统版本。请保留原始电子书，定期备份重要书签和阅读进度。

第三方组件按各自的许可证提供。[第三方许可与源代码链接](THIRD_PARTY_NOTICES.txt) 随发行包提供。
