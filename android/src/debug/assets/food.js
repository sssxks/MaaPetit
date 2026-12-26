import { dishRows, editDishLevels, miracle, parseDishScan, planDishes } from './dishPlan.js';

const $ = id => document.getElementById(id);
const fmt = value => value.toLocaleString('zh-CN');
const node = (tag, text, className) => {
  const el = document.createElement(tag);
  if (text !== undefined) el.textContent = text;
  if (className) el.className = className;
  return el;
};
const notice = message => {
  $('message').textContent = message;
  $('message').hidden = !message;
};
$('back').onclick = () => Glenn.back();
$('scan').onclick = $('rescan').onclick = () => Glenn.scan();

function planner(inventory) {
  const { dishes, time, scan, skipped } = inventory;
  const values = { ratio: '2', reserve: '5000' };
  let mode = 'ratio';
  let edits = new Map();
  const value = $('value');
  $('planner').hidden = $('summary').hidden = $('rescan').hidden = false;
  $('stamp').textContent = new Date(time).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' }) +
    ' 扫描 · ' + dishes.length + ' 格 · 跳过 ' + skipped + ' 格';

  function choose(next) {
    mode = next;
    for (const id of Object.keys(values)) $(id).setAttribute('aria-pressed', String(mode === id));
    const ratio = mode === 'ratio';
    value.step = ratio ? '0.1' : '1';
    value.value = values[mode];
    value.inputMode = ratio ? 'decimal' : 'numeric';
    $('criterion').textContent = ratio ? '保留性价比不低于' : '至少保留的力气';
    render();
  }
  $('ratio').onclick = () => choose('ratio');
  $('reserve').onclick = () => choose('reserve');
  $('buff').onchange = $('miracle').onchange = () => render();
  value.oninput = () => { values[mode] = value.value; render(); };
  $('reset').onclick = () => { edits.clear(); render(); };

  function amount(level, label) {
    const box = node('div', undefined, 'stepper');
    const minus = node('button', '−');
    const plus = node('button', '+');
    const quantity = node('input');
    quantity.type = 'number';
    quantity.inputMode = 'numeric';
    quantity.min = '0';
    quantity.max = String(level.owned);
    quantity.value = String(level.sell);
    quantity.setAttribute('aria-label', label + '待售份数');
    minus.setAttribute('aria-label', '减少' + label);
    plus.setAttribute('aria-label', '增加' + label);
    minus.disabled = level.sell === 0;
    plus.disabled = level.sell === level.owned;
    const set = n => {
      if (!Number.isFinite(n)) n = level.sell;
      edits = editDishLevels(edits, [level], Math.max(0, Math.min(level.owned, Math.trunc(n))));
      render();
    };
    quantity.onfocus = () => quantity.select();
    quantity.onchange = () => set(quantity.valueAsNumber);
    quantity.onkeydown = event => { if (event.key === 'Enter') quantity.blur(); };
    minus.onclick = () => set(level.sell - 1);
    plus.onclick = () => set(level.sell + 1);
    box.classList.toggle('manual', level.parts.some(p => edits.has(p.key)));
    box.append(minus, quantity, plus);
    return box;
  }

  function item(row, locked) {
    const { dish, levels } = row;
    const article = node('article');
    const head = node('div', undefined, 'rowHead');
    head.append(node('strong', dish.name));
    if (dish.perfect) head.append(node('span', '完美', 'gold'));
    if (dish.buff) head.append(node('span', '增益'));
    head.append(node('small', '力气 +' + dish.stamina));
    article.append(head);
    for (const level of levels.slice().reverse()) {
      const line = node('div', undefined, 'level');
      const detail = node('div', level.price + ' 金币 · 共 ' + level.owned + ' 份');
      detail.append(node('small', level.ratio.toFixed(2) + ' 力气 / 金币'));
      line.append(detail, locked ? node('span', '全部保留', 'amount')
        : amount(level, dish.name + level.price + '金币'));
      article.append(line);
    }
    return article;
  }

  function render() {
    const valid = value.value !== '' && value.validity.valid && Number.isFinite(value.valueAsNumber);
    const threshold = valid ? value.valueAsNumber : 0;
    const keep = new Set(dishes.filter(d => ($('buff').checked && d.buff)
      || ($('miracle').checked && miracle.has(d.name))).map(d => d.slot));
    const plan = planDishes(dishes, { mode, value: threshold }, keep, edits);
    const reserve = mode === 'reserve' ? threshold : 0;
    const warning = !valid ? '请输入有效的保留值' : plan.stamina < reserve ? '保留力气不足，请减少待售份数' : '';
    $('warning').hidden = !warning;
    $('warning').textContent = warning;
    $('reset').hidden = !edits.size;
    $('select').disabled = !!warning || !plan.count;
    $('select').onclick = () => {
      if (!warning && plan.count) Glenn.select(JSON.stringify({ scan, sell: plan.sell, reserve }));
    };
    for (const key of ['count', 'coins', 'stamina']) $(key).textContent = valid ? fmt(plan[key]) : '—';
    const rows = dishRows(plan.groups).reverse();
    $('rows').replaceChildren(...rows.map(row => item(row, keep.has(row.dish.slot))));
  }
  choose('ratio');
}

try {
  const { inventory, message } = JSON.parse(Glenn.state());
  if (!inventory?.dishes?.length) {
    $('intro').hidden = false;
    if (message) {
      $('intro').querySelector('button').before($('message'));
      notice(message);
    }
  } else {
    planner(parseDishScan(JSON.stringify(inventory)));
    if (message && !message.startsWith('已识别')) {
      $('rows').before($('message'));
      $('message').classList.toggle('done', message.startsWith('已勾选') || message.startsWith('已核对'));
      notice(message);
    }
  }
} catch {
  $('intro').hidden = false;
  notice('上次的记录无法读取，请重新扫描。');
}
