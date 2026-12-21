# Changelog

本文件记录本项目所有值得关注的变更。

格式基于 [Keep a Changelog](https://keepachangelog.com/zh-CN/1.1.0/)，
版本号遵循 [语义化版本 2.0.0](https://semver.org/lang/zh-CN/)。

> **版本号说明（0.x 阶段）**：在 1.0.0 发布之前，次版本号（`0.MINOR.0`）的变更
> 也可能包含破坏性改动，请留意标注为 **[BREAKING]** 的条目。

---

## [Unreleased]

### Added

- 加强 `ControlFlowEntanglement` CFG 拓扑与调度：
  - 假块终结符不再生成双目标相同 / 所有 case 同一目标的退化分支；末尾假块保证包含至少两个不同目标；
  - 新增多出口假簇与假回边/局部假环，并随机打散假块插入位置（现收敛为内部固定 rich 假块拓扑）；
  - `real_block_pct` 假边支持含 PHI 的真实目标块（自动补 `undef` incoming），放宽目标块终结符限制，并按循环头 / 多前驱汇合块 / PHI 块加权选择候选；
  - 新增边级采样（现为 `uncond_pct` 与各类型独立概率），并随机化候选边处理顺序；
  - 每个改写函数使用独立随机命名的 state 全局量（`v*`）与按需创建的 scratch 缓冲区（`w*`），假块统一使用 `__llvm_cfe_blk` 前缀；
  - 假块终结符统一按后继边数同步所有 PHI incoming，支持多出口/回边/同目标多 case；
  - 新增 `test_ir_topology`、`test_ir_real_target_phi`、`test_ir_gating` 测试。
- `ControlFlowEntanglement` 边类型泛化（Phase 3）：
  - 新增 `cond_br_pct`、`switch_pct`、`invoke_pct` 配置（默认 `70`，规则级可覆盖）：条件分支与 `switch` 目标通过受守卫 trampoline 改写，`invoke` 正常后继通过 trampoline 守卫，`unwind` / `landingpad` 保持不变；
  - 新增 `replace_phi_predecessor` 通用 PHI 前驱替换；trampoline 块纳入改写并经 `verify` 校验，守卫谓词调用显式标记 `nounwind`；
  - 条件分支两个目标相同 / `switch` 重复 case 目标 / EH pad 或 funclet 目标保持跳过；
  - 新增 `test_ir_cond_br`、`test_ir_switch`、`test_ir_invoke` 测试，CFE e2e 开启全部边类型验证。
- `ControlFlowEntanglement` 守卫与谓词去指纹化（Phase 4）：
  - 谓词桩链接后立即重命名为无共享语义的随机内部符号（`q<hex>_<idx>`），不再暴露 `_llvm_pred_*` 语义名；
  - 每个守卫随机选择状态混合模板（`xor` / `add` / `mul` / 复合运算）、32→64 位扩展方式与额外混合，并随机取反谓词比较方向与分支标签顺序，消除统一守卫模板指纹；
  - 函数级 state / scratch 全局量改为纯随机命名（`v*` / `w*`）；
  - 更新相关 IR 测试与跨平台 PE 静态断言。
- `ControlFlowEntanglement` 新增运行期语义双胞胎分支（Phase 5）：
  - 新增 `twin_pct` 配置（全局与规则级覆盖，默认 `70`）：命中概率的无条件 `br` 改写为基于 volatile state 的运行期可变分支，一侧直达真实后继、另一侧经过包含纯计算克隆指令与状态更新的 `__llvm_cfe_blk` 前缀 twin 块；
  - 新增 `duplicate_phi_incoming_for_new_predecessor`，为 twin 新前驱复制原 `prev` 的 PHI incoming 值；
  - 纯 twin 模式不链接不透明谓词桩；非 twin 站点仍按原逻辑链接；
  - 新增 `test_ir_twin` 测试，CFE e2e 开启 `twin_pct = 40` 验证运行期语义。
- 新增 `ControlFlowEntanglement`（`cfe`）Pass：将选中函数中的无条件 `br` 改写为不透明谓词守卫的条件分支，假边按 `real_block_pct` 概率指向同函数原始真实基本块或克隆垃圾块。
  - 配置段 `[control_flow_entanglement]`（字段见下方激进版简化条目），并接入 `target_func` 规则键 `control_flow_entanglement` 与规则级覆盖；
  - 承接原 `BasicBlockSplit` 的不透明谓词桩、幽灵状态、克隆垃圾块池（含副作用指令克隆、安全操作数合成、scratch 全局量）、真实块假边支配关系校验与谓词极性守卫方向不变量；
  - 支持目标块含 PHI 的无条件边：为克隆垃圾块前驱按后继边数补入 `undef` incoming，保持 IR 合法；
  - 共享基础设施抽取到 `src/utils/ir_utils/entangle.rs` 与 `src/utils/ir_utils/cfg.rs`，谓词桩类型更名为 `OpaquePredicate*`；
  - 提供完整 IR 级、Cargo e2e、`poj_cargo` 压测与 Linux / macOS → Windows 交叉编译测试矩阵。
- 新增 `MixedBooleanArithmetic`（`mba`，替代并重命名自旧 `InstructionSubstitute`）纯 MBA Pass：将整数标量及整数向量（固定宽度 `<N x iM>` 与可扩展 `<vscale x N x iM>`）的 `add/sub/xor/and/or`
  与 `icmp eq/ne` 替换为等价混合布尔算术表达式，不做常量分裂、不创建噪音池。
  - 配置段 `[mixed_boolean_arithmetic]`：`enabled`、`other_pct = 32`、
    `skip_total_insts = 20000`、`max_replaced_insts = 4096`、`inst_pct = 60`、`min_bitwidth = 8`、`simd_enabled = true`、
    `poison_refinement_enabled = true`；
  - 向量运算按 lane 并行展开，不拆分为标量；`min_bitwidth` 对向量按元素位宽判断；`simd_enabled`（默认 `true`）可关闭向量替换；
  - 默认 `poison_refinement_enabled = true` 时允许将 `nsw`/`nuw` 的 `add`/`sub` 与 `disjoint` 的 `or` 替换为无 flag 包裹算术（合法 poison refinement）；关闭时保持旧跳过行为，`icmp samesign` 始终跳过；
  - 同一 opcode 的 MBA 变体在内部完全等概率随机选择，不暴露权重配置；
  - 接入 `target_func` 规则键 `mixed_boolean_arithmetic` 与规则级覆盖配置
    （仅可覆盖 `skip_total_insts`、`max_replaced_insts`、`inst_pct`、`min_bitwidth`、`simd_enabled`、`poison_refinement_enabled`）；
  - 保留标量/向量元素位宽门控、`simd_enabled` 开关、`naked` 函数跳过、声明 / 空函数跳过与指令总数上限；
  - 提供 IR 级、配置单测、Cargo e2e、`poj_cargo` 压测与 Linux / macOS →
    Windows 交叉编译测试矩阵，内含固定宽度与可扩展向量 SIMD IR 测试。
- 新增 `AffineEncoding`（`ae`）Pass：模 `2^n` 仿射编码运算替换，将整数标量运算改写为
  `E_K(x) = a*x + b (mod 2^n)` 编码域运算，支持逐 SSA 值随机密钥与重编码融合、常量折叠、
  `and/or/xor` 等不封闭操作的边界解码、`icmp eq/ne` 编码域比较、`phi` 入边解码与 `trunc`
  低位兼容密钥。配置段 `[affine_encoding]` 提供 `other_pct`、`skip_total_insts`、`max_replaced_insts`、
  `min_bitwidth`、`encode_pct`、`rekey_pct`，接入 `target_func` 规则键 `affine_encoding` 与规则级覆盖；
  提供 IR 级、Cargo e2e、`poj_cargo` 压测与 Linux / macOS → Windows 交叉编译测试矩阵。
- 新增 `ControlFlowFlattening`（`cff`）Pass：移植旧 C++ PRNG 控制流平坦化思想（不迁移 XorDelta），
  通过 `rs2ir` 编译 `lib-unknown-rand` 的 `SplitMix64` / `Xoshiro256PlusPlus` / `Cwg64`
  `init`/`peek`/`consume` helper，函数入口在栈上分配不透明 PRNG 状态槽并通过指针调用 helper 推进状态；
  PHI 与跨块 SSA 值先降级到栈槽，原基本块随机排序后生成 switch 状态机分发器，支持诱饵 case 与
  `target_func` 规则键 `control_flow_flattening` 及规则级覆盖配置。
- 新增 `AntiDisassembly`（`ad`）Pass：通过 `rs2ir` 编译
  `anti_disassembly!` 模板函数，并借助 `llvm-pass 0.4.2` 原生
  `AlwaysInlinerPass` 与 `GlobalDCEPass` 在目标函数中注入反反汇编内联汇编；
  支持 x86 / x86_64 / AArch64（含 `arm64` LLVM 三元组别名），接入 `target_func`
  规则键 `anti_disassembly` 与规则级覆盖配置。
- 新增 [赞助说明](docs/sponsorship.md) 与 GitHub Sponsor 入口，支持 USDT（TRON TRC-20 / BNB Smart Chain BEP-20）。

### Changed

- **BREAKING**：重构 `[control_flow_flattening]` 配置：
  - `max_flatten_blocks` 重命名为 `skip_total_blocks`（默认值改为 `4096`，`0` 表示跳过所有非空函数）；
  - `max_native_switch_cases` 默认值改为 `2048`，`max_fix_stack_iters` 默认值改为 `1024`；
  - `decoy_cases` 改为 `decoy_cases_pct`（函数原始基本块数百分比，默认 `10`，`0..=100` 越界截断，诱饵数 `= ceil(blocks * decoy_cases_pct / 100)`）；
  - 移除 `splitmix64_weight` / `xoshiro_weight` / `cwg_weight`，新增 `dispatch`（`"splitmix64"` / `"xoshiro"` / `"cwg"`，默认 `"xoshiro"`）直接指定 PRNG 调度器，并移除 `Cwg64` 的 `>= 15` 基本块可用门槛；
  - `[control_flow_flattening]` 全局段新增 `deny_unknown_fields`，旧字段不再接受；`target_func` 规则 `passes.control_flow_flattening` 同步仅支持 `skip_total_blocks`、`max_native_switch_cases`、`max_fix_stack_iters`、`decoy_cases_pct`、`dispatch`。
- **BREAKING**：`[affine_encoding]` 与 `target_func` 规则中的 `max_rewrites` 重命名为 `max_replaced_insts`（单函数最大指令替换数，默认值仍为 `4096`）；旧字段不再接受。`[mixed_boolean_arithmetic]` 同步新增 `max_replaced_insts` 配置与规则级覆盖（默认 `4096`，`0` 修正为 `1`），限制单函数成功替换的候选指令数。
- **BREAKING**：`[mixed_boolean_arithmetic]` 与 `[affine_encoding]` 的 `max_total_insts` 重命名为 `skip_total_insts`（默认 `20000`，`0` 表示跳过所有非空函数，命名与 `skip_total_blocks` 对齐）；旧字段不再接受。
- **BREAKING**：`InstructionSubstitute`（短名 `is`）重命名为 `MixedBooleanArithmetic`，长名 `mixed_boolean_arithmetic`、短名 `mba`；配置段与 `target_func` 规则键同步改为 `[mixed_boolean_arithmetic]` / `mixed_boolean_arithmetic`。移除常量分裂与 `const_pct`，并移除全部 MBA 变体 `*_weight` 配置，变体改为内部完全随机选择；旧 `is` / `instruction_substitute` / `const_pct` / `*_weight` 不再接受。
- 更新依赖并刷新 `Cargo.lock`：`lz4_flex` 0.13 → 0.14、`object` 0.39 → 0.41（根包测试依赖与 `xtask` 同步升级并适配 `object 0.41` 的迭代器/`NameOrOrdinal`/ELF newtype API）、`llvm-pass` 0.4.2、`rustc-hash` 2.1.5、`memchr` 2.8.4、`toml` 1.2.3、`serde` 1.0.230。
- 测试 harness 的编译产物符号解析统一改用 `object` crate：替换手写 ELF64 `.dynsym` 与 PE32/PE32+ 导入目录解析，并移除 Mach-O 的 `nm` 外部兜底；现原生支持 ELF 32/64 位、PE 与 Mach-O（含 fat/universal），仅作为 `dev-dependencies` 引入，不影响插件运行期依赖。
- **BREAKING**：按激进版简化 `[control_flow_entanglement]` 配置，仅保留 `enabled`、`other_pct`、`skip_total_blocks`、`uncond_pct`、`cond_br_pct`、`switch_pct`、`invoke_pct`、`twin_pct`、`pred_level`、`real_block_pct`：
  - 移除 `max_added_blocks` 与 `max_entangled_edges`，新增块数与单函数纠缠边数不再设上限；
  - 移除 `bogus_min`、`bogus_max`、`fake_multi_exit_pct`、`fake_backedge_pct`、`scatter_layout`，假块拓扑内部固定为 rich 档（1..=3 垃圾块、多出口 60%、假回边 30%、随机打散布局）；
  - `edge_pct` 重命名为 `uncond_pct`，仅控制无条件 `br` 的普通谓词守卫；`cond_br_pct` / `switch_pct` / `invoke_pct` / `twin_pct` 独立抽样，不再与总闸门相乘；`twin_pct` 命中优先于 `uncond_pct`；
  - 默认概率统一为 `uncond_pct = cond_br_pct = switch_pct = invoke_pct = twin_pct = 70`，`real_block_pct = 60`；
  - `max_total_blocks` 重命名为 `skip_total_blocks`（默认 4096，支持规则级覆盖）；全局段启用 `deny_unknown_fields`，旧字段不再接受；
  - 仅按可执行站点判定函数、按需构建克隆池并链接谓词桩；
  - `target_func` 规则 `passes.control_flow_entanglement` 可覆盖 `skip_total_blocks`、`uncond_pct`、`pred_level`、`real_block_pct`、`cond_br_pct`、`switch_pct`、`invoke_pct`、`twin_pct`。
- **BREAKING**：简化 `[basic_block_split]` 配置，保留 `enabled`、`other_pct`、`max_added_blocks`、`split_pct`、`skip_total_blocks`：
  - 移除 `mandatory_blocks`、`max_splits_per_block`、`min_block_insts`、`min_segment_insts`；`max_total_blocks` 重命名为 `skip_total_blocks`（默认 `4096`，仍支持全局与规则级配置）；全局段与规则覆盖表启用 `deny_unknown_fields`，旧字段不再接受；
  - `other_pct` 语义修正为真正的函数抽样参与概率（未命中 `target_func` 规则且抽样未命中时直接跳过，不再强制切分固定块数）；
  - 新增 `split_pct`（默认 `45`，`0..=100`）：单函数目标新增块预算利用率，`target = ceil(max_added_blocks * split_pct / 100)`，`0` 等效不切分；
  - 候选块继续按指令数降序处理，单块刀数改由内部凹曲线 `ceil(sqrt(ceil(len / 2))) - 1` 决定并受剩余预算与块容量约束，移除均匀随机 `1..=max_splits_per_block`；
  - `min_segment_insts = 2`、`min_block_insts = 5` 降为内部常量；
  - `target_func` 规则 `passes.basic_block_split` 可覆盖 `max_added_blocks`、`split_pct` 与 `skip_total_blocks`。
- **BREAKING**：将 `BasicBlockSplit` 拆分为纯切分 Pass 与独立的 `ControlFlowEntanglement` 边纠缠 Pass：
  - `BasicBlockSplit`（`bbs`）仅保留长基本块随机切分并留下无条件 `br`，移除谓词桩链接、垃圾块、真实块假边与 `rs2ir`/`rust-src` 依赖；`max_added_blocks` 仅统计新增切分子块预算；
  - `[basic_block_split]` 移除 `bogus_min`、`bogus_max`、`pred_level`、`real_block_pct` 字段，规则级 `passes.basic_block_split` 同步移除对应字段，旧字段不再接受；
  - 新增 `[control_flow_entanglement]` 配置段、`target_func` 规则键 `control_flow_entanglement` 与 `-C passes=cfe` 短名；
  - 推荐流水线顺序为 `-C passes=bbs,cfe`（先切分再纠缠）；只显式列出 `basic_block_split` 的 `target_func` 规则不会让 `cfe` 生效，需要同时列出 `control_flow_entanglement` 或使用通配规则；
  - 单独运行 `bbs` 仅产生无守卫的无条件 `br` 链，混淆效果依赖 `cfe`。

- **BREAKING**：重构 `AntiDisassembly` 配置与注入语义：
  - `max_sites_per_function` 重命名为 `insert_count_max`（仅统计入口之外的额外中间注入点，允许 `0..=128`，`0` 表示仅入口注入）；
  - `block_pct` 重命名为 `insert_pct`（已选中函数追加中间注入点的概率）；
  - `count` / `garbage` 重命名为 `asm_count` / `asm_garbage`；旧字段不再接受；
  - 被选中的函数（显式规则命中或 `other_pct` 抽样命中）入口块始终注入；入口块不满足安全条件时跳过整函数并告警（附带具体原因），不再降级为中间注入；
  - 额外中间注入点从除入口块外的安全基本块中均匀随机采样；
  - 入口注入位置改为入口块首个非 PHI / 非前导 `alloca` 指令之前；
  - 放开以 `invoke` 终结的基本块（入口与中间注入均可），并在模板函数与调用点显式标记 `nounwind`；
  - 放开包含 `musttail` 的入口块注入；包含 `musttail` 的中间块继续跳过，避免破坏 `musttail call` 与 `ret` 的相邻关系；
  - 默认配置调整为 `other_pct = 30`、`insert_count_max = 3`、`insert_pct = 30`、`asm_count = 1`、`asm_garbage = 2`。
- 升级 `llvm-pass` 依赖至 `0.4.2`，使用其新增原生 `AlwaysInlinerPass`、
  `VerifierPass` 与 `FunctionRef` 属性/链接性辅助接口。
- 统一 Pass 命名约定：`ModulePass::name()` 与日志标签使用 PascalCase
  （`RemoveLeak`、`RustRemovePanic`、`SliceObfuscation`、`ResolveDeclare`、
  `BasicBlockSplit`），配置段、`target_func` 规则键与 `-C passes` 长名统一使用
  snake_case（`resolve_declare`、`basic_block_split` 等）。
- **BREAKING**：`TargetFuncRule.passes` 由字符串/数组改为 `HashMap<String, PassRule>`，
  规则中的 Pass 名统一为 snake_case（`resolve_declare`、`basic_block_split`，
  日志展示用 `PASS_NAME` 保持原值），语法为
  `passes = { resolve_declare = { level = 3 } }`；顶层 `level` 字段移除，
  `resolve_declare` 规则等级迁至 `passes.resolve_declare.level`。
  旧 `pass = [...]` / `passes = [...]`、`BasicBlockSplit` 键与顶层 `level` 不再接受，
  请同步更新配置文件。
- **BREAKING**：统一 `target_func` 未命中时的配置命名：
  `[basic_block_split]` 的 `prob_pct` 重命名为 `other_pct`，
  `[resolve_declare]` 的 `level` 重命名为 `other_level`。旧配置键不再识别，
  请同步更新配置文件。
- `BasicBlockSplit` 支持在 `target_func` 规则中通过 `passes.basic_block_split`
  按函数覆盖 `max_added_blocks`、`split_pct`、`skip_total_blocks`；`ControlFlowEntanglement` 通过
  `passes.control_flow_entanglement` 覆盖 `skip_total_blocks`、`uncond_pct`、`pred_level`、
  `real_block_pct`、`cond_br_pct`、`switch_pct`、`invoke_pct` 与 `twin_pct`；未设置字段继承各自全局配置段。
- 升级 `lib-unknown` 依赖链至 `0.8.1`：主项目 `lib-unknown` 由 `0.7.0` 更新，
  `rs2ir` 临时工程同步升级 `lib-unknown-sys` 0.8.1 与 `obfstr2` 0.8.1；解析桩
  改用 `lib_unknown_sys::resolve::resolve`。`lib-unknown-opaque` 已为最新的 0.8.1。
- 升级 `rs2ir` 临时工程的 `anti-disassembly` 依赖至 `0.1.2`（保持固定启用
  `red-zone-safety` 特性），并接入其新增的 `aarch64` 模板生成支持；新增
  `test_ir_aarch64` IR 注入用例，原不支持架构用例改用 RISC-V 样本。

### Fixed

- 修复 `[rust_toolchain] target_dir` 校验接受绝对路径中 `.` / `..` 段的问题，拒绝路径穿越并补充对应单测。
- 修复 `RustRemovePanic` 在目标仅被间接引用、无实际改写时仍创建/修改 `exit` / `llvm.trap` 声明却返回 `PreservedAnalyses::All` 的问题；无改写时保持 IR 不变。
- 修复 `ControlFlowEntanglement` 重复运行时未将自生成 `__llvm_cfe_blk*` 假块从目标 / trampoline 与真实块候选池排除的问题；自环无条件边不再被收集为未实际改写的 twin 站点。
- 修复 `ControlFlowEntanglement` 在 LLVM 21 特性下无法编译的问题：`switch` 改写改为通过 `LLVMSetSuccessor` 原地替换选中后继，不再依赖 LLVM 22 才新增的 `LLVMGetSwitchCaseValue`，同时保留 case 值与分支权重元数据。
- 修复 `ControlFlowEntanglement` 生成非法 CFG/SSA 导致 LTO 压测在 LLVM SimplifyCFG 中崩溃的问题：`landingpad` 块识别改为扫描块内指令（覆盖 PHI 位于 `landingpad` 之前的 EH pad 块），避免假边/ trampoline 进入 EH pad；真实块假边支配校验补充 `invoke` 结果仅在其正常边可达的边支配约束，拒绝从 unwind 清理路径跳入使用 `invoke` 结果的普通块；新增 `test_ir_landingpad_phi` 与 `test_ir_invoke_result_dominance` 回归测试。
- 删除未文档化的临时环境变量开关 `OLLVM_TEMP_NO_HIDDEN`。
- 更正文档与 CHANGELOG 中的若干事实偏差：`ControlFlowFlattening` 的 `max_native_switch_cases` 按单个原生 switch 的 case 数判定、`v0.1.1-rc3` 发布说明中的 `-nostartfiles` 链接参数（实际使用 `-lc`，原文误写为 `-lm`）、`CACHEDIR.TAG` 由 Cargo 生成而非测试 harness 写入。
- 修复 `ControlFlowFlattening` 的多类正确性与边界问题：
  - 形态门控新增入口块非静态 alloca（动态大小 / `inalloca`）、任意非 entry 块 alloca、`presplitcoroutine`、`returns_twice` 调用点以及 `llvm.localescape` / `llvm.localrecover` / `llvm.coro.*` / `llvm.eh.sjlj.*` intrinsic，避免入口块切分后产生非法 IR（支配关系破坏、`llvm.localescape` 移出 entry 等），以及 `fix_stack` 降级非 entry alloca 指针时破坏 `llvm.lifetime` / `llvm.gcroot` / `llvm.stackprotector` 等要求操作数直接指向 alloca 的结构约束；同时拒绝缺少终结指令或终结符形态无法安全改写的函数；
  - 修复 `max_fix_stack_iters` 的 off-by-one：收敛校验不再额外消耗一轮；`max_fix_stack_iters = 1` 可正常完成一轮降级，修复前会在完成降级后误报未收敛并留下部分改写；
  - 修复 `fix_stack` 对无使用者 PHI 的清理，避免 `DemotePHIToStack` 返回空指针触发断言，以及残留 PHI 在 CFG 改写后与新的前驱不匹配；
  - `fix_stack` 降级栈槽的 load/store 统一标记为 volatile，避免后续 SROA/mem2reg 把降级槽重新提升为带 `undef` 入边的 SSA PHI；修正 `hoist_static_allocas` 注释中关于非 entry alloca 提升的错误描述；
  - 修复 helper 复用判断：仅在三个 helper 均有定义时复用，存在不完整定义时跳过平坦化以避免符号冲突；仅有声明时会正常链接 helper 定义覆盖声明；
  - 终结符改写路径不再静默 `continue` 丢弃 case/块：switch 先完成全部条件与目标校验再擦除终结符，异常时中止该函数平坦化；`max_native_switch_cases = 0` 同时禁止无 case 的 switch；`flatten_function` 先完成只读前置检查再执行改写，避免切分后才失败留下半改写函数；
  - 修正汇总日志漏计 `flatten_function` 阶段跳过函数的问题；
  - 补充 IR 回归测试覆盖非静态 alloca / 非 entry 块 alloca（含 `llvm.lifetime` 跨块使用）/ `localescape` / `returns_twice` / coroutine 门控、无使用者 PHI、`max_fix_stack_iters = 1`、helper 声明/不完整定义冲突与 `max_native_switch_cases = 0`。
- 修复 `AffineEncoding` 的两类语义标志错误：`trunc nuw/nsw` 不再进入编码候选（保持原指令并边界解码操作数），`icmp samesign eq/ne` 保持跳过并边界解码操作数，避免旧标志继续作用于编码值而产生错误 poison；新增 `test_ir_flags` 回归测试。
- 修复 `AffineEncoding` 的 `max_replaced_insts` 预算统计：`icmp eq/ne` 改写不再消耗非 `icmp` 改写预算，保证预算语义与文档一致；新增 `test_ir_rewrite_budget` 回归测试。
- 修复 `AffineEncoding` 规则级 `skip_total_insts` 覆盖不生效：先解析 `target_func` 规则得到有效配置，再按有效上限检查函数指令数；同时处理截断恒等密钥与不可达块 PHI incoming 的边界一致性，并新增 `test_ir_target_func_max_insts` 回归测试。
- 修复 `MixedBooleanArithmetic` 的 `undef` 多次求值漏洞：候选替换前通过 `MbaIntValue::freeze_if_needed` 对原始 `a`、`b` 各至多插入一次 `LLVMBuildFreeze`（覆盖标量、固定宽度向量与可扩展向量），后续 MBA 展开图共享冻结后的 SSA 值，不再让 `undef` / `poison` 在展开后的重复操作数中多次独立求值；补充标量/向量/可扩展向量 freeze IR 回归测试。
- 修复 `MixedBooleanArithmetic` 规则级 `skip_total_insts` 覆盖不生效：先解析 `target_func` 规则得到有效配置，再按有效上限检查函数指令数；补充规则提高 / 降低 `skip_total_insts` 与 `min_bitwidth` 的 IR 回归测试。
- 调整 `MixedBooleanArithmetic` 对带语义约束标志指令的处理：新增 `poison_refinement_enabled`（默认 `true`，支持 `target_func` 规则级覆盖），默认将带 `nsw` / `nuw` 的 `add` / `sub` 与带 `disjoint` 的 `or` 替换为无 flag 包裹算术等价表达式（LLVM 合法 poison refinement），关闭时恢复跳过；`icmp samesign` 保持跳过。`SubViaNeg` 改为在两个 Add MBA 变体中随机展开，并补充默认精化、开关关闭与向量标志 IR 测试。
- 修复 `ControlFlowEntanglement` 不透明谓词极性混用与分支方向随机的问题：将谓词桩按 `t_*` / `f_*` 计算族与翻转参数显式分为恒真、恒假两类，每条守卫边先随机选择极性再在对应类别内抽取谓词，并按极性生成标签顺序（恒真 `cond ? real : bogus`、恒假 `cond ? bogus : real`），使垃圾块不再位于实际执行路径上；同步补充守卫方向断言与谓词极性单测。
- 修复 `ControlFlowEntanglement` 垃圾块克隆的 UB 风险：除/取模改用非零正除数，移位量限制在位宽内，浮点转整数使用安全常量，清除指令的 wrap/exact/disjoint/samesign/nneg/fast-math 标志与指令 metadata，避免垃圾块产生 poison/UB 或触发真实除零异常。
- 修复 `ControlFlowEntanglement` 的 Pass 契约与资源边界：无任何函数可纠缠时不链接谓词桩、不创建函数级 state / scratch 全局量（`v*` / `w*`）并返回 `PreservedAnalyses::All`；发生链接或改写后返回 `PreservedAnalyses::None`。`BasicBlockSplit` 在无可切分函数时同样返回 `PreservedAnalyses::All`。
- 放宽 `ControlFlowEntanglement` 垃圾块克隆池以允许更多副作用指令：除纯运算/比较/转换外，可克隆 `load` / `store` / `atomicrmw` / `cmpxchg` / `fence` 等内存操作与直接非 intrinsic 函数调用（跳过内联汇编、operand bundle、尾调用标记及 `naked` / `returns_twice` / `noreturn` 目标；含 token 指令的宿主函数跳过调用克隆）；副作用指令的指针操作数统一指向模块级内部 scratch 缓冲区并合成安全操作数，提升假路径逼真度。
- `BasicBlockSplit` 与 `ControlFlowEntanglement` 整函数跳过新增 `naked` 与 `returns_twice` 属性保护。
- 统一 `ResolveDeclare` 动态解析失败语义：删除 Pass 内的 `trap_fn_ref` 与跳板判空，
  失败行为收敛到解析桩并按声明链接属性自动选择——强未定义 / `dllimport` 导入在解析
  失败时通过 `lib_unknown_sys::io::eprint` 输出诊断并执行目标平台 trap，`extern_weak`
  弱导入返回空指针并缓存失败结果；同一符号名下的强弱声明按「符号名 + 失败策略」拆分
  解析桩，跳板、指令级替换与 `__imp_*` 槽共享统一语义。`rs2ir` 临时工程启用
  `lib-unknown-sys` 的 `io` 特性（零分配、Windows 零导入解析）。
- 为 `AntiDisassembly` 依赖 x86 注入效果的测试（IR 注入、目标排除、
  Cargo e2e 与压测）补充 `#![cfg(any(target_arch = "x86", target_arch = "x86_64"))]`
  架构门控，避免在 arm64 等宿主上因 `rs2ir` 生成空模板导致断言失败或无意义跳过；
  禁用与不支持架构用例保持全架构运行。
- 修复 `AntiDisassembly` 在 macOS 上的模板编译失败：移除模板函数的 `link_section`
  属性（Mach-O 不接受 `.text.xxx` 写法），改为在 Pass 中解析 LLVM MergeFunctions
  合并产生的 `GlobalAlias` 并将别名内部化；受影响的 IR 测试显式指定
  `x86_64-unknown-linux-gnu` 目标三元组，避免 arm64 宿主机按宿主架构生成空模板。

## [0.1.1-rc3] - 2026-12-15

### Added

- 新增 `BasicBlockSplit`（`bbs`）Pass：移植旧 C++ 项目 `basic_block_split`
  思想，把长基本块随机切分并以不透明谓词守卫切分边，假分支插入填有克隆纯
  指令的垃圾块。不透明谓词不再手写 IR 恒等式，改由 `rs2ir` 在 Pass 期编译
  `lib-unknown-opaque` 生成的 10 个谓词桩（fast/medium/heavy 三层）并链接进
  宿主模块（进程内 `LazyLock` 缓存、无切分时不付编译成本）；选函数复用
  `target_func`（显式规则强制/排除，未命中走 `prob_pct` 抽样），强度与预算
  由 `[basic_block_split]` 配置段控制。
- 新增 Linux → Windows 交叉编译 Cargo e2e 测试：每个 Pass 提供
  `test_cargo_cross_linux_x86_64-pc-windows-gnu.rs`，以
  `x86_64-pc-windows-gnu` 构建 PE 产物并在 Wine 中运行验证；测试 harness
  对非 Windows 宿主上的 `.exe` 自动调用 Wine，并向 `rs2ir` 注入与构建一致
  的 `OLLVM_TEST_TARGET`；`rs2ir` 在目标标准库未安装时自动改用
  `-Z build-std` 编译运行期桩；CI Linux 任务安装 `wine` / `wine64` 与
  `gcc-mingw-w64-x86-64`。
- 新增 macOS → Windows 交叉编译 Cargo 测试：每个 Pass 提供
  `test_cargo_cross_macos_x86_64-pc-windows-gnu.rs`，以
  `x86_64-pc-windows-gnu` 构建 PE 后通过 Wine 运行，并叠加 PE 静态效果校验
  （明文擦除、PE 导入表差分、panic 文本移除、BBS `ghost_state` 链接）。
  Homebrew 的 `wine-stable` cask 因 Gatekeeper 校验失败已禁用，CI macOS 任务
  安装 Rosetta 2 与 Gcenx Wine 11.23（含 GStreamer）。
- `rs2ir` 内部编译入口抽出 `compile_ir_unit(fns, extra_deps)` 支持按单元追加
  临时工程依赖（锁缓存标签隔离），`to_ir` 签名与既有行为不变。

### Changed

- `BasicBlockSplit` 采用按块门控：含 token 型指令、musttail 调用或 EH/间接跳转
  终结符的块单独跳过，其余块在含 unwind 的函数中也能正常切分；整函数跳过
  `rust_eh_personality`（由展开器直接调用，不可注入谓词与垃圾块，macOS 上实测
  全量作用于 build-std 时会导致启动崩溃）。
- 升级 `llvm-pass` 0.3.2 → 0.4.0：上游已修复 MSVC `-isystem` 传递与
  `--cxxflags` 清洗、新增 `llvm*-link` 链接模式选择器与加载期版本自检、
  `PreserveCFG` 不再引用 `CFGAnalyses::SetKey`。据此移除 Windows CI 的
  编译器包装器、静态组件库 `RUSTFLAGS` 列表与 target-all 空桩（Windows
  改用 `llvm21-link`，仅保留 `/MT` 对齐与 libxml2s 兜底）。
- `resolve_declare` 白名单增加构建期 LZ4 压缩：`build.rs` 将
  `assets/symbols/*.symbols` 压缩到 `OUT_DIR`，运行时通过 `include_bytes!`
  嵌入并在首次查询时用 `LazyLock<Box<[u8]>>` 懒解压；查找改为解压字节上的
  零分配行二分。当前资产约 2.75 MB，LZ4 后约 1.10 MB（2.49x），减少约
  1.65 MB 只读数据。
- `resolve_declare` 的系统库白名单改为资产化维护：删除
  `tools/gen_resolve_whitelist.py` 与 70k 行生成源，数据迁移到
  `assets/symbols/{elf,macho,coff}.symbols`，由新的 Rust `xtask` 抓取、剔除、
  排序和校验；数据由 `build.rs` 压缩后嵌入，运行时使用字节行内二分查找。
  `cargo xtask symbols check` 纳入 CI，`.github/workflows/symbols.yml` 定时从
  `lib-unknown-sys` 的 `SYSTEM_DIRS`、musl、Android NDK、Windows
  System32/SysWOW64 与 macOS SDK `.tbd` 更新白名单并开 PR。生成器按 resolver
  的 `finalize` 条件过滤 TLS、地址 0、hidden 可见性与非法 binding，Mach-O 跳过
  `thread-local-symbols`；不再依赖 libc-database。生成时恢复
  `deny-exact.txt` / `deny-prefixes.txt` 剔除规则，并修正 Mach-O 前导 `_` 与
  COFF 32 位修饰名的匹配问题。
- 将 IR 链接、IR 改写、Rust→IR 编译与 Pass 专用桩源码模板收敛到
  `utils::ir_utils`：`link`、`rewrite`、`rs2ir`、`stubs` 与 `llvm_raw` 子模块保持
  私有，跨 Pass API 从模块根统一导出；同时删除未使用的 `utils/predicates.rs`。
- `resolve_declare` 解析桩统一采用 `lib-unknown-sys` 的 auto-open 语义：未命中已加载
  模块时仅扫描系统库目录并按需加载，移除 8 次忙重试、ELF/Mach-O 的冗余 ABI 候选
  （COFF x86 仍保留修饰名回退），普通构建不再需要仅为 `pow` 保留 `-lm`；`resolve`
  的内部缓存、ELF 版本回退与系统库优先级直接复用。`-nostartfiles` 极限用例仍需
  通过 `-lc` 确保存在动态解析环境。测试与配置
  文档同步更新。
- 测试工具链探测改为「规则表 + 运行时实测」：通过 `rustup toolchain list` 枚举本机
  工具链，按 LLVM 21 ~ 23 的 Nightly 日期 / Rust 版本区间、CI 固定版本与 `rust-src`
  状态排序，并用 `rustc -vV` 最终校验；`OLLVM_TEST_TOOLCHAIN` 仍是最高优先级，
  但会校验 LLVM 主版本，未安装与版本不匹配分别给出明确错误。新增
  `tests/toolchain_rules.rs` 覆盖解析与排序逻辑。
- **BREAKING**：`resolve_declare` 移除 9 个配置字段且不做兼容处理：
  `enable_builtins` / `resolve_functions` / `resolve_data` / `resolve_delay_load` /
  `try_abi_candidates` / `resolve_plain_c` / `resolve_mangled_imports` /
  `resolve_dso_local` / `resolve_hidden_visibility`。函数与全局数据声明一律处理；
  `dso_local`、`hidden`/`protected` 与延迟加载槽固定跳过；ABI 回退仅保留 32 位
  COFF 修饰名。抽样（`other_pct`）、`target_func` 规则、`stub_mem_builtins` 与
  `resolve_math_intrinsics` 保持不变。
- **BREAKING**：`resolve_declare` 新增「系统库白名单」作为符号选择的**入口闸门**
  （在 `target_func` 规则、`other_pct` 抽样与 `dso_local` / 可见性过滤之前），
  避免非白名单 mangled 声明触发全模块 SlotTracker。只有 resolver 系统目录中可解析的
  导出会被改写为动态解析；仅存在于静态归档、自定义库、TLS 或 Mangled 声明中的符号
  保持原导入（若 `ZSTD_*` / `BZ2_*` / `sqlite3_*` 等已作为系统共享库安装，则可被解析）。
  白名单按目标平台分区（ELF / Mach-O / COFF），数据位于
  `assets/symbols/*.symbols`，由 `cargo xtask symbols fetch` 生成，生成时按
  `deny-exact.txt` / `deny-prefixes.txt` 剔除链接单元 / CRT 提供的符号。
- **BREAKING**：LLVM 支持范围调整为 21 ~ 23，移除 `llvm18` / `llvm19` / `llvm20`
  Cargo 特性；默认特性仍为 `llvm23`。这与项目 MSRV Rust 1.92 对齐：LLVM 21 对应的
  Rust 1.92 工具链满足 `rs2ir` 依赖要求，LLVM 18 ~ 20 对应工具链低于 1.92。
- 测试目录按 Pass 重组为 `tests/passes/<pass>/`：每个 Pass 独立维护
  `demo_llvm_ir/`（IR 样本）与 `demo_cargo/`（仅保留该 Pass 效果验证所需的
  最小工程）；`resolve_declare` 额外提供 `demo_cargo_nostartfiles/` 与零导入测试。
  程序语义正确性改由独立于所有 Pass 的公共压测
  样例 `tests/samples/poj_cargo` 验证：每个 Pass 的 Cargo 测试都会用自己的配置
  编译并以 `gate` profile（fat LTO / 单 CGU / unwind）运行该样例的全部检查项。
  原先共用控制流自检 `tests/common/demo/flow.rs` 已删除。
- 测试目标按「一文件一用例」拆分：`tests/passes/<pass>/test_<layer>_<scenario>.rs`
  每个文件只包含一个 `#[test] fn run()`，Cargo 目标名统一为
  `<pass>_<layer>_<scenario>`；`resolve_declare` 零导入用例共享的构建配置抽取到
  `tests/passes/resolve_declare/support.rs`。
- `resolve_declare` 的压测改为在公共样例上做导入表差分：基线（关闭 Pass）128 个
  未定义动态符号，启用后降至 32 个；打开 `stub_mem_builtins` /
  `resolve_math_intrinsics` 后进一步消除 `mem*` / `strlen` / `pow`，剩余
  `malloc` / `free` / `__assert_fail` 等来自 `zstd-sys` 的 C 目标文件，不经 rustc，
  属于 Pass 触及不到的部分。

### Fixed

- 修正测试 harness 的符号解析与构建并发边界：
  - `nm` 兜底在调用成功但输出为空时不再误判为解析失败（Mach-O 零未定义符号不再
    panic），并归一化 Mach-O 符号的前导下划线；移除会把已定义符号当成未定义符号的
    `-gU` 兜底。
  - PE 导入表解析只在节原始数据范围内做 RVA → 文件偏移映射，避免
    `virtual_size > raw_size` 时读到下一节的字节；非序号导入按规范取低 31 位 RVA。
  - 同一 `target_dir` 的清理与构建增加进程内串行锁，避免 `remove_dir_all` 与并发
    构建互相破坏；测试进程轮询改为 1ms → 50ms 指数退避。
- 修复 `resolve_declare` 在 ThinLTO（`-C linker-plugin-lto`，例如 `-Z build-std`）下导致
  `rustc` 崩溃 / `LLVM ERROR` 的问题：
  - 不再对 `GlobalValue`（Constant）调用 `LLVMReplaceAllUsesWith`。当声明只剩
    LLVMContext 中的「死 ConstantExpr」引用时保留原声明（它已无活引用，不会产生动态导入），
    避免就地改写 uniqued ConstantExpr 破坏 LLVM 常量池，导致 `ModuleSummaryIndex`
    读到损坏指针而 SIGSEGV。
  - 为链接进宿主模块、却缺少 `!guid` 元数据的定义补齐稳定 GUID（同名符号在各 CGU 中
    一致）。LLVM 的 `GlobalValue::getGUID()` 对非声明值要求已分配 GUID，否则为未定义
    行为，会报 `expected function definition memcmp/memcpy ... associated value info`。
  - 修正此前「剥离外部 IR `!guid`」的错误做法：ThinLTO 模块依赖该元数据。
- `stub_mem_builtins` 在模块已定义 `mem*`/`str*` 符号时跳过注入，避免重复定义干扰
  LTO 摘要索引。
- 修复 `clippy -D warnings` 报告的 `as_chunks`、`Option::map`、自动解引用和可折叠 `if` 问题，
  并将 `rust-version` 明确为 `1.92`（与 `lib-unknown 0.7` 等依赖的 MSRV 一致）。
- `stub_mem_builtins` 生成的临时 crate 启用 `cold_path` 特性门并允许已稳定的特性门，
  修复 Rust < 1.95（如 LLVM 21 对应的 Rust 1.92）下 `resolve_declare` 端到端测试
  因 `core::hint::cold_path` 不稳定而失败的问题。
- `stub_mem_builtins` 临时 crate 启用 `unmangled-names` 并使用 v2 缓存键，避免新版
  `compiler-builtins` 的 C 符号导出模式与旧缓存不兼容；同时移除 `rs2ir` 生成
  依赖表内联表的尾逗号，兼容严格 TOML 解析。
- 使用 harness 检查 Cargo 生成的 `CACHEDIR.TAG`，并用插件 mtime 戳记
  判断复用，避免 Cargo 在依赖目录中展开缓存或在插件更新后复用陈旧构建。
- `ResolveDeclare` 的 `ConstantExpr` 兜底路径改为以运行期解析调用作为叶子重建表达式。
  旧实现用目标声明物化 `ptrtoint` / `getelementptr` / `bitcast`，会被 `ConstantFolder`
  重新折叠成常量表达式，导致 `ptrtoint (ptr @weak_sym to i64)` 之类的检查永远无法替换；
  LLVMContext 中残留的死 `ConstantExpr` 还会让声明无法删除。std 的
  `__cxa_thread_atexit_impl` 正是该路径，修复后可从 `.dynsym` 中移除。
- 删除声明前会递归忽略没有实际 User 的死 `ConstantExpr`，避免 `LLVMGetFirstUse`
  把常量唯一化表中的孤儿表达式误判为活引用。

### Added

- CI 检查/测试矩阵扩展到 Linux、Windows 与 macOS：Linux 覆盖 LLVM 21 ~ 23；
  Windows 使用 LLVM 21（官方 `clang+llvm` MSVC 归档），macOS check 为
  LLVM 21、Full test 为 LLVM 23，并通过 `.github/actions/setup-llvm`
  统一安装与配置 `llvm-config`、`LLVM_SYS_*_PREFIX` 与 `opt-<major>`。
  Windows 的加载型测试暂跳过：插件静态链接的 LLVM 副本与宿主
  rustc/opt 的 LLVM 双实例会触发堆损坏，仅运行 lib 单测。
- 新增 GitHub Actions 验证 CI（`.github/workflows/ci.yml`）：rustfmt、LLVM 21 ~ 23
  的 `cargo check --all-targets` / `clippy -D warnings` 与完整测试矩阵（匹配 Rust
  工具链 + `rust-src`）、MSRV 1.92 + LLVM 23 检查以及 rustdoc 构建；不含发布流程。
- 支持 LLVM 21 ~ 23：新增 `llvm21` / `llvm22` / `llvm23` Cargo 特性（默认
  `llvm23`），分别转发到 `llvm-pass` 的对应版本特性；`inkwell` 与匹配的
  `llvm-sys` 互操作层始终启用。构建时必须且只能启用一个 `llvm*` 特性，
  非标准安装路径可通过 `LLVM_CONFIG_PATH` 与 `LLVM_SYS_<ver>_PREFIX` 指定。
- 测试 harness 根据 `LLVM_VERSION_MAJOR` 自动构建匹配版本的插件、选择
  `opt-<major>`、匹配的 Rust 工具链（可用 `OLLVM_TEST_TOOLCHAIN` 覆盖）与独立
  `target` 目录；测试 TOML 使用 `__TEST_TOOLCHAIN__` 占位符自动替换，确保
  `rs2ir` 生成的 IR 与插件 LLVM 主版本一致。
- `[resolve_declare] stub_mem_builtins`（默认 `false`）：直接转发工具链
  `rust-src` 中的原生 `compiler_builtins::mem` 实现，编译为 IR 后以 hidden weak
  定义注入每个 CGU（Windows 目标暂不启用），使解析桩自身依赖的 `bcmp` / `strlen` /
  `memcpy` / `memmove` / `memset` 全部本地化。实测在不启用 `-Z build-std-features` 时，
  解析桩自身依赖的这些符号也会从导入表消失（压测样例上的 `stub_mem_builtins` 用例断言
  `bcmp` / `strlen` / `memcpy` / `memmove` / `memset` 不再作为未定义动态符号
  出现）。要求 nightly + `rust-src`；
  mem IR 在 `target_cache` 下按工具链/目标做磁盘缓存，跨 rustc 进程复用。
- `[resolve_declare] resolve_math_intrinsics`（默认 `false`）：把 `llvm.pow.*` /
  `llvm.exp.*` / `llvm.log.*` / `llvm.sin.*` / `llvm.cos.*` / `llvm.tan.*` 提升为
  普通 libm 声明并生成动态解析跳板，消除后端合法化阶段产生的 `pow` 等未定义符号。
  解析桩默认启用 `sys-auto-open`，普通构建无需额外保留 `-lm`；仅 `-nostartfiles`
  极限场景需要通过 `-lm` 建立 libm → libc 依赖链（见 `docs/zero-import.md`）。
- 零导入 Linux PoC 文档：`compiler-builtins-mem` + `resolve_math_intrinsics` +
  `-nostartfiles` + 自定义 `_start` 可让 std/Tokio 二进制达到 `nm -D` 空输出。
- 新增 `tests/passes/resolve_declare/test_no_import_allow_crt.rs` 与
  `test_no_import_strict_zero.rs`：
  - `allow_crt`：允许 Pass 触及不到的 CRT 符号，验证其余导入全部消除；
  - `strict_zero`：`-nostartfiles` + 自定义 naked `_start`，验证 `nm -D`
    未定义动态符号严格为空。两个用例均校验 demo 的运行期自检，
    用于评估 Pass 是否支撑 shellcode 等极限受限环境。

---

## [0.1.1-rc2] - 2026-12-06

### Added

- 新增 `ResolveDeclare` Pass（配置名 `resolve_declare`，短名 `rd`）：扫描模块中的外部
  函数 / 全局数据声明，批量编译零导入的 `lib-unknown` 动态解析桩，并改写为运行期解析。
  - **原地跳板（主路径）**：非变参强符号外部函数声明原地改写为 `define internal @foo`，
    内部调用解析桩并以 `tail call` 转发全部参数；调用点、`ConstantExpr`、PHI、
    全局函数指针表与 MSVC WinEH funclet 均无需修改。转换时收敛链接属性
    （`internal` / 默认可见性 / 清除 `dllimport` / 隐式 `dso_local`）、剥离
    `nocallback` / `memory(...)` / `speculatable` / `willreturn` / `nosync` / `builtin`
    等失效属性，并透传原调用约定与 Return / 参数 ABI 属性。
  - **指令级替换（兜底）**：外部全局变量、变参函数、`extern_weak` 函数以及带 Comdat /
    `preallocated` / `inalloca` / `immarg` 的声明仍走 `ConstantExpr` 展开 + 块顶解析
    调用 + 操作数替换；无法安全替换的常量级引用会保留原声明。
- `target_func` 新增外部导入声明分类：`SymbolTarget` 按目标三元组归一化 ELF / Mach-O /
  COFF x86 / COFF / Wasm 符号名，`DeclKind` / `DeclScope` 支持在规则中区分
  `import` 与 `definition`，并新增规则级 `level`。
- **BREAKING**：移除 `[target_func.<pass_name>]` 单 Pass 补充配置（`PassTargetConfig`）。
  `target_func` 现在只维护显式选择 / 排除规则；各 Pass 的 `other_pct` / 等级必须在
  自己的配置段（如 `[resolve_declare]`、`[slice_obfuscation]`）中单独设置。
- `ResolveDeclare` 移除 `keep` / `keep_prefixes` / `max_symbols` 配置项；内置运行时
  保留表仍由 `enable_builtins` 控制。
- `ResolveDeclare` 新增**解析桩自递归保护**：解析桩被链接进宿主模块后，其自身依赖的
  外部符号（`open` / `read` 等）与宿主模块同名声明合并，必须整体排除在本轮改写之外，
  否则会形成 `_llvm_resolve → lib_unknown::resolve → _llvm_resolve` 的无限递归。
  该问题由新增的 Cargo 端到端测试（`cfg(unix)` / `cfg(windows)`）发现并覆盖。
- `ResolveDeclare` 默认只解析 C ABI 外部声明并跳过 `dso_local` 声明，避免把同一链接
  单元内其他 CGU / 静态库的 Mangled 符号误判为动态导入；可通过显式 `target_func`
  规则、`resolve_mangled_imports` 与 `resolve_dso_local` 扩大覆盖范围。
- `rs2ir` 新增 `resolve_sym_multi`，解析桩可对同一符号依次尝试平台归一化名与 ABI
  修饰名（如 `foo` / `_foo@12`），并内置无锁 `AtomicPtr` 缓存与多档字符串混淆。
- `SliceObfuscation` 新增 `level = 0`：使用传统 `CasualX/obfstr` 的 `obfbytes!`。
  宽元素在生成边界按小端字节传入，解密后恢复为目标元素类型；`1..=3` 继续使用 `obfstr2`。
- `[rust_toolchain] target_dir` 现在必须是绝对路径，支持 POSIX、Windows 盘符与 UNC；
  相对路径会回退为临时目录下的 `albedollvm/target_YYYY_MM_DD`，避免 Cargo 在各依赖库目录展开缓存。

### Changed

- 抽出 `src/utils/ir_rewrite.rs` 共享 IR 改写工具集（Use 遍历、操作数替换、
  `ConstantExpr` 展开、PHI 前驱可插桩点判定、WinEH funclet pad 映射与带
  `"funclet"` operand bundle 的调用构建），`slice_obfuscation` 与 `resolve_declare`
  复用同一实现，消除了两个 Pass 之间约 800 行重复代码。
- `resolve_declare` 新增 Cargo 端到端测试（`cfg(unix)` / `cfg(windows)`）：差分对比
  动态未定义符号表（自实现 ELF64 `.dynsym` 与 PE32/PE32+ 导入目录解析），
  并校验解析桩 / 跳板 ABI 的运行期正确性。

---

## [0.1.1-rc1] - 2026-11-29

### Added

- 新增 `SliceObfuscation` Pass（配置名 `slice_obfuscation`，短名 `so`），基于规则匹配
  LLVM IR 中的常量数组，并调用 `obfstr2` 在编译期生成解密逻辑。
  - 支持三级混淆强度（`level = 1..=3`），规则可分别指定等级。
  - 支持三种预筛方式（互斥）：字符串子序列 `substr`、Base64 字节子序列
    `subb64`、元素数组 `subarr`；可叠加 `regex` 精确匹配。
  - 支持 `exclude = true` 排除规则，以及 `other_pct` / `other_level` 对未命中规则的
    8-bit 常量数组按概率抽样混淆。
- 新增 `SliceObfuscation` 的两种解密驻留方式：
  - **Lazy 静态堆模式**：解密函数签名为 `fn() -> *const {ty}`，使用 `OnceLock`
    将结果驻留于静态堆缓冲区。
  - **非 Lazy 栈模式**：解密函数签名为 `fn(out_buf: *mut {ty}, buf_len: usize) -> i32`，
    在调用点所在函数入口分配栈缓冲区并解密；按单函数 `stack_budget`
    以“混淆等级 / 字节长度 / 引用次数”为优先级贪心分配预算。
- 新增 `[slice_obfuscation]` 配置段及 `[[slice_obfuscation.rules]]` 规则数组
  （支持单数别名 `[[slice_obfuscation.rule]]`），支持 `stack_budget`、`other_pct`、
  `other_level` 等参数，并对长度区间、混淆等级、预筛方式和正则做启动期校验。
- 新增 `rs2ir` 子系统，用于将 Rust 源码动态编译为 LLVM IR：
  - 按 `[rust_toolchain]` 调用 `cargo +<toolchain> rustc`，支持 `--target`
    与自定义 `--target-dir`。
  - 支持 `talc` / `libc` / `std` 三种临时单元内存分配器，`talc` 堆大小可配置。
  - 复用 `target_cache` 与按分配器区分的 `Cargo.lock` 缓存，降低重复依赖解析开销。
  - 使用 PID、原子序号与随机数生成唯一临时工程，配合 RAII 守卫清理源码、
    IR 与编译产物；串行化缓存读写以避免并发文件系统竞态。
- 新增 `[rust_toolchain]` 配置段，支持 `toolchain`、`target`、`target_dir`
  （别名 `build_dir`）、`allocator`、`talc_heap_size`（别名 `heap_size`）。
- 新增 `base64` 与 `memchr` 依赖，分别用于规则字节串解码和 SIMD 子串/符号扫描。
- 新增 `tests/test_slice_obfuscation.rs` 与 `tests/demo/src/bytes.ll`，覆盖规则匹配、
  排除规则、PHI 节点替换、共享常量保留、`other_pct` 抽样、Pass 禁用及 Cargo 端到端验证；
  `tests/demo/atest` 增加 `--check-so` 运行时自检。

### Changed

- `so` Pass 的对外命名统一为 `slice_obfuscation` / `SliceObfuscation`：Pass 注册名、
  配置段名、结构体名与源文件名保持一致，短名统一为 `so`（与 `rl` / `rp` 风格对齐）；
  规则预筛键名统一为 `substr` / `subb64` / `subarr`，测试、示例配置与文档同步更新。
- `RemoveLeak` 的规则编译与校验从 Pass 运行时迁移至配置 `finalize()` 阶段：
  统一处理空规则名、`min_len`、无效 `max_len`、空正则和正则编译失败等场景，
  并使用 `memchr::memmem::Finder` 预构建 SIMD 子串搜索器、预编译字节正则。
- `RemoveLeak` 会根据最短预筛子串自动收紧 `min_len`，减少无效扫描；
  `[[remove_leak.rules]]` 现支持单数别名 `[[remove_leak.rule]]`。
- `TargetFunc` 符号解析改用 `memchr` / `memmem` / `memchr2` / `memrchr` 进行
  SIMD 扫描，降低大规模符号匹配开销；`[[target_func.rules]]` 现支持单数别名
  `[[target_func.rule]]`。
- 内部文件 `src/utils/conf/func.rs` 重命名为 `src/utils/conf/target_func.rs`，
  配置键 `[target_func]` 保持不变。
- `RustRemovePanic` 完成日志由 `debug` 级别调整为 `info`，便于在常规构建日志中
  确认 panic 函数清理与调用阻断结果。
- 测试工具统一将 `stderr` 合并到日志输出并启用彩色日志，便于失败时定位；
  `tests/demo/atest` 关闭 `strip = "symbols"` 并移除独立 workspace 声明，
  以适配端到端字节串检测。
- `Cargo.toml` 新增 `[profile.release]`：关闭调试信息、启用 LTO 与单 codegen unit，
  缩减插件体积并提升运行效率。

### Fixed

- 修复测试执行失败时仅输出 `stdout`、遗漏 `stderr` 诊断信息的问题。

### Security

- `[rust_toolchain]` 对 `toolchain`、`target`、`target_dir` 与 `talc_heap_size`
  做严格校验与安全回退，拒绝非法参数及 `..` 等路径穿越片段。
- `rs2ir` 在临时编译单元中清除 `RUSTFLAGS`、`RUSTC`、`RUSTC_WRAPPER` 等宿主环境变量，
  并使用独立临时目录，避免外部构建配置污染生成的 IR。

---

## [0.1.0] - 2026-11-22

### Added

- 首个公开版本：以 `cdylib` 形式提供 LLVM 树外 Pass 插件。
- `RemoveLeak`（`rl`）Pass：清理字符串常量中的主目录、Rust 标准库构建路径、
  源码路径、panic / backtrace 提示与 Tokio 运行时指纹。
- `RustRemovePanic`（`rp`）Pass：移除 Rust panic 函数体与直接调用点，
  支持 `trap` / `exit` 终止模式。
- 基于 TOML 的配置加载与合并机制，支持 `OLLVM_CONFIG`、工作目录 `ollvm.toml`
  及内置默认值。
- IR 级测试与 Cargo 端到端测试框架，覆盖同步与 Tokio 异步控制流。

---

[Unreleased]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc3...HEAD
[0.1.1-rc3]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc2...v0.1.1-rc3
[0.1.1-rc2]: https://github.com/AlbusPhos/albedollvm/compare/v0.1.1-rc1...v0.1.1-rc2
[0.1.1-rc1]: https://github.com/AlbusPhos/albedollvm/compare/b8f54ae0c3b4c7c13a7ca7f3472062d72522da0a...v0.1.1-rc1
[0.1.0]: https://github.com/AlbusPhos/albedollvm/commit/b8f54ae0c3b4c7c13a7ca7f3472062d72522da0a
