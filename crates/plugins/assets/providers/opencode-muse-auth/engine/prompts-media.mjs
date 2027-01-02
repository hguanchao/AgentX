// 生图 / 生视频提示词构建，移植自 muse2api app.py（MIT，MUSE2API Authors）。
// AgentX 的媒体接口当前只发送文本提示词（不含参考素材附件），因此保留文生图 / 文生视频分支。

export const VIDEO_MIN_SECONDS = 4
export const VIDEO_MAX_SECONDS = 30
export const VIDEO_RATIOS = { "21:9": 21 / 9, "16:9": 16 / 9, "4:3": 4 / 3, "1:1": 1.0, "3:4": 3 / 4, "9:16": 9 / 16 }
const RATIO_WORDS = {
  "9:16": ["9:16", "9/16", "portrait", "vertical", "竖屏"],
  "16:9": ["16:9", "16/9", "landscape", "horizontal", "横屏"],
  "21:9": ["21:9", "21/9", "ultrawide", "ultra-wide", "cinema", "超宽"],
  "1:1": ["1:1", "1/1", "square", "正方形", "方形"],
  "4:3": ["4:3", "4/3"],
  "3:4": ["3:4", "3/4"],
}
const VIDEO_RATIO_TEXT = {
  "21:9": ["21:9超宽银幕横屏", "21:9 ultra-wide cinematic landscape video，宽高比约 2.33:1，严禁生成竖屏"],
  "4:3": ["4:3横向", "4:3 landscape video，宽略大于高，严禁生成竖屏或 16:9 宽屏"],
  "1:1": ["1:1正方形", "1:1 square video，宽高完全相等，严禁生成横屏或竖屏"],
  "3:4": ["3:4竖向", "3:4 portrait video，高略大于宽，严禁生成横屏或 9:16 全屏竖版"],
}

function cleanText(value) {
  return String(value ?? "").trim()
}

export function videoRatio(aspectRatio, size) {
  for (const text of [cleanText(aspectRatio).toLowerCase(), cleanText(size).toLowerCase()]) {
    if (!text) continue
    for (const ratio of ["21:9", "16:9", "9:16", "4:3", "3:4", "1:1"]) {
      if (RATIO_WORDS[ratio].some((word) => text.includes(word))) return ratio
    }
    const m = text.match(/^(\d+(?:\.\d+)?)\s*[x×*:/]\s*(\d+(?:\.\d+)?)$/)
    if (m && Number(m[2]) > 0) {
      const value = Number(m[1]) / Number(m[2])
      return Object.keys(VIDEO_RATIOS).sort((a, b) => Math.abs(VIDEO_RATIOS[a] - value) - Math.abs(VIDEO_RATIOS[b] - value))[0]
    }
  }
  return null
}

export function videoSeconds(duration) {
  const value = Number.parseInt(duration, 10)
  const seconds = Number.isFinite(value) && value > 0 ? value : 6
  return Math.max(VIDEO_MIN_SECONDS, Math.min(VIDEO_MAX_SECONDS, seconds))
}

const CJK_RE = /[\u4e00-\u9fff]/
const ZH_META_STRIP_RE =
  /【画面文字规则】[^\n]*|台词只用声音说出来|(?:全片)?(?:无|没有|零|禁止|不要|不出现|不含)[^，,。；;！？!?\n]{0,14}(?:台词|对白|旁白|画外音|口播|人声|说话)/gi
const ZH_SPEECH_CUE_RE =
  /\{[^}\n]{0,80}(?:说|喊|道|问|答|念|讲|唱|叹|画外音|旁白)[：:]?\s*[^}]*[\u4e00-\u9fff][^}]*\}|(?:说|喊|道|问|讲|念|画外音|旁白|口播|台词|对白|配音)[：:]?\s*[“"「][^”"」\n]*[\u4e00-\u9fff][^”"」\n]*[”"」]|(?:口播|旁白|画外音|配音|念白|解说)(?:[：:\s]|用中文|女声|男声|说|讲|念)|用中文[^。！？!?\n]{0,24}(?:说|讲|念|喊|口播)/i

export function needsChineseSpeechSegmentation(userPrompt, dur) {
  if (dur <= 20 || !userPrompt || !CJK_RE.test(userPrompt)) return false
  const cleaned = userPrompt.replace(ZH_META_STRIP_RE, " ")
  return ZH_SPEECH_CUE_RE.test(cleaned)
}

