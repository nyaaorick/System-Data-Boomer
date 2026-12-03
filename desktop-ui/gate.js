import { renderViews, formatBytes, kindLabel, riskLabel } from './views.js';

const { invoke } = window.__TAURI__.core;
const el = id => document.getElementById(id);
const state = { items: [], view: 'map', selected: null, planned: new Set(), sort: 'size' };
const accessLabel = { readable: 'Readable', partial: 'Partial scan', missing: 'Missing', needsAccess: 'Needs access', failed: 'Scan failed' };
let busy = false;
let review = null;

function item(id) {
  return state.items.find(candidate => candidate.id === id);
}

function setStatus(message) {
  el('status').textContent = message;
}

function select(id) {
  if (busy) return;
  state.selected = id;
  render();
}

function toggle(id) {
  const target = item(id);
  if (busy || !target?.eligible) return;
  state.selected = id;
  if (state.planned.has(id)) {
    state.planned.delete(id);
  } else {
    const overlap = state.items.find(candidate => state.planned.has(candidate.id)
      && (candidate.id === target.parent || candidate.parent === id));
    if (overlap) {
      setStatus('Remove ' + overlap.label + ' from the plan before adding an overlapping target.');
    } else {
      state.planned.add(id);
    }
  }
  render();
}

function render() {
  const focused = document.activeElement;
  const focusKey = ['select', 'toggle', 'sort'].find(key => focused?.hasAttribute('data-' + key));
  renderViews(el('candidates'), state, {
    select, toggle,
    changeSort(sort) { state.sort = sort; render(); },
  });
  if (focusKey) {
    const value = focused.getAttribute('data-' + focusKey);
    const replacement = Array.from(el('candidates').querySelectorAll('[data-' + focusKey + ']'))
      .find(node => node.getAttribute('data-' + focusKey) === value);
    (replacement || document.querySelector('[data-view][aria-pressed=true]'))?.focus();
  }

  const current = item(state.selected);
  el('detail').hidden = !current;
  el('empty-detail').hidden = !!current;
  el('detail-name').textContent = current?.label ?? 'Target details';
  if (current) {
    el('facts').textContent = [kindLabel(current.kind), riskLabel[current.risk],
      formatBytes(current.bytes), accessLabel[current.access]].join(' · ');
    el('path').textContent = current.path;
    el('reason').textContent = current.reason;
    el('consequence').textContent = current.consequence;
    el('command').textContent = current.command ?? '';
    el('command').hidden = !current.command;
    el('toggle-plan').textContent = !current.eligible ? 'Unavailable for cleanup'
      : state.planned.has(current.id) ? 'Remove from plan' : 'Add to plan';
    el('toggle-plan').disabled = !current.eligible || busy;
  }
  const planned = state.items.filter(candidate => state.planned.has(candidate.id));
  const bytes = planned.reduce((total, entry) => total + (entry.bytes ?? 0), 0);
  const incomplete = planned.some(entry => entry.bytes == null || entry.access === 'partial');
  el('total').textContent = planned.length
    ? planned.length + ' selected · ' + (incomplete ? 'at least ' : '') + formatBytes(bytes)
    : '0 selected';
  el('preview').disabled = !planned.length || busy;
  el('mode').disabled = busy;
  el('scan').disabled = busy;
  document.querySelectorAll('[data-view]').forEach(button => {
    button.setAttribute('aria-pressed', String(button.dataset.view === state.view));
  });
}

function clearScan() {
  state.items = [];
  state.planned.clear();
  state.selected = null;
}

async function scan() {
  if (busy) return;
  busy = true;
  clearScan();
  render();
  setStatus('Scanning…');
  try {
    state.items = await invoke('scan_cleaner');
    setStatus(state.items.length + ' targets scanned.');
  } catch (error) {
    setStatus('Scan failed. ' + String(error));
  } finally {
    busy = false;
    render();
  }
}

async function authorize(command) {
  el('retry').hidden = true;
  setStatus('Waiting for administrator authorization…');
  try {
    const status = await invoke(command);
    if (status === 'granted') {
      el('home').textContent = await invoke('cleaner_home');
      el('cleaner').hidden = false;
      el('scan').hidden = false;
      await scan();
      return;
    }
    setStatus(status === 'cancelled' ? 'Authorization was cancelled.'
      : 'Administrator authorization is required to continue.');
  } catch {
    setStatus('The desktop session could not be opened.');
  }
  el('retry').hidden = false;
  el('retry').focus();
}

