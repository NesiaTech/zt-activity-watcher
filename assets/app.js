// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

// Small enhancements on top of HTMX, served from the binary at /static/app.js. No eval and no inline
// handlers: the Content-Security-Policy only allows scripts from this origin.
//
// - The periodic table refresh is skipped while a control inside the table has focus or a selector
//   change is waiting for its delay, so an open selector does not close, a choice is not lost and the
//   keyboard focus stays. This is checked before the request and again before a response already on
//   its way replaces the table (the next refresh tries again).
// - Results announced by the server (`[data-announce]` in a swapped fragment) and HTMX errors are
//   written into the `#flash` live region (`role="status"`), with texts localised by the server.
// - A disabled group button (`aria-disabled`, still focusable) sends nothing.
// - If a swap removes the focused control (a deleted group), focus moves to the groups heading.
// - A rejected group form moves the focus to the field marked `aria-invalid` and clears an older result
//   from `#flash`, so the region does not contradict the error shown next to the field.
// - A group operation on a group deleted meanwhile (another tab) gets a 404 that carries the current group
//   area: it is swapped in like any other reply, so the stale list goes away.
// - The table refresh keeps the horizontal scroll of the table region.
// - A graph node focused from the keyboard is scrolled into view inside the graph region.
(function () {
  'use strict';

  var clearTimer = null;
  var writeTimer = null;
  // Horizontal scroll of the table region (`#nodes-wrap`) before a swap replaces it.
  var tableScroll = 0;
  // A selector of the table whose change waits for its delay (`change delay:700ms`) before being sent.
  var pendingChange = null;

  function say(text) {
    var region = document.getElementById('flash');
    if (!region || !text) {
      return;
    }
    // Emptying first and writing a moment later makes screen readers announce a repeated message too.
    region.textContent = '';
    window.clearTimeout(clearTimer);
    window.clearTimeout(writeTimer);
    writeTimer = window.setTimeout(function () {
      region.textContent = text;
    }, 50);
    clearTimer = window.setTimeout(function () {
      region.textContent = '';
    }, 8000);
  }

  function clearFlash() {
    var region = document.getElementById('flash');
    window.clearTimeout(clearTimer);
    window.clearTimeout(writeTimer);
    if (region) {
      region.textContent = '';
    }
  }

  function message(key) {
    var region = document.getElementById('flash');
    return region ? region.getAttribute(key) || '' : '';
  }

  // Whether the user is working in the table (`#nodes`), so the periodic refresh must not replace it.
  // The scrollable region itself (`#nodes-wrap`, focused by a click on the table) does not count: HTMX
  // gives the focus back to it by its id after the swap, and its scroll is restored below.
  function tableBusy(nodes) {
    var active = document.activeElement;
    if (active && active !== nodes && active.id !== 'nodes-wrap' && nodes.contains(active)) {
      return true;
    }
    return pendingChange !== null && nodes.contains(pendingChange);
  }

  document.addEventListener('change', function (e) {
    var t = e.target;
    if (t && t.tagName === 'SELECT' && t.closest('#nodes')) {
      pendingChange = t;
    }
  });

  document.addEventListener('htmx:beforeRequest', function (e) {
    var elt = e.detail.elt;
    if (elt.getAttribute('aria-disabled') === 'true') {
      e.preventDefault();
      return;
    }
    if (elt === pendingChange) {
      // The delayed change is being sent now; its own reply replaces the table.
      pendingChange = null;
    }
    if (elt.id === 'nodes' && tableBusy(elt)) {
      e.preventDefault();
    }
  });

  // A refresh that started before the user opened or changed a selector must not replace the table either.
  // `detail.elt` is the target here; the element that made the request is in `requestConfig.elt`.
  document.addEventListener('htmx:beforeSwap', function (e) {
    var config = e.detail.requestConfig;
    var source = config && config.elt;
    if (source && source.id === 'nodes' && tableBusy(source)) {
      e.detail.shouldSwap = false;
      return;
    }
    var xhr = e.detail.xhr;
    var type = (xhr && xhr.getResponseHeader('Content-Type')) || '';
    if (xhr && xhr.status === 404 && e.detail.target.id === 'graph-area' && type.indexOf('text/html') === 0) {
      // The current group area with its error (`role="alert"`), instead of a stale list.
      e.detail.shouldSwap = true;
      e.detail.isError = false;
    }
    var wrap = document.getElementById('nodes-wrap');
    tableScroll = wrap ? wrap.scrollLeft : 0;
  });

  document.addEventListener('htmx:afterSwap', function (e) {
    var target = e.detail.target;
    var note = target.querySelector('[data-announce]');
    if (note) {
      say(note.textContent);
    }
    var wrap = document.getElementById('nodes-wrap');
    if (wrap && tableScroll) {
      wrap.scrollLeft = tableScroll;
    }
    if (target.querySelector('#group-error')) {
      clearFlash();
    }
    var invalid = target.querySelector('[aria-invalid="true"]');
    if (invalid) {
      invalid.focus();
      return;
    }
    var active = document.activeElement;
    if (target.id === 'graph-area' && (!active || active === document.body)) {
      var heading = document.getElementById('groups-h');
      if (heading) {
        heading.focus();
      }
    }
  });

  // The node link holds its card, so the browser sees it as already visible and does not scroll the region:
  // scroll the node's own area (`.hit`) into the middle of the region instead. Only for keyboard focus.
  document.addEventListener('focusin', function (e) {
    var link = e.target;
    if (!link || !link.closest || !link.closest('.graph-wrap') || !link.matches('a.hot')) {
      return;
    }
    var visible = true;
    try {
      visible = link.matches(':focus-visible');
    } catch (err) {
      // A browser without :focus-visible scrolls on every focus.
    }
    var hit = link.querySelector('.hit');
    if (visible && hit && hit.scrollIntoView) {
      hit.scrollIntoView({ inline: 'center', block: 'nearest' });
    }
  });

  document.addEventListener('htmx:responseError', function (e) {
    var text = message('data-msg-error');
    var xhr = e.detail.xhr;
    var type = (xhr && xhr.getResponseHeader('Content-Type')) || '';
    // The server's own short replies are plain text in the page language ("group not found").
    if (type.indexOf('text/plain') === 0 && xhr.responseText && xhr.responseText.length <= 200) {
      text += ' (' + xhr.responseText + ')';
    }
    say(text);
  });

  document.addEventListener('htmx:sendError', function () {
    say(message('data-msg-offline'));
  });
})();
