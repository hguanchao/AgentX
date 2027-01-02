// muse.ai 网页生图 / 生视频驱动，移植并精简自 muse2api engine.py（MIT，MUSE2API Authors）：
// 发送文字提示词 → 等待聊天里的媒体卡片（视频必要时点开查看器取真正的视频源）→ 从页面上下文
// 读取 blob 字节。AgentX 媒体能力目前只发送文字提示词，不包含参考素材上传。
import { AuthError, GenerationError, QuotaError } from "./muse.mjs"

const sleep = (ms) => new Promise((r) => setTimeout(r, ms))
const cleanText = (s) => String(s ?? "").replace(/\s+/g, " ").trim()

const ATT_JS = `(function(){
  var list = []; var seen = new Set();
  function addEl(el, tid){
    if(!el || seen.has(el)) return;
    seen.add(el);
    if(el.closest('form, [class*=chat-user-bubble], [class*="group/msg"]')) return;
    if(el.closest('[data-testid*=presentation-file]')) return;
    var v = el.querySelector('video') || (el.tagName === 'VIDEO' ? el : null);
    var img = el.querySelector('img') || (el.tagName === 'IMG' ? el : null);
    var isVid = (tid || '').includes('video') || !!v;
    var primary = isVid ? (v || img) : (img || v);
    var src = primary ? (primary.currentSrc || primary.src || '') : '';
    var wrap = el.querySelector('[data-hatch-video-wrapper]');
    var isPresentation = (tid || '').indexOf('hatch-chat-attachment-presentation-') === 0;
    if(!src && !isPresentation) return;
    if(src && seen.has(src)) return;
    if(src) seen.add(src);
    list.push({
      tid: tid || el.getAttribute('data-testid') || (isVid ? 'video' : 'image'),
      hasVideo: !!v,
      hasImg: !!img,
      src: src,
      vSrc: v ? (v.currentSrc || v.src || '') : '',
      iSrc: img ? (img.currentSrc || img.src || '') : '',
      w: primary ? (primary.videoWidth || primary.naturalWidth || 0) : 0,
      h: primary ? (primary.videoHeight || primary.naturalHeight || 0) : 0,
      videoWrapper: !!wrap,
      videoReady: wrap ? (wrap.getAttribute('data-hatch-video-ready') || '') : '',
      label: (wrap || el).getAttribute('aria-label') || ''
    });
  }
  document.querySelectorAll('[data-testid^="hatch-chat-attachment-presentation-"]').forEach(function(a){ addEl(a, a.getAttribute('data-testid')); });
  document.querySelectorAll('div[class*="hatch-agent-bubble-bg"] img, div[class*="hatch-agent-bubble-bg"] video').forEach(function(m){
    var s = m.currentSrc || m.src || '';
    if(s && !s.includes('avatar') && !s.includes('emoji')) addEl(m.parentElement || m, 'agent-media');
  });
  return JSON.stringify(list);
})()`

const AGENT_COUNT_JS = `(function(){
  var bs=[].slice.call(document.querySelectorAll('div[class*="hatch-chat-groupable-bubble"]'));
  var n=0;for(var i=0;i<bs.length;i++){if(/hatch-agent-bubble-bg/.test(bs[i].className||''))n++;}
  return String(n);})()`

const AGENT_STATUS_JS = (baseCnt) => `(function(baseCnt){
  var bs=[].slice.call(document.querySelectorAll('div[class*="hatch-chat-groupable-bubble"]'))
    .filter(function(b){return /hatch-agent-bubble-bg/.test(b.className||'');});
  var turn = bs.slice(Math.max(0, baseCnt));
  var picked = turn.length ? turn : bs.slice(-1);
  var turnTxt = picked.map(function(b){return (b.innerText||'').trim();}).filter(Boolean).join('\\n');
  var hasStop = !!(document.querySelector('[data-testid="hatch-composer-stop-button"]')
    || document.querySelector('button[aria-label*="Stop" i]')
    || document.querySelector('button[aria-label*="停止"]'));
  var tail = document.body ? (document.body.innerText||'').slice(-1200) : '';
  return JSON.stringify({cnt: bs.length, txt: turnTxt, stop: hasStop, tail: tail,
    path: location.pathname || '', href: location.href || ''});
})(${Number(baseCnt) || 0})`

const SCROLL_BOTTOM_JS = `(function(){
  var els=[...document.querySelectorAll('*')].filter(function(e){
    var s=getComputedStyle(e);
    return (s.overflowY==='auto'||s.overflowY==='scroll')&&e.scrollHeight>e.clientHeight+100;});
  els.sort(function(a,b){return b.scrollHeight-a.scrollHeight;});
  if(els[0])els[0].scrollTop=els[0].scrollHeight;
  var s=document.scrollingElement||document.body;
  if(s)s.scrollTop=s.scrollHeight;
  return 1;})()`

const CLEAR_ATTACHMENTS_JS = `(function(){
  var btns=Array.from(document.querySelectorAll('button[aria-label]')).filter(function(b){
    var al=b.getAttribute('aria-label')||'';
    return /remove\\s*attachment|移除附件|删除附件/i.test(al);
  });
  btns.forEach(function(b){b.click();});
  Array.from(document.querySelectorAll('input[type="file"]')).forEach(function(inp){inp.value='';});
  return btns.length;})()`

const COMPOSER_UNSENT_JS = `(function(){
  var n=0;
  Array.from(document.querySelectorAll('button[aria-label]')).forEach(function(b){
    if(/remove\\s*attachment|移除附件|删除附件/i.test(b.getAttribute('aria-label')||'')) n++;
  });
  var ta=document.querySelector('textarea');
  return JSON.stringify({n:n, t:ta?(ta.value||'').length:0});})()`

