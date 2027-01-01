# AgentX UI 基础组件约定

`src/ui` 是唯一的基础组件层，遵循「约定大于配置」：**默认样式由组件自己决定，业务代码只传语义参数，不重写外观。**

## 硬性约定

1. **业务代码禁止直接引用 `@radix-ui/*`**，只能通过 `@/ui` 使用封装后的组件。
2. **尺寸、层级、圆角、动效一律读 `styles/tokens.css`**，禁止在新样式里硬编码 `z-index`、弹窗圆角、弹窗宽度。
3. **弹窗只用 `Dialog` 家族**：`Dialog` 负责遮罩、面板、圆角、阴影、动效、嵌套层级与关闭行为；业务不再写 `backdrop` / `modal` / `close`。
4. **下拉只用 `Select`**，开关只用 `Switch`，分段/Tab 只用 `Tabs`，按钮用 `Button`，提示用 `Tooltip` / `useToast`。
5. **业务 CSS Module 只负责内容布局**（列表、表单栅格、卡片内部），不得复刻组件外壳样式。

## 层级约定（tokens.css）

| Token | 值 | 用途 |
| --- | --- | --- |
| `--z-modal-overlay` / `--z-modal` | 100 / 101 | 一级弹窗遮罩与面板 |
| `--z-modal-overlay-nested` / `--z-modal-nested` | 102 / 103 | 弹窗内再打开的弹窗（自动由 `Dialog` 嵌套深度计算） |
| `--z-dropdown` | 120 | 下拉浮层（Select 等） |
| `--z-popover` | 130 | 自定义浮层（选择器、右键菜单） |
| `--z-tooltip` | 140 | 文字提示 |
| `--z-toast` | 150 | 全局消息 |

## 弹窗约定

- 宽度预设：`xs 400` / `sm 480` / `md 640` / `lg 780` / `xl 860`。
- 结构固定为 `Dialog > DialogHeader? + DialogBody + DialogFooter?`；头部统一为「图标 + 标题 + 副标题 + 右侧操作 + 关闭」。
- 只有内容布局差异才允许给 `Dialog` / `DialogBody` 传 `className`（如滚动列表间距），不得改边框、圆角、底色、阴影。
- 确认框统一使用 `ConfirmDialog`，不要在业务里手写确认弹窗。

## 新增组件的流程

1. 在 `src/ui` 新建 `Component.tsx` + `Component.module.css`，样式只消费 tokens。
2. 通过 `src/ui/index.ts` 导出。
3. 业务侧改从 `@/ui` 引用，并删除原有的重复 CSS。
