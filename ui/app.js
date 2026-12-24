const $ = (selector) => document.querySelector(selector);
const request = (action, data = {}) => window.ipc.postMessage(JSON.stringify({ action, ...data }));
const link = $('#url');
const meter = $('progress');
const scope = $('#scope');
const list = $('#playlist');
const account = $('#accountDialog');
const historyDialog = $('#historyDialog');
let connected = false;
let playlist = null;
let choices = [];
let queue = null;
let cancelling = false;

function feedback(message = '', problem = false) {
  $('#message').textContent = message;
  $('.feedback').classList.toggle('problem', problem);
  $('#reveal').hidden = true;
  $('#help').hidden = true;
  $('#urlBox').classList.remove('invalid');
  link.removeAttribute('aria-invalid');
}

function busy(value, status = 'Preparing download…') {
  $('#settings').disabled = value;
  $('#account').disabled = value;
  $('#go').hidden = value;
  $('#working').hidden = !value;
  $('#current').hidden = true;
  $('#cancel').disabled = false;
  $('#retryLogin').hidden = true;
  $('#status').textContent = status;
  meter.removeAttribute('value');
  cancelling = false;
}

function updateAction() {
  $('#goText').textContent = scope.value === 'playlist' ? 'Review playlist' : 'Download';
}

function edit() {
  playlist = null;
  choices = [];
  feedback();
  $('#clear').hidden = !link.value;
  const raw = link.value.trim();
  let direct = false;
  let mixed = false;
  try {
    const url = new URL(raw.includes('://') ? raw : 'https://' + raw);
    direct = url.pathname.replace(/\/+$/, '') === '/playlist';
    mixed = !direct && !!url.searchParams.get('list');
  } catch {}
  scope.hidden = !mixed;
  scope.value = direct ? 'playlist' : 'single';
  updateAction();
}

scope.onchange = () => {
  feedback();
  updateAction();
};
link.oninput = edit;
$('#clear').onclick = () => {
  link.value = '';
  edit();
  link.focus();
};
$('#paste').onclick = () => request('paste');
$('#change').onclick = () => request('folder');
$('#showHistory').onclick = () => historyDialog.showModal();
$('#dismiss').onclick = () => historyDialog.close();
$('#cancel').onclick = () => {
  cancelling = true;
  $('#cancel').disabled = true;
  $('#status').textContent = 'Cancelling…';
  request('cancel');
};

$('#account').onclick = $('#help').onclick = () => {
  if (connected) request('logout');
  else account.showModal();
};
$('#closeAccount').onclick = $('#stayGuest').onclick = () => account.close();
$('#retryLogin').onclick = () => request('retrylogin');
$('#login').onclick = () => {
  account.close();
  busy(true, 'Waiting for Google verification…');
  $('#retryLogin').hidden = false;
  feedback('Already approved on your phone? If the window stalls, click Retry sign-in.');
  request('login');
};

$('form').onsubmit = (event) => {
  event.preventDefault();
  if ($('#settings').disabled) return;
  feedback();
  if (scope.value === 'playlist') {
    if (playlist) return showList();
    busy(true, 'Loading playlist…');
    request('preview', { link: link.value });
  } else {
    busy(true);
    request('download', { link: link.value, format: $('input[name="format"]:checked').value });
  }
};

function duration(seconds) {
  if (!seconds) return '';
  const minutes = Math.floor(seconds / 60);
  const pad = (n) => String(n).padStart(2, '0');
  return (
    (minutes >= 60 ? Math.floor(minutes / 60) + ':' + pad(minutes % 60) : minutes) +
    ':' +
    pad(Math.floor(seconds % 60))
  );
}

function renderList(data) {
  playlist = data;
  $('#listTitle').textContent = data.title;
  const rows = document.createDocumentFragment();
  choices = data.entries.map((entry) => {
    const row = document.createElement('label');
    row.className = 'item';
    const box = document.createElement('input');
    box.type = 'checkbox';
    box.checked = entry.available;
    box.disabled = !entry.available;
    box.onchange = selection;
    row.append(box);
    const fields = {
      number: entry.position,
      name: entry.title,
      length: entry.available ? duration(entry.duration) : '—',
    };
    for (const [key, value] of Object.entries(fields)) {
      const text = document.createElement('span');
      text.className = key;
      text.dir = 'auto';
      text.textContent = value;
      row.append(text);
    }
    rows.append(row);
    return box;
  });
  $('#entries').replaceChildren(rows);
  $('#entries').scrollTop = 0;
  showList();
}