const CLICK_SEND_JS = `(function(){
  var ta=document.querySelector('textarea');
  if(!ta) return 'no-ta';
  function visible(e){return e.getClientRects().length>0 && getComputedStyle(e).visibility!=='hidden';}
  var tests=[/(?:send(?:\\s*message)?|发送(?:消息)?|發送(?:訊息)?|傳送(?:訊息)?|送出)$/i];
  function isSend(b){
    if(!visible(b)||b.closest('aside,nav,[role="navigation"],div[class*="chat-user-bubble"],div[class*="group/msg"],div[class*="hatch-chat-groupable-bubble"]')) return false;
    var a=(b.getAttribute('aria-label')||'').trim();
    var id=(b.getAttribute('data-testid')||'').trim();
    var t=(b.innerText||'').trim();
    if(/stop|停止|取消|cancel/i.test(a+' '+id+' '+t)) return false;
    if(/^(?:hatch-composer-send-button|composer-send-button|send-button)$/i.test(id)) return true;
    return /^(?:send(?:\\s+message)?|发送(?:消息)?|發送(?:訊息)?|傳送(?:訊息)?|送出)$/i.test(a) || t.length<=16 && /^(?:send|发送|發送|傳送|送出)$/i.test(t);
  }
  for(var r=ta.parentElement; r && r!==document.body; r=r.parentElement){
    var b=Array.from(r.querySelectorAll('button,[role="button"]')).find(isSend);
    if(b){ if(b.disabled||b.getAttribute('aria-disabled')==='true') return 'disabled'; b.click(); return 'clicked'; }
    if(r.matches('form,main,[role="main"]')) break;
  }
  return 'no-button';})()`

const STOP_JS = `(function(){
  var b=document.querySelector('[data-testid="hatch-composer-stop-button"]')
    ||document.querySelector('button[aria-label*="Stop" i]')
    ||document.querySelector('button[aria-label*="停止"]');
  if(b)b.click(); return !!b;})()`

const EXTRACT_JS = (src, expect) => `(async function(src, expect){
  try{
    var u = src;
    if(!u) return JSON.stringify({ok:false,err:'no-media-src'});
    var r = await fetch(u);
    if(!r.ok) return JSON.stringify({ok:false,err:'media-http-'+r.status});
    var b = await r.blob();
    var ab = await b.arrayBuffer();
    var bytes = new Uint8Array(ab);
    var s = '';
    for(var i=0; i<bytes.length; i+=65536){
      s += String.fromCharCode.apply(null, bytes.subarray(i, i+65536));
    }
    return JSON.stringify({ok:true, mime:b.type||'', size:b.size, url:u, b64:btoa(s)});
  }catch(e){
    return JSON.stringify({ok:false, err:String(e)});
  }
})(${JSON.stringify(src)}, ${JSON.stringify(expect)})`

// ---------------- 图片查看器（取原图） ----------------
const OPEN_IMAGE_VIEWER_JS = (src) => `(function(src){
  var img=[...document.querySelectorAll('img')].find(function(m){return (m.currentSrc||m.src||'')===src;});
  if(!img) return 'no-thumbnail';
  var box=img.closest('[data-testid^="hatch-chat-attachment-presentation-"]');
  var b=img.closest('button,[role=button]');
  if(!b||!box||!box.contains(b)) return 'no-button';
  if(b.disabled||b.getAttribute('aria-disabled')==='true') return 'disabled';
  b.click(); return 'clicked';
})(${JSON.stringify(src)})`
const PRE_VIEWER_IMGS_JS = `JSON.stringify([].slice.call(document.querySelectorAll('img')).map(function(m){return m.currentSrc||m.src||'';}).filter(Boolean))`
const VIEWER_IMG_JS = (src, minW, stale) => `(function(src, minW, stale){
  var best=null;
  document.querySelectorAll('img').forEach(function(m){
    var s=m.currentSrc||m.src||'';
    if(!s||s===src||stale.indexOf(s)!==-1||!m.complete||!(m.naturalWidth>minW)) return;
    if(!m.closest('[role=dialog],[aria-modal=true],[data-hatch-media-lightbox]')) return;
    if(m.closest('form,[class*=chat-user-bubble],[class*="group/msg"],[data-testid^="hatch-chat-attachment-presentation-"]')) return;
    var area=m.naturalWidth*m.naturalHeight;
    if(!best||area>best.area) best={src:s,w:m.naturalWidth,h:m.naturalHeight,area:area,dialog:true};
  });
  return JSON.stringify(best);
})(${JSON.stringify(src)}, ${Number(minW) || 0}, ${JSON.stringify(stale || [])})`

// ---------------- 视频查看器 ----------------
const OPEN_VIDEO_VIEWER_JS = (src) => `(function(src){
  var img=[...document.querySelectorAll('img')].find(function(m){return (m.currentSrc||m.src||'')===src;});
  if(!img) return 'no-poster';
  var box=img.closest('[data-testid^="hatch-chat-attachment-presentation-"]');
  var b=img.closest('button,[role=button]');
  if(!b||!box||!box.contains(b)) return 'no-button';
  if(b.disabled||b.getAttribute('aria-disabled')==='true') return 'disabled';
  b.click(); return 'clicked';
})(${JSON.stringify(src)})`
const VIEWER_VIDEO_JS = (stale) => `(function(stale){
  var best=null;
  document.querySelectorAll('video').forEach(function(v){
    var s=v.currentSrc||v.src||'';
    if(!s||stale.indexOf(s)!==-1) return;
    if(!v.closest('[role=dialog],[aria-modal=true]')) return;
    if(!(v.videoWidth>0)||!(v.videoHeight>0)) return;
    if(!(v.duration>0)||!isFinite(v.duration)) return;
    var area=v.videoWidth*v.videoHeight;
    if(!best||area>best.area) best={src:s,w:v.videoWidth,h:v.videoHeight,area:area,dur:v.duration};
  });
  return JSON.stringify(best);
})(${JSON.stringify(stale || [])})`
const DIALOG_VIDEO_SRCS_JS = `JSON.stringify([].slice.call(document.querySelectorAll('[role=dialog] video,[aria-modal=true] video')).map(function(v){return v.currentSrc||v.src||'';}))`

