'use strict';

const names = ['粉月季', '蓝月季', '黄百合'];
const palette = ['pink', 'blue', 'gold'];
const byId = id => document.getElementById(id);
const board = byId('board');
const colors = byId('colors');
let scanning = false;
const actions = byId('actions');
const rows = 5, cols = 5;
const sample = [
  0, null, 1, null, 0,
  null, 1, null, 1, null,
  2, null, 0, null, 2,
  null, 1, null, 1, null,
  0, null, 2, null, 0
];
let cells, stock, brush, trial;
const placed = new Set();
const skipped = new Set();

function reset() {
  cells = sample.map(index => names[index] || null);
  stock = [6, 5, 4];
  brush = 0;
  placed.clear();
  skipped.clear();
  trial = null;
  render();
}

function invoke(method, request) {
  const reply = JSON.parse(window.Flower[method](JSON.stringify(request)));
  if (reply.error) throw new Error(reply.error);
  return reply;
}

function button(text, run) {
  const node = document.createElement('button');
  node.textContent = text;
  node.onclick = run;
  return node;
}

function flower(index) {
  return '<svg aria-hidden="true" class="' + palette[index] + '"><use href="#bloom"/></svg>';
}

function tile(index) {
  return '第 ' + (Math.floor(index / cols) + 1) + ' 行第 ' + (index % cols + 1) + ' 列';
}

function buildEditor() {
  sample.forEach((_, index) => {
    board.append(button('', () => {
      cells[index] = cells[index] === names[brush] ? null : names[brush];
      render();
    }));
  });
  names.forEach((name, i) => {
    const row = document.createElement('div');
    row.className = 'row';
    const select = button(name, () => { brush = i; render(); });
    select.className = 'choose';
    select.insertAdjacentHTML('afterbegin', flower(i));
    const quantity = document.createElement('div');
    quantity.className = 'quantity';
    const adjust = delta => {
      const change = button(delta > 0 ? '+' : '−', () => { stock[i] += delta; render(); });
      change.setAttribute('aria-label', (delta > 0 ? '增加' : '减少') + name + '库存');
      return change;
    };
    quantity.append(adjust(-1), document.createElement('span'), adjust(1));
    row.append(select, document.createElement('b'), quantity);
    colors.append(row);
  });
}

function message(title, detail, error = false) {
  byId('state').textContent = title;
  byId('detail').textContent = detail;
  byId('state').parentElement.classList.toggle('error', error);
}

function updateEditor(required) {
  const locked = trial !== null;
  byId('scan').disabled = locked || scanning;
  cells.forEach((name, i) => {
    const node = board.children[i];
    const mark = placed.has(i) ? 'done' : skipped.has(i) ? 'skip' : '';
    node.className = locked && trial.index === i ? 'current' : mark;
    node.innerHTML = name ? flower(names.indexOf(name)) : '';
    node.disabled = locked || !!mark;
    const status = {done: '已摆放', skip: '已跳过'}[mark] || '';
    node.setAttribute('aria-label', tile(i) + (name || '空地') + status);
  });
  names.forEach((name, i) => {
    const [select, needed, quantity] = colors.children[i].children;
    select.disabled = locked;
    select.setAttribute('aria-pressed', String(brush === i));
    needed.textContent = required.get(name) || 0;
    needed.classList.toggle('shortage', stock[i] < Number(needed.textContent));
    const [less, value, more] = quantity.children;
    less.disabled = locked || stock[i] === 0;
    value.textContent = stock[i];
    more.disabled = locked || stock[i] >= 99;
  });
  byId('hint').textContent = locked ? tile(trial.index) + '  ' + cells[trial.index] :
      placed.size || skipped.size ? '已摆 ' + placed.size + ' 株，跳过 ' + skipped.size + ' 格' :
      '选好花色，点格子种下或移除';
  byId('size').textContent = rows + ' × ' + cols;
}

function plan() {
  const pending = cells.map((name, i) => placed.has(i) || skipped.has(i) ? null : name);
  if (!pending.some(Boolean)) {
    const complete = placed.size || skipped.size;
    message(complete ? '演练结束' : '花田是空的', complete ? '可以继续编辑空格或恢复示例。' : '点击上方格子添加花朵。');
    return;
  }
  const request = {names, params: {rows, cols, cells: pending}};
  const summary = invoke('plan', request);
  updateEditor(new Map(summary.required));
  const page = names.map((name, i) => [name, stock[i]]);
  const inventory = page.filter(([, count]) => count > 0).map(([name, count]) => [name, false, count]);
  const checked = invoke('plan', { ...request, inventory, page });
  const name = names[checked.card];
  const target = checked.targets.find(t => t.name === name);
  const index = target.row * cols + target.col;
  message('库存充足，还需摆放 ' + checked.targets.length + ' 株', '下一格为' + tile(index) + '的' + name + '。');
  actions.append(button('试摆一格', () => {
    trial = { index, card: checked.card, before: stock[checked.card], events: [], required: summary.required };
    render();
  }));
}

