// Exercise the IPC response handler without a browser or a real account.
const fs = require('node:fs');
const vm = require('node:vm');
const assert = require('node:assert/strict');
const controls = new Map();
let opened = 0;
function control(id) {
  if (!controls.has(id))
    controls.set(id, {
      classList: { toggle() {}, remove() {}, add() {} },
      children: [],
      append(...nodes) {
        this.children.push(...nodes);
      },
      setAttribute() {},
      remove() {
        this.removed = true;
      },
      prepend() {},
      removeAttribute() {},
      replaceChildren() {},
      close() {},
      focus() {},
      showModal() {
        opened++;
      },
    });
  return controls.get(id);
}
const messages = [];
const window = {
  ipc: {
    postMessage(raw) {
      messages.push(JSON.parse(raw));
    },
  },
};
const document = {
  createElement: () => control(Symbol()),
  createDocumentFragment: () => control(Symbol()),
  querySelector: (id) => (id === 'dialog[open]' ? null : control(id)),
};
vm.runInNewContext(fs.readFileSync('ui/app.js', 'utf8'), {
  window,
  document,
  URL,
  Option: function () {},
});
for (let i = 0; i < 2; i++) {
  window.receive({
    error: 'YouTube requested verification',
    verification: true,
    browsers: [{ name: 'Microsoft Edge', id: 'edge' }],
  });
}
assert.equal(opened, 0, 'Verification errors must stay inline');
control('#login').onclick();
assert.equal(messages.at(-1).action, 'login');
assert.notEqual(control('#cancel').hidden, true, 'Sign-in must be cancellable');
assert.equal(control('#retryLogin').hidden, false);
control('#retryLogin').onclick();
assert.equal(messages.at(-1).action, 'retrylogin');
control('#cancel').onclick();
assert.equal(messages.at(-1).action, 'cancel');
window.receive({ loginClosed: true });
assert.equal(control('#retryLogin').hidden, true);
control('#login').onclick();
window.receive({ error: 'Sign-in timed out.' });
assert.equal(control('#working').hidden, true);
assert.match(control('#message').textContent, /timed out/);
assert.equal(control('#settings').disabled, false);
control('#login').onclick();
window.receive({ connected: true });
assert.equal(control('#accountName').textContent, 'Sign out');
assert.equal(control('#working').hidden, true);
control('#account').onclick();
assert.equal(messages.at(-1).action, 'logout');
window.receive({ connected: false });
const input = control('#url');
const submit = () => control('form').onsubmit({ preventDefault() {} });
input.value = 'https://www.youtube.com/watch?v=a_B-c012345&list=PL123';
input.oninput();
assert.equal(control('#scope').value, 'single');
assert.equal(control('#scope').hidden, false);
input.value = 'https://www.youtube.com/playlist?list=PL123';
input.oninput();
assert.equal(control('#goText').textContent, 'Review playlist');
control('input[name="format"]:checked').value = 'audio';
submit();
assert.equal(messages.at(-1).action, 'preview');
window.receive({
  playlist: {
    title: 'Test',
    entries: [true, false, true, true].map((available, i) => ({
      available,
      title: 'Example',
      position: i + 1,
    })),
  },
});
assert.equal(control('#count').textContent, '3 of 4 selected');
const all = control('#all');
all.checked = false;
all.onchange();
assert.equal(control('#downloadList').disabled, true);
all.checked = true;
all.onchange();
control('#downloadList').onclick();
const batch = messages.slice(-3);
assert.deepEqual(
  batch.map((job) => job.index),
  [0, 2, 3],
);
assert.ok(batch.every((job) => job.format === 'audio'));
assert.equal(control('#settings').disabled, false);
window.receive({ job: 1, started: true });
window.receive({ job: 2, started: true });
assert.match(control('#queueCount').textContent, /2 active · 1 queued/);
const [first, second, third] = control('#jobs').children;
window.receive({
  job: 2,
  progress: { audio: { percent: 32.1, bytes: 1048576, total: 3145728, speed: 1024, eta: 62 } },
});
assert.equal(
  second.children[0].children[1].textContent,
  'Audio · 32% · 1.0 MiB / 3.0 MiB · 1.0 KiB/s · ETA 1:02',
);
assert.equal(first.children[0].children[1].textContent, 'Preparing download…');
window.receive({ job: 2, saved: '003 - Test.mp3', index: 0 });
assert.equal(second.removed, true);
window.receive({ paused: true });
window.receive({ job: 1, error: 'HTTP 429', verification: true });
assert.equal(control('#help').hidden, false);
assert.equal(opened, 1, 'Only the selection dialog should have opened');
first.children[1].onclick();
assert.deepEqual(messages.at(-1), { action: 'retry', id: 1 });
control('#pause').onclick();
assert.deepEqual(messages.at(-1), { action: 'pause', paused: false });
window.receive({ paused: false });
third.children[2].onclick();
assert.deepEqual(messages.at(-1), { action: 'canceljob', id: 3 });
window.receive({ job: 3, cancelled: true });
window.receive({ job: 1, error: 'Unavailable', unavailable: true });
first.children[2].onclick();
window.receive({ job: 1, cancelled: true });
submit();
assert.equal(control('#count').textContent, '2 of 4 selected');
control('#closeList').onclick();
control('input[name="format"]:checked').value = 'video';
control('#quality').value = '2160';
input.value = 'https://youtu.be/AbcDef12345\nhttps://youtu.be/a_B-c012345';
input.oninput();
submit();
assert.deepEqual(
  messages.slice(-2).map((job) => job.link),
  ['https://youtu.be/AbcDef12345', 'https://youtu.be/a_B-c012345'],
);
assert.ok(messages.slice(-2).every((job) => job.quality === '2160' && job.format === 'video'));
control('#stopAll').onclick();
assert.deepEqual(
  messages.slice(-2).map((job) => job.id),
  [4, 5],
);
console.log('Passed sign-in, playlist, concurrent transfers, retry and queue controls.');
window.receive({ update: 'checking', version: '0.2.0', auto: false });
assert.equal(control('#updates').hidden, false);
assert.equal(control('#checkUpdates').disabled, true);
window.receive({ update: 'available', latest: '0.3.0' });
assert.equal(control('#installUpdate').hidden, false);
control('#installUpdate').onclick();
assert.deepEqual(messages.at(-1), { action: 'installupdate' });
control('#autoInstall').checked = true;
control('#autoInstall').onchange();
assert.deepEqual(messages.at(-1), { action: 'autoinstall', enabled: true });
window.receive({ update: 'waiting' });
assert.equal(control('#installUpdate').hidden, true);
window.receive({ update: 'installed' });
assert.match(control('#updateStatus').textContent, /reopen/);
window.receive({ update: 'error', reason: 'Verification failed' });
assert.equal(control('#checkUpdates').disabled, false);
assert.equal(control('#updateStatus').textContent, 'Verification failed');
console.log('Passed update availability, install, preference and error checks.');
