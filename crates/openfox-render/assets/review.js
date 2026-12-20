"use strict";
// OpenFox review interactions (Todo 16): severity filters, finding
// detail panel, file-by-file diff viewer, source-line jumps, and
// keyboard traversal. Vanilla DOM APIs only; untrusted text is set
// exclusively through textContent / createTextNode.
//
// Keyboard scheme (also shown in the UI legend #keyboard-help):
//   Tab / Shift+Tab  reach every control natively.
//   ArrowDown/ArrowUp while a finding (or a control inside it) is
//     focused move focus to the next/previous visible finding.
//   Enter or Space on a focused finding opens its detail panel.
//   Escape closes the detail panel and returns focus to the finding.

function slugifyPath(path) {
  var out = "";
  var text = String(path || "").toLowerCase();
  for (var i = 0; i < text.length; i += 1) {
    var ch = text.charAt(i);
    var alnum = (ch >= "a" && ch <= "z") || (ch >= "0" && ch <= "9");
    if (alnum) {
      out += ch;
    } else if (out.length > 0 && out.charAt(out.length - 1) !== "-") {
      out += "-";
    }
  }
  while (out.length > 0 && out.charAt(out.length - 1) === "-") {
    out = out.slice(0, -1);
  }
  return out || "file";
}

function parseDataBlock(id) {
  var element = document.getElementById(id);
  if (!element) {
    return null;
  }
  try {
    return JSON.parse(element.textContent || "null");
  } catch {
    return null;
  }
}

function el(tag, className, text) {
  var node = document.createElement(tag);
  if (className) {
    node.className = className;
  }
  if (typeof text === "string") {
    node.textContent = text;
  }
  return node;
}

function clearChildren(node) {
  while (node.firstChild) {
    node.removeChild(node.firstChild);
  }
}

var KIND_CLASS = { context: "diff-context", add: "diff-add", delete: "diff-delete" };
var KIND_SIGN = { context: " ", add: "+", delete: "-" };

function buildDiffViewer(diff) {
  var container = document.getElementById("diff-viewer");
  if (!container || !diff) {
    return;
  }
  clearChildren(container);
  container.appendChild(el("h2", null, "Diff viewer"));
  var files = Array.isArray(diff.files) ? diff.files : [];
  if (files.length === 0) {
    container.appendChild(el("p", "diff-empty", "No changed files in this diff."));
    return;
  }
  files.forEach(function (file) {
    var slug = slugifyPath(file.path);
    var section = el("section", "diff-file");
    section.id = "file-" + slug;
    section.setAttribute("tabindex", "-1");
    section.setAttribute("data-file-path", String(file.path || ""));
    var title = file.previous_path
      ? String(file.previous_path) + " \u2192 " + String(file.path || "")
      : String(file.path || "");
    section.appendChild(el("h3", "diff-file-title", title));
    var meta = el("p", "diff-file-meta");
    meta.appendChild(el("span", "diff-status", String(file.status || "")));
    meta.appendChild(document.createTextNode(" "));
    meta.appendChild(
      el("span", "diff-stats", "+" + (file.additions || 0) + " -" + (file.deletions || 0))
    );
    section.appendChild(meta);
    if (file.binary) {
      section.appendChild(
        el("p", "diff-binary-note", "Binary file \u2014 no text diff available.")
      );
    } else if (!Array.isArray(file.hunks) || file.hunks.length === 0) {
      section.appendChild(el("p", "diff-empty-note", "No text hunks for this file."));
    } else {
      file.hunks.forEach(function (hunk) {
        var wrap = el("div", "diff-hunk");
        wrap.id = "hunk-" + slug + "-" + hunk.old_start;
        wrap.setAttribute("data-old-start", String(hunk.old_start));
        wrap.setAttribute("data-new-start", String(hunk.new_start));
        var header =
          "@@ -" + hunk.old_start + "," + hunk.old_count +
          " +" + hunk.new_start + "," + hunk.new_count + " @@";
        wrap.appendChild(el("p", "diff-hunk-header", header));
        var table = el("table", "diff-table");
        var tbody = el("tbody");
        (Array.isArray(hunk.lines) ? hunk.lines : []).forEach(function (line) {
          var kind = KIND_CLASS[line.kind] ? line.kind : "context";
          var row = el("tr", "diff-line " + KIND_CLASS[kind]);
          var useNew = line.new_line !== null && line.new_line !== undefined;
          row.id =
            "diff-line-" + slug + "-" + (useNew ? "new" : "old") + "-" +
            (useNew ? line.new_line : line.old_line || 0);
          row.setAttribute("data-kind", kind);
          row.setAttribute("data-old-line", line.old_line == null ? "" : String(line.old_line));
          row.setAttribute("data-new-line", line.new_line == null ? "" : String(line.new_line));
          row.appendChild(el("td", "diff-lineno diff-old", line.old_line == null ? "" : String(line.old_line)));
          row.appendChild(el("td", "diff-lineno diff-new", line.new_line == null ? "" : String(line.new_line)));
          row.appendChild(el("td", "diff-sign", KIND_SIGN[kind]));
          var content = el("td", "diff-content");
          content.appendChild(document.createTextNode(String(line.content || "")));
          if (line.no_newline_at_eof) {
            content.appendChild(
              el("span", "diff-no-newline", " \\ No newline at end of file")
            );
          }
          row.appendChild(content);
          tbody.appendChild(row);
        });
        table.appendChild(tbody);
        wrap.appendChild(table);
        section.appendChild(wrap);
      });
    }
    container.appendChild(section);
  });
}

