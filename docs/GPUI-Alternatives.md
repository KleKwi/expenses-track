# Windows · 官方 GPUI 0.3.0 组件库选型

2026-12-14｜结论：四个候选中，优先验证 **gpui-widgets 0.4.0**。它直接精确依赖 [Zed 官方 gpui 0.3.0](https://crates.io/crates/gpui/0.3.0)，本机 rustc 1.100.1（x86_64-pc-windows-msvc）满足其 Rust 1.100 要求。这里的“匹配”仅指依赖声明，不代表已经通过 Windows 编译、运行或中文输入验收。

## 发布包对照

| 候选及发布清单 | 框架身份与默认特性 | 已核对的控件与取舍 |
| --- | --- | --- |
| [gpui-widgets 0.4.0](https://docs.rs/crate/gpui-widgets/0.4.0/source/Cargo.toml) | gpui =0.3.0；未列出自身默认特性组 | [作者说明](https://docs.rs/crate/gpui-widgets/0.4.0/source/README.md)：TextInput 支持选区、剪贴板和中文 IME；Select 可搜索，另有 DatePicker、DateRangePicker、Modal、按稳定行键选择的 DataTable。可覆盖录入、筛选、流水列表和确认弹窗。 |
| [gpui-ui-kit 0.5.10](https://docs.rs/crate/gpui-ui-kit/0.5.10/source/Cargo.toml) | gpui 0.2（即 ≥0.2.0、<0.3.0）；未列出自身默认特性组 | [导出](https://docs.rs/crate/gpui-ui-kit/0.5.10/source/src/lib.rs)：Input、NumberInput、Select、Dialog。会引入另一条 GPUI 版本线，不直接接入。 |
| [gpui_ce_components 0.3.0](https://docs.rs/crate/gpui_ce_components/0.3.0/source/Cargo.toml) | 实际包 gpui-ce =0.3.0；未列出自身默认特性组 | [导出](https://docs.rs/crate/gpui_ce_components/0.3.0/source/src/lib.rs)：input、select、date_picker、table、dialog。版本号相同但包名不同，不能据此共用 App。 |
| [gpui-cn 0.9.0](https://docs.rs/crate/gpui-cn/0.9.0/source/Cargo.toml) | Rust 1.96；依赖 gpui-kit 0.8.1，默认开启 gpui-fast 并转发给 gpui-kit | [导出](https://docs.rs/crate/gpui-cn/0.9.0/source/src/lib.rs)：Input、Textarea、Select、Dialog、FilePicker。[随包锁文件](https://docs.rs/crate/gpui-cn/0.9.0/source/Cargo.lock)记录 gpui-fast 0.1.12、gpui-component 0.8.1；锁文件不是实际启用图，关闭默认特性也不能据此认定切回官方 gpui。 |

## 接入前验证

1. 独立最小工程用相同注册表的官方 gpui、gpui_platform 和 gpui-widgets。检查 cargo tree -d 及 cargo tree -i gpui@0.3.0，并在宿主窗口实际创建 TextInput，验证跨库类型。官方 [默认特性](https://docs.rs/crate/gpui/0.3.0/source/Cargo.toml)含 windows-manifest，勿为消除冲突盲目关闭。
2. 按[初始化说明](https://docs.rs/crate/gpui-widgets/0.4.0/source/src/lib.rs)注册 text_input::bind_keys，实测微软拼音候选确认不触发保存、弹窗关闭后焦点恢复、排序后仍选中相同流水 ID。
3. 金额用文本草稿，提交时按十进制校验并转换为 i64 分。[NumberInput 源码](https://docs.rs/crate/gpui-widgets/0.4.0/source/src/input/number_input.rs)的回调值是 Option<f64>，不宜作为账务金额来源。

**证据范围**：在线 crates.io API 请求被网络策略拦截，无法独立确认实时最新稳定版。以上版本来自 cargo info --offline --verbose 和本机 crates.io 发布包源码；链接指向对应版本供复核。Cargo 提示全局缓存使用记录只读，但五项元数据查询均成功。未单独缓存 gpui-kit 0.8.1，未核实其非默认后端；本调研未改依赖或执行编译。

## 主工程选型补验（2026-12-14）

主会话在线 cargo info 核实 gpui-widgets 0.4.0。另建忽略目录中的独立 Windows 探针，依赖 gpui =0.3.0 与 gpui-widgets =0.4.0，在接收 &mut gpui::App 的函数中通过 cx.new(|cx| TextInput::new(cx).placeholder("备注")) 返回 Entity<TextInput>。cargo build --offline --locked 成功，cargo tree -i gpui 确认两条路径共用官方 0.3.0。仅验证构造与编译，未打开窗口或实测输入法。正式工程未接入。
