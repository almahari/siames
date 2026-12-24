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
      append() {},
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
assert.equal(messages.at(-1).index, 0);
assert.equal(messages.at(-1).format, 'audio');
window.receive({ saved: '001 - Test.mp3', index: 0 });
assert.equal(messages.at(-1).index, 2);
const count = messages.length;
window.receive({ error: 'HTTP 429', verification: true });
assert.equal(messages.length, count);
assert.equal(opened, 1, 'Only the selection dialog should have opened');
submit();
assert.equal(control('#count').textContent, '2 of 4 selected');
control('#downloadList').onclick();
assert.equal(messages.at(-1).index, 2);
window.receive({ error: 'Unavailable', unavailable: true });
assert.equal(messages.at(-1).index, 3);
control('#cancel').onclick();
window.receive({ cancelled: true });
assert.equal(messages.at(-1).action, 'cancel');
assert.equal(control('#settings').disabled, false);
assert.match(control('#message').textContent, /cancelled/);
console.log('Passed popup, playlist selection, queue, resume, skip and cancel checks.');
