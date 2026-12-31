/* src/web/static/app.js
   Minimal vanilla enhancement layer (no framework): command palette
   (Ctrl+K), archive table sort clicks, theme override buttons.
   Every page works without this file; it only progressively enhances. */
(function () {
  "use strict";

  var dlg = document.getElementById("palette");
  var input = document.getElementById("palette-input");
  var list = document.getElementById("palette-list");
  var items = [];
  var selected = 0;

  function openPalette() {
    if (!dlg) return;
    dlg.showModal();
    if (input) { input.value = ""; filter(""); }
    if (input) input.focus();
  }
  function closePalette() { if (dlg && dlg.open) dlg.close(); }

  function subsequence(query, text) {
    var q = query.toLowerCase(), t = text.toLowerCase();
    var i = 0;
    for (var c = 0; c < t.length && i < q.length; c++) {
      if (t[c] === q[i]) i++;
    }
    return i === q.length;
  }

  function applySelection() {
    var rows = visibleRows();
    rows.forEach(function (li, idx) {
      li.classList.toggle("is-selected", idx === selected);
    });
    if (rows[selected]) rows[selected].scrollIntoView({ block: "nearest" });
  }

  function visibleRows() {
    if (!list) return [];
    return Array.prototype.slice.call(list.querySelectorAll("li[data-label]:not([hidden])"));
  }

  function filter(query) {
    if (!list) return;
    var any = false;
    Array.prototype.slice.call(list.querySelectorAll("li[data-label]")).forEach(function (li) {
      var hit = subsequence(query, li.getAttribute("data-label"));
      li.hidden = !hit;
      if (hit) any = true;
    });
    var empty = document.getElementById("palette-empty");
    if (empty) empty.hidden = any;
    selected = 0;
    applySelection();
  }

  function runSelected() {
    var rows = visibleRows();
    var li = rows[selected];
    if (!li) return;
    var href = li.getAttribute("data-href");
    closePalette();
    if (!href || href.charAt(0) === "#") {
      if (href === "#action-seed") {
        fetch("/api/seed", { method: "POST" }).then(function () { window.location.reload(); });
      } else if (href === "#action-selftest") {
        window.location.href = "/api/selftest";
      }
      return;
    }
    window.location.href = href;
  }

  document.addEventListener("keydown", function (e) {
    var k = e.key.toLowerCase();
    if ((e.ctrlKey || e.metaKey) && k === "k") {
      e.preventDefault();
      if (dlg && dlg.open) { closePalette(); } else { openPalette(); }
      return;
    }
    if (dlg && dlg.open) {
      if (k === "escape") { closePalette(); }
      if (k === "arrowdown") { e.preventDefault(); selected = Math.min(selected + 1, visibleRows().length - 1); applySelection(); }
      if (k === "arrowup") { e.preventDefault(); selected = Math.max(selected - 1, 0); applySelection(); }
      if (k === "enter") { e.preventDefault(); runSelected(); }
    }
  });

  document.querySelectorAll("[data-cmdk-open]").forEach(function (el) {
    el.addEventListener("click", openPalette);
  });
  if (input) input.addEventListener("input", function () { filter(input.value); });
  if (list) list.addEventListener("click", function (e) {
    var li = e.target.closest("li[data-href]");
    if (li) { selected = visibleRows().indexOf(li); if (selected < 0) selected = 0; runSelected(); }
  });
  if (list) list.addEventListener("mousemove", function (e) {
    var li = e.target.closest("li[data-href]");
    if (li) { var idx = visibleRows().indexOf(li); if (idx >= 0) { selected = idx; applySelection(); } }
  });

  /* table sort: th[data-sort-key] click navigates with toggled dir */
  document.querySelectorAll("th[data-sort-key]").forEach(function (th) {
    th.addEventListener("click", function () {
      var key = th.getAttribute("data-sort-key");
      var url = new URL(window.location.href);
      var current = url.searchParams.get("sort");
      var dir = url.searchParams.get("dir") || "asc";
      url.searchParams.set("sort", key);
      url.searchParams.set("dir", current === key && dir === "asc" ? "desc" : "asc");
      url.searchParams.set("page", "0");
      window.location.href = url.toString();
    });
  });

  /* theme override buttons: [data-theme-set="light"|"dark"|"auto"] */
  document.querySelectorAll("[data-theme-set]").forEach(function (btn) {
    btn.addEventListener("click", function () {
      var mode = btn.getAttribute("data-theme-set");
      if (mode === "auto") { delete document.documentElement.dataset.theme; }
      else { document.documentElement.dataset.theme = mode; }
      try { localStorage.setItem("lmu-theme", mode); } catch (err) { /* private mode */ }
    });
  });
  try {
    var saved = localStorage.getItem("lmu-theme");
    if (saved === "light" || saved === "dark") document.documentElement.dataset.theme = saved;
  } catch (err) { /* private mode */ }
})();
