// The Mermaid renderer frame (first party). Runs inside the sandboxed iframe served by /mermaid-frame,
// after the vendored mermaid.min.js. It only talks to its parent by postMessage: the parent sends
// {kind:'render', id, source, theme}; this replies {kind:'svg', id, svg, width, height} or
// {kind:'error', id, message}. It never writes markup into a document.
(function () {
  'use strict';
  var queue = [];
  var busy = false;

  function size(svg) {
    var box = /viewBox="[-\d.e]+[ ,]+[-\d.e]+[ ,]+([\d.e]+)[ ,]+([\d.e]+)"/.exec(svg);
    return box ? { width: Math.ceil(Number(box[1])), height: Math.ceil(Number(box[2])) } : { width: 0, height: 0 };
  }

  function reply(message) {
    window.parent.postMessage(message, '*');
  }

  function configure(theme) {
    mermaid.initialize({
      startOnLoad: false,
      securityLevel:'strict',
      htmlLabels: false,
      flowchart: { htmlLabels: false },
      maxTextSize: 50000,
      theme: theme === 'dark' ? 'dark' : 'default',
    });
  }

  function next() {
    if (busy || queue.length === 0) return;
    busy = true;
    var job = queue.shift();
    Promise.resolve()
      .then(function () {
        configure(job.theme);
        return mermaid.render('mmd' + job.id, job.source);
      })
      .then(function (out) {
        var dims = size(out.svg);
        reply({ kind: 'svg', id: job.id, svg: out.svg, width: dims.width, height: dims.height });
      })
      .catch(function (err) {
        reply({ kind: 'error', id: job.id, message: String((err && err.message) || err) });
      })
      .then(function () {
        busy = false;
        next();
      });
  }

  window.addEventListener('message', function (event) {
    if (event.source !== window.parent) return;
    var data = event.data;
    if (!data || data.kind !== 'render' || typeof data.source !== 'string') return;
    queue.push({ id: Number(data.id), source: data.source, theme: data.theme });
    next();
  });

  reply({ kind: 'ready' });
})();
