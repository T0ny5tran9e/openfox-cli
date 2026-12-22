"use strict";
// OpenFox feedback capture (Todo 17; wired into the page by Todo 18).
//
// Implements, in vanilla JS, the annotation behaviors the spec defines
// (spec section 5.2: element/text selection annotations, feedback
// serialization) — no upstream code is executed or shelled out to.
//
// Safety/correctness rules honored here (spec sections 8.3, 11.3-11.5):
// - Listeners are registered with addEventListener only; no inline handler
//   attributes, so the file stays hash-includable under the page CSP.
// - User text (notes, selected text, selectors) is only ever inserted via
//   textContent / value properties. This file never builds HTML strings
//   from user input, so markup in a note stays inert text.
// - No network calls. Export downloads feedback.json via a Blob and also
//   fills a readonly textarea as a copy fallback.
// - No dynamic code execution of any kind.
//
// Capture target fidelity (Feedback IR Target requires file_path +
// start_line/end_line, so every mode resolves a best-effort file+range):
// 1. Finding note: bound to the clicked finding card; file/lines come from
//    window.__openfoxReview.findings when present, else the card datasets.
//    The target carries the finding's side (LEFT/RIGHT, default RIGHT).
// 2. Text annotation: the live Selection Range snapshot (text, anchor
//    element path, offsets) is captured at mouseup. File context comes
//    from the closest [data-file-path] ancestor (diff viewer, Todo 16);
//    line range from a [data-line] ancestor if present, else 1..1. The
//    snapshot is stored in the structured selected_text / anchor_path
//    fields (anchor_path carries the offsets appended as
//    " (offsets S-E)"); the exported body is the user's text only.
// 3. Element annotation: a CSS selector path (id / classes / nth-of-type
//    chain, depth capped) identifies the clicked element; it is recorded
//    in the structured element_selector field and the exported body is
//    the user's text only. File context resolves like mode 2, falling
//    back to the first review file.
// 4. General comment: file chosen from a select populated from the review
//    file inventory, lines 1..1.
// 5. Local line notes (theme comment threads kept in
//    localStorage["ofx:notes:" + review_id]): ingested only at export as
//    line_comment entries (additions->RIGHT, deletions->LEFT). Seed notes
//    (seed:true DB threads already submitted elsewhere) and malformed
//    notes are skipped. Each ingested note gets a stable feedbackId
//    written back to the store so re-exports keep the same entry id.
//
// Export emits schema_version "2" (base_sha included only when the review
// carries one) and aborts with a status message when repository.id or
// pull_request.number is missing. exportFeedback is the only export path.
//
// Draft state: while any entry is unsubmitted, the banner element
// (.feedback-unsubmitted-banner) is visible and draft list items carry
// .feedback-unsubmitted. Export hides the banner and flips drafts to
// .feedback-submitted. window.__openfoxReview is read lazily at capture
// and export time (its script may run after this one).

var MAX_SELECTOR_DEPTH = 5;
var FALLBACK_FILE = "openfox-review.html";
var idCounter = 0;
var entries = [];
var annotateElementMode = false;
var lastSelection = null;

function makeId() {
  if (window.crypto && typeof window.crypto.randomUUID === "function") {
    return window.crypto.randomUUID();
  }
  idCounter += 1;
  return "feedback_" + Date.now().toString(36) + "_" + idCounter;
}

function reviewData() {
  return window.__openfoxReview || null;
}

function findFinding(findingId) {
  var review = reviewData();
  if (!review || !Array.isArray(review.findings)) {
    return null;
  }
  for (var i = 0; i < review.findings.length; i += 1) {
    if (review.findings[i].id === findingId) {
      return review.findings[i];
    }
  }
  return null;
}

function reviewFiles() {
  var review = reviewData();
  if (review && Array.isArray(review.files)) {
    return review.files.map(function (file) {
      return file.path;
    }).filter(function (path) {
      return typeof path === "string" && path.length > 0;
    });
  }
  return [];
}

function firstReviewFile() {
  var files = reviewFiles();
  return files.length > 0 ? files[0] : FALLBACK_FILE;
}

function closestElement(node, selector) {
  var element = node && node.nodeType === 1 ? node : node && node.parentElement;
  return element && typeof element.closest === "function"
    ? element.closest(selector)
    : null;
}

function datasetFile(element) {
  if (!element || !element.dataset) {
    return null;
  }
  return element.dataset.filePath || null;
}

