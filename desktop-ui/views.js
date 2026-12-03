// Use the same decimal units as the original System Data map.
export function formatBytes(bytes) {
  if (bytes == null) return 'Unknown';
  const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000;
    unit++;
  }
  return `${value.toFixed(unit === 0 || value >= 100 ? 0 : 1)} ${units[unit]}`;
}

export function kindLabel(kind) {
  return { catalogTarget: 'System data', child: 'Child item', developerArtifact: 'Developer artifact' }[kind] ?? 'Item';
}

export const riskLabel = { safe: 'Safe', caution: 'Clean with care', never: 'Protected' };
const riskOrder = { safe: 0, caution: 1, never: 2 };
const accessLabel = { missing: 'Missing', needsAccess: 'Needs access', partial: 'Partial size', failed: 'Scan failed' };

function escapeHtml(value) {
  return String(value).replace(/[&<>"']/g, c => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
}

function bySize(a, b) {
  return (b.bytes ?? -1) - (a.bytes ?? -1) || a.label.localeCompare(b.label);
}

function byRisk(a, b) {
  return riskOrder[a.risk] - riskOrder[b.risk] || bySize(a, b);
}

function candidateButton(item, selected) {
  return `<button type="button" class="candidate-name" data-select="${escapeHtml(item.id)}" aria-pressed="${selected === item.id}">${escapeHtml(item.label)}</button>`;
}

function table({ items, selected, sort }) {
  const [column, reverse] = sort.split('-');
  const compare = { size: bySize, risk: byRisk, name: (a, b) => a.label.localeCompare(b.label) }[column];
  const rows = [...items].sort((a, b) => {
    if (column === 'size' && (a.bytes == null || b.bytes == null)) return Number(a.bytes == null) - Number(b.bytes == null);
    return reverse ? compare(b, a) : compare(a, b);
  });

  function heading(key, label) {
    const active = key === column;
    const ascending = (key !== 'size') !== Boolean(reverse);
    const direction = ascending ? 'ascending' : 'descending';
    const next = active && !reverse ? `${key}-reverse` : key;
    return `<th scope="col"${active ? ` aria-sort="${direction}"` : ''}><button type="button" data-sort="${key}" data-order="${next}">${label}${active ? ` <span aria-hidden="true">${ascending ? '↑' : '↓'}</span>` : ''}</button></th>`;
  }

  return `<div class="candidate-scroll"><table class="candidate-table" aria-label="All targets">
    <thead><tr>${heading('name', 'Target')}${heading('risk', 'Risk')}${heading('size', 'Size')}</tr></thead>
    <tbody>${rows.map(item => `<tr>
      <th scope="row">${candidateButton(item, selected)}<small>${kindLabel(item.kind)} · ${item.eligible ? 'Eligible' : 'View only'}</small></th>
      <td>${riskLabel[item.risk]}</td><td>${formatBytes(item.bytes)}${accessLabel[item.access] ? `<small>${accessLabel[item.access]}</small>` : ''}</td>
    </tr>`).join('')}</tbody></table></div>`;
}

function plan({ items, planned, selected }) {
  const rows = items.filter(item => item.eligible).sort(byRisk);
  if (!rows.length) return '<p>No eligible targets.</p>';
  return `<ul class="candidate-plan">${rows.map(item => `<li>
    <input type="checkbox" data-toggle="${escapeHtml(item.id)}" aria-label="Include ${escapeHtml(item.label)} in plan"${planned.has(item.id) ? ' checked' : ''}>
    <div>${candidateButton(item, selected)}<small>${kindLabel(item.kind)} · ${riskLabel[item.risk]}</small></div>
    <span>${formatBytes(item.bytes)}</span></li>`).join('')}</ul>`;
}

// Squarified layout from src/public/app.js. Each strip uses the shorter edge
// of the remaining space and grows while the worst aspect ratio improves.
function squarify(items, width, height) {
  const total = items.reduce((sum, item) => sum + item.bytes, 0);
  const cells = items.map(item => ({ item, area: item.bytes / total * width * height }));
  const result = [];
  let x = 0, y = 0, start = 0;
  while (start < cells.length && width > 0 && height > 0) {
    const vertical = width >= height;
    const edge = vertical ? height : width;
    const largest = cells[start].area;
    const worst = (sum, smallest) => Math.max(edge ** 2 * largest / sum ** 2, sum ** 2 / (edge ** 2 * smallest));
    let end = start + 1;
    let area = largest;
    while (end < cells.length) {
      const next = cells[end].area;
      if (worst(area + next, next) > worst(area, cells[end - 1].area)) break;
      area += next;
      end++;
    }

    const strip = area / edge;
    let offset = vertical ? y : x;
    for (let i = start; i < end; i++) {
      const side = cells[i].area / strip;
      result.push(vertical
        ? { item: cells[i].item, x, y: offset, width: strip, height: side }
        : { item: cells[i].item, x: offset, y, width: side, height: strip });
      offset += side;
    }
    if (vertical) { x += strip; width -= strip; }
    else { y += strip; height -= strip; }
    start = end;
  }
  return result;
}

function map({ items, selected }) {
  const current = items.find(item => item.id === selected);
  const parentId = current?.parent ?? (current && items.some(item => item.parent === current.id) ? current.id : null);
  const parent = parentId && items.find(item => item.id === parentId);
  const level = items.filter(item => (item.parent ?? null) === (parent?.id ?? null));
  const measured = level.filter(item => item.bytes > 0).sort(bySize);
  const other = level.filter(item => !(item.bytes > 0));
  const crumb = parent ? `<div class="map-crumb"><button type="button" data-map-back>All targets</button> / ${candidateButton(parent, selected)}</div>` : '';
  const cells = squarify(measured, 720, 420).map(({ item, x, y, width, height }) => {
    const label = escapeHtml(`${item.label}, ${formatBytes(item.bytes)}, ${riskLabel[item.risk]}`);
    const maxChars = Math.max(0, Math.floor((width - 18) / 9));
    const shortName = item.label.length > maxChars ? item.label.slice(0, maxChars - 1) + '…' : item.label;
    return `<g class="map-cell risk-${escapeHtml(item.risk)}" data-select="${escapeHtml(item.id)}" role="button" tabindex="0" aria-label="${label}" aria-pressed="${selected === item.id}">
      <title>${label}</title><rect x="${x}" y="${y}" width="${width}" height="${height}" rx="3"/>
      ${maxChars > 3 && height > 26 ? `<text x="${x + 8}" y="${y + 20}">${escapeHtml(shortName)}</text>` : ''}
      ${maxChars > 6 && height > 48 ? `<text x="${x + 8}" y="${y + 40}">${formatBytes(item.bytes)}</text>` : ''}</g>`;
  });
  const legend = Object.keys(riskLabel).map(risk =>
    `<span class="risk-${risk}">${riskLabel[risk]}</span>`).join('');
  return crumb + (cells.length
    ? `<svg class="candidate-map" viewBox="0 0 720 420" role="group" aria-label="Targets by measured size">${cells.join('')}</svg><div class="map-legend">${legend}</div>`
    : '<p>No measured sizes.</p>') + (other.length
    ? `<details class="map-other"${other.some(item => item.id === selected) ? ' open' : ''}><summary>Empty or unmeasured (${other.length})</summary>${other.map(item => candidateButton(item, selected)).join('')}</details>`
    : '');
}

export function renderViews(container, state, { select, toggle, changeSort }) {
  container.innerHTML = { table, plan, map }[state.view](state);
  container.onclick = event => {
    const control = event.target.closest('[data-select], [data-sort], [data-map-back]');
    if (!control) return;
    if (control.hasAttribute('data-select')) select(control.dataset.select);
    else if (control.hasAttribute('data-sort')) changeSort(control.dataset.order);
    else select(null);
  };
  container.onchange = event => {
    if (event.target.hasAttribute('data-toggle')) toggle(event.target.dataset.toggle);
  };
  container.onkeydown = event => {
    const cell = event.target.closest('.map-cell');
    if (!cell || (event.key !== 'Enter' && event.key !== ' ')) return;
    event.preventDefault();
    if (!event.repeat) select(cell.dataset.select);
  };
}
