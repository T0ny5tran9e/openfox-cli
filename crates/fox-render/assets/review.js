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
