# AgentX UI 基础组件约定

`src/ui` 是唯一的基础组件层，样式 token 唯一来源是 `src/styles/tokens.css`，遵循「约定大于配置」：**默认样式由 token 和组件自己决定，业务代码只传语义参数，不重写外观。**

## 硬性约定

1. **业务代码禁止直接引用 `@radix-ui/*`**，只能通过 `@/ui` 使用封装后的组件。
2. **所有设计变量统一使用 `--ax-` 前缀**（参考 Element Plus 的 `--el-*` 命名体系），禁止再新增短名变量（如 `--bg`、`--acc`、`--txt`）。
3. **颜色、字号、圆角、阴影、层级、动效一律读 token**，禁止在业务 CSS 中硬编码 `font-size: 12px`、`border-radius: 8px` 等数值；新增取值先补 token。
4. **弹窗只用 `Dialog` 家族**：`Dialog` 负责遮罩、面板、圆角、阴影、动效、嵌套层级与关闭行为；业务不再写 `backdrop` / `modal` / `close`。
5. **交互控件只用 `@/ui`**：下拉 `Select` / `MultiSelect`、开关 `Switch`、分段/Tab `Tabs`、文本输入 `Input`、文本域 `Textarea`、动作按钮 `Button`、右键菜单 `ContextMenu` / `MenuItem` / `MenuSeparator`、浮层外框 `PopoverPanel`、提示 `Tooltip` / `useToast`。原生 `<input>` 仅允许 checkbox / radio / file 类型。
6. **业务 CSS Module 只负责内容布局**（列表、表单栅格、卡片内部、复合控件布局），不得复刻组件外壳样式；选择芯片、列表选择项、导航项等复合控件保留业务实现，但内部不再重复定义输入框/按钮外壳。

以上第 1、3、5 条（含手写 `role="tab"` 控件）以及旧变量名由 `scripts/check-ui-conventions.mjs` 在 `pnpm build` 前强制校验。

## Token 命名（`src/styles/tokens.css`）

| 类别 | Token | 说明 |
| --- | --- | --- |
| 基础色 | `--ax-color-white` / `--ax-color-black` | 纯白、纯黑 |
| 品牌与语义色 | `--ax-color-primary` / `success` / `warning` / `danger` / `error` / `info` | 对应主色、成功、警告、危险、信息；每个语义色提供 `-light-9` / `-border` / `-dark-2` 等派生 |
| 文本色 | `--ax-text-color-primary` / `regular` / `secondary` / `placeholder` / `disabled` | 主文本、常规、次要、占位、禁用 |
| 边框色 | `--ax-border-color` / `light` / `lighter` / `extra-light` / `dark` | 常规边框、浅边框、更浅、极浅、深边框 |
| 填充色 | `--ax-fill-color` / `light` / `lighter` / `extra-light` / `dark` / `darker` / `blank` | hover、浅填充、更深填充、控件底色 |
| 背景色 | `--ax-bg-color-page` / `--ax-bg-color` / `soft` / `overlay` / `sidebar` / `glass`、`--ax-mask-color` | 页面背景、卡片/面板、次级面板、浮层/弹窗、侧栏、毛玻璃、遮罩 |
| 字号 | `--ax-font-size-extra-large`(20) / `large`(18) / `medium`(16) / `base`(14) / `small`(13) / `extra-small`(12) | 主字号阶梯 |
| 扩展字号 | `caption`(11) / `extra-caption`(10) / `display-medium`(24) / `display`(26) / `metric`(34) | AgentX 紧凑界面补充：角标、辅助说明、页面标题、大数字指标 |
| 字体 | `--ax-font-family` / `-display` / `-brand` / `-mono`、`--ax-font-weight-primary`、`--ax-font-line-height-primary` | 正文字体、展示字体、品牌字体、等宽字体 |
| 圆角 | `--ax-border-radius-mini`(4) / `extra-small`(6) / `small`(8) / `base`(10) / `medium`(12) / `large`(14) / `extra-large`(16) / `2x-large`(18) / `round`(999) / `circle`(50%) | 统一圆角阶梯 |
| 阴影 | `--ax-box-shadow` / `light` / `lighter` / `dark` / `primary` | 浮层、卡片、轻阴影、弹窗、主色辉光 |
| 组件尺寸 | `--ax-component-size-extra-small`(28) / `small`(32) / `medium`(36) / `large`(40) | 控件高度（所有交互控件共用） |
| 状态色 | `--ax-focus-ring-color`、`--ax-select-highlight-bg` / `-border`、`--ax-switch-*`、`--ax-meter-track-bg`、`--ax-scrollbar-thumb-bg` | 焦点、高亮、开关、进度轨道、滚动条 |
| 弹窗 | `--ax-dialog-width-xs/sm/md/lg/xl`、`--ax-dialog-padding-x`、`--ax-dialog-border-radius`、`--ax-dialog-max-height` | Dialog 专用 |
| 动效 | `--ax-transition-duration-fast` / `--ax-transition-duration` / `--ax-transition-function-ease-out` | 过渡时长与缓动 |
| 层级 | `--ax-z-index-modal-overlay` / `modal` / `modal-overlay-nested` / `modal-nested` / `dropdown` / `popover` / `tooltip` / `toast` | 统一层级表；弹窗内再开弹窗由 `Dialog` 按嵌套深度自动叠加 |

