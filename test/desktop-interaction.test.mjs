import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { mkdtemp, readFile, rm } from 'node:fs/promises';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { promisify } from 'node:util';

// Run the shipped page against a fixture IPC implementation in an actual DOM.
async function exercise() {
  const byId = id => document.getElementById(id);
  const click = id => byId(id).click();
  const check = (condition, message) => { if (!condition) throw new Error(message); };
  async function until(predicate) {
    for (let i = 0; i < 100; i++) {
      if (predicate()) return;
      await new Promise(resolve => setTimeout(resolve, 10));
    }
    throw new Error('Timed out waiting for ' + predicate);
  }
  const base = { kind: 'catalogTarget', parent: null, risk: 'safe', eligible: true,
    bytes: 4096, access: 'readable', consequence: 'A rebuild is required.', command: null };
  const candidates = [
    { ...base, id: '1', label: 'Generated objects', kind: 'developerArtifact', path: '/fixture/build',
      reason: 'Generated from project sources.', risk: 'caution' },
    { ...base, id: '2', label: 'Toolchain', kind: 'developerArtifact', path: '/fixture/tool',
      reason: 'In use.', eligible: false },
    { ...base, id: '3', label: 'Application caches', path: '/fixture/cache', reason: 'Regenerable.' },
  ];
  const calls = [];
  window.__TAURI__ = { core: { async invoke(name, args) {
    calls.push({ name, args });
    switch (name) {
      case 'authorization_status': return 'cancelled';
      case 'retry_authorization': return 'granted';
      case 'cleaner_home': return '/fixture';
      case 'scan_cleaner': return candidates;
      case 'preview_cleaner': return { id: '18446744073709551615', targets: args.ids, mode: args.mode,
        required: args.mode === 'trash' ? { '1': null } : { '1': 'Generated objects', '3': null } };
      case 'execute_cleaner': return [
        { id: '1', status: 'partial', bytes: 512, skipped: 2, reason: 'File busy.', logError: null },
        { id: '3', status: 'refused', bytes: 0, skipped: 0, reason: 'Changed since scan.', logError: 'Log unavailable.' },
      ];
      default: throw new Error(name);
    }
  } } };
  try {
    await until(() => !byId('retry').hidden);
    check(byId('cleaner').hidden && calls.length === 1, 'Gate scanned before authorization');
    click('retry');
    await until(() => byId('status').textContent === '3 targets scanned.');
    check(byId('mode').value === 'trash', 'Trash default');
    const view = name => document.querySelector('[data-view="' + name + '"]').click();
    const pick = id => {
      const button = document.querySelector('[data-select="' + id + '"]');
      button.focus();
      button.click();
    };
    view('table');
    pick('2');
    check(byId('toggle-plan').disabled && byId('reason').textContent === 'In use.', 'Eligibility');
    pick('1');
    check(document.activeElement.dataset.select === '1', 'Candidate lost keyboard focus');
    click('toggle-plan');
    view('map');
    const cell = document.querySelector('.map-cell[data-select="3"]');
    cell.focus();
    cell.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true }));
    check(document.activeElement.dataset.select === '3', 'Map keyboard focus');
    check(document.querySelectorAll('.map-cell[aria-pressed=true]').length === 1, 'Single map selection');
    check(byId('detail-name').textContent === 'Application caches', 'Map detail');
    const artifact = document.querySelector('.map-cell[data-select="1"]');
    artifact.dispatchEvent(new KeyboardEvent('keydown', { key: ' ', bubbles: true }));
    check(byId('detail-name').textContent === 'Generated objects', 'Map selection');
    check(getComputedStyle(byId('path')).userSelect === 'text', 'Path selection');
    view('plan');
    check(byId('path').textContent === '/fixture/build', 'Plan selection');
    click('preview');
    await until(() => !byId('review').hidden);
    check(byId('execute').disabled && byId('review-items').querySelector('[type=checkbox]'), 'Trash risk confirmation');
    click('cancel');
    await until(() => document.activeElement === byId('preview'));
    view('table');
    pick('3');
    click('toggle-plan');
    byId('mode').value = 'permanent';
    click('preview');
    await until(() => !byId('review').hidden);
    const typed = byId('review-items').querySelector('[type=text]');
    const acknowledge = byId('review-items').querySelector('[type=checkbox]');
    acknowledge.click();
    typed.value = 'wrong';
    typed.dispatchEvent(new Event('input', { bubbles: true }));
    check(byId('execute').disabled, 'Mismatched name accepted');
    typed.value = 'Generated objects';
    typed.dispatchEvent(new Event('input', { bubbles: true }));
    click('execute');
    await until(() => !byId('results').hidden && byId('total').textContent === '0 selected');
    const executions = calls.filter(call => call.name === 'execute_cleaner');
    check(executions.length === 1 && executions[0].args.id === '18446744073709551615', 'Reviewed handle');
    check(JSON.stringify(executions[0].args.responses) === '{"1":"Generated objects","3":null}', 'Exact confirmations');
    const results = byId('outcomes').textContent;
    for (const text of ['2 skipped', 'File busy.', '/fixture/build', 'Changed since scan.', 'Log unavailable.']) {
      check(results.includes(text), 'Missing result ' + text);
    }
    document.body.dataset.fixture = 'passed';
  } catch (error) {
    document.body.dataset.fixture = String(error);
  }
}

test('desktop review, confirmations and per-target outcomes', async t => {
  const assets = new URL('../desktop-ui/', import.meta.url);
  const page = (await readFile(new URL('index.html', assets), 'utf8'))
    .replace('</body>', '<script src="fixture.js"></script></body>');
  const server = http.createServer(async (req, res) => {
    const filename = req.url.slice(1);
    if (filename === '') return res.end(page);
    if (filename === 'fixture.js') {
      res.setHeader('Content-Type', 'text/javascript');
      return res.end('(' + exercise.toString() + ')()');
    }
    if (!['gate.js', 'views.js', 'style.css', 'views.css'].includes(filename)) {
      res.writeHead(404).end();
      return;
    }
    res.setHeader('Content-Type', filename.endsWith('.js') ? 'text/javascript' : 'text/css');
    res.end(await readFile(new URL(filename, assets)));
  });
  await new Promise(resolve => server.listen(0, '127.0.0.1', resolve));
  t.after(() => server.close());
  const profile = await mkdtemp(path.join(os.tmpdir(), 'cleaner-browser-'));
  t.after(() => rm(profile, { recursive: true, force: true }));
  const browser = process.env.CHROME_BIN || (process.platform === 'darwin'
    ? '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome' : 'chromium');
  const args = ['--headless', '--disable-gpu', '--no-first-run', '--disable-background-networking',
    '--user-data-dir=' + profile, '--virtual-time-budget=5000', '--dump-dom',
    'http://127.0.0.1:' + server.address().port];
  if (process.getuid?.() === 0) args.unshift('--no-sandbox');
  const { stdout } = await promisify(execFile)(browser, args, { timeout: 30000 });
  assert.equal(stdout.match(/<body data-fixture="([^"]*)"/)?.[1], 'passed');
});
