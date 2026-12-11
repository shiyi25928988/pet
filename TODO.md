# 桌面宠物助手 · TODO

> 由《桌面宠物助手_留白项待评审清单.md》提炼。分三段：**A 待决策**（需评审拍板）→ **B 可直接执行**（不依赖决策）→ **C 待启动**（依赖 A/B 的结果）。
> 勾选即完成；决策类条目完成后把结论写回待评审清单的汇总决策表。

## A · 待决策（需评审拍板后才能排期）

- [x] **A1** 帧动画美术资源方案拍板（A 程序化优化 / B PNG 帧序列 / C 骨骼动画；建议 B）
  - 结论（2026-12-11）：**B · PNG 帧序列 + JSON 帧描述，自绘播放器**，目标阶段四 a；资源契约以 `桌面宠物助手_美术资源契约.md` 为准
- [x] **A2** 装扮资源包导入方案拍板（A 不开放 / B 本地 zip + 安全校验 / C 在线市场；建议 B，C 违反纯本地红线）
  - 结论（2026-12-11）：**B · 本地 zip 导入 + 安全校验同版本交付（R1）**，目标阶段四 a
- [ ] **A3** 长期/跨会话记忆方案拍板（A 不做 / B 偏好卡片式 / C 自动摘要式；建议 B）
- [ ] **A4** 天气源拍板（A 不做 / B 联网天气 API / C 手动天气；建议缓做，若做选 C）
- [ ] **A5** 多会话管理方案拍板（A 不做 / B 会话列表 UI / C 分组搜索导出；建议 B，与 A3 同批评审）
- [ ] **A6** 开机自启方案拍板（A 独立写 HKCU Run 键 / B 并入安装器 / C 不做；建议 A）
- [ ] **A7** 安装器选型拍板（NSIS / MSI 二选一）——R3 的前置，可与 A6 同场决策

## B · 可直接执行（无前置决策）

- [x] **B1** 备份恢复机制（R4）：SQLite 开启 WAL + 启动时 `PRAGMA integrity_check` + 每日首次启动备份 db 至 `backup/` 保留 7 份，损坏时按"最近备份 → 默认值"恢复并提示
  - 落地：`src/backup.rs`（完整性检查 / 每日备份 / 保留 7 份 / 损坏隔离与恢复）+ `Store::open_with_recovery`；备份走 SQLite 在线备份 API 并收敛为单文件；恢复失败或无备份时退化为内存库并弹窗提示，损坏文件另存为 `pet.db.corrupt-*`
- [x] **B2** P2 一致性修订（R5）：`test_ai_connection(config)` 补入参、`build_system_prompt` 改 `Result`、`PetState`/`State` 消歧、`equippedItems` 双写收敛、`ChatMessage` 增 `tokenCount`、术语统一（Outfit / Skin / Theme）
  - 落地：`ai::test_ai_connection(config, key)` + 错误脱敏；`ai::build_system_prompt` 未知角色返回 `Err`；`PetState` → `PetActor`（运行期表现体，与 `BehaviorState` / `PetProfileState` 区分）；装扮渲染缓存统一由 `refresh_equipped_cache` 从 `owned_items.equipped` 派生；`ChatMessage.token_count` + `Store::context_messages`（按轮数与 token 上限裁剪）；`OutfitCategory` 枚举 + 旧值迁移
- [x] **B3** 记忆三档切换的配置与 UI 骨架（off / session / cross-session），为 A3 落地铺路，不实现 cross-session 本身
  - 落地：`config::MemorySettings` / `MemoryMode`（`memory_settings.json`）+ AI 设置窗口的记忆档位、上下文轮数、上下文 token 上限；`off` 档不落库不带历史（聊天窗口内存态显示），`cross-session` 可选但按会话内工作并在界面明示未实现
- [x] **B4** 美术资源契约文档：尺寸、锚点、帧率、命名、`bodyPart/layer` 枚举——A1 选 B/C 的前置，写出来不依赖决策
  - 落地：`桌面宠物助手_美术资源契约.md`（本体帧序列、装扮图层、manifest 字段、导入安全边界、验收清单）

## C · 待启动（依赖 A/B 结论，按推荐打包节奏）

### 阶段四 a · 表现层（依赖 A1、A2、B4）

- [x] **C1** 帧动画播放器与资源加载（按 A1 拍板方案）
  - 落地：`src/assets.rs` —— manifest 解析与契约校验（画布 256×256、锚点脚底中心、状态/帧率/命名/枚举）、PNG/WebP 解码、双线性预乘 alpha 缩放、帧动画播放器（按状态持续时间 × fps 推进，非循环动画停在末帧）；`src/pet.rs` 的 `render_pet` 优先走帧资源，**无资源时自动回退到 GDI 程序化占位图形**
- [x] **C2** 装扮包导入链路 + 安全校验**同版本**交付（R1）：扩展名白名单（png/webp/json）、解压路径规范化（拒 `..` 与绝对路径）、体积上限、manifest SHA-256 校验、在线地址默认关闭
  - 落地：`src/pack.rs` —— 扩展名白名单、路径规范化（拒 `..`/绝对路径/盘符/符号链接）、单包 20 MB / 解压后 60 MB / 单文件 8 MB / 512 条目上限、manifest SHA-256 逐文件校验、**任一环节失败整包回滚**；衣橱窗口新增「导入装扮包…」按钮（文件选择框 + 显式确认），导入后登记到 `outfits` 表并热加载资源

### 阶段四 b · AI 增强（依赖 A3、A5、B2、B3）

- [ ] **C3** 跨会话记忆落地（按 A3 拍板方案，仅 B 方案时做偏好卡片读写与注入）
- [ ] **C4** 多会话管理 UI（按 A5 拍板方案，复用 `chat_sessions` 表）
- [ ] **C5** 记忆摘要触发与失败回退（仅 A3 选 C 时启动）

### 阶段四 c · 系统集成（依赖 A6、A7、B1）

- [ ] **C6** 开机自启写入/删除 HKCU Run 键（按 A6 拍板方案），含失败提示
- [ ] **C7** 安装器制作（按 A7 选型），卸载提供"保留数据 / 删除数据"选项
- [ ] **C8** 卸载清理闭环（R3）：卸载脚本同步清理 Run 键与 `%APPDATA%` 数据（按用户选择）

### 暂缓

- [ ] **C9** 天气源（仅 A4 拍板做时启动；选 B 需先过联网授权评审）

---

**流程约定**：决策条目（A）完成后立即勾选并把结论填入待评审清单汇总表；执行条目（B/C）完成后走既有流程——`cargo test` + `cargo build --release` + 冒烟验证，通过后直接提交推送。