深色主题在 `:root` 定义，浅色主题在 `:root[data-theme="light"]` 覆盖同名语义 token；尺寸、字号、圆角、动效与主题无关，只在 `:root` 定义一次。

## 弹窗约定

- 宽度预设：`xs 400` / `sm 480` / `md 640` / `lg 780` / `xl 860`。
- 结构固定为 `Dialog > DialogHeader? + DialogBody + DialogFooter?`；头部统一为「图标 + 标题 + 副标题 + 右侧操作 + 关闭」。
- 只有内容布局差异才允许给 `Dialog` / `DialogBody` 传 `className`（如滚动列表间距），不得改边框、圆角、底色、阴影。
- 确认框统一使用 `ConfirmDialog`，不要在业务里手写确认弹窗。

## 按钮约定（`Button`）

- `variant`：`primary`（主操作）、`secondary`（常规描边）、`soft`（主色浅底强调）、`ghost`（无边框图标/次要操作）、`danger`（危险实心）、`danger-soft`（危险描边）、`danger-ghost`（无边框危险图标）、`link`（文字链接）。
- `size`：`xs 28px` / `sm 32px` / `md 36px` / `lg 40px`；`iconOnly` 用于正方形图标按钮。
- 页面级按钮只允许通过 `className` 补布局（宽度、外边距），不得重写颜色、边框、圆角、字号。

## 输入约定（`Input` / `Textarea`）

- `Input`：`size` 为 `sm 32px` / `md 36px`；`mono` 使用等宽字体；`invalid` 显示危险态；`prefix` / `suffix` 插槽用于搜索图标、清除按钮、单位等；`bare` 仅用于嵌入复合控件（由外层容器负责边框与焦点样式）。
- `Textarea`：`mono`、`invalid` 与 `Input` 一致，`rows` 控制高度，宽度通过 `className` 控制。
- 搜索框统一用 `Input` 的 `prefix={<Search />}` + `suffix` 清除按钮实现，不再手写 `searchWrap` 结构。

## 控件高度约定

- `xs 28px`：仅用于卡片内紧凑操作、输入框内嵌图标等辅助场景。
- `sm 32px`：工具栏、设置页表单、弹窗内列表/模型操作区的标准控件高度；`Tabs` 外框总高固定为 32px，`Select`/`Input`/`Button` 的 `size="sm"` 同样为 32px。
- `md 36px`：弹窗主表单、页面主操作区；`Input`/`Select`/`Button` 的 `size="md"` 统一为 36px。
- `lg 40px`：页面级主 CTA（如顶部「添加供应商」）。
- 同一行并排的控件必须使用同一档高度：工具栏用 `sm`，弹窗表单用 `md`，行内编辑输入框与同排按钮保持同档。

## 浮层约定（`ContextMenu` / `PopoverPanel`）

- 右键菜单使用 `ContextMenu` + `MenuItem` + `MenuSeparator`，定位、视口收拢、点击外部关闭、Esc 关闭与层级由组件负责。
- 选择器/弹出面板使用 `PopoverPanel` 提供统一浮层外框（背景、边框、圆角、阴影、动效、层级），内部列表与搜索布局由业务实现；多选下拉统一使用 `MultiSelect`。

## 选项列表状态约定（`Select` / 搜索型下拉）

- 选中态与 `Tabs` 激活态一致：主色实底 `--ax-color-primary`、白字、字重 600、`--ax-box-shadow-primary`，勾选图标为白色；多选组件保留复选框样式，列表保持展开以连续勾选。
- hover 与键盘高亮只作用于未选中项：`--ax-select-highlight-bg` 浅主色底 + 1px 内描边 `--ax-select-highlight-border`；选中项 hover 不改变样式。
- 两类下拉的选项行高度统一为 34px，圆角统一 `--ax-border-radius-small`；`Select` 选项提供 `description` 时在同一行右侧展示次要说明（如 User-Agent），触发器仍只显示名称。
- 下拉内搜索框使用 `Input size="sm"` + `prefix` 搜索图标，置于 `PopoverPanel` 顶部独立区域（6px 内边距 + 底部分隔线），不要用无边框裸输入框贴边。

## 状态占位约定（`StateView`）

- 页面级、卡片级与表格内的空状态、加载态、错误占位统一使用 `StateView`，不要在业务 CSS 中重复实现图标、标题、说明与操作按钮布局。
- `size="md"` 用于整页或独立面板，`size="sm"` 用于卡片或表格内部；`tone` 分为 `neutral`（无结果/加载）、`accent`（引导型空状态）、`danger`（读取失败）。
- `loading` 会使用内置加载指示器替代 `icon`；操作按钮统一放入 `actions`。
- 搜索框按 `/` 聚焦、`Esc` 清空的交互复用 `hooks/useSlashSearchFocus`。

## 新增组件的流程

1. 在 `src/ui` 新建 `Component.tsx` + `Component.module.css`，样式只消费 `--ax-*` tokens。
2. 通过 `src/ui/index.ts` 导出。
3. 业务侧改从 `@/ui` 引用，并删除原有的重复 CSS。