function append(parent, tag, text) {
  const node = document.createElement(tag);
  node.textContent = text;
  parent.append(node);
  return node;
}

function responses() {
  const values = {};
  for (const input of el('review-items').querySelectorAll('input')) {
    const id = input.dataset.id;
    if (input.type === 'checkbox') {
      if (!input.checked) return null;
      values[id] = null;
    } else {
      if (input.value !== review.required[id]) return null;
      values[id] = input.value;
    }
  }
  return values;
}

function showReview() {
  const trash = review.mode === 'trash';
  el('effect').textContent = trash
    ? 'Recoverable until you empty the Trash.' : 'Permanent deletion cannot be undone.';
  el('execute').textContent = trash ? 'Move to Trash' : 'Delete permanently';
  const list = el('review-items');
  list.replaceChildren();
  for (const id of review.targets) {
    const target = item(id);
    const row = append(list, 'li', '');
    append(row, 'strong', target.label);
    append(row, 'span', ' · ' + formatBytes(target.bytes) + ' · ' + riskLabel[target.risk]);
    append(row, 'code', target.path);
    append(row, 'p', target.reason);
    if (target.consequence) append(row, 'p', target.consequence);
    if (!(id in review.required)) continue;
    const name = review.required[id];
    const label = append(row, 'label', '');
    const input = document.createElement('input');
    input.dataset.id = id;
    if (name === null) {
      input.type = 'checkbox';
      label.append(input, ' I understand the impact.');
    } else {
      input.type = 'text';
      input.autocomplete = 'off';
      input.spellcheck = false;
      label.append('Type “' + name + '” to confirm. ', input);
    }
  }
  el('execute').disabled = !responses();
  el('cleaner').hidden = true;
  el('scan').hidden = true;
  el('review').hidden = false;
  el('cancel').focus();
}

function closeReview() {
  review = null;
  el('review-items').replaceChildren();
  el('review').hidden = true;
  el('cleaner').hidden = false;
  el('scan').hidden = false;
  if (!busy) {
    setStatus('Review cancelled.');
    el('preview').focus();
  }
}

async function preview() {
  if (busy || !state.planned.size) return;
  busy = true;
  render();
  setStatus('Checking selection…');
  try {
    review = await invoke('preview_cleaner', { ids: [...state.planned], mode: el('mode').value });
    showReview();
    setStatus('Review the selected targets.');
  } catch (error) {
    review = null;
    setStatus('Preview failed. ' + String(error));
  } finally {
    busy = false;
    render();
  }
}

function showResults(outcomes) {
  const list = el('outcomes');
  list.replaceChildren();
  for (const result of outcomes) {
    const target = item(result.id);
    const row = append(list, 'li', '');
    append(row, 'strong', target.label);
    append(row, 'code', target.path);
    const messages = { completed: 'Completed', partial: 'Partially completed', failed: 'Failed', refused: 'Refused' };
    let summary = messages[result.status];
    if (result.status === 'completed' || result.status === 'partial') {
      summary += ' · ' + formatBytes(result.bytes) + ' processed';
    }
    if (result.skipped) summary += ' · ' + result.skipped + ' skipped';
    append(row, 'span', [summary, result.reason].filter(Boolean).join(' · '));
    if (result.logError) append(row, 'p', 'Action log: ' + result.logError);
  }
  el('results').hidden = false;
}

async function execute() {
  if (busy || !review) return;
  const answers = responses();
  if (!answers) return;
  const id = review.id;
  busy = true;
  closeReview();
  render();
  setStatus('Cleaning selected targets…');
  try {
    const outcomes = await invoke('execute_cleaner', { id, responses: answers });
    showResults(outcomes);
    el('results-title').focus();
    busy = false;
    await scan();
  } catch (error) {
    setStatus('Cleanup failed. ' + String(error));
    busy = false;
    render();
    el('preview').focus();
  }
}

document.querySelectorAll('[data-view]').forEach(button => button.addEventListener('click', () => {
  state.view = button.dataset.view;
  render();
}));
el('toggle-plan').addEventListener('click', () => toggle(state.selected));
el('preview').addEventListener('click', preview);
el('execute').addEventListener('click', execute);
el('review-items').addEventListener('input', () => { el('execute').disabled = !responses(); });
el('cancel').addEventListener('click', closeReview);
document.addEventListener('keydown', event => {
  if (event.key === 'Escape' && review) closeReview();
});
el('scan').addEventListener('click', scan);
el('retry').addEventListener('click', () => authorize('retry_authorization'));
el('quit').addEventListener('click', () => invoke('quit'));
authorize('authorization_status');
