# 小账本 · Expenses Track

小账本是用 Rust 和 GPUI 编写的 Windows 个人记账应用。交易保存在本机 SQLite 数据库中，使用单账本、人民币记账，金额精确到分。不开启 AI 也能记账、导入、统计和备份。

![Windows 11 正式版统计页，使用一万笔合成交易](docs/release-statistics.svg)

> 截图来自 Windows 11 上的 Release 构建，展示 10,000 笔合成交易中的当月数据。

## 可以用它做什么

- **总览与账单**：查看月度收支和分类排行，按日期、类型、分类、来源、商户或备注查找交易。支持编辑、跨页批量选择、删除和从回收站恢复。
- **退款与转账**：可从原支出登记退款。退款在实际发生日抵扣支出，内部转账不计入收入或支出。例如上月支出 100 元、本月退回 20 元，本月没有其他支出时，净支出为 −20 元。
- **导入中心**：读取支付宝 CSV、微信支付 XLSX 和本应用导出的账单。先预览，核对重复、冲突及异常行，再确认入账。可从导入历史查看批次明细。
- **统计分析**：按周、月、年或自定义区间比较收支，从分类或商户跳转到对应账单。
- **偏好设置**：管理分类，按日期或筛选结果导出 CSV，创建和恢复完整备份。
- **可选 AI 助手**：按 Ctrl+3 打开。支持 OpenAI 和 Claude 协议，需自行配置服务和密钥。自然语言记账先生成草稿，确认后才保存。使用外部服务前请核对接收方、发送范围及费用；不要把密钥写进仓库。

## 编译与运行

建议使用 Windows 11 x64。安装 Visual Studio Build Tools，选择“使用 C++ 的桌面开发”及 Windows SDK，再通过 rustup 安装稳定版 Rust（MSVC）。项目使用 Rust 2024 edition，开发环境为 Rust 1.100.1、x86_64-pc-windows-msvc。SQLite 随依赖编译，无需另装数据库服务。

在项目根目录打开 PowerShell。首次构建需要下载依赖；保留 Cargo.lock 以使用锁定版本。

```powershell
rustc -Vv
cargo run --locked
```

退出调试版后，运行测试并构建正式版：

```powershell
cargo test --locked --target-dir ./target
cargo build --release --locked --target-dir ./target
.\target\release\expenses-track.exe
```

指定 `--target-dir ./target` 可避免本机 Cargo 配置改变上述产物位置。依赖已缓存时可追加 `--offline`。正式版也可直接双击启动。调试版和正式版默认打开同一账本，不能同时占用它。

## 数据目录与试用

默认账本是 `%LOCALAPPDATA%\ExpensesTrack\data\ledger.sqlite3`。首次启动自动创建目录。日志位于 `%LOCALAPPDATA%\ExpensesTrack\logs\app.log`，下一条记录将使文件超过 1 MiB 时轮换为 `app.1.log`。启动异常时先检查目录是否可写、是否已有实例运行，再查看日志。

要试导入而不影响日常账本，可在**新的 PowerShell 窗口**里从项目根目录执行：

```powershell
$env:EXPENSES_DATA_DIR = Join-Path $env:LOCALAPPDATA ("ExpensesTrack-Test-" + [guid]::NewGuid())
$env:EXPENSES_DATA_DIR
.\target\release\expenses-track.exe
```

记下打印的路径。自定义目录必须是可写的绝对路径，账本直接放在该目录下，日志在其 `logs` 子目录。切换目录不会迁移旧数据。退出程序并关闭这个 PowerShell 窗口后，临时设置不再影响新开的窗口。若账本看起来为空，先核对启动时使用的目录，不要急着重新导入。

## 备份、恢复与换机

**CSV 是交易明细，不是整本备份。** 换机、升级或大批量调整前，请使用“偏好设置 → 备份与恢复”。

1. **创建备份**：点击“创建备份”，选择可信、可写的本地 NTFS 目录。成功后核对笔数和实际路径，保留生成的 `expenses-backup-*.sqlite3`。备份包含账单、分类和导入历史，不包含 AI 密钥，文件未加密。建议另存一份到受保护的独立存储设备。
2. **核对来源**：在目标电脑将备份复制到可写的本地目录，点击“选择备份”。检查校验结果、笔数、备份路径和恢复前安全副本路径。如果要保留当前账本，建议先另做备份。
3. **整本替换**：确认无误再点击“确认整本替换”。恢复不会合并两份账本，未提交的导入预览和问答会被清除。应用先在所选备份旁创建 `expenses-before-restore-*.sqlite3`，创建失败会停止恢复。
4. **验证或退回**：重启后核对月份收支、代表性交易和导入历史。需要退回时，在“选择备份”中选取上一步的安全副本，核对后再次整本恢复。

只恢复可信来源的文件。不要在应用运行时直接覆盖数据库，也不要把日志或锁文件当作备份。

## 许可证

小账本的原创代码采用 [PolyForm Noncommercial License 1.0.0](LICENSE)。源码公开，个人可免费记账、学习、研究和进行非商业二次开发。非商业再分发时，请向接收者提供许可证全文或链接，并按条款保留要求传递的声明。

本许可不授予商业使用权。如需销售原版或修改版、集成到商业产品或提供收费服务，请事先向相关权利人取得单独授权。具体范围以 [英文许可条款](https://polyformproject.org/licenses/noncommercial/1.0.0/) 为准。

第三方代码保留各自的许可，详见[第三方代码声明](THIRD_PARTY_NOTICES.md)。