export function buildImagePrompt({ prompt, size, aspect_ratio, extra } = {}) {
  const parts = [
    `全新文生图创作（当前未提供任何参考图，请勿查找历史相册或向用户索要原图，直接根据文字描述从零绘制生成一张全新图片）：${cleanText(prompt)}`,
  ]
  const ar = cleanText(aspect_ratio).toLowerCase()
  const sz = cleanText(size).toLowerCase()
  const has = (...keys) => keys.some((key) => ar.includes(key) || sz.includes(key))
  if (has("9:16", "9/16", "portrait", "竖屏", "720x1280", "1080x1920")) {
    parts.push("【画面构图与比例要求】：严格 9:16 竖屏满屏画幅（9:16 vertical portrait aspect ratio，高大于宽的手机全屏竖版画面），绝对不要生成横屏，保持垂直构图")
  } else if (has("16:9", "16/9", "landscape", "横屏", "1280x720", "1920x1080")) {
    parts.push("【画面构图与比例要求】：16:9 宽屏横屏画幅（16:9 widescreen landscape aspect ratio）")
  } else if (has("1:1", "square", "正方形", "1024x1024")) {
    parts.push("【画面构图与比例要求】：1:1 正方形画幅（1:1 square aspect ratio）")
  } else if (has("4:3", "4/3")) {
    parts.push("【画面构图与比例要求】：4:3 比例画幅")
  } else if (has("3:4", "3/4")) {
    parts.push("【画面构图与比例要求】：3:4 竖向画幅")
  } else if (cleanText(aspect_ratio)) {
    parts.push(`【画面构图与比例要求】：${cleanText(aspect_ratio)} 画面比例`)
  } else if (cleanText(size)) {
    parts.push(`尺寸/比例：${cleanText(size)}`)
  }
  parts.push("【直出要求】：请直接按上述要求一次生成并交付成品图片，严禁在生图前停下来核对细节冲突、反问定版或只输出版式选项等我确认")
  if (cleanText(extra)) parts.push(cleanText(extra))
  return parts.join("，")
}

export function buildVideoPrompt({ prompt, size, aspect_ratio, seconds, duration, resolution, extra } = {}) {
  const userPrompt = cleanText(prompt)
  const dur = videoSeconds(duration != null && duration !== "" ? duration : seconds)
  const ratio = videoRatio(aspect_ratio, size)
  const isVertical = ratio === "9:16"
  const parts = []
  if (ratio && VIDEO_RATIO_TEXT[ratio]) {
    const [zh, en] = VIDEO_RATIO_TEXT[ratio]
    parts.push(`全新文生视频创作（纯文本全新生成，严禁参考任何历史图片或上下文）：生成一个严格${zh}视频（${en}，时长严格为 ${dur} 秒）：${userPrompt}`)
  } else if (isVertical) {
    parts.push(`全新文生视频创作（纯文本全新生成，严禁参考任何历史图片或上下文）：生成一个严格9:16竖屏手机满屏视频（9:16 vertical portrait video，720x1280，高大于宽的手机全屏竖版画面，严禁生成横屏或带有左右黑边，保持垂直构图，时长严格为 ${dur} 秒）：${userPrompt}`)
  } else if (ratio === "16:9") {
    parts.push(`全新文生视频创作（纯文本全新生成，严禁参考任何历史图片或上下文）：生成一个16:9横屏宽屏视频（16:9 widescreen landscape video，时长严格为 ${dur} 秒）：${userPrompt}`)
  } else {
    parts.push(`全新文生视频创作（纯文本全新生成，严禁参考任何历史图片或上下文）：生成一个视频（时长严格为 ${dur} 秒）：${userPrompt}`)
  }
  if (needsChineseSpeechSegmentation(userPrompt, dur)) {
    const s1 = Math.floor(dur / 2)
    const s2 = dur - s1
    parts.push(
      `长视频中文语音防乱码强制分段规范（重要）：本片总时长 ${dur} 秒且含中文台词/画外音，` +
        "底层视频模型单次直出超过 18–20 秒会导致 20 秒后中文发音粘连、跨镜抢念或尾音复读乱码！" +
        `严禁单次调用 ${dur} 秒一口气直出；你必须在沙盒内按分镜时间轴自然切点拆分为 2～3 段生成` +
        `（每段严格控制在 10–15 秒以内，各段时长之和严格等于 ${dur} 秒，例如 ${s1}s+${s2}s 或 10s×3）：` +
        "每段只传入该时间段对应的分镜与台词（严禁把后段台词塞进前段提前抢念，无台词镜头保持纯配乐/环境音，" +
        "若某段台词字数偏密请在不改核心卖点前提下适度精简词句留出自然呼吸气口，绝不吞字或重复念词），" +
        "后一段提取前一段尾帧（结合本次上传的原参考素材）保持人物、商品、场景与声线一致；" +
        "所有中间分段仅在沙盒本地暂存并用内置 ffmpeg 无缝拼接为统一分辨率与音轨的完整 " + dur + " 秒视频，" +
        "严禁在对话中提前挂载单段半成品，最终只向对话挂载并交付拼接完成后的唯一一条 " + dur + " 秒成品视频文件",
    )
  }
  parts.push(
    "通道要求：请直接使用 Muse 内置通道按上述 brief 立即生成并交付成品视频文件，" +
      "无需再向我确认通道或 MuseGate 连接，也不要只记待生成清单；" +
      "直出执行铁律：严禁在生成前停下来核对台词字速、首帧冲突或向我反问定版，严禁只输出修正版选项等我回复确认——" +
      "若个别镜头台词略密或参考图在中后段镜头出场，请自行按分镜剧本顺畅微调语速与画面衔接，必须直接生成并交付完整成品视频",
  )
  if (cleanText(resolution)) parts.push(`画质规格：${cleanText(resolution)}`)
  if (cleanText(extra)) parts.push(cleanText(extra))
  return parts.join("，")
}