document.addEventListener("DOMContentLoaded", function () {
  var reviewElement = document.getElementById("review-data");
  if (!reviewElement) {
    return;
  }
  try {
    window.__openfoxReview = JSON.parse(reviewElement.textContent || "{}");
  } catch {
    window.__openfoxReview = null;
  }
  var diffData = parseDataBlock("diff-data");
  window.__openfoxDiff = diffData;
  document.documentElement.setAttribute("data-review-ready", "true");
  buildDiffViewer(diffData);

  var detailPanel = document.getElementById("finding-detail");
  var selectedCard = null;
  var lastFocus = null;
  var suppressFocusSelect = false;

  function visibleFindingCards() {
    var cards = [];
    document.querySelectorAll(".finding").forEach(function (card) {
      if (!card.hidden) {
        cards.push(card);
      }
    });
    return cards;
  }

  function findFinding(id) {
    var review = window.__openfoxReview;
    if (!review || !Array.isArray(review.findings)) {
      return null;
    }
    for (var i = 0; i < review.findings.length; i += 1) {
      if (String(review.findings[i].id) === String(id)) {
        return review.findings[i];
      }
    }
    return null;
  }

  function closeDetail(returnFocus) {
    if (!detailPanel) {
      return;
    }
    detailPanel.hidden = true;
    detailPanel.classList.remove("is-open");
    if (selectedCard) {
      selectedCard.classList.remove("is-selected");
      selectedCard.removeAttribute("aria-current");
    }
    selectedCard = null;
    if (returnFocus && lastFocus && typeof lastFocus.focus === "function") {
      suppressFocusSelect = true;
      lastFocus.focus();
    }
  }

  function selectFinding(card, moveFocus) {
    if (!detailPanel || !card) {
      return;
    }
    var finding = findFinding(card.getAttribute("data-finding-id"));
    if (!finding) {
      return;
    }
    var titleEl = document.getElementById("finding-detail-title");
    document.getElementById("finding-detail-body").hidden = false;
    document.getElementById("finding-detail-empty").hidden = true;
    titleEl.textContent = String(finding.title || "");
    var location =
      String(finding.file_path || "") + ":" + finding.start_line + "-" + finding.end_line;
    document.getElementById("finding-detail-location").textContent =
      location + " (" + String(finding.side || "") + ")";
    document.getElementById("finding-detail-severity").textContent =
      String(finding.severity || "");
    document.getElementById("finding-detail-confidence").textContent =
      "confidence " + Number(finding.confidence || 0).toFixed(2);
    document.getElementById("finding-detail-text").textContent = String(finding.body || "");
    var evidenceList = document.getElementById("finding-detail-evidence");
    clearChildren(evidenceList);
    (Array.isArray(finding.evidence) ? finding.evidence : []).forEach(function (item) {
      evidenceList.appendChild(el("li", null, String(item)));
    });
    var sourceLink = document.getElementById("finding-detail-source");
    var fileValue = String(finding.file_path || "");
    sourceLink.setAttribute(
      "href",
      diffData ? "#file-" + slugifyPath(fileValue) : "#diff-viewer"
    );
    sourceLink.setAttribute("data-file-path", fileValue);
    sourceLink.setAttribute("data-start-line", String(finding.start_line));
    sourceLink.setAttribute("data-end-line", String(finding.end_line));
    sourceLink.setAttribute("data-side", String(finding.side || "RIGHT"));
    sourceLink.textContent = location;
    detailPanel.hidden = false;
    detailPanel.classList.add("is-open");
    document.querySelectorAll(".finding.is-selected").forEach(function (node) {
      node.classList.remove("is-selected");
      node.removeAttribute("aria-current");
    });
    selectedCard = card;
    card.classList.add("is-selected");
    card.setAttribute("aria-current", "true");
    lastFocus = card.querySelector(".finding-select") || card;
    if (moveFocus && titleEl && typeof titleEl.focus === "function") {
      titleEl.focus();
    }
  }

  function highlightRange(filePath, startLine, endLine, side) {
    if (!filePath) {
      return;
    }
    document.querySelectorAll(".diff-line.is-highlighted").forEach(function (node) {
      node.classList.remove("is-highlighted");
    });
    var section =
      document.getElementById("file-" + slugifyPath(filePath)) ||
      document.getElementById("diff-viewer");
    if (!section) {
      return;
    }
    var start = Number(startLine);
    var end = Number(endLine);
    var first = null;
    section.querySelectorAll(".diff-line").forEach(function (row) {
      var raw = side === "LEFT" ? row.getAttribute("data-old-line") : row.getAttribute("data-new-line");
      var num = Number(raw);
      if (raw !== "" && num >= start && num <= end) {
        row.classList.add("is-highlighted");
        if (!first) {
          first = row;
        }
      }
    });
    if (first && typeof first.scrollIntoView === "function") {
      first.scrollIntoView({ block: "center" });
    }
  }

  function moveFindingFocus(card, delta) {
    var cards = visibleFindingCards();
    var index = cards.indexOf(card);
    if (index < 0 || cards.length === 0) {
      return;
    }
    var next = index + delta;
    if (next < 0) {
      next = 0;
    }
    if (next > cards.length - 1) {
      next = cards.length - 1;
    }
    cards[next].focus();
  }

  document.querySelectorAll(".finding").forEach(function (card) {
    card.addEventListener("focusin", function () {
      if (suppressFocusSelect) {
        suppressFocusSelect = false;
        return;
      }
      selectFinding(card, false);
    });
    card.addEventListener("click", function (event) {
      var target = event.target;
      if (target && typeof target.closest === "function" && target.closest(".finding-source-link")) {
        return;
      }
      var viaButton = Boolean(
        target && typeof target.closest === "function" && target.closest(".finding-select")
      );
      selectFinding(card, viaButton);
    });
    card.addEventListener("keydown", function (event) {
      if (event.key === "ArrowDown") {
        event.preventDefault();
        moveFindingFocus(card, 1);
      } else if (event.key === "ArrowUp") {
        event.preventDefault();
        moveFindingFocus(card, -1);
      } else if ((event.key === "Enter" || event.key === " ") && event.target === card) {
        event.preventDefault();
        selectFinding(card, true);
      }
    });
  });

  document.querySelectorAll(".finding-source-link").forEach(function (link) {
    link.addEventListener("click", function () {
      highlightRange(
        link.getAttribute("data-file-path"),
        link.getAttribute("data-start-line"),
        link.getAttribute("data-end-line"),
        link.getAttribute("data-side")
      );
    });
  });

  var detailSource = document.getElementById("finding-detail-source");
  if (detailSource) {
    detailSource.addEventListener("click", function () {
      highlightRange(
        detailSource.getAttribute("data-file-path"),
        detailSource.getAttribute("data-start-line"),
        detailSource.getAttribute("data-end-line"),
        detailSource.getAttribute("data-side")
      );
    });
  }

  var closeButton = document.getElementById("finding-detail-close");
  if (closeButton) {
    closeButton.addEventListener("click", function () {
      closeDetail(true);
    });
  }

  document.addEventListener("keydown", function (event) {
    if (event.key === "Escape" && detailPanel && !detailPanel.hidden) {
      closeDetail(true);
    }
  });

  function setChapterCount(sectionId, count) {
    document.querySelectorAll("[data-chapter-count]").forEach(function (node) {
      if (node.getAttribute("data-chapter-count") === sectionId) {
        node.textContent = String(count);
      }
    });
  }

  function applyFilters() {
    var enabled = { critical: false, warning: false, info: false };
    document.querySelectorAll("[data-severity-filter]").forEach(function (box) {
      enabled[box.getAttribute("data-severity-filter")] = Boolean(box.checked);
    });
    var perSeverity = { critical: 0, warning: 0, info: 0 };
    var visible = 0;
    var total = 0;
    document.querySelectorAll(".finding").forEach(function (card) {
      total += 1;
      var severity = card.getAttribute("data-severity");
      var show = Boolean(enabled[severity]);
      card.hidden = !show;
      if (show) {
        visible += 1;
        if (perSeverity[severity] !== undefined) {
          perSeverity[severity] += 1;
        }
      }
    });
    document.querySelectorAll("[data-severity-count]").forEach(function (node) {
      var severity = node.getAttribute("data-severity-count");
      node.textContent = String(perSeverity[severity] || 0);
    });
    var status = document.getElementById("filter-status");
    if (status) {
      status.textContent = "Showing " + visible + " of " + total + " findings.";
    }
    document.querySelectorAll("section.chapter").forEach(function (section) {
      var count = 0;
      section.querySelectorAll(".finding").forEach(function (card) {
        if (!card.hidden) {
          count += 1;
        }
      });
      var sectionId = section.id || "";
      setChapterCount(sectionId.slice("chapter-".length), count);
    });
    var orphanSection = document.getElementById("orphan-findings");
    if (orphanSection) {
      var orphanCount = 0;
      orphanSection.querySelectorAll(".finding").forEach(function (card) {
        if (!card.hidden) {
          orphanCount += 1;
        }
      });
      setChapterCount("orphan-findings", orphanCount);
    }
    if (selectedCard && selectedCard.hidden) {
      closeDetail(false);
    }
  }

  document.querySelectorAll("[data-severity-filter]").forEach(function (box) {
    box.addEventListener("change", applyFilters);
  });
  var resetButton = document.getElementById("filter-reset");
  if (resetButton) {
    resetButton.addEventListener("click", function () {
      document.querySelectorAll("[data-severity-filter]").forEach(function (box) {
        box.checked = true;
      });
      applyFilters();
    });
  }
  applyFilters();
});

