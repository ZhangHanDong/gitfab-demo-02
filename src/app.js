'use strict';

const form = document.getElementById('create-task');
const draft = document.getElementById('draft');
const list = document.getElementById('tasks');
const statusLine = document.getElementById('status');
const filters = Array.from(document.querySelectorAll('[data-filter]'));
let selected = 'all';
let generation = 0;
let pending;
let draftRevision = 0;

draft.addEventListener('input', () => { draftRevision += 1; });

async function request(path, options = {}) {
  const response = await fetch(path, { cache: 'no-store', ...options });
  if (response.status === 204) return null;
  const value = await response.json();
  if (!response.ok) {
    const messages = { title_empty: '请输入任务内容', title_too_long: '任务不能超过 200 个字符' };
    throw new Error(messages[value.error] || '请求失败，请重试');
  }
  return value;
}

function action(label, method, path) {
  const button = document.createElement('button');
  button.type = 'button';
  button.textContent = label;
  button.addEventListener('click', async () => {
    button.disabled = true;
    try {
      await request(path, { method });
      await selectFilter(selected);
    } catch (error) {
      statusLine.textContent = error.message;
    } finally {
      button.disabled = false;
    }
  });
  return button;
}

function render(view) {
  for (const button of filters) {
    const key = button.dataset.filter;
    document.getElementById(`count-${key}`).textContent = String(view.counts[key]);
  }
  const rows = document.createDocumentFragment();
  for (const task of view.items) {
    const row = document.createElement('li');
    row.dataset.taskId = String(task.id);
    const title = document.createElement('span');
    title.textContent = task.title;
    row.append(title);
    if (task.completed) {
      row.className = 'done';
    } else {
      row.append(action('完成', 'POST', `/tasks/${task.id}/complete`));
    }
    row.append(action('删除', 'DELETE', `/tasks/${task.id}`));
    rows.append(row);
  }
  list.replaceChildren(rows);
  statusLine.textContent = view.items.length ? '' : '当前筛选下暂无任务';
}

async function loadView(filter, token) {
  try {
    const view = await request(`/tasks/view/${filter}`);
    if (token !== generation) return false;
    render(view);
    return true;
  } catch (error) {
    if (token === generation) statusLine.textContent = error.message;
    return false;
  }
}

function selectFilter(filter) {
  selected = filter;
  for (const button of filters) {
    button.setAttribute('aria-pressed', String(button.dataset.filter === filter));
  }
  statusLine.textContent = '正在加载…';
  pending = loadView(filter, ++generation);
  return pending;
}

for (const button of filters) {
  button.addEventListener('click', () => selectFilter(button.dataset.filter));
}

form.addEventListener('submit', async event => {
  event.preventDefault();
  const submit = form.querySelector('button[type="submit"]');
  if (submit.disabled) return;
  const title = draft.value;
  const revision = draftRevision;
  submit.disabled = true;
  try {
    await request('/tasks', {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ title })
    });
    if (draftRevision === revision && draft.value === title) draft.value = '';
    await selectFilter(selected);
  } catch (error) {
    statusLine.textContent = error.message;
  } finally {
    submit.disabled = false;
  }
});

async function testChineseDraft() {
  const output = document.getElementById('regression');
  output.hidden = false;
  const original = draft.value;
  const sample = '  尚未提交的中文草稿：整理清单，明天核对！  ';
  try {
    output.dataset.result = 'running';
    const snapshot = await request('/tasks');
    const expected = {
      all: snapshot,
      open: snapshot.filter(task => !task.completed),
      done: snapshot.filter(task => task.completed)
    };
    draft.value = sample;
    draft.dispatchEvent(new Event('input', { bubbles: true }));
    for (const key of ['all', 'open', 'done', 'all']) {
      const button = filters.find(item => item.dataset.filter === key);
      const previous = pending;
      button.click();
      if (pending === previous || !(await pending)) throw new Error(`筛选未加载：${key}`);
      if (button.getAttribute('aria-pressed') !== 'true' || selected !== key) {
        throw new Error(`筛选未切换：${key}`);
      }
      for (const name of ['all', 'open', 'done']) {
        const control = filters.find(item => item.dataset.filter === name);
        const count = document.getElementById(`count-${name}`);
        if (control.getAttribute('aria-pressed') !== String(name === key)) {
          throw new Error(`筛选选中状态错误：${key}/${name}`);
        }
        if (count.textContent !== String(expected[name].length)) {
          throw new Error(`全局计数错误：${key}/${name}`);
        }
      }
      const rows = Array.from(document.querySelectorAll('#tasks > li'));
      if (rows.length !== expected[key].length) {
        throw new Error(`列表长度错误：${key}`);
      }
      rows.forEach((row, index) => {
        const task = expected[key][index];
        if (row.dataset.taskId !== String(task.id) ||
            row.querySelector('span').textContent !== task.title ||
            row.classList.contains('done') !== task.completed) {
          throw new Error(`任务顺序、标题或完成状态错误：${key}/${index}`);
        }
      });
      if (statusLine.textContent !== (rows.length ? '' : '当前筛选下暂无任务')) {
        throw new Error(`空列表提示错误：${key}`);
      }
      const current = document.getElementById('draft');
      if (current !== draft || current.value !== sample) {
        throw new Error(`中文草稿发生变化：${key}`);
      }
      const unchanged = await request('/tasks');
      if (JSON.stringify(unchanged) !== JSON.stringify(snapshot)) {
        throw new Error(`筛选后原清单发生变化：${key}`);
      }
    }
    output.dataset.result = 'pass';
    output.textContent = '通过：三种筛选的列表、顺序和全局计数正确，原清单与未提交中文草稿均未改变';
  } catch (error) {
    output.dataset.result = 'fail';
    output.textContent = error.message;
    throw error;
  } finally {
    if (draft.value === sample) draft.value = original;
  }
}

if (location.hash === '#test-chinese-draft') {
  void testChineseDraft();
} else {
  void selectFilter('all');
}
