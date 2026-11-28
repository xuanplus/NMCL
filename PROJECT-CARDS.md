<!-- deep-ptc:project-cards v1 next=R1,F32,Q1,T18 -->
# Project cards

> Maintained by Deep PTC in DeepSeek Harness: edit in a Deep PTC conversation, view 特点卡片 / Project cards.
> User-approved settings guide this project. Features and requirements are records that can be checked and corrected.

## Phase 6A Win11 单页导航、三主题与光影/资源包管理
<!-- card id=features kind=features rev=16 updated=2026-11-28T17:46:57.400Z -->

- **F1** F1 虚拟 Cargo Workspace 根：members=crates/*、统一 [workspace.dependencies]（gpui 锁定 Zed v1.30.2 提交 610ea4b8）、release 优化配置；fmt / clippy(-D warnings) / check / test 均通过。
- **F2** F2 launcher-core 规则引擎：allow/disallow 顺序覆盖语义，匹配 windows/osx/linux、x86/x86_64/arm/aarch64、os.version 正则与 features 开关；未知动作按 disallow 处理；Windows 系统版本经 ntdll RtlGetVersion 探测。
- **F3** F3 launcher-core 版本元数据：解析 version_manifest_v2.json 与版本 JSON（downloads/libraries/assetIndex/javaVersion/arguments/minecraftArguments）；arguments 兼容对象与裸数组，条件参数按规则过滤；Maven 坐标与 natives 分类器解析。
- **F4** F4 launcher-core 实例模型：Prism 兼容 instance.cfg（INI 往返、未知键保留、内存/JVM/JavaPath 强类型）与 mmc-pack.json（Vanilla/Fabric/Quilt/Forge/NeoForge/LegacyFabric/LiteLoader 识别与切换）；目录骨架、原子写入、InstanceStore 扫描容错。
- **F5** F5 CorePaths 便携数据布局（instances/versions/libraries/assets/java/meta/cache/logs），支持 NMCL_DATA_ROOT 覆盖与系统标准目录模式。
- **F6** F6 launcher-net 下载层：HttpTransport 抽象 + reqwest 实现（HTTP/1.1、连接/读取/总超时、UA）、Semaphore 并发队列、.part 断点续传、失败重试、SHA1 校验、mpsc 进度事件，以及 Mojang 元数据客户端。
- **F7** F7 launcher-net 镜像源：Mirror::Official / BMCLAPI 可切换（NMCL_MIRROR），重写清单、版本 JSON、Maven 库与资源对象地址；资源索引与日志仍走官方；映射有单元测试。
- **F8** F8 launcher-java：JAVA_HOME/PATH/注册表/Program Files 等常见目录/本地 JRE 探测，java -version 解析主版本，按 MC 需求精确或就近选择运行时。
- **F9** F9 launcher-core 启动链路：inheritsFrom 合并与 group:artifactId(:classifier) 冲突仲裁、ModLoader 分层命名、LaunchPlan（classpath 用 std::env::join_paths、natives 现代/旧式解压与指纹复用/文件锁容错、占位符替换、下载清单与资源对象路径）。
- **F10** F10 端到端验证：通过 BMCLAPI 下载 87 个库/客户端与 4041 个资源对象（425,684,470 字节，与索引 totalSize 一致），natives 解压 138 文件，使用本机 JDK 21 拉起 Minecraft 1.21.4 进入主菜单（已截图）。
- **F11** F11 Phase 3A 应用层与桌面壳：launcher-auth 离线账号（AccountKind、RFC4122 v3 UUID、AccountStore 多账号/默认账号/皮肤路径、accounts.json 原子持久化）；launcher-app 事件总线与服务门面（账号事件、下载进度转发）；launcher-net 镜像失败自动回退官方（库/资源/清单/版本 JSON）；launcher-ui GPUI 主窗口（工具栏账号下拉、添加离线角色弹窗实时 UUID 预览、实例网格、状态栏）。124 测试、clippy -D warnings、fmt 全绿，窗口重启后账号恢复。
- **F12** F12 Phase 3B 可玩闭环：launcher-app 启动状态机（Idle/Preparing/Downloading/Running(pid)）与编排（版本 JSON 缓存+VersionResolver、增量下载、natives、资源对象、Java 选择、进程拉起/终止、log4j XML 解析与 stdout/stderr 分级）；launcher-ui 动态启动/终止按钮、状态栏进度、新建实例（远程清单/正式版过滤/搜索）、编辑实例、跨平台打开文件夹、uniform_list 日志面板（着色/自动滚动/清空）。真实 1.21.4 启动与终止验证；133 测试、clippy/fmt/check/build 零警告。
- **F13** F13 Phase 4A 加载器链路：launcher-net 新增 Fabric Meta v2 / Quilt Meta v3 客户端（BMCLAPI fabric-meta 优先、Quilt 无镜像自动回退官方，稳定版推导）；launcher-app 缓存 loader profile 至 versions/loader-profiles 并写 mmc-pack，启动时 base+loader 用 resolve_layered 合并、按 KnotClient/mainClass 拉起；新建实例弹窗支持原版/Fabric/Quilt 与稳定版过滤，Forge/NeoForge 预留。
- **F14** F14 Phase 4A 模组与交互：launcher-core 本地 Mods 扫描（fabric.mod.json/quilt.mod.json）、.jar↔.jar.disabled 启停、删除；launcher-net Modrinth 搜索/版本/依赖客户端；launcher-app required 依赖 BFS 安装并 SHA1 下载；UI 侧栏真实分组计数筛选、日志按实例过滤、编辑弹窗“模组”标签（本地启停/删除 + Modrinth 搜索安装，CurseForge 仅枚举占位）。真实 Fabric+ Sodium 主菜单验证；149 测试、clippy/fmt 全绿，commit 933af2c 已推送。
- **F15** F15 Phase 4B Forge/NeoForge 安装引擎：launcher-core installer 解析 install_profile/version、sided data、裸与 [maven:] 坐标、Processor 参数/类路径/MANIFEST Main-Class；launcher-net 四类加载器列表（NeoForge BMCLAPI→官方 XML，Forge BMCLAPI→官方 XML，官方失败回退）；launcher-app 下载 installer 与 70 个库、解包 data、执行 6 个 client Processor、写 versions/neoforge-21.4.161 并自动启动。真机 1.21.4+NeoForge 21.4.161 主菜单（3 mods）。
- **F16** F16 Phase 4B 模组元数据与更新：解析 META-INF/mods.toml 与 neoforge.mods.toml（modId/displayName/version/description）；Modrinth /version_files/update SHA1 批量 POST，显式>固定>浮动优先级仲裁并去重；launcher-app 检查/下载替换并保留启停；UI 模组页检查更新、可更新徽标与更新按钮。真机 JEI 20.0.0.3→20.0.0.4 替换。
- **F17** F17 Phase 4B UI：新建实例解锁 Forge/NeoForge 真实版本列表；首次启动自动安装并复用 .installed；状态栏与日志显示 [n/N] Running Processor 阶段；四类加载器实例卡与模组页本地计数。
- **F18** F18 Phase 5 整合包生态：launcher-core 解析 .mrpack 索引、dependencies 推导四类加载器、客户端文件过滤、SHA1/SHA512 校验、overrides/client-overrides 覆盖与 MrpackIndex 往返；launcher-net Modrinth 整合包搜索/版本；launcher-app 在线下载/本地导入创建实例、生成 mmc-pack、并发下载 48 文件、记录来源清单并导出标准 .mrpack（46 模组）；真机 Fabulously Optimized 8.2.0 以 Fabric 41 模组进入主菜单。
- **F19** F19 Phase 5 全局设置与生命周期：launcher.json 持久化下载源/并发 4–64/超时重试/全局 Java/内存/JVM/高对比度主题/启动后行为，保存后动态更新镜像与下载参数；新建实例继承默认内存、JVM 与 Java；UI 设置弹窗、整合包标签页、右键启动/编辑/文件夹/导出/复制/删除二次确认/图标、工具栏导出与 --launch <instance_id> 单实例拉起。
- **F20** F20 Win11 设置风格单页壳：固定侧栏（账号胶囊 + 游戏实例/创建实例/账号管理/运行日志/全局设置）、顶部栏、页面切换；实例详情含「游戏实例 > 实例名」面包屑与概览/版本加载器/模组/光影/资源包 5 个分段 Tab；原新建/编辑/设置/日志弹窗改为主工作区页面。
- **F21** F21 三套主题 Token（theme.rs）：浅色、Win11 深色（#1C1C1C 底/#272727 卡/#323232 悬浮/#3A3A3A hover）、高对比度；ThemeMode 持久化到 launcher.json，设置页即时切换；导航 Pill、按钮、卡片 hover、进度条、页面/Tab 切换使用 GPUI 帧动画。
- **F22** F22 光影与资源包管理：launcher-core content.rs 扫描 shaderpacks/resourcepacks（zip/文件夹/.disabled、pack.mcmeta 描述、zip 图标缓存）；UI 支持启停、删除、打开目录、刷新；Modrinth project_type:shader/resourcepack + versions:<MC> 双组 facet 搜索与 SHA1 下载安装。
- **F23** F23 Phase 6A 门禁：fmt 通过；clippy -D warnings 通过；cargo test --workspace 169 passed / 1 ignored；代码 commit 34866a5 已推送；Fabulously Optimized 资源包搜索、下载、启停、图标/描述真机验证。
- **F24** F24 Phase 6B UI 重构：创建实例入口移入游戏实例 Tab 并用统一模态；自绘隐藏标题栏与侧栏同底色、面包屑/窗口控制；新建/整合包/光影/资源包统一模态壳（遮罩、Esc/点外部、进出淡入淡出）；41 枚统一 SVG 线性图标随 Light/Dark/HighContrast 着色；Tab 指示线、页面切换、列表行入场、按钮按压动效；900x600/1196x799/1800x1040 逐页检查溢出与控件对齐；账号/日志/设置/实例详情单列并限制最大宽度；主题点击即写入 launcher.json 持久化；资源包描述清洗 Minecraft 格式码。
- **F25** F25 Phase 6B.1 视觉打磨：非实例 Tab 共用 760/900 最大宽度并水平居中；实例图标改为草方块/箱子/钻石/Fabric/Forge/NeoForge 矢量图形，默认图标按加载器区分；下载整合包抓取来源图标并转 PNG 缓存；实例卡片 hover 150ms 淡入淡出；整合包版本行复用选中态并在底部固定导入条；设置卡片条目分隔、数值控件固定列宽。
- **F26** F26 Phase 6B.2 实例列表：游戏实例改为 900px 居中单列列表（图标、名称、版本、加载器/分组/状态、启动/编辑）；整合包版本行精简为单行版本号；右键菜单在启动/编辑、文件夹、导出/复制、删除、自定义图标之间加分隔线；移除实例页副标题，状态栏左侧固定显示已安装实例数。
- **F27** F27 Phase 6B.3 移除实例分组 UI：实例列表不再显示分组，创建与编辑实例不再提供分组输入，侧栏无分组筛选；instance.cfg 的 group 字段保留以兼容旧数据，编辑保存不会清除已有值。
- **F28** F28 Phase 6B.4 内容添加菜单与描述渐隐：模组/资源包/光影 Tab 工具条统一提供添加按钮及「下载新的 / 从本地导入」下拉；下载走现有 Modrinth 弹窗（模组搜索迁入弹窗），本地导入多选 zip/文件夹（模组为 jar）并落到对应目录、跳过重名与不支持格式；模组描述固定单行，超出尾部 44px 渐隐到表面色。
- **F29** F29 Phase 6B.5 下拉浮层修复：移除游戏实例页工具栏「整合包」入口；内容添加菜单移出工具条、放到 Tab 内容末尾以绝对定位绘制在列表之上，避免被行内容覆盖而显得透明；宽度随菜单项内容自适应，展开仅做 120ms 位移过渡，背景保持不透明；模组描述渐隐改用页面底色 token。
- **F30** F30 非日志 Tab 宽度统一：游戏实例页由 1400px 收敛到 760px，与账号、实例详情、全局设置一致并居中；运行日志保持 900px。
- **F31** F31 自绘标题栏拖拽：标题区改用 WindowControlArea::Drag 命中测试，Windows 由系统返回 HTCAPTION 并原生拖动；品牌区与面包屑区均可拖，窗口控制按钮仍独立点击。


## Phase 5 交付
<!-- card id=tasks kind=tasks rev=17 updated=2026-11-28T17:39:41.457Z -->

- **T1** [done] 在已有的 Cargo Workspace 中从零实现 Phase 1：搭建目录结构与根 Cargo.toml（membe — Phase 1 交付：虚拟 Workspace + launcher-core 六大模块（3000+ 行，42 测试全绿，clippy -D warnings / fmt / check 通过）。 (11/28)
- **T2** [done] P2 启动链路·核心层：launcher-core 新增 version.rs（inheritsFrom 合并）、ass — P2 启动链路完成：版本合并/启动计划/并发下载/Java 探测/BMCLAPI 镜像，真实拉起 1.21.4 进主菜单；101 测试全绿。 (11/28)
- **T3** [done] 实现 launcher-auth 离线账号体系：AccountKind（Offline/Microsoft 仅占位）、R — Phase 3A 完成：离线账号体系 + 事件总线 + 镜像自动回退 + GPUI 主窗口；124 测试全绿，截图验证弹窗/下拉/切换/重启恢复。 (11/28)
- **T4** [done] Phase 3B：把主窗口占位按钮接通底层执行链路，形成启动/终止、新建实例、文件夹/编辑、实时日志的完整可玩闭环。 — Phase 3B 完成：启动/终止状态机与真实 1.21.4 拉起、增量下载与日志流、新建/编辑实例、打开文件夹、uniform_list 日志面板；133 测试、clippy/fmt 全绿。 (11/28)
- **T5** [done] Phase 4A：实现 Fabric/Quilt 元数据客户端、加载器分层启动、实例加载器选择、分组与日志过滤、Loca — Phase 4A 完成：Fabric/Quilt 元数据与分层启动、加载器选择、分组/日志过滤、本地 Mods 与 Modrinth 依赖安装；Fabric+Sodium 真机进入主菜单，149 测试与门禁全绿，commit 933af2c 已推送。 (11/28)
- **T6** [done] Phase 4B：Forge/NeoForge 安装器与 Processor 管线、mods.toml 解析、Modrinth 冲突仲裁与 SHA1 更新、UI 四加载器解锁；真机 NeoForge 1.21.4+JEI 进主菜单；158 测试与 fmt/clippy 全绿，代码 commit 4f449ea 已推送。
- **T7** [done] Phase 4B：实现 Forge/NeoForge 安装器与 Processor 执行引擎，补齐四类加载器，增强模组冲 — Phase 4B 完成：Forge/NeoForge 安装器与 6 个 Processor 真机跑通，JEI 安装/更新与主菜单验证，158 测试及 fmt/clippy 全绿，commit e2c3e52 已推送。 (11/28)
- **T8** [done] T8 Phase 5：在线/本地 .mrpack 导入与标准导出、launcher.json 全局设置、实例右键生命周期与 --launch；Fabulously Optimized 8.2.0 真机启动（Fabric 41 模组）；165 项测试、fmt/clippy 全绿，代码 commit 8891ea2 已推送。
- **T9** [done] Phase 5：实现 Modrinth .mrpack 在线/本地导入与实例导出、全局设置 launcher.json、 — Phase 5 完成：在线/本地 .mrpack 导入与标准导出、launcher.json 全局设置、右键生命周期/图标/--launch；Fabulously Optimized 8.2.0 真机 Fabric 41 模组；165 测试与 fmt/clippy 全绿，commit 8891ea2 已推送。 (11/28)
- **T10** [done] Phase 6A：将 launcher-ui 重构为 Win11 设置风格单页导航，加入完整三主题与 GPUI 动效、响 — Phase 6A 完成：Win11 单页导航/5 Tab 详情、Light/Dark/HighContrast 主题与动效、光影/资源包扫描启停与 Modrinth 下载；fmt/clippy/169 测试全绿，commit 34866a5 已推送，launcher-ui 运行中。 (11/29)
- **T11** [done] Phase 6B：launcher-ui 视觉与交互重构 — 创建实例入口移入实例页、统一模态壳、自绘标题栏、41 枚矢量图标、Tab/页面/弹窗/列表动效、单列布局与三档窗口溢出/对齐修复；fmt/clippy 全绿，170 测试通过，提交并保持窗口运行。 (11/29)
- **T12** [done] 继续改进 NMCL launcher-ui：创建实例入口移入游戏实例 Tab，标题栏融合，添加内容改为弹窗，统一重绘图标 — Phase 6B 完成：实例创建入口移入游戏实例页、统一添加弹窗、自绘标题栏、41 枚矢量图标、进出动效、单列布局与三档窗口对齐修复；fmt/clippy 全绿，170 测试通过，commit 79d0775 已推送，窗口运行中。 (11/29)
- **T13** [done] G29 继续打磨 launcher-ui：Tab 内容居中、内容图标改为矢量/来源图标、增强 hover 过渡、整合包导 — Phase 6B.1 完成：Tab 居中、内容/来源图标、卡片 hover 过渡、整合包底部导入条与版本选中、设置分隔与数字列对齐；fmt/clippy 全绿、170 测试通过，commit b99c4db + 22128b3 已推送，窗口运行中。 (11/29)
- **T14** [done] G30 实例页改为居中列表，整合包版本行精简，右键菜单分组，移除实例页副标题并让状态栏显示已安装实例数。 — Phase 6B.2 完成：实例页改为 900px 居中单列列表，版本行精简为单行版本号，右键菜单加分隔线，标题副标题移除，状态栏显示已安装实例数；fmt/clippy 全绿、测试通过，commit d18ef6c 已推送。 (11/29)
- **T15** [done] G31 删除实例分组功能，移除实例列表及相关界面中的分组字段与筛选。 — 移除实例分组 UI：列表不再显示分组，创建/编辑不再提供分组输入，侧栏无分组筛选；保留 instance.cfg group 字段兼容旧数据。fmt/clippy/测试全绿，commit 23da9ae 已推送。 (11/29)
- **T16** [done] G32 模组、资源包、光影 Tab 的添加功能改为按钮下拉（下载新的/从本地导入），描述单行渐隐截断。 — Phase 6B.4 完成：模组/资源包/光影统一添加按钮与下载/本地导入下拉，模组搜索迁入弹窗，导入落盘与重名/格式校验，模组描述单行渐隐；fmt/clippy 全绿、172 测试通过，commit 409ae98 已推送。 (11/29)
- **T17** [done] G33 删除游戏实例页整合包按钮；修复添加下拉菜单导致布局变化且无动画；修复模组描述渐隐颜色与底色不符。 — G33/G34 完成：移除实例页整合包按钮；内容添加菜单改为列表之上的不透明浮层、宽度随文字、120ms 位移动画且不推动布局；模组渐隐改用页面底色；fmt/clippy/测试全绿，commit 0ca2b30 已推送。 (11/29)
