# UClone Slices

[![CI](https://github.com/gkeyes/uclone-slices/actions/workflows/ci.yml/badge.svg)](https://github.com/gkeyes/uclone-slices/actions/workflows/ci.yml)
[![License](https://img.shields.io/badge/License-Apache_2.0-blue.svg)](LICENSE)
![Platform](https://img.shields.io/badge/Android-13%2B%20(Hook)%20%7C%20arm64-3DDC84)
![Root](https://img.shields.io/badge/Root-KernelSU-orange)

**UClone Slices** 是一款面向 Root Android / KernelSU 设备的应用多账号空间管理工具。通过进程级数据命名空间隔离，它可以为同一个 App 维护多个相互独立的私有数据槽位（Slice），实现单包多号与快速切换。

> [!WARNING]
> **实验性项目（当前开发候选版：`v0.3.20` / Runtime 协议 `0.3.20`）**
> Manager APK 与 KernelSU 模块**必须成对更新**。完整真机行为验收状态请参阅 [docs/DEVICE_QA.md](docs/DEVICE_QA.md)。

---

## 核心特性

* **多槽位管理**：在保留系统原始空间（Base）的基础上，为同一应用创建空白分空间或克隆原始空间，支持随时重命名与删除。
* **无感切换与默认账号**：点击槽位即可完成切换并启动 App；支持为每个应用设定**默认账号**——外部入口（桌面、通知、深层链接等）或真正离开后返回时自动切回默认账号，拍照、选文件、支付、锁屏等临时跳转则保持当前会话。
* **加密备份与恢复**：基于 `tar + zstd + age` 对 Base、单个或全部账号进行密码加密备份（`.ucsbackup`）。仅打包账号私有数据，并针对部分大型游戏（如《三角洲行动》）自动跳过可重新下载的资源文件。
* **安全防串号机制**：切换、备份与恢复前自动停止并校验目标进程，防止数据混写；应用升降级或设备重启后自动重绑配置，支持按需开启“重启后自动打开 App”。
* **安全回收区**：取消配置不会卸载应用或删除原始数据，分空间会先移入回收区保留 **7 天**，到期后自动永久清理。

---

## 隔离范围与限制

UClone Slices **仅隔离应用的内部私有数据（CE / DE）**，不修改应用包名，也不构建完整的系统级虚拟容器。使用前请明确以下边界：

| 类别 | 具体内容 |
| :--- | :--- |
| **独立隔离（按槽位切换）** | 内部私有数据目录：CE（`/data/user/0/<包名>`）与 DE（`/data/user_de/0/<包名>`） |
| **全局共享（所有槽位共用）** | 外部存储（`Android/data`、`Android/media`、OBB）、公共媒体与下载目录、Android Keystore 密钥、AccountManager、JobScheduler、FCM 推送令牌、`ANDROID_ID`、运行时权限与 AppOps、通知设置 |

> [!NOTE]
> * 某一槽位写入外部存储的文件对其他槽位可见。
> * 若应用在某个槽位重建了 **Android Keystore** 密钥，其他槽位使用旧密钥加密的本地凭证可能失效，需要重新登录。
> * **Android 17 native App zygote**：Chrome 158 等应用会派生由系统 `zygote_next` 管理的 native 进程（`<进程名>_zygote_native`、javaless renderer）。它们运行在 init 的 mount namespace 中，平台 SELinux 策略禁止其读取 App 私有数据；UClone 不会为它们安装账号数据视图，也不会因此拒绝启动，切换账号时会停止它们。
> * **暂不支持**：工作资料（Work Profile）、第二用户、系统应用 / Shared-UID 应用，以及 UID 或签名不兼容的替换安装（触发身份不兼容时会保护旧空间，拒绝自动接管）。

---

## 运行条件

| 项目 | 要求 |
| :--- | :--- |
| **Android 版本** | **Android 13 (API 33) 及以上**（完整功能，真机验证至 Android 17 / API 37）<br>Android 10–12 (API 29–32) 仅支持安装 Manager，不安装启动前切换 Hook，仅可执行账号备份与取消管理 |
| **CPU 架构** | `arm64` |
| **Root 环境** | **KernelSU**（支持加载模块并授予 Manager Root 权限） |
| **注入框架** | **Vector（libxposed API 102）** 及 **Zygisk API 4** |
| **系统用户** | 已解锁的主用户（`user0`） |
| **目标应用** | 具有桌面启动入口（Launcher）的普通第三方应用 |

---

## 下载与安装

GitHub Actions 每次 Release 会基于同一提交 SHA 生成以下产物：

* `uclone-slices-manager-<version>-<sha>.apk`
* `uclone-slices-kernelsu-<version>-<sha>.zip`
* `SHA256SUMS.txt`
* `update.json`（从 v0.3.20 正式版起供 KernelSU 使用，无需手动安装此文件）

### 安装步骤

1. **安装应用与模块**：安装 Manager APK，并在 KernelSU 中刷入对应的模块 ZIP。
2. **配置作用域**：在 Vector 中启用 UClone Slices 模块，并勾选**系统框架（System Framework）**作用域。
3. **重启设备**：重启手机并解锁 `user0`。
4. **验证运行环境**：打开 Manager 并授予 Root 权限，确认：
   * 首页标题旁的状态指示点为**绿色**；
   * 「运行环境」页面显示 Runtime 版本为 `0.3.20`，且**启动前切换已就绪**。

> [!TIP]
> Release APK 使用固定证书签名，后续升级直接**覆盖安装**即可，切勿卸载或清除 Manager 数据。

### 正式版更新

从 0.3.19 或更早版本升级时，需先手动安装一次支持更新的**正式版** APK 和同版模块。测试包（含 Actions 手动构建）不联网检查更新，模块也不注册更新源；从测试包转回正式版仍需手动覆盖两件套。

* 首页「更多 → 版本更新」：正式版默认在打开应用时每 24 小时最多检查一次，支持关闭或手动检查。只读 GitHub 最新正式 Release，不查分支、测试包或预发布。不会上传账号、应用列表或日志。
* 发现新版本后，点击下载，校验同一提交的文件、大小和 SHA-256。应用还要核对包名、安装证书与更高的版本码。应用安装交由 Android 确认，首次可能需要允许此来源安装应用。
* 覆盖安装应用后重新打开「版本更新」，获取同版模块（已下载的文件可复用），选择 KernelSU 确认；也可另存 ZIP 后从模块页安装。已安装带更新源的正式模块也可以在 KernelSU 内直接查更新，应用的自动检查开关不影响 KernelSU。不要在备份或恢复期间安装更新。若模块已暂存，按提示手动重启，勿反复刷入。

---

## 基本使用

### 1. 添加与切换账号

1. 点击首页标题栏的 **「添加」** 图标，选择需要托管的应用。
2. 进入应用详情页，创建**空白空间**或**原始空间副本**。
3. 返回首页，点击应用卡片下方的槽位按钮即可切换并启动（按钮上会实时显示进度）；当前激活槽位以**西瓜红**高亮显示，再次点击仅重新启动 App。

### 2. 默认账号与重启行为

* **默认账号**：在应用详情页可指定 Base 或任意分空间为默认账号（删除默认账号时会自动关闭此功能）。具体会话保持规则见 [默认账号与前台会话](docs/DEFAULT_ACCOUNT.md)。
* **重启自启**：在已配置应用的菜单中可开启「重启后自动切换并打开 App」；默认关闭时，重启后仅恢复槽位挂载，不主动拉起应用。

### 3. 首页排序、隐藏与备份

* 点击首页 **「更多操作」→「排序」** 调整顺序。退出搜索且有至少两个可见应用时才显示该选项。
* 在应用详情中可选择「在首页隐藏」。长按刷新临时显示，再长按收起；只影响管理器列表，不是访问控制。
* 点击首页 **「更多操作」→「备份与恢复」**，可打包全部账号、仅 Base 或单个分空间，过程在页面与通知栏显示百分比进度。
* 恢复时选择 `.ucsbackup` 文件并输入密码核对来源：Base 固定恢复至原始空间，分空间可选择覆盖已有槽位或恢复为新槽位。
* 更多格式规范与安全边界见 [docs/BACKUP_RESTORE.md](docs/BACKUP_RESTORE.md)。

### 4. 取消配置

在应用菜单中执行 **「取消配置并移除分空间」** 后，系统会自动切回 Base 并移除托管登记。原有分空间的 CE/DE 数据会移入回收区保留 **7 天**，到期后由 Runtime 在开机协调或下一次取消配置时永久清理。

---

## 架构概览

```mermaid
flowchart LR
    UI["Manager<br/>Compose UI + SAF + 前台服务"] --> RPC["版本化 JSON 协议<br/>Unix Socket"]
    UI --> Helper["校验过的 Root Helper<br/>tar + zstd + age"]
    RPC --> Runtime["Rust Runtime<br/>Use Cases"]
    Runtime --> Store["PackageStore"]
    Runtime --> Slots["SlotStorage<br/>CE + DE 成对操作"]
    Runtime --> Android["AndroidOps<br/>停止 / 挂载 / 验证 / 启动"]
```

* **单一真相源**：`PackageAggregate` 是唯一的持久化业务状态；启动许可、进程证明与临时会话均为运行时派生状态，备份/恢复仅使用可清理的事务 sidecar。
* **职责分离**：Manager 负责 UI、SAF 文件交互及归档加解密，不直接操作账号目录；Rust Runtime 通过 `PackageStore`、`SlotStorage`、`AndroidOps` 三个底层端口封装完整事务顺序与中断恢复。
* **隔离执行链**：KernelSU Shell 从 `init` 派生独立 slave mount namespace 启动 Runtime（由 namespace anchor 在 daemon 重启期间维持视图）；Vector 在系统启动入口与业务 Application 绑定前执行门禁；Zygisk companion 在业务代码运行前固定进程的 CE/DE 视图。

### 仓库结构

* `runtime/`：Rust 领域聚合、Use Case、端口、生产适配器与 Unix Socket 入口。
* `manager-app/`：Jetpack Compose 管理端应用。
* `protocol/fixtures/`：Rust 与 Kotlin 共用的协议测试夹具。
* `kernelsu/`：KernelSU 模块启动脚本与打包层。
* `native/`：Zygisk 接入、进程视图 worker 与 namespace anchor。
* `tools/`：构建校验脚本及只读设备诊断脚本 `diagnose-runtime.sh`。
* `docs/`：开发约束、设置来源、真机验收清单与架构决策记录（ADR）。

---

## 开发与构建

<details>
<summary><strong>点击展开：本地构建环境、测试命令与设备数据路径</strong></summary>

### 工具链要求

* JDK 17
* Android SDK 37 / Build Tools `37.0.0` / NDK `29.0.14206865`
* Rust `1.95`（含 Android `arm64` target）

### 构建与验证命令

```bash
# Rust 格式、测试、Lint 与文档检查
cargo fmt --all -- --check
cargo test --workspace --all-targets --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --locked

# 构建 Root Helper 与 Native 组件
ANDROID_NDK_HOME=/path/to/android-ndk ./tools/build-manager-helper.sh
ANDROID_NDK_HOME=/path/to/android-ndk ./tools/build-native.sh

# Native 生命周期与 Linux 命名空间测试（后者需 sudo 与 g++ 静态库）
./tools/test-native-lifecycle.sh
./tools/test-native-namespaces.sh

# 构建并验证 Manager APK
./gradlew --no-daemon \
  :manager-app:testDebugUnitTest \
  :manager-app:lintRelease \
  :manager-app:assembleRelease

# 校验架构对齐并打包 KernelSU 模块
./tools/check-decision-alignment.sh
./tools/test-kernelsu.sh
ANDROID_NDK_HOME=/path/to/android-ndk ./tools/build-kernelsu.sh
```

### 设备端数据路径

* **状态与元数据**：`/data/adb/uclone-slices-v2/packages/<package>/`（包含 `aggregate.json`、`binding-v1.json` 及各类事务 intent/result journal）
* **Runtime Socket**：`/data/adb/uclone-slices-v2/runtime.sock`（`root:root 0600`）
* **CE 槽位存储**：`/data/misc_ce/0/uclone-slices-v2/slots/<package>/<slot>`
* **DE 槽位存储**：`/data/misc_de/0/uclone-slices-v2/slots/<package>/<slot>`
* **回收区与暂存**：各 CE/DE 根目录下的 `trash/`、`transfers/`、`maintenance/`、`rollback/`（目录权限为 `root:root 0700`，槽位内部维持目标 App 原有 UID、mode 与 SELinux MCS 标签）

</details>

### 贡献与开发规范

提交代码前请先阅读 [docs/DEVELOPMENT_RULES.md](docs/DEVELOPMENT_RULES.md) 与 [docs/SETTINGS_PROVENANCE.md](docs/SETTINGS_PROVENANCE.md)。修复问题前须先通过可稳定复现的失败测试或只读诊断脚本定位根因，再修改生产代码。

---

## License

本项目基于 [Apache License 2.0](LICENSE) 开源。
