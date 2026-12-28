// The outer page of a mockup preview (first party), served by /mockup-frame inside a sandboxed iframe. It takes one
// message, only from its parent: {kind:'mockup', html}. The HTML never runs here, only in the inner frame, which may
// not leave it because the policy of this page allows no address.
(function () {
  'use strict';

  // Runs in the mockup, at its end: a `#part` link would load the page's own address, which the policy blocks.
  function linksInPage() {
    window.addEventListener('click', function (event) {
      var link = event.target instanceof Element && event.target.closest('a[href^="#"]');
      if (!link || event.defaultPrevented) return;
      event.preventDefault();
      var name = link.getAttribute('href').slice(1);
      try {
        name = decodeURIComponent(name);
      } catch (_) {
        // Not encoded: the name as it is.
      }
      var part = name ? document.getElementById(name) || document.getElementsByName(name)[0] : document.documentElement;
      if (part) part.scrollIntoView();
    });
  }

  function take(event) {
    if (event.source !== window.parent) return;
    var data = event.data;
    if (!data || data.kind !== 'mockup' || typeof data.html !== 'string') return;
    window.removeEventListener('message', take);
    // The tag is cut in two, so that this script does not end here.
    document.querySelector('iframe').srcdoc = data.html + '<script>(' + linksInPage + ')()</' + 'script>';
  }

  window.addEventListener('message', take);
  window.parent.postMessage({ kind: 'ready' }, '*');
})();
