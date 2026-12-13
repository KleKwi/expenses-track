# Expenses Track 开发约定

- 新增或升级依赖前先核实注册表最新稳定版、包名、默认特性、工具链和目标平台兼容性。优先最新稳定版；不只依赖当前锁文件或版本号相似性。冲突时先说明原因，不擅自改用预发布版或分支。
- UI 组件应核查底层 GPUI 包身份和版本；必要时用独立最小工程编译验证，避免引入两套不兼容的 App 类型。
- 每次提交只做一件事，使用中文提交信息，提交前确保编译与测试通过。只暂存本次相关文件。
- Windows 下，DSH 在项目根目录执行 `cargo build --offline --locked --target-dir ./target` 和 `cargo test --offline --locked --target-dir ./target`，避免写入工作区外的构建目录。用户在普通 PowerShell 中直接执行 `cargo run`，由本机 `.cargo/config.toml` 指向独立构建目录。不要提交该配置或用沙箱构建的程序验证真实账本权限。
