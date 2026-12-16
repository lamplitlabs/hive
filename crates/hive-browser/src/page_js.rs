//! The small scripts the browser runs in a page for Hive: what is under
//! a point, what an element is, choosing in a dropdown. Each is one
//! function with no outside names, called with its arguments as JSON.
//! They run in the page's own world, where a React page keeps the names
//! of its components.

/// `(x, y) => element | null`, through open shadow roots and frames of
/// the same origin. Prefixed to the functions below as `at`.
const AT: &str = r#"
function at(x, y) {
  var doc = document, el = null, guard = 0;
  while (guard++ < 20) {
    var hit = doc.elementFromPoint(x, y);
    if (!hit) break;
    el = hit;
    var deeper = 0;
    while (el.shadowRoot && deeper++ < 20) {
      var inner = el.shadowRoot.elementFromPoint(x, y);
      if (!inner || inner === el) break;
      el = inner;
    }
    if (el.tagName !== 'IFRAME' && el.tagName !== 'FRAME') break;
    var inside = null;
    try { inside = el.contentDocument; } catch (e) { inside = null; }
    if (!inside) break;
    var r = el.getBoundingClientRect();
    x -= r.left + el.clientLeft; y -= r.top + el.clientTop;
    doc = inside;
  }
  return el;
}
"#;

fn with_at(body: &str) -> String {
    format!("function(){{{AT}\nreturn ({body}).apply(null, arguments);}}")
}

/// `(x, y) => null | {x, y, w, h, options: [{value, label, selected, disabled}]}`:
/// the dropdown under the point. A browser without a window draws no
/// menu for one, so the console draws it.
pub fn select_at() -> String {
    with_at(
        r#"function(x, y) {
  var el = at(x, y);
  while (el && el.tagName !== 'SELECT') el = el.tagName === 'OPTION' || el.tagName === 'OPTGROUP' ? el.parentElement : null;
  if (!el || el.disabled || el.multiple || el.size > 1) return null;
  var r = el.getBoundingClientRect(), options = [];
  for (var i = 0; i < el.options.length && i < 500; i++) {
    var o = el.options[i];
    options.push({ value: o.value, label: (o.label || o.text || '').slice(0, 200), selected: o.selected, disabled: o.disabled || (o.parentElement && o.parentElement.disabled) || false });
  }
  return { x: Math.round(r.left), y: Math.round(r.top), w: Math.round(r.width), h: Math.round(r.height), options: options };
}"#,
    )
}

/// `(x, y, value) => bool`: chooses `value` in the dropdown under the point.
pub fn choose_at() -> String {
    with_at(
        r#"function(x, y, value) {
  var el = at(x, y);
  while (el && el.tagName !== 'SELECT') el = el.tagName === 'OPTION' || el.tagName === 'OPTGROUP' ? el.parentElement : null;
  if (!el || el.disabled) return false;
  for (var i = 0; i < el.options.length; i++) {
    if (el.options[i].value === value && !el.options[i].disabled) {
      if (el.selectedIndex !== i) {
        el.selectedIndex = i;
        el.dispatchEvent(new Event('input', { bubbles: true }));
        el.dispatchEvent(new Event('change', { bubbles: true }));
      }
      el.focus();
      return true;
    }
  }
  return false;
}"#,
    )
}

/// `(x, y) => "pointer"`: the cursor a page shows at the point.
pub fn cursor_at() -> String {
    with_at(
        r#"function(x, y) {
  var el = at(x, y);
  if (!el) return 'default';
  var c = getComputedStyle(el).cursor || 'auto';
  if (c !== 'auto') return c.indexOf('url(') >= 0 ? 'pointer' : c;
  var tag = el.tagName;
  if (tag === 'INPUT' || tag === 'TEXTAREA') {
    var t = (el.getAttribute('type') || 'text').toLowerCase();
    return ['button', 'submit', 'reset', 'checkbox', 'radio', 'range', 'file', 'color', 'image'].indexOf(t) >= 0 ? 'default' : 'text';
  }
  if (el.isContentEditable) return 'text';
  if (el.closest && el.closest('a[href]')) return 'pointer';
  var sel = getComputedStyle(el).userSelect;
  for (var n = el.firstChild; n; n = n.nextSibling) if (n.nodeType === 3 && n.nodeValue.trim() && sel !== 'none') return 'text';
  return 'default';
}"#,
    )
}

