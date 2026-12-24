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
const jobs = new Map();
let nextId = 1;
let paused = false;
const quality = $('#quality');
const format = () => $('input[name="format"]:checked').value;
const links = () => link.value.trim().split(/\s+/).filter(Boolean);
$('.formats').onchange = () => {
  quality.disabled = format() === 'audio';
};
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
  $('#cancel').disabled = false;
  $('#retryLogin').hidden = true;
  $('#status').textContent = status;
  meter.removeAttribute('value');
  cancelling = false;
}

function updateAction() {
  const n = links().length;
  $('#goText').textContent =
    scope.value === 'playlist'
      ? 'Review playlist'
      : n > 1
        ? 'Add ' + n + ' to queue'
        : jobs.size
          ? 'Add to queue'
          : 'Download';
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
  if (links().length > 1) direct = mixed = false;
  link.rows = Math.min(3, Math.max(1, link.value.split('\n').length));
  scope.hidden = !mixed;
  scope.value = direct ? 'playlist' : 'single';
  updateAction();
}

scope.onchange = () => {
  feedback();
  updateAction();
};
link.oninput = edit;
link.onkeydown = (event) => {
  if (event.key === 'Enter' && !event.shiftKey && !event.isComposing) {
    event.preventDefault();
    $('form').requestSubmit();
  }
};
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
    const urls = links();
    if (!urls.length) return window.receive({ invalid: 'Paste a YouTube link first.' });
    for (const url of urls) enqueue(url);
    queueSummary();
    if (urls.length > 1) {
      link.value = '';
      edit();
    }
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
  for (const index of items) {
    const entry = playlist.entries[index];
    const box = choices[index];
    box.checked = false;
    box.disabled = true;
    enqueue(link.value, index, entry.position + ' · ' + entry.title, box);
  }
  queueSummary();
};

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

function enqueue(url, index, title, box) {
  const id = nextId++;
  const audio = format() === 'audio';
  const row = document.createElement('div');
  row.className = 'job';
  const details = document.createElement('div');
  const name = document.createElement('strong');
  const label = audio
    ? 'MP3'
    : 'MP4 · ' + (quality.value === 'best' ? 'Best' : quality.value + 'p');
  name.textContent = label + '  ·  ' + (title || url);
  name.title = name.textContent + ' → ' + $('#destination').title;
  const stats = document.createElement('div');
  stats.textContent = 'Queued';
  const bar = document.createElement('progress');
  bar.max = 100;
  bar.hidden = true;
  bar.setAttribute('aria-label', name.textContent);
  details.append(name, stats, bar);
  const retry = document.createElement('button');
  retry.textContent = 'Retry';
  retry.hidden = true;
  const cancel = document.createElement('button');
  cancel.textContent = 'Cancel';
  const job = { row, box, name, label, stats, bar, retry, cancel, state: 'queued' };
  cancel.onclick = () => {
    cancel.disabled = retry.disabled = true;
    job.state = 'cancelling';
    stats.textContent = 'Cancelling…';
    request('canceljob', { id });
  };
  retry.onclick = () => {
    job.state = 'queued';
    row.classList.remove('failed');
    retry.hidden = true;
    cancel.textContent = 'Cancel';
    stats.textContent = 'Queued';
    request('retry', { id });
    queueSummary();
  };
  row.append(details, retry, cancel);
  $('#jobs').append(row);
  jobs.set(id, job);
  request('download', { id, link: url, format: format(), quality: quality.value, index });
}

function queueSummary() {
  const items = [...jobs.values()];
  const active = items.filter((job) => job.state === 'running').length;
  const waiting = items.filter((job) => job.state === 'queued').length;
  const failed = items.filter((job) => job.state === 'failed').length;
  $('#queue').hidden = !items.length && !paused;
  $('.hero').hidden = !$('#queue').hidden;
  $('#queueCount').textContent = [
    active + ' active',
    waiting + ' queued',
    failed && failed + ' failed',
  ]
    .filter(Boolean)
    .join(' · ');
  $('#pause').textContent = paused ? 'Resume queue' : 'Pause queue';
  $('#hold').hidden = !paused;
  $('#stopAll').disabled = !items.length;
  updateAction();
}

$('#pause').onclick = () => request('pause', { paused: !paused });
$('#stopAll').onclick = () => {
  for (const job of jobs.values()) if (!job.cancel.disabled) job.cancel.onclick();
  if (paused) request('pause', { paused: false });
};

function size(bytes) {
  const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB'];
  let i = 0;
  while (bytes >= 1024 && i < units.length - 1) {
    bytes /= 1024;
    i++;
  }
  return bytes.toFixed(i ? 1 : 0) + ' ' + units[i];
}