function ancestorLine(element) {
  var holder = closestElement(element, "[data-line]");
  if (holder && holder.dataset && holder.dataset.line) {
    var line = parseInt(holder.dataset.line, 10);
    if (Number.isFinite(line) && line > 0) {
      return line;
    }
  }
  return 1;
}

function selectorPath(element) {
  var parts = [];
  var node = element;
  var depth = 0;
  while (node && node.nodeType === 1 && depth < MAX_SELECTOR_DEPTH) {
    var part = node.tagName.toLowerCase();
    if (node.id) {
      parts.unshift("#" + node.id);
      break;
    }
    var classes = [];
    if (node.classList) {
      node.classList.forEach(function (name) {
        if (name.indexOf("feedback") !== 0) {
          classes.push(name);
        }
      });
    }
    if (classes.length > 0) {
      part += "." + classes.join(".");
    }
    var parent = node.parentElement;
    if (parent) {
      var siblings = Array.prototype.filter.call(parent.children, function (child) {
        return child.tagName === node.tagName;
      });
      var index = siblings.indexOf(node) + 1;
      if (index > 0) {
        part += ":nth-of-type(" + index + ")";
      }
    }
    parts.unshift(part);
    node = parent;
    depth += 1;
  }
  return parts.join(" > ");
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

function setStatus(text) {
  var status = document.getElementById("feedback-status");
  if (status) {
    status.textContent = text;
  }
}

function renderDraftList() {
  var list = document.getElementById("feedback-list");
  if (!list) {
    return;
  }
  while (list.firstChild) {
    list.removeChild(list.firstChild);
  }
  entries.forEach(function (entry) {
    var label = entry.kind + " · " + entry.target.file_path + ":" +
      entry.target.start_line + "-" + entry.target.end_line +
      (entry.target.finding_id ? " · " + entry.target.finding_id : "") +
      " — " + entry.body;
    var item = el("li", entry.submitted ? "feedback-entry feedback-submitted" : "feedback-entry feedback-unsubmitted", label);
    item.dataset.feedbackId = entry.id;
    list.appendChild(item);
  });
  var banner = document.getElementById("feedback-unsubmitted-banner");
  if (banner) {
    var hasDraft = entries.some(function (entry) {
      return !entry.submitted;
    });
    banner.hidden = !hasDraft;
  }
}

function addEntry(kind, target, body, structured) {
  var entry = {
    id: makeId(),
    kind: kind,
    target: target,
    body: body,
    created_at: new Date().toISOString(),
    submitted: false
  };
  if (structured) {
    if (typeof structured.selected_text === "string" && structured.selected_text.length > 0) {
      entry.selected_text = structured.selected_text;
    }
    if (typeof structured.anchor_path === "string" && structured.anchor_path.length > 0) {
      entry.anchor_path = structured.anchor_path;
    }
    if (typeof structured.element_selector === "string" && structured.element_selector.length > 0) {
      entry.element_selector = structured.element_selector;
    }
  }
  entries.push(entry);
  renderDraftList();
}

function buildForm(fields, submitLabel, onSubmit) {
  var form = el("form", "feedback-form");
  fields.forEach(function (field) {
    form.appendChild(field);
  });
  var button = el("button", "feedback-submit", submitLabel);
  button.type = "submit";
  form.appendChild(button);
  form.addEventListener("submit", function (event) {
    event.preventDefault();
    onSubmit();
  });
  return form;
}

function noteTextarea(id, label) {
  var wrap = el("div", "feedback-field");
  var caption = el("label", "feedback-label", label);
  caption.htmlFor = id;
  var textarea = document.createElement("textarea");
  textarea.id = id;
  textarea.rows = 3;
  textarea.required = true;
  wrap.appendChild(caption);
  wrap.appendChild(textarea);
  return { wrap: wrap, textarea: textarea };
}

function openFindingForm(card) {
  var findingId = card.dataset.findingId;
  var finding = findFinding(findingId);
  var filePath = (finding && finding.file_path) || datasetFile(card) || firstReviewFile();
  var startLine = finding && finding.start_line > 0 ? finding.start_line : 1;
  var endLine = finding && finding.end_line >= startLine ? finding.end_line : startLine;
  var side = finding && finding.side === "LEFT" ? "LEFT" : "RIGHT";

  var host = document.getElementById("feedback-active-form");
  if (!host) {
    return;
  }
  while (host.firstChild) {
    host.removeChild(host.firstChild);
  }
  var note = noteTextarea("feedback-finding-note", "Note for " + findingId);
  var form = buildForm([note.wrap], "Add finding note", function () {
    var body = note.textarea.value.trim();
    if (!body) {
      return;
    }
    addEntry("finding_comment", {
      file_path: filePath,
      finding_id: findingId,
      start_line: startLine,
      end_line: endLine,
      side: side
    }, body);
    setStatus("Finding note added (not submitted).");
    while (host.firstChild) {
      host.removeChild(host.firstChild);
    }
  });
  host.appendChild(form);
  note.textarea.focus();
}

function captureSelection() {
  var selection = window.getSelection();
  if (!selection || selection.isCollapsed || selection.rangeCount === 0) {
    return null;
  }
  var range = selection.getRangeAt(0);
  var anchorElement = closestElement(range.startContainer, "*");
  var fileHolder = closestElement(range.startContainer, "[data-file-path]");
  var filePath = datasetFile(fileHolder);
  var findingCard = closestElement(range.startContainer, "[data-finding-id]");
  if (!filePath && findingCard) {
    filePath = datasetFile(findingCard);
    var finding = findFinding(findingCard.dataset.findingId);
    if (finding) {
      filePath = filePath || finding.file_path;
    }
  }
  return {
    text: range.toString(),
    anchorPath: anchorElement ? selectorPath(anchorElement) : "",
    startOffset: range.startOffset,
    endOffset: range.endOffset,
    filePath: filePath || firstReviewFile(),
    startLine: findingCard && findFinding(findingCard.dataset.findingId)
      ? findFinding(findingCard.dataset.findingId).start_line || ancestorLine(range.startContainer)
      : ancestorLine(range.startContainer),
    findingId: findingCard ? findingCard.dataset.findingId : undefined
  };
}

function showSelectionForm() {
  var host = document.getElementById("feedback-active-form");
  if (!host || !lastSelection) {
    return;
  }
  while (host.firstChild) {
    host.removeChild(host.firstChild);
  }
  var preview = el("p", "feedback-selection-preview", "Selected: " + lastSelection.text);
  var note = noteTextarea("feedback-selection-note", "Annotation for the selected text");
  var form = buildForm([preview, note.wrap], "Add text annotation", function () {
    var body = note.textarea.value.trim();
    if (!body) {
      return;
    }
    var anchorPath = lastSelection.anchorPath +
      " (offsets " + lastSelection.startOffset + "-" + lastSelection.endOffset + ")";
    var target = {
      file_path: lastSelection.filePath,
      start_line: lastSelection.startLine,
      end_line: lastSelection.startLine
    };
    if (lastSelection.findingId) {
      target.finding_id = lastSelection.findingId;
    }
    addEntry("text_annotation", target, body, {
      selected_text: lastSelection.text,
      anchor_path: anchorPath
    });
    setStatus("Text annotation added (not submitted).");
    while (host.firstChild) {
      host.removeChild(host.firstChild);
    }
  });
  host.appendChild(form);
  note.textarea.focus();
}

function openElementForm(element) {
  var host = document.getElementById("feedback-active-form");
  if (!host) {
    return;
  }
  while (host.firstChild) {
    host.removeChild(host.firstChild);
  }
  var selector = selectorPath(element);
  var fileHolder = closestElement(element, "[data-file-path]");
  var card = closestElement(element, "[data-finding-id]");
  var filePath = datasetFile(fileHolder) || datasetFile(card) || firstReviewFile();
  var finding = card ? findFinding(card.dataset.findingId) : null;
  var startLine = finding && finding.start_line > 0 ? finding.start_line : ancestorLine(element);

  var preview = el("p", "feedback-element-preview", "Selector: " + selector);
  var note = noteTextarea("feedback-element-note", "Annotation for the selected element");
  var form = buildForm([preview, note.wrap], "Add element annotation", function () {
    var body = note.textarea.value.trim();
    if (!body) {
      return;
    }
    var target = {
      file_path: filePath,
      start_line: startLine,
      end_line: startLine
    };
    if (finding) {
      target.finding_id = finding.id;
    }
    addEntry("element_annotation", target, body, {
      element_selector: selector
    });
    setStatus("Element annotation added (not submitted).");
    while (host.firstChild) {
      host.removeChild(host.firstChild);
    }
  });
  host.appendChild(form);
  note.textarea.focus();
}

function localNoteCreatedAt(note) {
  var match = typeof note.id === "string" ? note.id.match(/^local-(\d+)$/) : null;
  if (match) {
    var time = new Date(parseInt(match[1], 10));
    if (Number.isFinite(time.getTime())) {
      return time.toISOString();
    }
  }
  return new Date().toISOString();
}

function ingestLocalNotes(review) {
  var key = "ofx:notes:" + review.review_id;
  var raw = null;
  try {
    raw = window.localStorage.getItem(key);
  } catch {
    return;
  }
  if (!raw) {
    return;
  }
  var notes = null;
  try {
    notes = JSON.parse(raw);
  } catch {
    return;
  }
  if (!Array.isArray(notes)) {
    return;
  }
  var changed = false;
  var seen = Object.create(null);
  entries.forEach(function (entry) {
    seen[entry.id] = true;
  });
  notes.forEach(function (note) {
    if (!note || typeof note !== "object" || note.seed === true) {
      return;
    }
    if (typeof note.filePath !== "string" || note.filePath.trim().length === 0) {
      return;
    }
    if (typeof note.line !== "number" || !Number.isFinite(note.line) ||
        Math.floor(note.line) !== note.line || note.line <= 0) {
      return;
    }
    if (typeof note.body !== "string" || note.body.trim().length === 0) {
      return;
    }
    if (note.side !== "additions" && note.side !== "deletions") {
      return;
    }
    if (typeof note.feedbackId !== "string" || note.feedbackId.length === 0) {
      note.feedbackId = (window.crypto && typeof window.crypto.randomUUID === "function")
        ? window.crypto.randomUUID()
        : makeId();
      changed = true;
    }
    if (seen[note.feedbackId]) {
      return;
    }
    seen[note.feedbackId] = true;
    entries.push({
      id: note.feedbackId,
      kind: "line_comment",
      target: {
        file_path: note.filePath,
        start_line: note.line,
        end_line: note.line,
        side: note.side === "deletions" ? "LEFT" : "RIGHT"
      },
      body: note.body,
      created_at: localNoteCreatedAt(note),
      submitted: false
    });
  });
  if (changed) {
    try {
      window.localStorage.setItem(key, JSON.stringify(notes));
    } catch {
    }
  }
}

function exportFeedback() {
  var review = reviewData();
  if (!review || !review.review_id || !review.head_sha) {
    setStatus("Review data unavailable; cannot export yet.");
    return;
  }
  var repositoryId = review.repository && review.repository.id;
  var pullRequestNumber = review.pull_request && review.pull_request.number;
  if (repositoryId === undefined || repositoryId === null || repositoryId === "" ||
      pullRequestNumber === undefined || pullRequestNumber === null || pullRequestNumber === "") {
    setStatus("Repository ID or pull request number missing; cannot export feedback.");
    return;
  }
  ingestLocalNotes(review);
  var document_ = {
    schema_version: "2",
    review_id: review.review_id,
    repository_id: repositoryId,
    pull_request_number: pullRequestNumber,
    head_sha: review.head_sha
  };
  if (review.base_sha) {
    document_.base_sha = review.base_sha;
  }
  document_.feedback = entries.map(function (entry) {
    var exported = {
      id: entry.id,
      kind: entry.kind,
      target: entry.target,
      body: entry.body,
      created_at: entry.created_at
    };
    if (typeof entry.selected_text === "string" && entry.selected_text.length > 0) {
      exported.selected_text = entry.selected_text;
    }
    if (typeof entry.anchor_path === "string" && entry.anchor_path.length > 0) {
      exported.anchor_path = entry.anchor_path;
    }
    if (typeof entry.element_selector === "string" && entry.element_selector.length > 0) {
      exported.element_selector = entry.element_selector;
    }
    return exported;
  });
  var json = JSON.stringify(document_, null, 2);
  var output = document.getElementById("feedback-export-output");
  if (output) {
    output.hidden = false;
    output.value = json;
    output.select();
  }
  try {
    var blob = new Blob([json], { type: "application/json" });
    var url = URL.createObjectURL(blob);
    var link = document.createElement("a");
    link.href = url;
    link.download = "feedback.json";
    document.body.appendChild(link);
    link.click();
    link.remove();
    URL.revokeObjectURL(url);
  } catch {
    // Textarea fallback above still carries the payload for copy/paste.
  }
  entries.forEach(function (entry) {
    entry.submitted = true;
  });
  renderDraftList();
  setStatus("Feedback exported as feedback.json (also in the box above to copy).");
}

function buildPanel() {
  var panel = el("section", "feedback-panel");
  panel.id = "feedback-panel";

  var banner = el("div", "feedback-unsubmitted-banner", "Not submitted — export feedback to save these annotations.");
  banner.id = "feedback-unsubmitted-banner";
  banner.hidden = true;
  banner.dataset.feedbackState = "unsubmitted";
  panel.appendChild(banner);

  panel.appendChild(el("h2", "feedback-title", "Feedback"));

  var host = el("div", "feedback-active-form");
  host.id = "feedback-active-form";
  panel.appendChild(host);

  var generalNote = noteTextarea("feedback-general-note", "General comment");
  var fileSelect = document.createElement("select");
  fileSelect.id = "feedback-general-file";
  reviewFiles().forEach(function (path) {
    var option = document.createElement("option");
    option.value = path;
    option.textContent = path;
    fileSelect.appendChild(option);
  });
  if (!fileSelect.options.length) {
    var fallback = document.createElement("option");
    fallback.value = firstReviewFile();
    fallback.textContent = fallback.value;
    fileSelect.appendChild(fallback);
  }
  var fileField = el("div", "feedback-field");
  var fileCaption = el("label", "feedback-label", "File");
  fileCaption.htmlFor = "feedback-general-file";
  fileField.appendChild(fileCaption);
  fileField.appendChild(fileSelect);
  panel.appendChild(buildForm(
    [generalNote.wrap, fileField],
    "Add general comment",
    function () {
      var body = generalNote.textarea.value.trim();
      if (!body) {
        return;
      }
      addEntry("general_comment", {
        file_path: fileSelect.value || firstReviewFile(),
        start_line: 1,
        end_line: 1
      }, body);
      setStatus("General comment added (not submitted).");
      generalNote.textarea.value = "";
    }
  ));

  var toggle = el("button", "feedback-element-toggle", "Annotate element");
  toggle.type = "button";
  toggle.id = "feedback-element-toggle";
  toggle.setAttribute("aria-pressed", "false");
  toggle.addEventListener("click", function () {
    annotateElementMode = !annotateElementMode;
    toggle.setAttribute("aria-pressed", annotateElementMode ? "true" : "false");
    setStatus(annotateElementMode
      ? "Element annotation: click the element to annotate."
      : "Element annotation cancelled.");
  });
  panel.appendChild(toggle);

  var exportButton = el("button", "feedback-export", "Export feedback JSON");
  exportButton.type = "button";
  exportButton.id = "feedback-export";
  exportButton.addEventListener("click", exportFeedback);
  panel.appendChild(exportButton);

  var output = document.createElement("textarea");
  output.id = "feedback-export-output";
  output.className = "feedback-export-output";
  output.readOnly = true;
  output.hidden = true;
  output.rows = 8;
  panel.appendChild(output);

  var status = el("p", "feedback-status");
  status.id = "feedback-status";
  status.setAttribute("role", "status");
  panel.appendChild(status);

  var list = el("ul", "feedback-list");
  list.id = "feedback-list";
  panel.appendChild(list);

  document.body.appendChild(panel);
}

function insidePanel(element) {
  return Boolean(closestElement(element, "#feedback-panel"));
}

document.addEventListener("DOMContentLoaded", function () {
  buildPanel();

  document.addEventListener("click", function (event) {
    if (insidePanel(event.target)) {
      return;
    }
    if (annotateElementMode) {
      annotateElementMode = false;
      var toggle = document.getElementById("feedback-element-toggle");
      if (toggle) {
        toggle.setAttribute("aria-pressed", "false");
      }
      openElementForm(event.target);
      return;
    }
    var card = closestElement(event.target, "[data-finding-id]");
    if (card) {
      openFindingForm(card);
    }
  });

  document.addEventListener("mouseup", function (event) {
    if (insidePanel(event.target)) {
      return;
    }
    var snapshot = captureSelection();
    if (snapshot && snapshot.text.trim().length > 0) {
      lastSelection = snapshot;
      showSelectionForm();
    }
  });
});