const DESCRIBE: &str = r#"
function cut(s, n) { s = String(s == null ? '' : s); return s.length > n ? s.slice(0, n) : s; }
function classList(el) {
  var out = [], cls = typeof el.className === 'string' ? el.className : (el.getAttribute('class') || '');
  cls.split(/\s+/).forEach(function (c) { if (c && out.length < 12) out.push(c); });
  return out;
}
function nameOf(el) {
  var cls = classList(el).slice(0, 2);
  return el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (cls.length ? '.' + cls.join('.') : '');
}
function selectorOf(el) {
  var parts = [], node = el;
  while (node && node.nodeType === 1 && node !== node.ownerDocument.documentElement && parts.length < 12) {
    var tag = node.tagName.toLowerCase();
    if (node.id && /^[A-Za-z][\w-]*$/.test(node.id)) { parts.unshift(tag + '#' + node.id); break; }
    var step = tag, parent = node.parentElement;
    if (parent) {
      var same = Array.prototype.filter.call(parent.children, function (c) { return c.tagName === node.tagName; });
      if (same.length > 1) step += ':nth-of-type(' + (same.indexOf(node) + 1) + ')';
    }
    parts.unshift(step);
    if (tag === 'body') break;
    node = parent;
  }
  return parts.join(' > ');
}
function componentsOf(el) {
  var key = null;
  for (var k in el) if (k.indexOf('__reactFiber$') === 0 || k.indexOf('__reactInternalInstance$') === 0) { key = k; break; }
  if (!key) return [];
  var out = [], fiber = el[key], guard = 0;
  while (fiber && out.length < 6 && guard++ < 400) {
    var t = fiber.type;
    var name = typeof t === 'function' ? (t.displayName || t.name) : (t && typeof t === 'object' ? (t.displayName || (t.render && (t.render.displayName || t.render.name)) || (t.type && (t.type.displayName || t.type.name))) : '');
    if (name && /^[A-Z]/.test(name) && out.indexOf(name) < 0) out.push(name);
    fiber = fiber.return;
  }
  return out;
}
function boxOf(el) {
  // In the top page's own coordinates, also for an element inside a frame.
  var r = el.getBoundingClientRect(), x = r.left, y = r.top, win = el.ownerDocument.defaultView, guard = 0;
  while (win && win !== window && win.frameElement && guard++ < 20) {
    var f = win.frameElement.getBoundingClientRect();
    x += f.left + win.frameElement.clientLeft; y += f.top + win.frameElement.clientTop;
    win = win.parent;
  }
  return { x: Math.round(x), y: Math.round(y), w: Math.round(r.width), h: Math.round(r.height) };
}
"#;

fn with_describe(body: &str) -> String {
    format!("function(){{{AT}{DESCRIBE}\nreturn ({body}).apply(null, arguments);}}")
}

/// `(x, y) => null | {rect: {x, y, w, h}, label}`: the box of what is
/// under the point, for the outline shown while picking.
pub fn probe() -> String {
    with_describe(
        r#"function(x, y) {
  var el = at(x, y);
  if (!el || el === document.documentElement) return null;
  var b = boxOf(el);
  return { rect: b, label: nameOf(el) + '  ' + b.w + '×' + b.h };
}"#,
    )
}

/// `(x, y) => null | pick`: the element under the point as the console's
/// Pick describes one (`ElementPick` in web/hub/src/lib/pick.ts, less its key).
pub fn pick() -> String {
    with_describe(
        r#"function(x, y) {
  var el = at(x, y);
  if (!el || el === document.documentElement) return null;
  var b = boxOf(el);
  var label = el.getAttribute('aria-label') || el.getAttribute('alt') || el.getAttribute('title') || el.getAttribute('placeholder') || el.getAttribute('name') || '';
  return {
    url: location.href, title: cut(document.title, 200),
    tag: el.tagName.toLowerCase(), id: cut(el.id || '', 120), classes: classList(el),
    text: cut((el.innerText || el.textContent || '').replace(/\s+/g, ' ').trim(), 400),
    html: cut(el.outerHTML || '', 2000), selector: cut(selectorOf(el), 500),
    role: cut(el.getAttribute('role') || '', 40), label: cut(label, 200),
    href: cut(el.getAttribute('href') || '', 500), src: cut(el.getAttribute('src') || '', 500),
    components: componentsOf(el),
    rect: { x: b.x + Math.round(window.scrollX), y: b.y + Math.round(window.scrollY), w: b.w, h: b.h }
  };
}"#,
    )
}

/// `() => {text, editable}`: what is selected, in the page or in the
/// field that has the focus, and whether the focus is somewhere text can
/// be taken out of (a cut removes it only there).
pub const SELECTION: &str = r#"function() {
  var a = document.activeElement, guard = 0;
  while (a && a.shadowRoot && a.shadowRoot.activeElement && guard++ < 20) a = a.shadowRoot.activeElement;
  var field = a && (a.tagName === 'INPUT' || a.tagName === 'TEXTAREA');
  var editable = !!a && ((field && !a.readOnly && !a.disabled) || a.isContentEditable);
  if (field) {
    if ((a.getAttribute('type') || '').toLowerCase() === 'password') return { text: '', editable: editable };
    try { if (a.selectionStart !== a.selectionEnd) return { text: String(a.value).slice(a.selectionStart, a.selectionEnd).slice(0, 200000), editable: editable }; } catch (e) {}
  }
  return { text: String(window.getSelection ? window.getSelection() : '').slice(0, 200000), editable: editable };
}"#;