const CLOSE_VIEWER_BTN_JS = `(function(){var d=document.querySelector('[role=dialog],[aria-modal=true]');
  if(!d)return 'none';
  var b=d.querySelector('button[aria-label="Close" i],button[aria-label*="close" i],button[aria-label*="关闭"]');
  if(!b)return 'no-button';b.click();return 'clicked';})()`
const DIALOG_OPEN_JS = `!!document.querySelector('[role=dialog],[aria-modal=true]')`
const CLOSE_VIEWER_SYNTH_JS = `(function(){var t=document.activeElement||document.body;
  ['keydown','keyup'].forEach(function(k){t.dispatchEvent(new KeyboardEvent(k,{key:'Escape',code:'Escape',keyCode:27,which:27,bubbles:true,cancelable:true}));});return 1;})()`

// ---------------- 通道选项 ----------------
const ACTIVITY_JS = `(function(){
  var bs=[].slice.call(document.querySelectorAll('div[class*="hatch-chat-groupable-bubble"]')).filter(function(b){return /hatch-agent-bubble-bg/.test(b.className||'');});
  var lastTxt=bs.length?(bs[bs.length-1].innerText||''):'';
  var stop=!!(document.querySelector('[data-testid="hatch-composer-stop-button"]')||document.querySelector('button[aria-label*="Stop" i]')||document.querySelector('button[aria-label*="停止"]'));
  return JSON.stringify({cnt:bs.length,len:lastTxt.length,stop:stop});})()`
const BUILTIN_OPTION_JS = `(function(){
  var bs=[].slice.call(document.querySelectorAll('div[class*="hatch-chat-groupable-bubble"]')).filter(function(b){return /hatch-agent-bubble-bg/.test(b.className||'');});
  if(!bs.length) return '';
  var last=bs[bs.length-1];
  function txt(e){return (e.innerText||e.textContent||'').replace(/\\s+/g,' ').trim();}
  var cands=[].slice.call(last.querySelectorAll('button,a,[role="button"],[role="option"],[role="menuitem"],[tabindex]'));
  var hits=cands.filter(function(e){
    var t=txt(e);
    if(!t||t.length>160) return false;
    if(!e.getClientRects().length) return false;
    if(/MuseGate|不接|没接|待生成清单|拒绝|不要用|不用内置|额度恢复|耗尽|用完/.test(t)) return false;
    return /内置|built[-\\s]?in/i.test(t);
  });
  var best=hits.filter(function(e){return !hits.some(function(o){return o!==e&&e.contains(o);});})[0];
  if(!best) return '';
  if(best.disabled||best.getAttribute('aria-disabled')==='true') return 'disabled';
  var r=best.getBoundingClientRect();
  best.click();
  return JSON.stringify({t:txt(best), x:r.left+r.width/2, y:r.top+r.height/2});
})()`

// ---------------- 文本/状态判定（muse2api 规则） ----------------
const QUOTA_WEEKLY_RE = /video_weekly_budget_exhausted|\b(?:(?:video|media|generation)\s+)?limit\s+for\s+(?:the\s+)?(?:past|last|rolling)\s*7\s*days?\s+(?:(?:is|has\s+been)\s+)?(?:exhausted|reached|exceeded|used\s+up|depleted)\b|\b(?:you(?:['’]ve| have)?|we(?:['’]ve| have)?)\s+(?:already\s+)?(?:reached|exceeded|used up)\s+(?:your |the |our )?(?:weekly|7[- ]day) (?:video|media)(?: generation)? (?:limit|quota)\b|\b(?:weekly|7[- ]day) (?:video|media)(?: generation)? (?:limit|quota)\s+(?:(?:is|has been)\s+)?(?:exhausted|reached|exceeded|used up|depleted)\b|(?:本周|每周|(?:过去|最近|滚动)?\s*7\s*天)(?:的)?(?:视频|媒体)(?:生成)?(?:次数|额度|配额|限额)?(?:已(?:经)?(?:耗尽|用完|用尽|达(?:到)?(?:了)?上限)|耗尽|用尽)|已(?:经)?达(?:到)?(?:了)?(?:本周|每周|滚动\s*7\s*天)(?:的)?(?:视频|媒体)(?:生成)?(?:次数|额度)?(?:上限|限额)/i
const QUOTA_RE = /(?:滚动\s*(?:24\s*小时|7\s*天)[^。！？!?\n]{0,40}(?:已耗尽|耗尽|已用完|用完|用尽|已达(?:到)?[^。！？!?\n]{0,16}上限|达到上限|达上限|上限|已满|不足|限额|耗尽周期|同一额度周期|没法|无法|不能|没能|恢复后)|(?:视频|内置视频|图片|媒体|生成)?(?:通道|额度|配额|限额|积分)[^。！？!?\n]{0,24}(?:已耗尽|已用完|用尽|已达(?:到)?[^。！？!?\n]{0,16}上限|达到上限|达上限|已满|不足|仍在耗尽周期)|(?:等)?额度恢复后[^。！？!?\n]{0,20}(?:生成|交付|重试|处理)|(?:今日|今天|24\s*小时|每日|每天|过去\s*7\s*天|最近\s*7\s*天|近\s*7\s*天|7\s*天|本周|每周|一周)[^。！？!?\n]{0,20}(?:视频|图片|媒体|生成)?(?:额度|配额|次数|限额|limit)[^。！？!?\n]{0,16}(?:耗尽|用完|已达|达到|上限|已满|不足|reached|exhausted|exceeded)|返回了?限额|仍在耗尽周期|仍在同一额度周期|没有重复探额度|不再重复探额度|(?:rolling\s*(?:24[\s-]*h(?:our)?|7[\s-]*days?)|past\s*7\s*days?|last\s*7\s*days?|daily|weekly|24[\s-]*h(?:our)?|7[\s-]*days?)\s*(?:video\s*)?(?:quota|limit|allowance|credits?)\s*(?:is\s*|has\s*been\s*)?(?:exhausted|reached|used\s*up|exceeded|depleted)|(?:quota|allowance|credits?)\s*(?:for\s+(?:the\s+)?(?:past|last|rolling)\s*(?:24[\s-]*h(?:ours?)?|7\s*days?)\s*)?(?:is\s*|has\s*been\s*)?(?:exhausted|exceeded|reached|depleted|used\s*up)|(?:(?:video|media|generation|token)\s+)?limit\s+for\s+(?:the\s+)?(?:past|last|rolling)\s*(?:24[\s-]*h(?:ours?)?|7\s*days?)\s*(?:is\s*|has\s*been\s*)?(?:exhausted|exceeded|reached|depleted|used\s*up)|(?:video|media|generation|token)\s+limit\s*(?:is\s*|has\s*been\s*)?(?:exhausted|exceeded|reached|depleted|used\s*up)|\b(?:video|media|image)_(?:daily|weekly)_budget_exhausted\b|out\s*of\s*(?:credits?|quota)|\btoken limit (?:reached|exceeded)\b)/i
const QUOTA_NOT_RE = /(?:尚未|仍未|没有|未)(?:达|用完|耗尽)|(?:额度|配额)(?:已经?)?恢复(?!后)|(?:额度|配额)(?:还|仍)?(?:剩余?|可用)|\b(?:not|never|haven['’]t|hasn['’]t)\s+(?:yet\s+)?(?:reached|exhausted|exceeded|used up)\b|\b(?:limit|quota)\s+(?:has\s+)?(?:reset|recovered|been restored)\b/i