function selection() {
  const count = choices.filter((box) => box.checked).length;
  const available = choices.filter((box) => !box.disabled).length;
  $('#count').textContent = count + ' of ' + choices.length + ' selected';
  $('#all').checked = count === available;
  $('#all').indeterminate = count > 0 && count < available;
  $('#downloadList').disabled = !count;
  const format = $('input[name="format"]:checked').value === 'audio' ? 'MP3' : 'MP4';
  $('#downloadList').textContent = 'Download ' + count + ' · ' + format;
}

function showList() {
  selection();
  list.showModal();
}
$('#all').onchange = () => {
  for (const box of choices) if (!box.disabled) box.checked = $('#all').checked;
  selection();
};
$('#closeList').onclick = $('#back').onclick = () => list.close();
$('#downloadList').onclick = () => {
  const items = choices.flatMap((box, index) => (box.checked && !box.disabled ? [index] : []));
  if (!items.length) return;
  list.close();
  feedback();
  queue = {
    items,
    cursor: 0,
    saved: 0,
    skipped: 0,
    format: $('input[name="format"]:checked').value,
  };
  nextItem();
};

function nextItem() {
  busy(true);
  const index = queue.items[queue.cursor];
  $('#current').hidden = false;
  $('#current').textContent =
    queue.cursor + 1 + ' of ' + queue.items.length + ' · ' + playlist.entries[index].title;
  request('download', { link: link.value, format: queue.format, index });
}

function endQueue(reason = '', problem = false) {
  const summary =
    queue.saved +
    ' of ' +
    queue.items.length +
    ' saved' +
    (queue.skipped ? ' · ' + queue.skipped + ' unavailable' : '');
  queue = null;
  busy(false);
  feedback(summary + (reason ? '. ' + reason : ''), problem);
}

function addHistory(name, index) {
  const reveal = () => {
    historyDialog.close();
    request('reveal', { index });
  };
  $('#reveal').onclick = reveal;
  $('#empty').hidden = true;
  const row = document.createElement('li');
  const file = document.createElement('span');
  file.title = file.textContent = name;
  const button = document.createElement('button');
  button.textContent = 'Show in Finder';
  button.onclick = reveal;
  row.append(file, button);
  $('ol').prepend(row);
}

function itemFinished(data) {
  if (data.saved) {
    addHistory(data.saved, data.index);
    choices[queue.items[queue.cursor]].checked = false;
    queue.saved++;
  } else if (data.unavailable) {
    queue.skipped++;
  }
  if (data.cancelled || cancelling) return endQueue('Download cancelled.');
  if (data.invalid || (data.error && !data.unavailable)) {
    endQueue(data.invalid || data.error, true);
    $('#help').hidden = connected || !data.verification;
    return;
  }
  if (++queue.cursor < queue.items.length) nextItem();
  else endQueue();
}

window.receive = (data) => {
  if (data.folder) {
    $('#destination').title = data.folder;
    $('#destination').textContent = data.folder.split('/').pop() || '/';
    feedback();
  } else if ('paste' in data) {
    link.value = data.paste;
    edit();
    link.focus();
  } else if ('progress' in data) {
    if (cancelling) return;
    if (data.progress.setup) {
      $('#status').textContent = 'First-time setup · Downloading ' + data.progress.setup + '…';
      meter.removeAttribute('value');
    } else if (data.progress === 'processing') {
      $('#status').textContent = 'Finishing file…';
      meter.removeAttribute('value');
    } else {
      const stream = 'audio' in data.progress ? 'audio' : 'video';
      const percent = data.progress[stream];
      $('#status').textContent = 'Downloading ' + stream + ' · ' + Math.floor(percent) + '%';
      meter.value = percent;
    }
  } else if (data.missing) {
    feedback(data.missing, true);
  } else if (queue) {
    itemFinished(data);
  } else {
    busy(false);
    if ('connected' in data) {
      connected = data.connected;
      $('#accountName').textContent = connected ? 'Sign out' : 'Sign in';
      $('#account').classList.toggle('connected', connected);
      if (!connected) {
        playlist = null;
        choices = [];
        $('#entries').replaceChildren();
        $('#listTitle').textContent = '';
      }
      feedback(connected ? 'Signed in for this session.' : 'Signed out.');
    } else if (data.loginClosed) {
      feedback('Sign-in window closed.');
    } else if (data.playlist) {
      renderList(data.playlist);
    } else if (data.invalid) {
      feedback(data.invalid, true);
      link.setAttribute('aria-invalid', 'true');
      $('#urlBox').classList.add('invalid');
      link.focus();
    } else if (data.error) {
      feedback(data.error, true);
      $('#help').hidden = connected || !data.verification;
    } else if (data.saved) {
      feedback('Download complete');
      addHistory(data.saved, data.index);
      $('#reveal').hidden = false;
    } else if (data.cancelled) feedback('Download cancelled');
  }
};
request('ready');