function send(text, event) {
  actions.append(button(text, () => { trial.events.push(event); render(); }));
}

function replay() {
  const {before, events, index, card} = trial;
  const state = invoke('step', {before, events});
  switch (state.action) {
    case 'drag': {
      const layout = invoke('touch', {view: [0,0,1920,1080], fullscreen: false,
        action: {op: 'layout', rows, cols, center: [640,360], right: [60,0], down: [0,60]}});
      const point = layout.sites[index].touch;
      message(state.retry ? '已收回，原格重试第 ' + state.retry + ' 次' : '模拟拖到高亮格',
          '在 1920 × 1080 画面中触摸 (' + point.join(', ') + ')。选择预览结果。');
      send('绿框松手', 'released');
      send('红框', 'blocked');
      send('看不清', 'unreadable');
      return;
    }
    case 'check_recall':
      message('等待收回确认', '先核对原花卡和数量，确认后才能继续。');
      send('已收回，仍有 ' + before + ' 株', 'recalled');
      return;
    case 'observe':
      message(state.attempt ? '再次核对落位' : '已松手，核对落位', '选择模拟画面与库存的变化。');
      send('落位且少一株', {tile: 'changed', stack: before === 1 ? 'missing' : before - 1});
      send('均未变化', {tile: 'unchanged', stack: before});
      return;
  }
  if (state.result === 'placed' || state.result === 'skipped') {
    if (state.result === 'placed') {
      placed.add(index);
      stock[card]--;
    } else {
      skipped.add(index);
    }
    trial = null;
    render();
  } else if (state.result === 'no_preview') {
    message('未读清预览，已收回', '本格没有消耗库存。', true);
    actions.append(button('返回排阵', () => { trial = null; render(); }));
  } else {
    message('落位结果未知，已停止', '松手后无法确认是否种下，需要人工核对。请恢复示例重新演练。', true);
  }
}

function render() {
  actions.textContent = '';
  updateEditor(new Map(trial ? trial.required : []));
  try {
    if (trial) replay();
    else plan();
  } catch (error) {
    message('暂时无法摆放', error.message, true);
  }
}

const readings = byId('readings');
byId('dismiss').onclick = () => readings.close();

function reportScan(result) {
  scanning = false;
  byId('scan').disabled = trial !== null;
  byId('scan').textContent = '识别截图';
  if (result === '') return;
  const list = byId('cards');
  list.textContent = '';
  const apply = byId('apply');
  apply.hidden = true;
  apply.onclick = null;
  let note = '没有找到完整花卡。请选择横屏花卉仓库截图，保留底部卡片栏。';
  if (typeof result === 'string') {
    note = result;
  } else if (result.length) {
    for (const card of result) {
      const row = document.createElement('div');
      const value = document.createElement('b');
      row.textContent = card ? card[0] + (card[1] ? ' 花苞' : ' 盛开') : '未识别花色';
      value.textContent = card && card[2] ? card[2] + ' 株' : '未读清';
      row.append(value);
      list.append(row);
    }
    try {
      const {stock: totals} = invoke('stock', result.filter(Boolean));
      const matches = totals.filter(([name]) => names.includes(name));
      if (matches.length && !trial) {
        note = '仅用这张截图的可读数量替换' + matches.map(([name]) => name).join('、') + '。其他花色不变。';
        apply.hidden = false;
        apply.onclick = () => {
          for (const [name, count] of matches) stock[names.indexOf(name)] = count;
          readings.close();
          render();
        };
      } else {
        note = '本页没有可更新的示例花色，模拟库存保持不变。';
      }
    } catch (error) {
      note = error.message;
    }
  }
  byId('scanNote').textContent = note;
  readings.showModal();
}

byId('scan').onclick = () => {
  scanning = true;
  byId('scan').disabled = true;
  byId('scan').textContent = '读取中';
  try {
    window.Flower.pickScreenshot();
  } catch (error) {
    reportScan('请在 Android 样例中选择横屏花卉仓库截图。');
  }
};

byId('reset').onclick = reset;
buildEditor();
reset();
