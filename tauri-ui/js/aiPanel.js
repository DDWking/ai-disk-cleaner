import { REAL_BUCKETS } from './flow.js';

const buckets = Object.fromEntries(REAL_BUCKETS.map(b => [b.id, b.label]));
const phases = { preparing: '正在准备', running: '正在核对', refining: '正在补证', pausing: '正在暂停', paused: '已暂停',
  incomplete: '未完成', saving: '正在保存建议', saveFailed: '本机保存失败', cancelling: '正在取消' };
const verdicts = { suggested: '建议整理', review: '待核对', protected: '已保护' };
const sources = { ai: '实时 AI', local: '本地识别', cache: '缓存命中' };
const clues = { name: '目录名', context: '环境', dirs: '子目录', markers: '标记', mix: '本层类型', types: '采样类型', below: '子层特征' };
export const questions = { why: '为什么这样判断', impact: '处理后会怎样' };
export const emptyPlan = () => ({ items: [], bytes: 0, kept: [], covered: [], blocked: [] });
export function capacity(bytes) {
  const unit = Math.min(4, Math.floor(Math.log2(bytes || 1) / 10));
  return `${+(bytes / (1024 ** unit)).toFixed(1)} ${['B','KB','MB','GB','TB'][unit]}`;
}
const risk = { protected: 0, review: 1, suggested: 2 };
const pageSize = 5;
const date = v => new Date(v.publishedAt * 1000).toLocaleString('zh-CN', { hour12: false });
const gapCount = r => r.failed + r.notStarted + r.checking;
export function sortCards(d) {
  d.cards.sort((a, b) => (d.sort === 'risk' && risk[a.verdict] - risk[b.verdict]) || b.bytes - a.bytes);
}

