// The display of Terminal view (first party). Runs inside the sandboxed iframe served by /terminal-frame,
// after the vendored xterm.js and its fit addon. It only talks to its parent by postMessage.
// The parent sends {kind:'output', bytes, replay}, {kind:'reset'}, {kind:'key', name} and
// {kind:'ctrl', on}; this sends {kind:'ready'}, {kind:'input', text}, {kind:'size', cols, rows},
// {kind:'ctrl', on} and {kind:'leave'}. It never sees the token, and never takes the focus by itself.
(function () {
  'use strict';
  var KEYS = { esc: '\x1b', tab: '\t', 'shift-tab': '\x1b[Z' };
  var ARROWS = { up: 'A', down: 'B', right: 'C', left: 'D' };
  // Titles and icon names, hyperlinks and the clipboard: output changes nothing around its text.
  var IGNORED_COMMANDS = [0, 1, 2, 8, 52];
  // The limit of the server.
  var MAX_SIDE = 1000;

  var box = document.getElementById('terminal');
  var terminal = new Terminal({
    fontFamily: '"JetBrains Mono", ui-monospace, "SF Mono", SFMono-Regular, Menlo, Consolas, monospace',
    fontSize: window.innerWidth < 600 ? 12 : 13,
    logLevel: 'off',
    scrollback: 5000,
    theme: { background: '#0b0b0e', foreground: '#e4e4e7', cursor: '#e4e4e7' },
  });
  var fit = new FitAddon.FitAddon();
  var replaying = 0;
  var ctrl = false;
  var size = '';

  function send(message) {
    window.parent.postMessage(message, '*');
  }

  function setCtrl(on) {
    if (ctrl === on) return;
    ctrl = on;
    send({ kind: 'ctrl', on: on });
  }

  /** The control character of a typed one: Ctrl+C is 3. Others stay as they are. */
  function control(typed) {
    var code = typed.toUpperCase().charCodeAt(0);
    if (code === 32) return '\x00';
    return code >= 64 && code <= 95 ? String.fromCharCode(code - 64) : typed;
  }

  // Also the answers of the terminal to questions of a program.
  terminal.onData(function (text) {
    // A question in old output was answered long ago: now the answer would reach the shell as typed text.
    if (replaying > 0) return;
    if (ctrl && text.length === 1) {
      setCtrl(false);
      text = control(text);
    }
    send({ kind: 'input', text: text });
  });

  function write(bytes, replay) {
    if (!replay) return terminal.write(bytes);
    replaying += 1;
    terminal.write(bytes, function () {
      replaying -= 1;
    });
  }

  function press(name) {
    if (Object.hasOwn(KEYS, name)) send({ kind: 'input', text: KEYS[name] });
    else if (Object.hasOwn(ARROWS, name)) {
      send({ kind: 'input', text: (terminal.modes.applicationCursorKeysMode ? '\x1bO' : '\x1b[') + ARROWS[name] });
    }
  }

  function resize() {
    fit.fit();
    var cols = Math.min(terminal.cols, MAX_SIDE);
    var rows = Math.min(terminal.rows, MAX_SIDE);
    if (size === cols + 'x' + rows) return;
    size = cols + 'x' + rows;
    send({ kind: 'size', cols: cols, rows: rows });
  }

  IGNORED_COMMANDS.forEach(function (command) {
    terminal.parser.registerOscHandler(command, function () {
      return true;
    });
  });
  // Tab belongs to the shell, so another key has to lead out.
  terminal.attachCustomKeyEventHandler(function (event) {
    if (event.key !== 'F6') return true;
    event.preventDefault();
    if (event.type === 'keydown') send({ kind: 'leave' });
    return false;
  });

  window.addEventListener('message', function (event) {
    if (event.source !== window.parent) return;
    var data = event.data;
    if (!data) return;
    if (data.kind === 'output' && data.bytes instanceof Uint8Array) write(data.bytes, data.replay === true);
    else if (data.kind === 'reset') terminal.reset();
    else if (data.kind === 'key') press(data.name);
    else if (data.kind === 'ctrl') setCtrl(data.on === true);
  });

  terminal.loadAddon(fit);
  terminal.open(box);
  new ResizeObserver(resize).observe(box);
  resize();
  send({ kind: 'ready' });
})();
