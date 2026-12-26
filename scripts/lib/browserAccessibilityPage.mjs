/**
 * What the browser accessibility audit measures, from inside the page.
 *
 * `installAuditPage` is sent to the browser as text and runs before the app's
 * own code, so it may use nothing from outside its own body. It leaves one
 * object behind, `window.__a11yAudit`, that `browserAccessibility.mjs` drives.
 *
 * These are the checks that `src/lib/a11yAudit.ts` names as not covered because
 * jsdom has no layout, no colours and no focus: contrast, focus order and its
 * indicator, reading order, and the timing of live regions.
 */
export function installAuditPage() {
  const TEXT_MINIMUM = 4.5;
  const LARGE_TEXT_MINIMUM = 3;
  /** Pixels two boxes may overlap and still count as one after the other. */
  const TOLERANCE = 2;
  const TABBABLE =
    'a[href], button, input, select, textarea, summary, iframe, [contenteditable="true"], [contenteditable=""], [tabindex]';
  const POLITE = '[role="status"], [role="log"], [aria-live="polite"]';
  const LIVE = `${POLITE}, [role="alert"], [aria-live="assertive"]`;

  // --- describing and finding elements -------------------------------------

  /** Enough of an element to find it in the source, without its user content. */
  function describe(element) {
    const parts = [element.tagName.toLowerCase()];
    if (element.id) parts.push(`#${element.id}`);
    const role = element.getAttribute("role");
    if (role) parts.push(`[role="${role}"]`);
    const label = element.getAttribute("aria-label");
    if (label) parts.push(`[aria-label="${label.slice(0, 40)}"]`);
    const classes = (element.getAttribute("class") || "").trim().split(/\s+/).filter(Boolean);
    if (classes.length) parts.push(`.${classes.slice(0, 6).join(".")}`);
    return parts.join("");
  }

  function words(element) {
    return (element.textContent || "").replace(/\s+/g, " ").trim().slice(0, 60);
  }

  function isRendered(element) {
    return element.checkVisibility({ opacityProperty: true, visibilityProperty: true });
  }

  /** Clipped to a pixel: text for screen readers only, with no colours to see. */
  function isForScreenReadersOnly(element) {
    for (let node = element; node && node !== document.body; node = node.parentElement) {
      const box = node.getBoundingClientRect();
      if (box.width <= 1 && box.height <= 1 && getComputedStyle(node).overflow !== "visible") {
        return true;
      }
    }
    return false;
  }

  /** WCAG 1.4.3 leaves out controls that cannot be used at the moment. */
  function isDisabled(element) {
    if (element.closest(':disabled, [aria-disabled="true"]')) return true;
    const label = element.closest("label");
    return Boolean(label?.control?.disabled);
  }

  // --- contrast -------------------------------------------------------------

  const canvas = document.createElement("canvas");
  canvas.width = 1;
  canvas.height = 1;
  const paint = canvas.getContext("2d", { willReadFrequently: true });
  const painted = new Map();

  /**
   * The pixel that a stack of colours ends up as.
   *
   * The browser composites it, because the computed value of a colour can be
   * `oklab(…)` or `color(srgb …)` and re-implementing those is how a contrast
   * check starts to disagree with the screen.
   */
  function pixel(layers) {
    const key = layers.map(([color, alpha]) => `${color}@${alpha.toFixed(3)}`).join("|");
    const known = painted.get(key);
    if (known) return known;
    paint.globalAlpha = 1;
    paint.fillStyle = "#ffffff";
    paint.fillRect(0, 0, 1, 1);
    for (const [color, alpha] of layers) {
      paint.globalAlpha = alpha;
      paint.fillStyle = color;
      paint.fillRect(0, 0, 1, 1);
    }
    const [red, green, blue] = paint.getImageData(0, 0, 1, 1).data;
    painted.set(key, [red, green, blue]);
    return [red, green, blue];
  }

  /** Whether nothing behind this colour shows through it. */
  function coversAll(color) {
    const [onBlack, onWhite] = ["#000000", "#ffffff"].map((under) => pixel([[under, 1], [color, 1]]));
    return onBlack.every((value, index) => value === onWhite[index]);
  }

  function luminance([red, green, blue]) {
    const linear = (value) => {
      const share = value / 255;
      return share <= 0.04045 ? share / 12.92 : ((share + 0.055) / 1.055) ** 2.4;
    };
    return 0.2126 * linear(red) + 0.7152 * linear(green) + 0.0722 * linear(blue);
  }

  function ratio(first, second) {
    const [light, dark] = [luminance(first), luminance(second)].sort((a, b) => b - a);
    return (light + 0.05) / (dark + 0.05);
  }

  /**
   * The colours behind an element, outermost first, or `null` when one of them
   * is a picture or a gradient: its contrast depends on the pixel, and a guess
   * would be worse than saying that it was not decided.
   */
  function backgroundLayers(element) {
    const chain = [];
    for (let node = element; node; node = node.parentElement) chain.unshift(node);
    const layers = [];
    let opacity = 1;
    let undecided = false;
    for (const node of chain) {
      const style = getComputedStyle(node);
      opacity *= Number(style.opacity);
      const color = style.backgroundColor;
      const isOpaque = opacity === 1 && coversAll(color);
      if (isOpaque) {
        layers.length = 0;
        undecided = false;
      }
      layers.push([color, opacity]);
      if (style.backgroundImage !== "none") undecided = true;
    }
    return undecided ? null : { layers, opacity };
  }

  function hex(color) {
    return `#${color.map((value) => value.toString(16).padStart(2, "0")).join("")}`;
  }

  function contrastOf(element, color, style) {
    const behind = backgroundLayers(element);
    if (!behind) return null;
    const background = pixel(behind.layers);
    const foreground = pixel([...behind.layers, [color, behind.opacity]]);
    const size = Number.parseFloat(style.fontSize);
    const isLarge = size >= 24 || (size >= 18.66 && Number(style.fontWeight) >= 700);
    return {
      measured: ratio(foreground, background),
      minimum: isLarge ? LARGE_TEXT_MINIMUM : TEXT_MINIMUM,
      foreground: hex(foreground),
      background: hex(background),
    };
  }

  function checkContrast(root) {
    const violations = [];
    let checked = 0;
    let undecided = 0;
    const report = (element, color, text, style) => {
      const result = contrastOf(element, color, style);
      if (!result) {
        undecided += 1;
        return;
      }
      checked += 1;
      if (result.measured + 0.005 >= result.minimum) return;
      violations.push({
        rule: "contrast",
        element: describe(element),
        text,
        message:
          `${result.foreground} on ${result.background} is ${result.measured.toFixed(2)}:1, ` +
          `and this text needs ${result.minimum}:1`,
      });
    };

    const seen = new Set();
    const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
    while (walker.nextNode()) {
      const text = walker.currentNode.textContent.trim();
      const element = walker.currentNode.parentElement;
      // One letter or more: a separator such as "·" carries no information.
      if (!element || seen.has(element) || !/[\p{L}\p{N}]/u.test(text)) continue;
      seen.add(element);
      if (element.closest("svg, script, style, option, .xterm")) continue;
      if (!isRendered(element) || isForScreenReadersOnly(element) || isDisabled(element)) continue;
      const style = getComputedStyle(element);
      report(element, style.color, words(element), style);
    }
    for (const field of root.querySelectorAll("input, textarea, select")) {
      if (["checkbox", "radio", "range", "color", "hidden", "file"].includes(field.type)) continue;
      if (!isRendered(field) || isForScreenReadersOnly(field) || isDisabled(field)) continue;
      if (field.value) {
        const style = getComputedStyle(field);
        report(field, style.color, "(what is in the field)", style);
      } else if (field.placeholder) {
        const style = getComputedStyle(field, "::placeholder");
        report(field, style.color, field.placeholder.slice(0, 60), style);
      }
    }
    return { violations, checked, undecided };
  }

  // --- reading order --------------------------------------------------------

  /**
   * A screen reader follows the document, eyes follow the screen. Two
   * neighbours whose order differs are read in an order nobody designed.
   */
  function checkReadingOrder(root) {
    const violations = [];
    const matters = (element) =>
      isRendered(element) &&
      !isForScreenReadersOnly(element) &&
      !element.closest('[aria-hidden="true"]') &&
      ["static", "relative"].includes(getComputedStyle(element).position) &&
      (/[\p{L}\p{N}]/u.test(element.textContent) || element.matches(TABBABLE) || element.querySelector(TABBABLE));
    for (const parent of [root, ...root.querySelectorAll("*")]) {
      if (parent.childElementCount < 2 || parent.closest("svg, .xterm, pre, code, .katex")) continue;
      const rightToLeft = getComputedStyle(parent).direction === "rtl";
      let previous = null;
      for (const child of parent.children) {
        if (!matters(child)) continue;
        const box = child.getBoundingClientRect();
        if (!box.width || !box.height) continue;
        if (previous) {
          const isAbove = box.bottom <= previous.box.top + TOLERANCE;
          const sharesRow = box.top < previous.box.bottom - TOLERANCE && previous.box.top < box.bottom - TOLERANCE;
          const isBefore = rightToLeft
            ? box.left >= previous.box.right - TOLERANCE
            : box.right <= previous.box.left + TOLERANCE;
          // The next column of a multi-column layout starts above the last one.
          const startsColumn = isAbove && box.left >= previous.box.right - TOLERANCE;
          if ((isAbove && !startsColumn) || (sharesRow && isBefore)) {
            violations.push({
              rule: "reading-order",
              element: describe(child),
              text: words(child),
              message: `is shown ${isAbove ? "above" : "in front of"} ${describe(previous.child)}, which is read first`,
            });
          }
        }
        previous = { child, box };
      }
    }
    return violations;
  }

  // --- focus ----------------------------------------------------------------

  const focusStyles = new Map();

  function focusSignature(element) {
    const parts = [];
    let node = element;
    // A wrapper may draw the indicator for the field inside it.
    for (let depth = 0; node && depth < 4; depth += 1, node = node.parentElement) {
      const style = getComputedStyle(node);
      parts.push(
        style.outlineStyle === "none" ? "none" : `${style.outlineStyle} ${style.outlineWidth} ${style.outlineColor}`,
        style.boxShadow,
        style.borderColor,
        style.backgroundColor,
        style.color,
        style.textDecorationLine,
        style.opacity,
      );
    }
    return parts.join(";");
  }

  /** The modal dialog on top, which is where the keyboard has to stay. */
  function openDialog() {
    const dialogs = [...document.querySelectorAll('[aria-modal="true"]')].filter(isRendered);
    return dialogs[dialogs.length - 1] || null;
  }

  function tabbables(root) {
    const radios = new Set();
    return [...root.querySelectorAll(TABBABLE)].filter((element) => {
      if (element.tabIndex < 0 || element.matches(":disabled") || !isRendered(element)) return false;
      if (element.closest("[inert]") || element.matches('input[type="hidden"]')) return false;
      if (element.matches('input[type="radio"]')) {
        // One stop for the whole group: the selected one, or the first.
        const group = `${element.form?.id || ""}/${element.name}`;
        const chosen = element.name
          ? root.querySelector(`input[type="radio"][name="${CSS.escape(element.name)}"]:checked`)
          : null;
        if (chosen && chosen !== element) return false;
        if (radios.has(group)) return false;
        radios.add(group);
      }
      return true;
    });
  }

  let expected = [];
  let reached = [];

  function startFocusWalk() {
    const dialog = openDialog();
    const violations = [];
    if (dialog && !dialog.contains(document.activeElement)) {
      violations.push({
        rule: "dialog-takes-focus",
        element: describe(dialog),
        text: "",
        message: `opened and left the keyboard on ${describe(document.activeElement || document.body)}`,
      });
    }
    document.activeElement?.blur?.();
    const root = dialog || document.body;
    expected = tabbables(root);
    for (const element of expected.filter(({ tabIndex }) => tabIndex > 0)) {
      violations.push({
        rule: "focus-order",
        element: describe(element),
        text: words(element),
        message: `jumps ahead of everything before it with tabindex="${element.tabIndex}"`,
      });
    }
    // They are reached before the walk starts, wherever it starts.
    expected = expected.filter(({ tabIndex }) => tabIndex === 0);
    reached = [];
    focusStyles.clear();
    for (const element of expected) focusStyles.set(element, focusSignature(element));
    // Tab starts from here instead of wherever the last click was.
    const start = dialog || document.body;
    const hadTabIndex = start.getAttribute("tabindex");
    if (hadTabIndex === null) start.setAttribute("tabindex", "-1");
    start.focus({ preventScroll: true });
    if (hadTabIndex === null) start.removeAttribute("tabindex");
    return { violations, count: expected.length };
  }

  /** Looks at the element one press of Tab has moved to. */
  function readFocus() {
    const element = document.activeElement;
    if (!element || element === document.body || element === document.documentElement) {
      // Past the last stop. On a page that is the end; from a modal window the
      // next one is behind it, and whether Tab lands there or on nothing first
      // differs from run to run.
      const left = openDialog();
      const last = reached[reached.length - 1];
      if (!left || !last) return { done: true, violations: [] };
      return {
        done: true,
        violations: [
          {
            rule: "focus-leaves-dialog",
            element: describe(last),
            text: words(last),
            message: `is the last stop, and Tab goes on out of ${describe(left)}`,
          },
        ],
      };
    }
    if (reached.includes(element)) return { done: true, violations: [] };
    const violations = [];
    const add = (rule, message) =>
      violations.push({ rule, element: describe(element), text: words(element), message });
    const previous = reached[reached.length - 1];
    reached.push(element);
    const dialog = openDialog();
    if (dialog && !dialog.contains(element)) {
      add("focus-leaves-dialog", `takes the keyboard while ${describe(dialog)} is open`);
      return { done: true, violations };
    }
    if (previous && element.compareDocumentPosition(previous) & Node.DOCUMENT_POSITION_FOLLOWING) {
      add("focus-order", `comes after ${describe(previous)}, which stands behind it in the document`);
    }
    const box = element.getBoundingClientRect();
    const isOnScreen =
      box.width > 0 && box.height > 0 &&
      box.bottom > 0 && box.right > 0 && box.top < innerHeight && box.left < innerWidth;
    // A native control may be hidden behind the drawn one that its label shows.
    const stand = element.matches("input") ? element.closest("label") || element.parentElement : null;
    if (!isOnScreen || (isForScreenReadersOnly(element) && !stand)) {
      add("focus-visible-element", "has the keyboard and is nowhere on the screen");
    }
    const before = focusStyles.get(element);
    if (before !== undefined && before === focusSignature(element)) {
      const sibling = element.matches("input") ? element.nextElementSibling : null;
      if (!sibling) add("focus-indicator", "looks the same with and without the keyboard on it");
    }
    return { done: false, violations };
  }

  function finishFocusWalk() {
    const missed = expected.filter((element) => element.isConnected && isRendered(element) && !reached.includes(element));
    return {
      reached: reached.length,
      violations: missed.map((element) => ({
        rule: "focus-reaches-all",
        element: describe(element),
        text: words(element),
        message: "can be used with a mouse and is never reached with Tab",
      })),
    };
  }

  // --- live regions ---------------------------------------------------------

  const lateRegions = [];
  const announced = [];

  /**
   * A polite live region is announced when its content changes. One that
   * arrives together with its message has not changed, and most screen readers
   * say nothing. (`role="alert"` is announced on arrival.) It is fine when a
   * region that was there before says the same.
   */
  function watchLiveRegions() {
    // What a page has from the start is its content and not a message.
    let isLoaded = false;
    addEventListener("load", () => setTimeout(() => { isLoaded = true; }));
    new MutationObserver((records) => {
      if (!isLoaded) return;
      const arrived = new Set();
      for (const record of records) {
        for (const node of record.addedNodes) {
          if (node.nodeType !== Node.ELEMENT_NODE || !node.matches(POLITE)) continue;
          arrived.add(node);
          const text = words(node);
          if (!text || node.parentElement?.closest(LIVE)) continue;
          lateRegions.push({
            rule: "live-region-timing",
            element: describe(node),
            text,
            message: "arrives together with its message, so most screen readers do not announce it",
          });
        }
      }
      for (const { target } of records) {
        const element = target.nodeType === Node.ELEMENT_NODE ? target : target.parentElement;
        const region = element?.closest(POLITE);
        if (region && !arrived.has(region)) announced.push((region.textContent || "").replace(/\s+/g, " ").trim());
      }
    }).observe(document, { childList: true, characterData: true, subtree: true });
  }

  function takeLateRegions() {
    const silent = lateRegions.splice(0).filter(({ text }) => !announced.some((message) => message.includes(text)));
    announced.length = 0;
    return silent;
  }

  function checkLiveRegions(root) {
    const violations = [];
    for (const region of root.querySelectorAll(LIVE)) {
      const add = (rule, message) =>
        violations.push({ rule, element: describe(region), text: words(region), message });
      const outer = region.parentElement?.closest(LIVE);
      if (outer) add("live-region-nesting", `stands inside ${describe(outer)}, so its message is announced twice`);
      if (region.closest('[aria-hidden="true"]')) {
        add("live-region-hidden", "is hidden from screen readers, so nothing in it is announced");
      }
    }
    return violations;
  }

  // --- the pieces together --------------------------------------------------

  /** Brings every transition to its end: half a fade has half the contrast. */
  function settle() {
    for (const animation of document.getAnimations()) {
      try {
        animation.finish();
      } catch {
        animation.cancel();
      }
    }
  }

  window.__a11yAudit = {
    settle,
    checkContrast: () => checkContrast(openDialog() || document.body),
    checkStructure: () => {
      const root = openDialog() || document.body;
      return [...checkReadingOrder(root), ...checkLiveRegions(root)];
    },
    takeLateRegions,
    startFocusWalk,
    readFocus,
    finishFocusWalk,
  };
  watchLiveRegions();
}