// Never parse model text, local paths or IPC errors as markup.
function node(tag, text, cls) {
  const n = document.createElement(tag);
  if (text != null) n.textContent = text;
  if (cls) n.className = cls;
  return n;
}
function button(label, action, value = '', cls = '', disabled = false) {
  const b = node('button', label, cls);
  b.type = 'button';
  b.dataset.action = action;
  b.dataset.value = value;
  b.disabled = disabled;
  return b;
}
function line(parent, text, cls) { parent.append(node('p', text, cls)); }
function versions(body, s) {
  const old = s.versions.filter(v => v.publicationId !== s.receipt?.publicationId);
  if (!old.length) return;
  const list = node('details');
  list.dataset.detail = 'versions';
  list.append(node('summary', `其他已发布版本 · ${old.length}`));
  for (const v of old) list.append(button(`${date(v)} · ${v.scopeTotal} 项`, 'version', s.versions.indexOf(v)));
  body.append(list);
}
function recovery(body, foot, r) {
  line(body, `已保存 ${r.checked} 项 · 缺口 ${gapCount(r)} 项`, 'ai-strong');
  line(body, `未开始 ${r.notStarted} · 待补证 ${r.checking} · 失败 ${r.failed}`);
  if (r.refresh) line(body, '续跑将跳过已有响应缓存。');
  if (r.notStarted || r.checking || !r.failed) foot.append(button(gapCount(r) ? '继续核对' : '继续保存', 'prepare', 'resume', 'ai-primary'));
  if (r.failed) foot.append(button(`重试 ${r.failed} 项`, 'prepare', 'retryFailed'));
  body.append(button('清除全部断点', 'ask', 'clear', 'ai-link'));
}
// 仅服务于断点续跑（resume / retryFailed）的二级核对；首次分析已改由画布冒泡气泡确认。
function confirmRecovery(body, foot, s) {
  const p = s.preview, g = p.scanGaps;
  const empty = !p.scope.total;
  const blocked = g.needsIndex || g.truncated || !p.evidenceReady;
  if (blocked || empty || !p.ticket || !p.recovery) {
    line(body, blocked ? '扫描索引不完整，请重新扫描后再试。' : empty ? '没有符合条件的目录，无需发送请求。' : '当前断点无法核对，请重新扫描。');
    foot.append(button('返回概览', 'close'));
    return;
  }
  const r = p.recovery;
  line(body, `${p.provider} · ${p.model}`, 'ai-strong');
  line(body, REAL_BUCKETS.map(b => `${b.label} ${p.scope.byBucket[b.id]}`).join(' · '));
  line(body, `已保存 ${r.checked} 项 · 本次仅${s.mode === 'resume' ? `继续 ${r.notStarted + r.checking} 项` : `重试失败 ${r.failed} 项`}`);
  const label = s.mode === 'retryFailed' ? '只重试失败项' : '确认续跑';
  line(body, '确认后可能多次请求计费，取消不发送请求。', 'ai-cost');
  foot.append(button('取消', 'close', '', '', s.launching), button(s.launching ? '启动中…' : label, 'launch', '', 'ai-primary', s.launching));
}
function renderProgressBar(bar, s, pausable, autoRetryActive) {
  const j = s?.job;
  const show = Boolean(
    s?.view === 'progress' &&
    !s.question &&
    j &&
    j.progress &&
    (pausable || j.phase === 'pausing' || (j.phase === 'incomplete' && autoRetryActive)),
  );
  if (!show) {
    if (bar.childElementCount || bar.dataset.barMode) {
      bar.replaceChildren();
      delete bar.dataset.barMode;
    }
    return;
  }
  const locked = Boolean(j.command) || j.phase === 'pausing';
  const statusText = j.phase === 'pausing' ? '暂停中' : '分析中';
  const expanded = Boolean(s.detailsOpen);
  if (bar.dataset.barMode === 'running') {
    const statusEl = bar.querySelector('.scan-stop-status');
    const detailBtn = bar.querySelector('button[data-action="details"]');
    const pauseBtn = bar.querySelector('button[data-action="pause"]');
    if (statusEl && detailBtn && pauseBtn) {
      if (statusEl.textContent !== statusText) statusEl.textContent = statusText;
      detailBtn.setAttribute('aria-expanded', String(expanded));
      pauseBtn.disabled = locked;
      return;
    }
  }
  bar.replaceChildren();
  bar.dataset.barMode = 'running';
  const dot = node('span', '', 'scan-stop-dot');
  dot.setAttribute('aria-hidden', 'true');
  const status = node('span', statusText, 'scan-stop-status');
  const detailBtn = button('详情', 'details', '', 'ai-bar-detail-btn', false);
  detailBtn.setAttribute('aria-expanded', String(expanded));
  const pauseBtn = button('', 'pause', '', 'scan-stop-btn', locked);
  const pauseIcon = node('span', '', 'ai-pause-icon');
  pauseIcon.setAttribute('aria-hidden', 'true');
  pauseBtn.append(pauseIcon, node('span', '暂停'));
  bar.append(dot, status, detailBtn, pauseBtn);
}
function progressDetails(body, foot, j, autoRetry) {
  const p = j.progress;
  if (j.syncError) {
    line(body, j.syncError, 'ai-cost');
    foot.append(button('同步进度', 'sync'));
  }
  if (!p) {
    line(body, '正在等待首批分析进度…', 'ai-muted');
  } else {
    const usage = p.reportedRequests ? `${p.totalTokens} token${p.reportedRequests < p.requests ? '（部分上报）' : ''}` : 'token 未上报';
    if (p.total) {
      line(body, `已核对 ${p.checked}/${p.total} 项 · 其中缓存 ${p.cached}`, 'ai-strong');
      line(body, `失败 ${p.failed} · 未开始 ${p.notStarted} · 核对中 ${p.checking}`);
    }
    line(body, `${p.requests} 次请求 · ${usage}`, 'ai-muted');
    if (autoRetry?.state === 'retrying' || autoRetry?.state === 'scheduled') {
      const round = Math.min(autoRetry.maxRounds || 2, Math.max(1, autoRetry.roundsUsed || 1));
      line(body, `正在自动补齐失败项（第 ${round} / ${autoRetry.maxRounds || 2} 轮）…`, 'ai-muted');
    } else if (autoRetry?.state === 'abandoning') {
      line(body, '剩余失败项已跳过并标为依据不足，正在发布建议…', 'ai-muted');
    }
    if (p.storageWarning) line(body, `本轮不能跨重启续跑 · ${p.storageWarning}`, 'ai-cost');
    else if (p.saved != null) line(body, `已保存 ${p.saved} 项 · 未发布`, 'ai-muted');
    if (p.error) line(body, p.error, 'ai-cost');
    if (p.gaps?.length) {
      const details = node('details', null, 'ai-gap-details');
      details.dataset.detail = 'gaps';
      details.open = true;
      details.append(node('summary', `查看失败原因 · ${p.gaps.length}`));
      const list = node('div', null, 'ai-gap-list');
      for (const g of p.gaps) line(list, `${g.displayName} · ${g.reason}`);
      details.append(list);
      body.append(details);
    }
  }
  const locked = !!j.command;
  if (j.phase !== 'cancelling') foot.append(button('取消本轮', 'ask', 'cancel', 'ai-link', locked));
}
function choice(plan, id) {
  if (plan.kept.includes(id)) return '已保留';
  if (plan.items.some(v => v.objectId === id)) return '已纳入';
  if (plan.covered.includes(id)) return '已含于上级';
  if (plan.blocked.includes(id)) return '子项已保留';
  return '';
}
function decisions(body, s, item, state) {
  const actions = node('div', '', 'ai-decisions');
  const selected = state === '已纳入', kept = state === '已保留';
  const allowed = item.allowedActions.includes('add') && !['protected','insufficient'].includes(item.verdict);
  actions.append(button(selected ? '撤回' : '纳入', selected ? 'remove' : 'add', item.objectId, 'ai-primary',
    !!s.editing || (!selected && (!allowed || !!state))));
  if (item.allowedActions.includes('keep')) actions.append(button(kept ? '取消保留' : '保留', kept ? 'unkeep' : 'keep', item.objectId, '', !!s.editing));
  if (state) actions.append(node('small', state, kept ? 'ai-shield' : 'ai-strong'));
  body.append(actions);
  if (item.verdict === 'protected') line(body, '此项或其子项受保护，不能纳入。', 'ai-shield');
  else if (!item.allowedActions.includes('keep')) line(body, '历史版本 · 仅供查看', 'ai-muted');
  else if (state === '子项已保留') line(body, '含已保留的子项，不能纳入整个目录。', 'ai-muted');
}
function followUp(body, d, item) {
  const area = node('section', '', 'ai-qa');
  const q = d.followUp;
  const chips = node('div', '', 'ai-chips');
  for (const [id, label] of Object.entries(questions)) {
    const chip = button(label, 'explain', id);
    chip.setAttribute('aria-expanded', String(q?.id === id));
    chips.append(chip);
  }
  area.append(chips);
  if (q) {
    line(area, q.id === 'why' ? item.reason : item.impact);
    line(area, '来自本次分析', 'ai-muted');
    const response = node('div', '', 'ai-answer');
    response.setAttribute('role', 'status');
    if (q.pending) line(response, '灵核正在思考…', 'ai-strong');
    else if (q.answer) {
      line(response, '模型补充 · 仅供核对', 'ai-strong');
      line(response, q.answer);
    } else {
      if (q.error) line(response, q.error, 'ai-cost');
      response.append(button(q.error ? '重试询问' : '进一步询问模型', 'follow', q.id, 'ai-link'), node('small', '仅发本卡线索，可能计费'));
    }
    area.append(response);
  }
  body.append(area);
}
function planPanel(body, foot, s) {
  const { items, bytes } = s.plan;
  line(body, `已纳入清单 ${items.length} 项 · ${bytes.toLocaleString()} 字节`, 'ai-strong');
  line(body, '待核对 · 父子目录只计最外层', 'ai-muted');
  if (!items.length) line(body, '清单为空，可从对象卡手动纳入。');
  for (const item of items) {
    const row = node('section', '', 'ai-plan-row');
    const text = node('div');
    line(text, item.displayName, 'ai-name');
    line(text, `${buckets[item.bucket]} · ${item.bytes.toLocaleString()} 字节`, 'ai-muted');
    row.append(text, button('移出', 'remove', item.objectId, '', !!s.editing));
    body.append(row);
  }
  foot.append(button(s.drill ? '返回对象' : '返回概览', 'close'));
}
function cards(body, foot, s) {
  const d = s.drill;
  const i = d.index, n = d.cards.length;
  if (d.error || d.loading || !n) {
    line(body, d.error || (d.loading ? '正在核对本机版本…' : '此范围没有可用建议。'));
    if (!d.error && d.bucket !== 'all') foot.append(button('查看全部', 'all'));
    return;
  }
  const item = d.cards[i];
  line(body, item.displayName, 'ai-name');
  const state = choice(s.plan, item.objectId);
  line(body, `${buckets[item.bucket]} · ${item.bytes.toLocaleString()} 字节 · ${verdicts[item.verdict]}`, 'ai-strong');
  line(body, `来源：${sources[item.source] || '未标注'}${item.refined ? ' · 补证' : ''}${item.localOverride ? ' · 本地规则收紧判定' : ''}`, 'ai-muted');
  body.append(button(d.expanded ? '收起位置' : '展开真实位置', 'path', '', 'ai-link'));
  if (d.expanded) line(body, item.displayPath, 'ai-path');
  decisions(body, s, item, state);
  for (const [label, value] of [['用途', item.purpose], ['依据', item.reason], ['影响', item.impact]]) {
    const row = node('p');
    row.append(node('b', `${label}  `), document.createTextNode(value));
    body.append(row);
  }
  if (item.evidenceRefs?.length) line(body, `模型引用：${item.evidenceRefs.map(k => clues[k] || k).join('、')}`, 'ai-muted');
  const facts = node('details');
  facts.dataset.detail = 'facts';
  facts.append(node('summary', `本机证据线索 · ${item.facts.length}`));
  for (const fact of item.facts) line(facts, fact);
  body.append(facts);
  followUp(body, d, item);
  const list = node('div', '', 'ai-list');
  const start = Math.floor(i / pageSize) * pageSize;
  list.append(button('按风险', 'sort', 'risk', '', d.sort === 'risk'), button('按体积', 'sort', 'size', '', d.sort === 'size'));
  d.cards.slice(start, start + pageSize).forEach((v, k) => {
    const row = button('', 'select', start + k, 'ai-row');
    const status = choice(s.plan, v.objectId);
    row.append(node('span', v.displayName), node('small', `${status || verdicts[v.verdict]} · ${v.bytes.toLocaleString()} B`, status === '已保留' ? 'ai-shield' : ''));
    row.setAttribute('aria-current', String(start + k === i));
    list.append(row);
  });
  if (n > pageSize) list.append(button('上一页', 'select', start - pageSize, '', !start),
    node('small', ` ${1 + start / pageSize} / ${Math.ceil(n / pageSize)} `), button('下一页', 'select', start + pageSize, '', start + pageSize >= n));
  body.append(list);
  foot.append(button('上一项', 'select', i - 1, '', !i), node('small', `${i + 1}/${n}`), button('下一项', 'select', i + 1, '', i + 1 === n));
  if (d.bucket !== 'all') foot.append(button('全部', 'all', '', 'ai-link'));
}
export function renderAnalysis(panel, bar, s, pausable, options = null) {
  const showPanel = options?.showPanel !== undefined ? Boolean(options.showPanel) : true;
  const autoRetryActive = Boolean(options?.autoRetryActive);
  renderProgressBar(bar, s, pausable, autoRetryActive);
  if (!s.view || !showPanel) {
    panel.replaceChildren();
    delete panel.dataset.view;
    delete panel.dataset.mode;
    return;
  }
  const activeInPanel = panel.contains(document.activeElement) ? document.activeElement?.dataset : null;
  const previous = panel.querySelector('article');
  const renderMode = s.question ? `question:${s.question}` : s.view === 'progress' ? 'progress-details' : s.view;
  const same = panel.dataset.view === s.view && panel.dataset.mode === renderMode;
  const scroll = same && previous ? previous.scrollTop : 0;
  const gapScroll = same && previous ? (previous.querySelector('.ai-gap-list')?.scrollTop || 0) : 0;
  const detailStates = same
    ? new Map([...(previous?.querySelectorAll('details') || [])].map((d, idx) => [d.dataset.detail || `idx:${idx}`, Boolean(d.open)]))
    : null;
  panel.replaceChildren();
  panel.dataset.view = s.view;
  panel.dataset.mode = renderMode;
  const head = node('header'), body = node('article'), foot = node('footer');
  body.tabIndex = 0;
  const p = s.preview, r = p?.recovery;
  let label;
  if (s.question) {
    const clear = s.question === 'clear';
    label = clear ? '清除本机全部断点？' : '丢弃本轮草稿？';
    line(body, clear ? '全部磁盘的未发布进度将无法恢复。已发布版本保留。' : '取消后无法续跑本轮，已收到的合格响应仍可缓存。');
    foot.append(button('返回', 'close'), button(clear ? '确认清除' : '确认取消', s.question));
  } else if (s.view === 'loading') {
    label = '正在核对范围…';
  } else if (s.view === 'confirm') {
    label = p.scanGaps.needsIndex ? '需要完整扫描' : `核对续跑范围 · ${p.scope.total} 个目录`;
    confirmRecovery(body, foot, s);
  } else if (s.view === 'progress') {
    label = `分析详情 · ${phases[s.job.phase] || '分析中'}`;
    progressDetails(body, foot, s.job, s.autoRetry);
  } else if (s.view === 'cards') {
    label = buckets[s.drill.bucket] || '全部对象';
    cards(body, foot, s);
  } else if (s.view === 'plan') {
    label = '核对清单';
    planPanel(body, foot, s);
  } else {
    if (s.view === 'recovery') label = '发现未发布的分析';
    if (s.receipt) {
      label = '已发布 · 空间建议';
      const v = s.receipt, a = v.summary;
      line(body, `${date(v)} · ${v.scopeTotal} 个目录`, 'ai-muted');
      line(body, `建议整理 ${a.suggested} · 待核对 ${a.review} · 已保护 ${a.protected}`, 'ai-strong');
      line(body, `依据不足 ${a.insufficient} · 已选 ${s.plan.items.length}`);
      if (s.plan.items.length) body.append(button(`核对清单 · ${capacity(s.plan.bytes)}`, 'plan', '', 'ai-link'));
      if (a.suggested + a.review + a.protected) foot.append(button('查看全部', 'all', '', 'ai-primary'));
      else line(body, '没有可用建议，依据不足的目录保留待看。');
    }
    if (r) {
      recovery(body, foot, r);
    }
    versions(body, s);
  }
  const title = node('h2', label);
  title.id = 'ai-result-title';
  title.setAttribute('aria-live', 'polite');
  const attached = s.view === 'plan' || (s.view === 'cards' && !!s.drill.cards[s.drill.index] && !s.drill.loading);
  head.classList.toggle('ai-attached', attached);
  const caption = node('div');
  caption.append(title);
  if (attached) caption.append(button(`清单 · ${s.plan.items.length} 项 · ${capacity(s.plan.bytes)}`, 'plan', '', 'ai-link'));
  head.append(caption);
  if (s.view === 'progress' && s.detailsOpen && !s.question) {
    const closeBtn = button('×', 'details', '', 'ai-close');
    closeBtn.setAttribute('aria-label', '关闭详情');
    head.append(closeBtn);
  } else if (s.view !== 'progress' && !s.launching && !s.question) {
    const close = button('×', 'close', '', 'ai-close');
    close.setAttribute('aria-label', '关闭');
    head.append(close);
  }
  panel.append(head, body, foot);
  if (detailStates && detailStates.size && (panel.dataset.index === String(s.drill?.index) || !s.drill)) {
    body.querySelectorAll('details').forEach((d, idx) => {
      const key = d.dataset.detail || `idx:${idx}`;
      if (detailStates.has(key)) d.open = detailStates.get(key);
    });
  }
  if (same && (panel.dataset.index === String(s.drill?.index) || !s.drill)) {
    body.scrollTop = scroll;
    const gapList = body.querySelector('.ai-gap-list');
    if (gapList) gapList.scrollTop = gapScroll;
  }
  panel.dataset.index = s.drill?.index;
  if (activeInPanel?.action) {
    const next = [...panel.querySelectorAll('button')]
      .find(b => b.dataset.action === activeInPanel.action && b.dataset.value === activeInPanel.value && !b.disabled);
    next?.focus({ preventScroll: true });
  }
}