// Guided-review progress (N7): viewed checkboxes for chapters, files,
// and key changes. Restore precedence: URL-hash bitset
// (#s=<short review-id prefix>.<base64url> over the DOM-ordered viewed
// elements; a fingerprint mismatch ignores the hash), then best-effort
// namespaced localStorage (probe-written first). State is flushed on
// every change and again on pagehide, unless reset armed the guard.
// No per-report data is interpolated into this script; the review id
// comes from #review-data.
document.addEventListener("DOMContentLoaded", function () {
  var boxes = Array.prototype.slice.call(
    document.querySelectorAll("[data-viewed-id]")
  );
  var progress = document.getElementById("review-progress");
  var nextButton = document.getElementById("next-unreviewed");
  var resetButton = document.getElementById("reset-viewed");
  var reviewData = parseDataBlock("review-data");
  var reviewId =
    reviewData && reviewData.review_id ? String(reviewData.review_id) : "";
  var storageKey = reviewId ? "openfox.v2." + reviewId : "";
  var storageReady = false;
  var viewedReset = false;
  if (storageKey) {
    try {
      window.localStorage.setItem(storageKey + ".probe", "1");
      window.localStorage.removeItem(storageKey + ".probe");
      storageReady = true;
    } catch {
      storageReady = false;
    }
  }

  function encodeBitset() {
    var bytes = [];
    var i;
    for (i = 0; i < Math.ceil(boxes.length / 8); i += 1) {
      bytes.push(0);
    }
    boxes.forEach(function (box, index) {
      if (box.checked) {
        var slot = Math.floor(index / 8);
        bytes[slot] = bytes[slot] | (1 << (index % 8));
      }
    });
    var binary = "";
    bytes.forEach(function (byte) {
      binary += String.fromCharCode(byte);
    });
    return window
      .btoa(binary)
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
  }

  function decodeBitset(value) {
    try {
      var normalized = String(value).replace(/-/g, "+").replace(/_/g, "/");
      while (normalized.length % 4 !== 0) {
        normalized += "=";
      }
      var binary = window.atob(normalized);
      var bytes = [];
      for (var i = 0; i < binary.length; i += 1) {
        bytes.push(binary.charCodeAt(i));
      }
      return bytes;
    } catch {
      return null;
    }
  }

  function fingerprint() {
    return reviewId ? reviewId.slice(0, 8) : "";
  }

  function encodeHashValue() {
    return fingerprint() + "." + encodeBitset();
  }

  function decodeHashValue(value) {
    if (!value) {
      return null;
    }
    var dot = value.indexOf(".");
    if (dot < 0 || value.slice(0, dot) !== fingerprint()) {
      return null;
    }
    return decodeBitset(value.slice(dot + 1));
  }

  function hashBitsetValue() {
    var hash = window.location.hash || "";
    var match = hash.match(/(?:^#|&)s=([^&]*)/);
    return match ? match[1] : null;
  }

  function flushedHash() {
    var value = encodeHashValue();
    var raw = (window.location.hash || "").replace(/^#/, "");
    if (!raw) {
      return "#s=" + value;
    }
    var kept = raw.split("&").filter(function (part) {
      return part && part.indexOf("s=") !== 0;
    });
    return kept.length ? "#" + kept.join("&") + "&s=" + value : "#s=" + value;
  }

  function applyBits(bytes) {
    boxes.forEach(function (box, index) {
      var byte = bytes[Math.floor(index / 8)] || 0;
      box.checked = Boolean(byte & (1 << (index % 8)));
    });
  }

  function applyIds(ids) {
    var set = {};
    ids.forEach(function (id) {
      set[String(id)] = true;
    });
    boxes.forEach(function (box) {
      box.checked = Boolean(set[box.getAttribute("data-viewed-id")]);
    });
  }

  function checkedIds() {
    var ids = [];
    var seen = {};
    boxes.forEach(function (box) {
      var id = box.getAttribute("data-viewed-id");
      if (box.checked && id && !seen[id]) {
        seen[id] = true;
        ids.push(id);
      }
    });
    return ids;
  }

  function updateProgress() {
    var chaptersChecked = 0;
    var chaptersTotal = 0;
    var filesChecked = 0;
    var filesTotal = 0;
    var seen = {};
    boxes.forEach(function (box) {
      var id = box.getAttribute("data-viewed-id");
      if (!id || seen[id]) {
        return;
      }
      seen[id] = true;
      var kind = box.getAttribute("data-viewed-kind");
      if (kind === "chapter") {
        chaptersTotal += 1;
        if (box.checked) {
          chaptersChecked += 1;
        }
      } else if (kind === "file") {
        filesTotal += 1;
        if (box.checked) {
          filesChecked += 1;
        }
      }
    });
    if (progress) {
      progress.textContent =
        chaptersChecked + "/" + chaptersTotal + " chapters \u00b7 " +
        filesChecked + "/" + filesTotal + " files";
    }
  }

  function flush() {
    if (viewedReset) {
      return;
    }
    if (storageReady && storageKey) {
      try {
        window.localStorage.setItem(storageKey, JSON.stringify(checkedIds()));
      } catch {
      }
    }
    try {
      window.history.replaceState(null, "", flushedHash());
    } catch {
      // Some file:// contexts reject replaceState; storage still updated.
    }
    updateProgress();
  }

  var restored = false;
  var hashValue = hashBitsetValue();
  if (hashValue !== null) {
    var decoded = decodeHashValue(hashValue);
    if (decoded) {
      applyBits(decoded);
      restored = true;
    }
  }
  if (!restored && storageReady && storageKey) {
    try {
      var raw = window.localStorage.getItem(storageKey);
      if (raw) {
        var parsed = JSON.parse(raw);
        if (Array.isArray(parsed)) {
          applyIds(parsed);
          restored = true;
        }
      }
    } catch {
    }
  }
  updateProgress();

  boxes.forEach(function (box) {
    box.addEventListener("change", function (event) {
      var source = event.currentTarget;
      var id = source.getAttribute("data-viewed-id");
      if (id) {
        boxes.forEach(function (other) {
          if (other.getAttribute("data-viewed-id") === id) {
            other.checked = source.checked;
          }
        });
      }
      viewedReset = false;
      flush();
    });
  });
  if (nextButton) {
    nextButton.addEventListener("click", function () {
      for (var i = 0; i < boxes.length; i += 1) {
        if (!boxes[i].checked) {
          if (typeof boxes[i].focus === "function") {
            boxes[i].focus();
          }
          break;
        }
      }
    });
  }
  if (resetButton) {
    resetButton.addEventListener("click", function () {
      viewedReset = true;
      boxes.forEach(function (box) {
        box.checked = false;
      });
      if (storageKey) {
        try {
          window.localStorage.removeItem(storageKey);
        } catch {
        }
      }
      try {
        window.history.replaceState(
          null,
          "",
          window.location.href.split("#")[0]
        );
      } catch {
      }
      updateProgress();
    });
  }
  window.addEventListener("pagehide", flush);
});