const PROGRESS_RE = /(?:已|已经|正在|开始|启动|提交|排队|按|按照|根据)[^。！？!?\n]{0,48}(?:生成|制作|渲染|创作)|^(?:收到[，,。]\s*)?(?:视频|影片|短片|图片|图像)?(?:生成|渲染)中(?:[，,。.!！…\s]|$)|(?:生成|渲染|制作)[^。！？!?\n]{0,12}(?:启动|开始|已提交|排队|进行中|执行中)|(?:生成|渲染|制作)(?:完成|好|结束)?(?:后|之后)[^。！？!?\n]{0,30}(?:交付|发给你|发你|核验|返回|提供|发送)|(?:完成后|稍后|随后|稍等|待会)[^。！？!?\n]{0,24}(?:交付|发给你|发你|核验|提供|发送)|(?:成品|文件|视频|图片|媒体|结果)[^。！？!?\n]{0,8}(?:保存|存放|存储|附上|附后|见附件|见下方)|(?:保存|存放|存储)(?:在|至|到)[^。！？!?\n]{0,20}|\b(?:file|video|image|result|output|clip)\b[^.\n]{0,30}\b(?:saved|stored|attached)\b|\b(?:generating|creating|rendering)\b[^.\n]{0,40}\b(?:video|image|clip|picture)\b|\b(?:video|image|clip) (?:generation |rendering )?(?:has started|is underway|is in progress|is being rendered|has been saved)\b|\b(?:start(?:ed|ing)?|began|beginning|currently)\b[^.\n]{0,40}\b(?:generat(?:e|ing|ion)|render(?:ing|ed)?|creat(?:e|ing|ion))\b|\b(?:generation|render|creation)\b[^.\n]{0,30}\b(?:started|begun|underway|in\s+progress|running|queued)\b|\b(?:will|i['’]?ll|we['’]ll)\b[^.\n]{0,40}\b(?:deliver|send|share|verify|provide)\b[^.\n]{0,60}\b(?:once|when|after)\b|\b(?:once|when|after)\b[^.\n]{0,40}\b(?:done|complete|completed|finished|ready)\b[^.\n]{0,40}\b(?:deliver|send|share|verify|provide)\b/i
const PROGRESS_BLOCK_RE = /配额|额度|限额|积分|上限|不支持|不允许|未获授权|拒绝|抱歉|违规|政策|安全|地区|国家|无法|不能|未能|提示词|脚本|清单|计划|定时任务|自动重试|quota|credits?\b|limit\s+reached|not\s+allowed|not\s+supported|\bpolicy\b|refus\w*|scheduled\s+task|this message couldn['’]t be displayed|message formatting couldn['’]t load|\bregion\b|\bcountry\b|\bsorry\b|\bunable\b|\bcannot\b|\bfailed\b|[？?]/i
const NEGATED_RE = /[?？]\s*$|(?:生成|撰写|制作)(?:了)?(?:视频|图片|图像)?(?:提示词|文案|脚本|清单|计划|标题)|\b(?:generating|creating)\s+(?:(?:a|the|your|video|image)\s+){0,3}(?:prompt|script|plan|outline)\b|(?:scheduled\s+task|定时任务|自动重试|this message couldn['’]t be displayed|message formatting couldn['’]t load)|(?:不支持|不允许|未获授权|违规|not allowed|not supported|refused)|(?:未|没(?:有)?|无法|不能|未能)[^。！？!?\n]{0,16}(?:生成|制作|提供|完成|交付)|(?:生成|制作|渲染|处理)[^。！？!?\n]{0,12}(?:失败|未成功)|\b(?:not|never|hasn['’]t|wasn['’]t|isn['’]t)\s+(?:(?:be|been|successfully)\s+){0,3}(?:generated|created|completed|ready)|\b(?:no|without)\s+(?:video|clip|image|picture|animation)\b[^.\n]{0,60}\b(?:generated|created|ready)|\b(?:failed|cannot|can['’]t|could not|couldn['’]t|unable to)\b[^.\n]{0,60}\b(?:generat(?:e|ed|ing)|creat(?:e|ed|ing)|render|provide|video|image)\b|\b(?:video|image|render|upload)\b[^.\n]{0,32}\bfailed\b/i
const SERVICE_BUSY_RE = /(?:\b50[234]\b|过载|超载|繁忙|拥挤|(?:服务|接口|后端|那边)[^。！？!?\n]{0,16}(?:暂时)?(?:不可用|无法使用|无法确认结果|出错|返回(?:了)?(?:服务器)?(?:错误|不可用))|暂时不可用|暂不可用|(?:在)?服务端失败|返回(?:了)?服务器错误|\boverload(?:ed)?\b|\btemporarily unavailable\b|\bservice unavailable\b|\b(?:service|server|backend)\b[^.\n]{0,40}\b(?:unavailable|down|busy|error|failed)\b)/i
const SERVICE_BUSY_EXCLUDE_RE = /国家|地区|country|region|违规|政策|policy|安全|safety|不允许|not allowed|额度|积分|credits?\b|quota|上限|limit reached/i

function mediaQuotaExhausted(text) {
  const clean = cleanText(text).slice(0, 2000)
  if (!clean || /[?？]$/.test(clean) || QUOTA_NOT_RE.test(clean)) return false
  return QUOTA_WEEKLY_RE.test(clean) || QUOTA_RE.test(clean)
}
function mediaServiceBusy(text) {
  const clean = cleanText(text).slice(0, 2000)
  if (!clean || SERVICE_BUSY_EXCLUDE_RE.test(clean)) return false
  return SERVICE_BUSY_RE.test(clean)
}
function mediaProgressPending(text) {
  const clean = cleanText(text).slice(0, 2000)
  if (!clean) return false
  const probe = clean.replace(/按(?:照)?(?:上述|你的|分镜|分段)?(?:脚本|计划)/, "按要求")
  if (PROGRESS_BLOCK_RE.test(probe)) return false
  return PROGRESS_RE.test(probe)
}
function mediaStatusPending(text) {
  if (!text || mediaQuotaExhausted(text) || mediaServiceBusy(text)) return false
  if (NEGATED_RE.test(text)) return false
  return mediaProgressPending(text)
}
function mediaRefusalText(text, expect) {
  if (!text) return ""
  const patterns = expect === "video"
    ? [/^(?:没生成成|视频没生成成功|视频未生成成功|视频生成失败)[^\n]{0,240}(?:国家|地区|country|region)[^\n]{0,160}(?:不支持|不可用|无法|not available|unavailable|not supported)/i, /^(?:could not|couldn't|cannot|can't|unable to)[^\n]{0,120}video[^\n]{0,160}(?:country|region|not available|unavailable|not supported)/i]
    : [/^(?:图片没生成成功|图片未生成成功|图片生成失败|无法生成图片)/i, /^(?:could not|couldn't|cannot|can't|unable to)[^\n]{0,120}image/i]
  const lines = String(text || "").split(/\r?\n/).reverse()
  for (const line of lines) {
    const clean = cleanText(line).slice(0, 240)
    if (clean && patterns.some((re) => re.test(clean))) return clean
  }
  return ""
}

async function attachments(page) {
  try {
    const raw = await page.js(ATT_JS)
    return raw ? JSON.parse(raw) : []
  } catch {
    return []
  }
}
async function agentCount(page) {
  try {
    return Number(await page.js(AGENT_COUNT_JS)) || 0
  } catch {
    return 0
  }
}
async function agentStatus(page, baseCnt) {
  try {
    const raw = await page.js(AGENT_STATUS_JS(baseCnt))
    return raw ? JSON.parse(raw) : {}
  } catch {
    return {}
  }
}
async function scrollBottom(page) {
  try {
    await page.js(SCROLL_BOTTOM_JS)
  } catch {}
}
async function clickSend(page) {
  try {
    return String((await page.js(CLICK_SEND_JS)) ?? "")
  } catch {
    return "error"
  }
}
async function composerUnsent(page) {
  try {
    const raw = await page.js(COMPOSER_UNSENT_JS)
    const info = raw ? JSON.parse(raw) : null
    if (!info) return ""
    const parts = []
    if (Number(info.n) > 0) parts.push(`${Number(info.n)} 个附件`)
    if (Number(info.t) > 0) parts.push(`${Number(info.t)} 字提示词`)
    return parts.join("、")
  } catch {
    return ""
  }
}
async function dialogOpen(page) {
  try {
    return Boolean(await page.js(DIALOG_OPEN_JS))
  } catch {
    return false
  }
}

async function closeViewer(page) {
  let state = "error"
  try {
    state = String((await page.js(CLOSE_VIEWER_BTN_JS)) ?? "")
  } catch {}
  if (state === "none") return
  for (let attempt = 0; attempt < 2; attempt++) {
    if (attempt === 1) {
      try {
        for (const type of ["keyDown", "keyUp"]) {
          await page.send("Input.dispatchKeyEvent", {
            type,
            key: "Escape",
            code: "Escape",
            windowsVirtualKeyCode: 27,
            nativeVirtualKeyCode: 27,
          })
        }
      } catch {}
    }
    const end = Date.now() + 2000
    while (Date.now() < end) {
      if (!(await dialogOpen(page))) return
      await sleep(200)
    }
  }
  await page.js(CLOSE_VIEWER_SYNTH_JS).catch(() => {})
}

async function openVideoViewer(page, posterSrc, timeout = 25_000) {
  let stale = []
  try {
    const raw = await page.js(DIALOG_VIDEO_SRCS_JS)
    stale = raw ? JSON.parse(raw) : []
  } catch {}
  let opened = ""
  try {
    opened = String(await page.js(OPEN_VIDEO_VIEWER_JS(posterSrc)))
  } catch (err) {
    opened = `error: ${err?.name || "Error"}`
  }
  if (opened !== "clicked") return null
  let best = null
  let stable = 0
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) {
    await sleep(500)
    let cur = null
    try {
      const raw = await page.js(VIEWER_VIDEO_JS(stale))
      cur = raw ? JSON.parse(raw) : null
    } catch {}
    if (!cur) continue
    if (best && cur.src === best.src) stable++
    else {
      best = cur
      stable = 0
    }
    if (stable >= 2) break
  }
  if (!best) {
    await closeViewer(page)
    return null
  }
  return best
}

async function fullImageSrc(page, att, timeout = 20_000) {
  const src = String(att.src || "")
  const w = Number(att.w) || 0
  const h = Number(att.h) || 0
  if (!src || !w || Math.max(w, h) >= 1000) return null
  let stale = []
  try {
    const raw = await page.js(PRE_VIEWER_IMGS_JS)
    stale = raw ? JSON.parse(raw) : []
  } catch {}
  let opened = ""
  try {
    opened = String(await page.js(OPEN_IMAGE_VIEWER_JS(src)))
  } catch (err) {
    opened = `error: ${err?.name || "Error"}`
  }
  if (opened !== "clicked") return null
  let best = null
  let stable = 0
  const deadline = Date.now() + timeout
  while (Date.now() < deadline) {
    await sleep(500)
    let cur = null
    try {
      const raw = await page.js(VIEWER_IMG_JS(src, w, stale))
      cur = raw ? JSON.parse(raw) : null
    } catch {}
    if (!cur) continue
    if (best && cur.src === best.src) stable++
    else {
      best = cur
      stable = 0
    }
    if (stable >= 2) break
  }
  return best
}

async function clickBuiltinOption(page) {
  let before = ""
  let raw = ""
  try {
    before = String((await page.js(ACTIVITY_JS)) ?? "")
    raw = String((await page.js(BUILTIN_OPTION_JS)) ?? "")
  } catch {
    return ""
  }
  if (!raw || raw === "disabled") return ""
  let info
  try {
    info = JSON.parse(raw)
  } catch {
    return ""
  }
  const label = String(info.t || "").trim() || "内置通道"
  await sleep(1500)
  let after = before
  try {
    after = String((await page.js(ACTIVITY_JS)) ?? "")
  } catch {}
  if (after === before && info.x != null && info.y != null) {
    try {
      for (const type of ["mousePressed", "mouseReleased"]) {
        await page.send("Input.dispatchMouseEvent", {
          type,
          x: info.x,
          y: info.y,
          button: "left",
          clickCount: 1,
        })
      }
    } catch {}
    await sleep(1000)
  }
  return label
}

async function extractBytes(page, src, expect, retries = 4) {
  let last = "未知"
  for (let i = 0; i < retries; i++) {
    let info = null
    try {
      const raw = await page.js(EXTRACT_JS(src, expect), { awaitPromise: true, timeoutMs: 600_000 })
      info = typeof raw === "string" ? JSON.parse(raw) : raw
    } catch (err) {
      info = { ok: false, err: `解析失败 ${String(err?.message || err).slice(0, 150)}` }
    }
    if (info?.ok) {
      return { bytes: Buffer.from(String(info.b64 || ""), "base64"), mime: String(info.mime || ""), url: String(info.url || "") }
    }
    last = info?.err || "未知"
    await sleep(2000)
  }
  throw new GenerationError(`未能取回生成结果: ${last}`)
}

function pickExt(mime, url) {
  const m = String(mime || "").toLowerCase()
  const u = String(url || "").toLowerCase()
  const pairs = [
    ["mp4", ".mp4"],
    ["webm", ".webm"],
    ["quicktime", ".mov"],
    ["mov", ".mov"],
    ["png", ".png"],
    ["jpeg", ".jpg"],
    ["jpg", ".jpg"],
    ["webp", ".webp"],
    ["gif", ".gif"],
  ]
  for (const [key, ext] of pairs) {
    if (m.includes(key) || u.includes(ext)) return ext
  }
  return ""
}

async function finishImage(page, att, onProgress) {
  const thumb = String(att.src || "")
  let chosen = { src: thumb, w: Number(att.w) || 0, h: Number(att.h) || 0 }
  if (thumb && chosen.w && Math.max(chosen.w, chosen.h) < 1000) {
    let full = null
    try {
      full = await fullImageSrc(page, att)
    } catch {}
    try {
      if (full?.src) {
        const got = await extractBytes(page, full.src, "image")
        const ext = pickExt(got.mime, full.src)
        if (/^video\//i.test(got.mime || "") || [".mp4", ".webm", ".mov"].includes(ext)) {
          // 查看器里取到的不是图片：退回缩略图再校验
        } else {
          onProgress?.(80)
          return { bytes: got.bytes, mime: got.mime || "image/png", ext: ext || ".png" }
        }
      }
    } catch {
      // fall back to the thumbnail below
    } finally {
      await closeViewer(page).catch(() => {})
    }
  }
  const got = await extractBytes(page, thumb, "image")
  const ext = pickExt(got.mime, thumb)
  if (ext === ".mp4" || ext === ".webm" || ext === ".mov") {
    throw new GenerationError(`期望生成图片，但提取成品类型为视频 (${ext})`)
  }
  onProgress?.(80)
  return { bytes: got.bytes, mime: got.mime || "image/png", ext: ext || ".png" }
}

async function finishVideo(page, att) {
  const src = String(att.vSrc || (/(mp4|webm|mov)/i.test(String(att.src || "")) ? att.src : ""))
  try {
    const got = await extractBytes(page, src, "video")
    const ext = pickExt(got.mime, src)
    if (!ext || ![".mp4", ".webm", ".mov"].includes(ext)) {
      throw new GenerationError(`期望生成视频，但提取成品类型为图片 (${ext || "unknown"})，拒绝以图片冒充视频交付`)
    }
    return { bytes: got.bytes, mime: got.mime || "video/mp4", ext }
  } finally {
    if (att.viewer) await closeViewer(page).catch(() => {})
  }
}

function mediaCardCount(atts, expect) {
  let count = 0
  for (const a of atts) {
    const tid = String(a.tid || "").toLowerCase()
    if (tid.includes("presentation-file") || tid.endsWith("-file")) continue
    const src = String(a.src || "")
    const hasVideo = Boolean(a.hasVideo)
    if (expect === "video") {
      const isMatch = hasVideo || Boolean(a.vSrc) || /\.(mp4|webm|mov)(?:$|\?)/i.test(src) || Boolean(a.videoWrapper)
      if (isMatch || tid.includes("video")) count++
    } else {
      const isMatch = Boolean(src) && !tid.includes("video") && !a.videoWrapper && !hasVideo && !/\.(mp4|webm|mov)(?:$|\?)/i.test(src)
      if (isMatch || tid.includes("image")) count++
    }
  }
  return count
}

export async function generateMedia(muse, account, prompt, expect = "image", { timeoutMs = 240_000, onProgress = () => {}, signal } = {}) {
  const release = await muse.acquireLock(account.id)
  muse.activeChats++
  let a = null
  let page = null
  try {
    if (signal?.aborted) throw new GenerationError("已取消")
    const t0 = Date.now()
    await muse.home(account)
    a = muse.accounts.get(account.id)
    page = a?.home?.page
    if (!page || page.closed) throw new GenerationError("浏览器页面连接已断开")
    await page.send("Page.bringToFront").catch(() => {})
    await muse.thread(a, page, null, false, "")
    await scrollBottom(page)
    await page.js(CLEAR_ATTACHMENTS_JS).catch(() => {})
    const attsBefore = await attachments(page)
    const baselineSources = new Set()
    for (const item of attsBefore) {
      for (const key of ["src", "vSrc", "iSrc"]) if (item[key]) baselineSources.add(item[key])
    }
    const baseAttCnt = mediaCardCount(attsBefore, expect)
    const baseAgentCnt = await agentCount(page)
    onProgress(15)
    const sent = await muse.send(page, prompt)
    if (sent === "not-sent") throw new GenerationError("消息没有发出去（输入框还在，发送按钮没有响应）")
    onProgress(20)
    const sentAt = Date.now()
    const deadline = sentAt + timeoutMs
    let stableSrc = ""
    let stableN = 0
    let progressSent = 20
    let resent = false
    let previousState = ""
    let lastActivity = Date.now()
    let seenStop = false
    let refusalLast = ""
    let refusalStable = 0
    let quotaLast = ""
    let quotaStable = 0
    let lastTxt = ""
    let txtStable = 0
    let claimTxt = ""
    let claimSince = 0
    let viewerRetryAt = 0
    let optionTxt = ""
    let optionStable = 0
    let optionRetryAt = 0
    let optionClicks = 0

    const bump = (value) => {
      if (value > progressSent) {
        progressSent = value
        onProgress(value)
      }
    }

    while (Date.now() < deadline) {
      if (signal?.aborted) {
        await page.js(STOP_JS).catch(() => {})
        throw new GenerationError("客户端已断开连接，终止生成任务")
      }
      await sleep(600)
      await scrollBottom(page)
      const atts = await attachments(page)
      const matching = []
      let pendingCard = false
      let mediaAttCnt = 0
      for (const att of atts) {
        const tid = String(att.tid || "").toLowerCase()
        if (tid.includes("presentation-file") || tid.endsWith("-file")) continue
        const src = String(att.src || "")
        const vSrc = String(att.vSrc || "")
        const hasVideo = Boolean(att.hasVideo)
        const isVideoExt = /\.(mp4|webm|mov)(?:$|\?)/i.test(src)
        if (expect === "video") {
          if ((tid.includes("video") || att.videoWrapper) && ((src && !baselineSources.has(src)) || (!src && atts.length > baseAttCnt))) {
            pendingCard = true
          }
          const isMatch = hasVideo || Boolean(vSrc) || isVideoExt || Boolean(att.videoWrapper)
          if (isMatch) matching.push(att)
          if (isMatch || tid.includes("video")) mediaAttCnt++
        } else {
          const isMatch = Boolean(src) && !tid.includes("video") && !att.videoWrapper && !hasVideo && !isVideoExt
          if (isMatch) matching.push(att)
          if (isMatch || tid.includes("image")) mediaAttCnt++
        }
      }
      const unseen = matching.filter((att) => {
        const key = expect === "video" ? att.vSrc || att.src || "" : att.src || ""
        return key && !baselineSources.has(key)
      })
      const att = unseen.length ? unseen[unseen.length - 1] : matching.length ? matching[matching.length - 1] : null
      if (att) {
        const src = String(att.src || "")
        const vSrc = String(att.vSrc || "")
        const w = Number(att.w) || 0
        const h = Number(att.h) || 0
        if (expect === "video") {
          const ext = /\.(mp4|webm|mov)(?:$|\?)/i.test(src)
          const checkSrc = vSrc || (ext ? src : "")
          if (checkSrc && !baselineSources.has(checkSrc)) {
            if (w > 0 && h > 0) return await finishVideo(page, att)
            if (checkSrc === stableSrc) stableN++
            else {
              stableSrc = checkSrc
              stableN = 0
            }
            if (stableN >= 1) return await finishVideo(page, att)
          } else if (!checkSrc && att.videoWrapper && src && !baselineSources.has(src) && Date.now() >= viewerRetryAt) {
            const resolved = await openVideoViewer(page, src)
            viewerRetryAt = Date.now() + 20_000
            if (resolved?.src && !baselineSources.has(resolved.src)) {
              return await finishVideo(page, { ...att, vSrc: resolved.src, w: resolved.w, h: resolved.h, viewer: true })
            }
          }
        } else if (src && !baselineSources.has(src)) {
          if (w > 0 && h > 0) return await finishImage(page, att, onProgress)
          if (src === stableSrc) stableN++
          else {
            stableSrc = src
            stableN = 0
          }
          if (stableN >= 1) return await finishImage(page, att, onProgress)
        }
      }

      const st = await agentStatus(page, baseAgentCnt)
      const elapsed = (Date.now() - sentAt) / 1000
      const cnt = Number(st.cnt) || 0
      const curTxt = String(st.txt || "").trim()
      const hasStop = Boolean(st.stop)
      const tail = String(st.tail || "")
      const path = String(st.path || "")
      seenStop = seenStop || hasStop
      const stateKey = [cnt, curTxt, atts.length, hasStop, path].join("|")
      if (stateKey !== previousState) {
        previousState = stateKey
        lastActivity = Date.now()
      }
      bump(seenStop ? 25 : 20)
      if (cnt > baseAgentCnt) bump(40)

      if (elapsed > 25 && cnt <= baseAgentCnt) {
        const unsent = await composerUnsent(page)
        if (unsent) {
          if (!resent) {
            resent = true
            await clickSend(page)
          } else if (elapsed > 60) {
            throw new GenerationError(`提示词没有发出去（${unsent} 仍在输入框里），终止等待并重试`)
          }
        }
      }
      if (elapsed > 30 && cnt <= baseAgentCnt && /Still sending|Delivery not confirmed|正在发送|未确认送达/i.test(tail)) {
        throw new GenerationError("提示词未成功送达后端（Still sending / Delivery not confirmed），终止等待并重试")
      }

      if (expect === "video" && optionClicks < 3 && cnt > baseAgentCnt && curTxt && !hasStop && !pendingCard && mediaAttCnt <= baseAttCnt && !mediaQuotaExhausted(curTxt)) {
        if (curTxt === optionTxt) optionStable++
        else {
          optionTxt = curTxt
          optionStable = 0
        }
        if (optionStable >= 3 && Date.now() >= optionRetryAt) {
          optionRetryAt = Date.now() + 3000
          const clicked = await clickBuiltinOption(page)
          if (clicked) {
            optionClicks++
            optionTxt = ""
            optionStable = 0
            lastTxt = ""
            txtStable = 0
            claimTxt = ""
            claimSince = 0
            refusalLast = ""
            refusalStable = 0
          }
        }
      } else {
        optionTxt = ""
        optionStable = 0
      }

      const refusalSource = cnt > baseAgentCnt ? curTxt : seenStop && !hasStop && elapsed > 20 ? tail : ""
      const refusal = mediaRefusalText(refusalSource, expect)
      if (refusal && !hasStop && (cnt > baseAgentCnt || mediaAttCnt <= baseAttCnt)) {
        if (refusal === refusalLast) refusalStable++
        else {
          refusalLast = refusal
          refusalStable = 0
        }
        if (refusalStable >= 4 && elapsed > 8) {
          if (mediaQuotaExhausted(refusalSource || refusal)) {
            throw new QuotaError(`账号视频/媒体额度已耗尽: ${cleanText(refusalSource || refusal).slice(0, 240)}`)
          }
          throw new GenerationError(`模型未生成媒体，仅返回文本: ${refusal}`)
        }
      } else {
        refusalLast = ""
        refusalStable = 0
      }

      if (cnt > baseAgentCnt && curTxt && !hasStop) {
        if (mediaQuotaExhausted(curTxt)) {
          if (curTxt === quotaLast) quotaStable++
          else {
            quotaLast = curTxt
            quotaStable = 0
          }
          if (quotaStable >= 3 && elapsed > 5) {
            const clean = cleanText(curTxt).slice(0, 240)
            if (QUOTA_WEEKLY_RE.test(curTxt)) throw new QuotaError(`视频周额度已耗尽（恢复时间未知）: ${clean}`)
            throw new QuotaError(`账号视频/媒体额度已耗尽: ${clean}`)
          }
        } else {
          quotaLast = ""
          quotaStable = 0
        }
        const isMediaReport =
          mediaStatusPending(curTxt) ||
          (pendingCard && !mediaServiceBusy(curTxt) && !/失败|无法|不能|不支持|未能|failed|unable|cannot/i.test(curTxt))
        if (isMediaReport) {
          txtStable = 0
          claimTxt = ""
          claimSince = 0
        } else {
          if (curTxt === lastTxt) txtStable++
          else {
            lastTxt = curTxt
            txtStable = 0
          }
          if (txtStable >= 15 && elapsed > 8) {
            const clean = cleanText(curTxt).slice(0, 240)
            if (mediaQuotaExhausted(curTxt)) {
              if (QUOTA_WEEKLY_RE.test(curTxt)) throw new QuotaError(`视频周额度已耗尽（恢复时间未知）: ${clean}`)
              throw new QuotaError(`账号视频/媒体额度已耗尽: ${clean}`)
            }
            if (mediaServiceBusy(curTxt)) {
              throw new GenerationError(`Muse 媒体服务暂时不可用（上游过载/503），本次未生成媒体: ${clean}`)
            }
            throw new GenerationError(`模型未生成媒体，仅返回文本: ${clean}`)
          }
        }
      } else {
        txtStable = 0
        quotaLast = ""
        quotaStable = 0
        claimTxt = ""
        claimSince = 0
      }

      if (
        expect === "video" &&
        seenStop &&
        !hasStop &&
        path.replace(/\/+$/, "").endsWith("/thread/new") &&
        cnt <= baseAgentCnt &&
        mediaAttCnt <= baseAttCnt &&
        elapsed >= 180 &&
        Date.now() - lastActivity >= 90_000
      ) {
        throw new GenerationError("Muse 未建立视频任务线程，页面在提交结束后持续无响应（已提前停止等待）")
      }
    }
    throw new GenerationError("等待生成超时，未出现新的生成结果")
  } catch (err) {
    if (err instanceof AuthError || err instanceof QuotaError || err instanceof GenerationError) throw err
    throw new GenerationError(err?.message || String(err))
  } finally {
    muse.activeChats--
    if (a) await muse._closeHome(a).catch(() => {})
    release()
  }
}

export { mediaQuotaExhausted }