/// On a field (`this`), `(value) => bool`: sets a value the way typing
/// cannot (a date, a colour, a slider) and tells the page it changed.
pub const SET_VALUE: &str = r#"function(value) {
  var proto = this.tagName === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
  var set = Object.getOwnPropertyDescriptor(proto, 'value');
  if (set && set.set) set.set.call(this, value); else this.value = value;
  this.dispatchEvent(new Event('input', { bubbles: true }));
  this.dispatchEvent(new Event('change', { bubbles: true }));
  return this.value === String(value);
}"#;

/// `() => {y, height, view}`: how far the page is scrolled, how tall it
/// is and how much of it shows.
pub const SCROLL: &str = r#"function() {
  var d = document.documentElement, b = document.body || d;
  return { y: Math.round(window.scrollY), height: Math.max(d.scrollHeight, b.scrollHeight), view: window.innerHeight };
}"#;

/// `(words) => bool`: whether the page shows the words (case ignored).
pub const HAS_TEXT: &str = r#"function(words) {
  var t = (document.body ? document.body.innerText : '') || '';
  return t.toLowerCase().indexOf(String(words).toLowerCase()) >= 0;
}"#;

/// On an element (`this`), `() => {tag, type, disabled, editable, over}`:
/// what it is and, when another element lies over its middle, that one's
/// name.
pub const WHAT: &str = r#"function() {
  function nameOf(el) {
    var cls = (typeof el.className === 'string' ? el.className : '').split(/\s+/).filter(Boolean).slice(0, 2);
    return el.tagName.toLowerCase() + (el.id ? '#' + el.id : '') + (cls.length ? '.' + cls.join('.') : '');
  }
  var out = { tag: this.tagName, type: (this.getAttribute('type') || '').toLowerCase(), disabled: !!this.disabled, editable: !!this.isContentEditable, over: '' };
  var rects = this.getClientRects ? this.getClientRects() : [];
  if (!rects.length) return out;
  var r = rects[0], x = r.left + r.width / 2, y = r.top + r.height / 2;
  var root = this.getRootNode ? this.getRootNode() : document;
  var top = (root && root.elementFromPoint ? root : document).elementFromPoint(x, y);
  if (top && top !== this && !this.contains(top) && !top.contains(this)) {
    var label = this.labels ? Array.prototype.some.call(this.labels, function (l) { return l === top || l.contains(top); }) : false;
    if (!label) out.over = nameOf(top);
  }
  return out;
}"#;

/// On a dropdown or one of its options (`this`), `(wanted) => {ok,
/// label, options}`: chooses the option whose value or label is `wanted`
/// (for an option: that option).
pub const CHOOSE: &str = r#"function(wanted) {
  var select = this, index = -1;
  if (this.tagName === 'OPTION') {
    select = this.closest('select');
    if (select) index = Array.prototype.indexOf.call(select.options, this);
  }
  if (!select || select.tagName !== 'SELECT') return { ok: false, why: 'not a dropdown', options: [] };
  var labels = Array.prototype.map.call(select.options, function (o) { return (o.label || o.text || '').trim(); });
  if (index < 0) {
    var w = String(wanted).trim(), lw = w.toLowerCase();
    var tries = [
      function (o, l) { return o.value === w || l === w; },
      function (o, l) { return o.value.toLowerCase() === lw || l.toLowerCase() === lw; },
      function (o, l) { return lw && l.toLowerCase().indexOf(lw) >= 0; }
    ];
    for (var t = 0; t < tries.length && index < 0; t++)
      for (var i = 0; i < select.options.length; i++)
        if (tries[t](select.options[i], labels[i])) { index = i; break; }
  }
  if (index < 0) return { ok: false, why: 'no such choice', options: labels.slice(0, 60) };
  if (select.disabled || select.options[index].disabled) return { ok: false, why: 'that choice is switched off', options: labels.slice(0, 60) };
  if (select.multiple) select.options[index].selected = true;
  else if (select.selectedIndex === index) return { ok: true, label: labels[index], same: true, options: [] };
  else select.selectedIndex = index;
  select.dispatchEvent(new Event('input', { bubbles: true }));
  select.dispatchEvent(new Event('change', { bubbles: true }));
  return { ok: true, label: labels[index], options: [] };
}"#;
