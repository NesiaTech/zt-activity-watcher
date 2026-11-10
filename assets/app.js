// SPDX-License-Identifier: MIT OR Apache-2.0
// SPDX-FileCopyrightText: 2026 Iván Hernández Cazorla (Nesia Tech)

// Small enhancements on top of HTMX, served from the binary at /static/app.js. No eval and no inline
// handlers: the Content-Security-Policy only allows scripts from this origin.
//
// - The periodic table refresh is skipped while a control inside the table has focus, so the keyboard
//   focus stays. This is checked before the request and again before a response already on its way
//   replaces the table (the next refresh tries again).
// - HTMX errors are written into the `#flash` live region (`role="status"`), with texts localised by the
//   server.
// - The table refresh keeps the horizontal scroll of the table region.
(function () {
  'use strict';

  var clearTimer = null;
  var writeTimer = null;
  // Horizontal scroll of the table region (`#nodes-wrap`) before a swap replaces it.
  var tableScroll = 0;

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

  function message(key) {
    var region = document.getElementById('flash');
    return region ? region.getAttribute(key) || '' : '';
  }

  // Whether the user is working in the table (`#nodes`), so the periodic refresh must not replace it.
  // The scrollable region itself (`#nodes-wrap`, focused by a click on the table) does not count: HTMX
  // gives the focus back to it by its id after the swap, and its scroll is restored below.
  function tableBusy(nodes) {
    var active = document.activeElement;
    return Boolean(active && active !== nodes && active.id !== 'nodes-wrap' && nodes.contains(active));
  }

  document.addEventListener('htmx:beforeRequest', function (e) {
    var elt = e.detail.elt;
    if (elt.id === 'nodes' && tableBusy(elt)) {
      e.preventDefault();
    }
  });

  // A refresh that started before the user moved the focus into the table must not replace it either.
  // `detail.elt` is the target here; the element that made the request is in `requestConfig.elt`.
  document.addEventListener('htmx:beforeSwap', function (e) {
    var config = e.detail.requestConfig;
    var source = config && config.elt;
    if (source && source.id === 'nodes' && tableBusy(source)) {
      e.detail.shouldSwap = false;
      return;
    }
    var wrap = document.getElementById('nodes-wrap');
    tableScroll = wrap ? wrap.scrollLeft : 0;
  });

  document.addEventListener('htmx:afterSwap', function () {
    var wrap = document.getElementById('nodes-wrap');
    if (wrap && tableScroll) {
      wrap.scrollLeft = tableScroll;
    }
  });

  document.addEventListener('htmx:responseError', function () {
    say(message('data-msg-error'));
  });

  document.addEventListener('htmx:sendError', function () {
    say(message('data-msg-offline'));
  });
})();