function progress(job, data) {
  if (data.title != null) {
    if (!job.box) job.name.textContent = job.label + ' · ' + data.title;
    return;
  }
  const { stats, bar } = job;
  bar.hidden = false;
  bar.removeAttribute('value');
  if (data.setup) return (stats.textContent = 'Setting up ' + data.setup + '…');
  if (data === 'processing') return (stats.textContent = 'Finishing file…');
  const t = data.video || data.audio;
  const parts = [data.video ? 'Video' : 'Audio'];
  if (t.percent != null) {
    bar.value = t.percent;
    parts.push(Math.floor(t.percent) + '%');
  }
  if (t.bytes != null)
    parts.push(size(t.bytes) + (t.total ? ' / ' + (t.estimated ? '≈' : '') + size(t.total) : ''));
  if (t.speed != null) parts.push(size(t.speed) + '/s');
  if (t.eta != null) parts.push('ETA ' + (duration(t.eta) || '0:00'));
  stats.textContent = parts.join(' · ');
}

function jobEvent(data) {
  const job = jobs.get(data.job);
  if (!job) return;
  if (data.progress || data.started) {
    if (job.state === 'cancelling') return;
    if (data.progress) return progress(job, data.progress);
    job.state = 'running';
    job.stats.textContent = 'Preparing download…';
    job.bar.hidden = false;
    job.bar.removeAttribute('value');
  } else if (data.error || data.invalid) {
    job.state = 'failed';
    job.row.classList.add('failed');
    job.bar.hidden = true;
    job.stats.textContent = data.error || data.invalid;
    job.retry.hidden = !!data.invalid;
    job.cancel.textContent = 'Remove';
    if (data.verification && !$('#settings').disabled) {
      feedback('YouTube requested verification or limited requests. Resume when ready.', true);
      $('#help').hidden = connected;
    }
  } else if (data.saved || data.cancelled) {
    if (job.box) {
      job.box.disabled = false;
      job.box.checked = !data.saved;
      selection();
    }
    jobs.delete(data.job);
    job.row.remove();
    if (data.saved) {
      addHistory(data.saved, data.index);
      if (!$('#settings').disabled && !paused) {
        feedback('Saved ' + data.saved);
        $('#reveal').hidden = false;
      }
    }
  }
  queueSummary();
}

$('#updates').onclick = () => $('#updateDialog').showModal();
$('#closeUpdates').onclick = () => $('#updateDialog').close();
$('#checkUpdates').onclick = () => request('checkupdates');
$('#installUpdate').onclick = () => request('installupdate');
$('#autoInstall').onchange = () => request('autoinstall', { enabled: $('#autoInstall').checked });

function updateStatus(data) {
  $('#updates').hidden = false;
  if (data.version) $('#version').textContent = 'Siames v' + data.version;
  if ('auto' in data) $('#autoInstall').checked = data.auto;
  if (data.update === 'preference') {
    $('#updateStatus').textContent = 'Couldn’t save your update preference.';
    return;
  }
  const messages = {
    checking: 'Checking for updates…',
    current: 'Siames is up to date.',
    available: 'Siames v' + data.latest + ' is available.',
    waiting: 'Waiting for downloads and sign-in to finish…',
    installing: 'Downloading and verifying the update…',
    installed: 'Update installed. Close and reopen Siames to use it.',
    error: data.reason,
  };
  const badge = $('#updateLabel');
  badge.hidden = !['available', 'waiting', 'installing', 'installed'].includes(data.update);
  badge.textContent =
    data.update === 'installed'
      ? 'Installed'
      : data.update === 'available'
        ? 'Update'
        : 'Updating…';
  $('#updateStatus').textContent = messages[data.update];
  $('#checkUpdates').disabled = !['available', 'current', 'error'].includes(data.update);
  $('#installUpdate').hidden = data.update !== 'available';
}

window.receive = (data) => {
  if (data.update) return updateStatus(data);
  if (data.job != null) return jobEvent(data);
  if ('paused' in data) {
    paused = data.paused;
    return queueSummary();
  }
  if (data.folder) {
    $('#destination').title = data.folder;
    $('#destination').textContent = data.folder.split(/[\\/]/).pop() || '/';
    feedback();
  } else if ('paste' in data) {
    link.value = data.paste;
    edit();
    link.focus();
  } else if (data.progress?.setup) {
    if (!cancelling)
      $('#status').textContent = 'First-time setup · Downloading ' + data.progress.setup + '…';
  } else if (data.missing) {
    feedback(data.missing, true);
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
    } else if (data.cancelled) feedback('Download cancelled');
  }
};
request('ready');
