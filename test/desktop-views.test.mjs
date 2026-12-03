import assert from 'node:assert/strict';
import test from 'node:test';
import { renderViews } from '../desktop-ui/views.js';

const core = { kind: 'catalogTarget', parent: null, risk: 'safe', eligible: true, access: 'readable' };
const items = [
  { ...core, id: '1', label: 'Caches', bytes: 8000 },
  { ...core, id: '2', kind: 'child', label: 'App cache', parent: '1', bytes: 3000 },
  { ...core, id: '3', kind: 'developerArtifact', label: 'Build <cache>', bytes: 2000 },
  { ...core, id: '4', kind: 'developerArtifact', label: 'Active environment', eligible: false, bytes: null, access: 'needsAccess' },
  { ...core, id: '5', label: 'Simulator', risk: 'caution', bytes: 5000 },
];

function render(view, selected, sort = 'size') {
  const container = {};
  const calls = [];
  renderViews(container, { view, selected, items, sort, planned: new Set(['3']) }, {
    select: id => calls.push(['select', id]),
    toggle: id => calls.push(['toggle', id]),
    changeSort: order => calls.push(['sort', order]),
  });
  return { container, html: container.innerHTML, calls };
}

function ids(html) {
  return [...html.matchAll(/data-select="(\d+)"/g)].map(match => match[1]);
}

test('map scales root cells by measured bytes and drills into the selected root', () => {
  const { html, container, calls } = render('map', null);
  assert.deepEqual(ids(html), ['1', '5', '3', '4']);
  const areas = [...html.matchAll(/<rect [^>]*width="([\d.]+)" height="([\d.]+)"/g)]
    .map(([, width, height]) => Number(width) * Number(height));
  assert.ok(Math.abs(areas[0] / areas[2] - 4) < 1e-8);

  let prevented = false;
  container.onkeydown({ target: { closest: () => ({ dataset: { select: '1' } }) }, key: ' ', preventDefault: () => { prevented = true; } });
  assert.deepEqual(calls, [['select', '1']]);
  assert.ok(prevented);
  const drill = render('map', '1');
  assert.deepEqual(ids(drill.html), ['1', '2']);
  assert.match(drill.html, /data-select="1" aria-pressed="true"/);
  drill.container.onclick({ target: { closest: () => ({ hasAttribute: () => false }) } });
  assert.deepEqual(drill.calls, [['select', null]]);
});

test('table exposes developer eligibility, unknown sizes and reversible sorting', () => {
  const { html, container, calls } = render('table', '3');
  assert.deepEqual(ids(html), ['1', '5', '2', '3', '4']);
  assert.match(html, /Build &lt;cache&gt;<\/button><small>Developer artifact · Eligible/);
  assert.match(html, /Active environment<\/button><small>Developer artifact · View only/);
  assert.match(html, /Unknown<small>Needs access/);
  assert.match(html, /aria-sort="descending"/);
  assert.equal((html.match(/aria-pressed="true"/g) ?? []).length, 1);
  const order = html.match(/data-sort="size" data-order="([^"]+)"/)[1];
  container.onclick({ target: { closest: () => ({ hasAttribute: attr => attr === 'data-sort', dataset: { order } }) } });
  assert.deepEqual(calls, [['sort', 'size-reverse']]);
  const sorted = render('table', '3', order);
  assert.deepEqual(ids(sorted.html), ['3', '2', '5', '1', '4']);
  assert.match(sorted.html, /aria-sort="ascending"/);
});

test('plan checks only eligible items in risk order and keeps detail selection independent', () => {
  const { html, container, calls } = render('plan', '2');
  assert.deepEqual(ids(html), ['1', '2', '3', '5']);
  assert.match(html, /data-toggle="3"[^>]* checked>/);
  assert.match(html, /data-select="2" aria-pressed="true"/);
  assert.doesNotMatch(html, /data-toggle="4"/);
  container.onchange({ target: { hasAttribute: attr => attr === 'data-toggle', dataset: { toggle: '3' } } });
  assert.deepEqual(calls, [['toggle', '3']]);
});
