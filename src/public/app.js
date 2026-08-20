const TOKEN = new URLSearchParams(location.search).get('t') || '';
const api = (p, o) => fetch(p + (p.includes('?') ? '&' : '?') + 't=' + encodeURIComponent(TOKEN), o);

const S = {
  targets: [], byId: new Map(), tiers: {}, groups: {}, baseline: null,
  scans: new Map(), selected: null, drill: null, view: 'map',
  sort: { key: 'bytes', dir: -1 }, checked: new Set(), done: false, disk: null,
};

/* ------------------------------------------------------------- utilities --- */
const $ = (id) => document.getElementById(id);

function fmt(b) {
  if (b == null) return '—';
  if (b < 1000) return b + ' B';
  const u = ['KB', 'MB', 'GB', 'TB'];
  let i = -1, n = b;
  while (n >= 1000 && i < u.length - 1) { n /= 1000; i++; }
  return (n >= 100 || i < 2 ? n.toFixed(n >= 100 ? 0 : 1) : n.toFixed(1)) + ' ' + u[i];
}

// Minimal, deliberately non-recursive markup: the catalog uses **bold** only.
function rich(s) {
  return String(s)
    .replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' }[c]))
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/\*([^*]+)\*/g, '<em>$1</em>')
    .replace(/`([^`]+)`/g, '<code>$1</code>');
}
const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }[c]));

let toastTimer;
function toast(msg) {
  const t = $('toast');
  t.textContent = msg;
  t.classList.add('on');
  clearTimeout(toastTimer);
  toastTimer = setTimeout(() => t.classList.remove('on'), 2200);
}

const scanOf = (id) => S.scans.get(id) || { bytes: 0, children: [], readable: true };
const rowsWithData = () => S.targets.map((t) => ({ t, s: scanOf(t.id) }));

/* ---------------------------------------------------------------- totals --- */
function totals() {
  let safe = 0, caution = 0, never = 0;
  for (const { t, s } of rowsWithData()) {
    if (t.tier === 'SAFE') safe += s.bytes;
    else if (t.tier === 'CAUTION') caution += s.bytes;
    else never += s.bytes;
  }
  return { safe, caution, never, total: safe + caution + never };
}

function renderGauge() {
  const { safe, caution, never, total } = totals();
  const base = S.baseline ? (S.baseline.lowBytes + S.baseline.highBytes) / 2 : 0;
  const reclaim = safe + caution;

  $('g-reclaim').textContent = fmt(reclaim);
  $('g-total').textContent = fmt(total);
  $('g-base').innerHTML = S.baseline ? `${fmt(S.baseline.lowBytes)}–${fmt(S.baseline.highBytes)} <small>est.</small>` : '—';
  $('k-safe').textContent = fmt(safe);
  $('k-caution').textContent = fmt(caution);
  $('k-never').textContent = fmt(never);

  if (S.disk) {
    $('g-free').innerHTML = `${fmt(S.disk.freeBytes)} <small>of ${fmt(S.disk.totalBytes)}</small>`;
  }

  const denom = Math.max(total, 1);
  $('g-bar').innerHTML =
    `<span class="b-safe"    style="width:${(safe / denom) * 100}%" title="Safe ${fmt(safe)}"></span>` +
    `<span class="b-caution" style="width:${(caution / denom) * 100}%" title="Caution ${fmt(caution)}"></span>` +
    `<span class="b-never"   style="width:${(never / denom) * 100}%" title="Never ${fmt(never)}"></span>`;

  $('foot').innerHTML =
    `Sizes come from <code>du -skx</code> and are base-1000 (1 GB = 1,000,000,000 bytes), so they read slightly larger than Finder’s ` +
    `binary figures for the same files. APFS clones and hard links are counted once, which means totals can under-report what Finder shows. ` +
    `Symlinks are never followed. This tool is read-only apart from an explicit move-to-Trash, never uses <code>sudo</code>, and sends nothing over the network.` +
    (base ? ` The baseline is an estimate of a clean macOS install’s System Data, not a measurement of your Mac.` : '');
}

/* --------------------------------------------------- squarified treemap ---- */
function squarify(items, x, y, w, h) {
  const out = [];
  const total = items.reduce((a, b) => a + b.value, 0);
  if (total <= 0 || w <= 0 || h <= 0) return out;

  let list = items.map((d) => ({ ...d, area: (d.value / total) * w * h }));
  let cx = x, cy = y, cw = w, ch = h;

  const worst = (row, len) => {
    const sum = row.reduce((a, b) => a + b.area, 0);
    const mx = Math.max(...row.map((r) => r.area));
    const mn = Math.min(...row.map((r) => r.area));
    const s2 = sum * sum, l2 = len * len;
    return Math.max((l2 * mx) / s2, s2 / (l2 * mn));
  };

  while (list.length) {
    const vertical = cw >= ch;
    const len = vertical ? ch : cw;
    const row = [list[0]];
    let i = 1;
    while (i < list.length && worst(row.concat(list[i]), len) <= worst(row, len)) row.push(list[i++]);

    const sum = row.reduce((a, b) => a + b.area, 0);
    const thick = sum / len;
    let off = vertical ? cy : cx;
    for (const r of row) {
      const side = r.area / thick;
      out.push(vertical
        ? { ...r, x: cx, y: off, w: thick, h: side }
        : { ...r, x: off, y: cy, w: side, h: thick });
      off += side;
    }
    if (vertical) { cx += thick; cw -= thick; } else { cy += thick; ch -= thick; }
    list = list.slice(row.length);
    if (cw < 0.5 || ch < 0.5) break;
  }
  return out;
}

function mapItems() {
  if (S.drill) {
    const t = S.byId.get(S.drill);
    const s = scanOf(S.drill);
    return (s.children || []).filter((c) => c.bytes > 0).map((c) => ({
      key: 'child:' + c.path, label: c.name, value: c.bytes, tier: t.tier, child: c, parent: t,
    }));
  }
  return rowsWithData()
    .filter(({ s }) => s.bytes > 0)
    .map(({ t, s }) => ({ key: t.id, label: t.label, value: s.bytes, tier: t.tier, target: t, scan: s }));
}

function renderMap() {
  const svg = $('map');
  const W = svg.clientWidth || 900, H = 560;
  svg.setAttribute('viewBox', `0 0 ${W} ${H}`);

  const items = mapItems().sort((a, b) => b.value - a.value);
  const crumb = $('map-crumb');
  if (S.drill) {
    const t = S.byId.get(S.drill);
    crumb.innerHTML = `— <button class="crumb" id="crumb-back">← all targets</button> / <strong>${esc(t.label)}</strong>`;
    $('crumb-back').onclick = () => { S.drill = null; render(); };
    $('map-title').textContent = 'Inside ' + t.label;
  } else {
    crumb.innerHTML = '';
    $('map-title').textContent = 'Every byte, by size and risk';
  }

  if (!items.length) {
    svg.innerHTML = `<text x="${W / 2}" y="${H / 2}" text-anchor="middle" fill="var(--ink-3)" font-size="13">${
      S.done ? 'Nothing measurable here.' : 'Scanning…'}</text>`;
    return;
  }

  const cells = squarify(items, 0, 0, W, H);
  const tierColor = (t) => `var(--${t.toLowerCase()})`;
  let out = `<defs><pattern id="hatch" width="7" height="7" patternTransform="rotate(45)" patternUnits="userSpaceOnUse">
      <rect width="7" height="7" fill="var(--panel-2)"/><line x1="0" y1="0" x2="0" y2="7" stroke="var(--ink-3)" stroke-width="2.5" opacity=".5"/>
    </pattern></defs>`;

  for (const c of cells) {
    const sel = (S.selected === c.key) ? ' sel' : '';
    const unreadable = c.scan && c.scan.readable === false;
    const fill = unreadable ? 'url(#hatch)' : tierColor(c.tier);
    const showLabel = c.w > 62 && c.h > 30;
    const showVal = c.w > 62 && c.h > 46;
    const pad = 7;
    out += `<g class="node${sel}" data-key="${esc(c.key)}" tabindex="0" role="button" aria-label="${esc(c.label)}, ${fmt(c.value)}, ${c.tier}">`;
    out += `<rect class="cell" x="${c.x}" y="${c.y}" width="${Math.max(0, c.w)}" height="${Math.max(0, c.h)}" fill="${fill}" rx="3"/>`;
    if (showLabel) {
      const maxChars = Math.floor((c.w - pad * 2) / 6.3);
      const label = c.label.length > maxChars ? c.label.slice(0, Math.max(1, maxChars - 1)) + '…' : c.label;
      out += `<text class="lab" x="${c.x + pad}" y="${c.y + pad + 12}" fill="#fff">${esc(label)}</text>`;
      if (showVal) out += `<text class="val" x="${c.x + pad}" y="${c.y + pad + 28}" fill="#fff">${fmt(c.value)}</text>`;
    }
    out += `<title>${esc(c.label)} — ${fmt(c.value)} — ${esc(S.tiers[c.tier]?.label || c.tier)}</title></g>`;
  }
  svg.innerHTML = out;

  svg.querySelectorAll('g.node').forEach((g) => {
    const key = g.dataset.key;
    g.onclick = () => selectKey(key);
    g.ondblclick = () => { const it = items.find((i) => i.key === key); if (it?.scan?.children?.length) { S.drill = it.target.id; render(); } };
    g.onkeydown = (e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); selectKey(key); } };
  });
}

/* ----------------------------------------------------------------- table --- */
function renderTable() {
  const rows = rowsWithData().map(({ t, s }) => ({
    id: t.id, label: t.label, tier: t.tier, bytes: s.bytes, group: S.groups[t.group] || t.group,
    path: t.paths[0] || (t.virtual ? 'managed by macOS' : ''), readable: s.readable !== false, t, s,
  }));
  const order = { SAFE: 0, CAUTION: 1, NEVER: 2 };
  const { key, dir } = S.sort;
  rows.sort((a, b) => {
    let v;
    if (key === 'bytes') v = a.bytes - b.bytes;
    else if (key === 'tier') v = order[a.tier] - order[b.tier];
    else v = String(a[key]).localeCompare(String(b[key]));
    return v * dir || b.bytes - a.bytes;
  });

  $('tbody').innerHTML = rows.map((r) => `
    <tr data-id="${esc(r.id)}" class="${S.selected === r.id ? 'sel' : ''}${r.readable ? '' : ' unreadable'}">
      <td><strong>${esc(r.label)}</strong>${r.t.anomaly ? ' <span style="color:var(--caution);font-size:11px">⚑ misfiled</span>' : ''}</td>
      <td><span class="pill ${r.tier}">${esc(S.tiers[r.tier]?.label || r.tier)}</span></td>
      <td class="num">${r.readable ? fmt(r.bytes) : '<span style="color:var(--ink-3)">needs access</span>'}</td>
      <td style="color:var(--ink-2)">${esc(r.group)}</td>
      <td class="path">${esc(r.path)}</td>
    </tr>`).join('');

  $('tbody').querySelectorAll('tr').forEach((tr) => { tr.onclick = () => selectKey(tr.dataset.id); });
  $('tab-count').textContent = ` ${rows.length}`;
}

/* ------------------------------------------------------------------ plan --- */
function planRows() {
  return rowsWithData()
    .filter(({ t, s }) => t.tier !== 'NEVER' && s.bytes > 0)
    .sort((a, b) => {
      if (a.t.tier !== b.t.tier) return a.t.tier === 'SAFE' ? -1 : 1;  // zero-risk first
      return b.s.bytes - a.s.bytes;                                     // then biggest win
    });
}

function renderPlan() {
  const rows = planRows();
  $('plan-list').innerHTML = rows.map(({ t, s }) => `
    <div class="plan-item" data-id="${esc(t.id)}">
      <input type="checkbox" ${S.checked.has(t.id) ? 'checked' : ''} aria-label="include ${esc(t.label)}">
      <div class="plan-body">
        <div class="plan-title">
          <b>${esc(t.label)}</b><span class="pill ${t.tier}">${esc(S.tiers[t.tier]?.label || t.tier)}</span>
        </div>
        <div class="plan-why">${rich(t.advice)}</div>
        ${t.reclaimCmd ? `<div class="plan-cmd" data-cmd="${esc(t.reclaimCmd)}">⧉ <span>${esc(t.reclaimCmd)}</span></div>` : ''}
      </div>
      <div class="plan-size">${fmt(s.bytes)}</div>
    </div>`).join('') || `<div class="d-empty">Nothing reclaimable found yet.</div>`;

  $('plan-list').querySelectorAll('.plan-item').forEach((el) => {
    const id = el.dataset.id;
    el.querySelector('input').onchange = (e) => {
      e.target.checked ? S.checked.add(id) : S.checked.delete(id);
      planTotal();
    };
    el.querySelector('.plan-body').onclick = (e) => { if (!e.target.closest('.plan-cmd')) selectKey(id); };
    el.querySelector('.plan-cmd')?.addEventListener('click', (e) => {
      navigator.clipboard.writeText(e.currentTarget.dataset.cmd).then(() => toast('Command copied'));
    });
  });
  planTotal();
}

function planTotal() {
  let sum = 0, n = 0;
  for (const { t, s } of planRows()) if (S.checked.has(t.id)) { sum += s.bytes; n++; }
  $('plan-total').textContent = fmt(sum);
  $('plan-count').textContent = n ? `${n} item${n > 1 ? 's' : ''} selected` : 'nothing selected yet';
}

/* --------------------------------------------------------------- details --- */
function selectKey(key) {
  S.selected = key;
  render();
  if (window.innerWidth <= 1080) $('detail').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
}

function renderDetail() {
  const key = S.selected;
  const body = $('d-body'), empty = $('d-empty');

  if (key && key.startsWith('child:')) {
    const p = key.slice(6);
    const parent = S.byId.get(S.drill);
    const kid = (scanOf(S.drill).children || []).find((c) => c.path === p);
    if (parent && kid) {
      empty.classList.add('hidden'); body.classList.remove('hidden');
      body.innerHTML = `
        <h3 class="d-title">${esc(kid.name)}</h3>
        <div class="d-paths">${esc(kid.path)}</div>
        <div class="d-size">${fmt(kid.bytes)}</div>
        <div class="d-tierline">Inside <strong>${esc(parent.label)}</strong>, which is rated
          <span class="pill ${parent.tier}">${esc(S.tiers[parent.tier]?.label)}</span>.
          ${esc(S.tiers[parent.tier]?.blurb || '')}</div>
        <div class="d-sec"><h4>Our advice for this group</h4><p>${rich(parent.advice)}</p></div>
        <div class="d-acts">
          <button class="act" id="a-reveal">Reveal in Finder</button>
          <button class="act" id="a-copy">Copy path</button>
          ${parent.tier === 'NEVER' ? '' : `<button class="act danger" id="a-trash">Move to Trash…</button>`}
        </div>`;
      wireActions(parent, kid.path);
      return;
    }
  }

  const t = key ? S.byId.get(key) : null;
  if (!t) { body.classList.add('hidden'); empty.classList.remove('hidden'); return; }
  empty.classList.add('hidden'); body.classList.remove('hidden');

  const s = scanOf(t.id);
  const tier = S.tiers[t.tier] || {};
  const canAct = t.tier !== 'NEVER' && !t.virtual && !t.requiresRoot;

  body.innerHTML = `
    <h3 class="d-title">${esc(t.label)}</h3>
    <div class="d-paths">${t.paths.length ? t.paths.map(esc).join('<br>') : 'managed by macOS — no fixed path'}</div>
    <div class="d-size">${s.readable === false ? '<span style="color:var(--ink-3);font-size:15px">needs Full Disk Access</span>' : fmt(s.bytes)}</div>
    <div class="d-tierline"><span class="pill ${t.tier}">${esc(tier.label || t.tier)}</span> — ${esc(tier.blurb || '')}</div>

    <div class="d-sec"><h4>What this is</h4><p>${rich(t.what)}</p></div>
    <div class="d-sec"><h4>Why it exists</h4><p>${rich(t.why)}</p></div>
    <div class="d-sec"><h4>If you delete it</h4><p>${rich(t.ifDeleted)}</p></div>
    <div class="d-sec warn"><h4>Our advice</h4><p>${rich(t.advice)}</p></div>
    ${s.note ? `<div class="d-sec"><h4>Measured</h4><p>${rich(s.note)}</p></div>` : ''}
    ${t.reclaimCmd ? `<div class="d-sec"><h4>Preferred way to reclaim this</h4>
        <div class="d-cmd" id="a-cmd">${esc(t.reclaimCmd)}</div>
        <div style="font-size:11px;color:var(--ink-3);margin-top:4px">click to copy</div></div>` : ''}

    <div class="d-acts">
      ${t.paths.length ? `<button class="act" id="a-reveal">Reveal in Finder</button><button class="act" id="a-copy">Copy path</button>` : ''}
      ${s.children?.length ? `<button class="act" id="a-drill">Break down by item</button>` : ''}
      ${canAct
        ? `<button class="act danger" id="a-trash">Move to Trash…</button>`
        : `<button class="act" disabled title="${esc(t.tier === 'NEVER' ? 'Blocked: this tier is refused by the server.' : 'Managed by macOS or needs root — out of scope for this tool.')}">Move to Trash — blocked</button>`}
    </div>
    ${s.children?.length ? `<div class="d-kids"><h4>Largest items inside${s.childCount > s.children.length ? ` (top ${s.children.length} of ${s.childCount})` : ''}</h4>
      ${s.children.map((c) => `<div class="kid"><span class="kn" title="${esc(c.path)}">${esc(c.name)}</span><span class="kv">${fmt(c.bytes)}</span></div>`).join('')}</div>` : ''}`;

  wireActions(t, t.paths[0]);
  $('a-drill')?.addEventListener('click', () => { S.drill = t.id; S.view = 'map'; syncTabs(); render(); });
  $('a-cmd')?.addEventListener('click', () => navigator.clipboard.writeText(t.reclaimCmd).then(() => toast('Command copied')));
}

function wireActions(target, pathStr) {
  $('a-reveal')?.addEventListener('click', async () => {
    const r = await api('/api/reveal', {
      method: 'POST', headers: { 'content-type': 'application/json' },
      body: JSON.stringify({ path: pathStr }),
    });
    toast(r.ok ? 'Revealed in Finder' : 'Could not reveal that path');
  });
  $('a-copy')?.addEventListener('click', () => navigator.clipboard.writeText(pathStr).then(() => toast('Path copied')));
  $('a-trash')?.addEventListener('click', () => trashFlow(target, pathStr));
}

async function trashFlow(target, pathStr) {
  const warn = target.tier === 'CAUTION'
    ? `\n\nThis is rated “clean with care”:\n${target.ifDeleted}\n`
    : '\n';
  const typed = prompt(
    `Move to Trash:\n${pathStr}${warn}\nIt goes to ~/.Trash, so you can put it back until you empty the Trash.\n\n` +
    `Type the target name exactly to confirm:\n${target.label}`);
  if (typed === null) return;

  const res = await api('/api/trash', {
    method: 'POST', headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id: target.id, path: pathStr, confirm: typed }),
  });
  const data = await res.json().catch(() => ({}));
  if (!res.ok) return toast(data.error || 'Refused');

  S.scans.set(target.id, data.target);
  toast(`Moved to Trash — ${fmt(data.freedBytes)} reclaimable once emptied`);
  render();
}

/* ------------------------------------------------------------------ view --- */
function syncTabs() {
  for (const b of document.querySelectorAll('.tab')) {
    const on = b.dataset.view === S.view;
    b.setAttribute('aria-selected', String(on));
    $('view-' + b.dataset.view).classList.toggle('hidden', !on);
  }
}

function render() {
  renderGauge();
  if (S.view === 'map') renderMap();
  else if (S.view === 'table') renderTable();
  else renderPlan();
  renderDetail();
}

/* ------------------------------------------------------------------ boot --- */
async function boot() {
  const cat = await (await api('/api/catalog')).json();
  S.targets = cat.targets;
  S.byId = new Map(cat.targets.map((t) => [t.id, t]));
  S.tiers = cat.tiers; S.groups = cat.groups; S.baseline = cat.baseline;

  if (!cat.fullDiskAccess.granted) {
    const b = $('fda-banner');
    b.classList.remove('hidden');
    b.innerHTML = `<b>Partial scan.</b> This terminal does not have Full Disk Access, so protected parts of
      <code>~/Library</code> (Messages, Mail, some containers) cannot be measured and appear as “needs access”.
      Granting it is optional — System Settings → Privacy &amp; Security → Full Disk Access, then add your terminal
      and restart it. This tool never asks for <code>sudo</code>, and it under-reports rather than guessing.`;
  }

  api('/api/disk').then((r) => r.json()).then((d) => { S.disk = d; renderGauge(); }).catch(() => {});

  document.querySelectorAll('.tab').forEach((b) => {
    b.onclick = () => { S.view = b.dataset.view; syncTabs(); render(); };
  });
  document.querySelectorAll('th[data-sort]').forEach((th) => {
    th.onclick = () => {
      const k = th.dataset.sort;
      S.sort = { key: k, dir: S.sort.key === k ? -S.sort.dir : (k === 'bytes' ? -1 : 1) };
      renderTable();
    };
  });
  let rt;
  addEventListener('resize', () => { clearTimeout(rt); rt = setTimeout(() => { if (S.view === 'map') renderMap(); }, 150); });

  syncTabs();
  render();
  await stream();
}

async function stream() {
  const res = await api('/api/scan');
  const reader = res.body.getReader();
  const dec = new TextDecoder();
  let buf = '', n = 0;

  for (;;) {
    const { value, done } = await reader.read();
    if (done) break;
    buf += dec.decode(value, { stream: true });
    let nl;
    while ((nl = buf.indexOf('\n')) >= 0) {
      const line = buf.slice(0, nl); buf = buf.slice(nl + 1);
      if (!line.trim()) continue;
      const r = JSON.parse(line);
      S.scans.set(r.id, r);
      n++;
      $('k-progress').textContent = `scanning… ${n} of ${S.targets.length}`;
      render();
    }
  }

  S.done = true;
  const { safe } = totals();
  $('k-status').innerHTML = `<span style="color:var(--safe)">✓</span> scan complete — ${fmt(safe)} is safe to clean right now`;
  // Pre-check the zero-risk items so the restore plan opens with a usable default.
  for (const { t } of planRows()) if (t.tier === 'SAFE') S.checked.add(t.id);
  render();
}

boot().catch((e) => {
  $('k-status').innerHTML = `<span style="color:var(--never)">✕</span> ${esc(e.message || e)}`;
});
