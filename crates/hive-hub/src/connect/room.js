// Keep drafts in the room's own controls, never in shared or persistent storage.
const views = new WeakMap();
const tabs = {
  conversation: 'Conversation', files: 'Files', tasks: 'Tasks',
  memory: 'Memory', people: 'People', agent: 'Agent access',
};
const descriptions = {
  viewer: 'Can read the room and download files. No access to your private sessions.',
  collaborator: 'Can talk to the agent, share files and add tasks and memories. No access to your private sessions.',
  manager: 'Can also remove files and memories, and manage viewers and collaborators. No access to your private sessions.',
};
const title = word => word.charAt(0).toUpperCase() + word.slice(1);

function el(tag, text, className) {
  const element = document.createElement(tag);
  if (text != null) element.textContent = text;
  if (className) element.className = className;
  return element;
}

function group(className, ...children) {
  const div = el('div', null, className);
  div.append(...children);
  return div;
}

function button(label, click, className) {
  const b = el('button', label, className);
  b.type = 'button';
  b.onclick = click;
  return b;
}

function field(tag, label) {
  const input = el(tag);
  input.setAttribute('aria-label', label);
  input.placeholder = label;
  return input;
}

function choices(label, values, selected) {
  const select = field('select', label);
  for (const [value, text] of values) select.add(new Option(text, value));
  select.value = selected;
  return select;
}

function folder() {
  const ns = 'http://www.w3.org/2000/svg';
  const svg = document.createElementNS(ns, 'svg');
  svg.setAttribute('class', 'room-folder');
  svg.setAttribute('viewBox', '0 0 24 24');
  svg.setAttribute('aria-hidden', 'true');
  const path = document.createElementNS(ns, 'path');
  path.setAttribute('fill', 'none');
  path.setAttribute('stroke', 'currentColor');
  path.setAttribute('stroke-width', '1.7');
  path.setAttribute('stroke-linejoin', 'round');
  path.setAttribute('d', 'M3 19V5a2 2 0 012-2h5l3 3h6a2 2 0 012 2v2M3 20h16l4-10H7z');
  svg.append(path);
  return svg;
}

function shell(root, room, actions) {
  const owner = room.me.role === 'owner';
  const head = group('room-head', folder(), group('', el('p', `Hive Connect / ${title(room.mode)}`),
    el('h1', room.name)), button(owner ? 'Back to rooms' : 'Sign out', () => actions.home()));
  const menu = el('article', null, 'room-menu');
  const nav = el('nav');
  nav.setAttribute('aria-label', 'Room');
  for (const [key, label] of Object.entries(tabs)) {
    const b = button(label, () => actions.tab(key));
    b.dataset.tab = key;
    nav.append(b);
  }
  menu.append(el('strong', 'Hive Connect'), nav);
  const panel = el('article', null, 'room-panel');
  root.replaceChildren(head, group('room-body', menu, panel));
  return { id: room.id, me: room.me.id, role: room.me.role, nav, panel, drafts: new Map() };
}

// Polling may replace a panel while a request is in flight. Reuse its input
// nodes, and only clear a submitted value if it hasn't changed since sending.
function draft(view, key, tag, label) {
  if (!view.drafts.has(key)) view.drafts.set(key, field(tag, label));
  return view.drafts.get(key);
}

function form(label, submit, className) {
  const form = el('form', null, className);
  const save = el('button', label, 'primary');
  save.type = 'submit';
  form.onsubmit = async event => {
    event.preventDefault();
    if (save.disabled) return;
    save.disabled = true;
    try {
      await submit(event.submitter);
    } catch {
      // The transport displays the error. Leave the draft for retry.
    } finally {
      save.disabled = false;
    }
  };
  return [form, save];
}

function operation(actions, label, op, id, confirmText) {
  const b = button(label, async () => {
    if (confirmText && !window.confirm(confirmText)) return;
    b.disabled = true;
    try { await actions.send({ op, id }); }
    catch { /* shown by the transport */ }
    finally { b.disabled = false; }
  }, confirmText ? 'room-remove' : '');
  b.dataset.focus = `${op}-${id}`;
  return b;
}

function showLink(box, link) {
  const input = field('input', 'Invite link');
  input.readOnly = true;
  input.value = link;
  const hint = el('p', 'Send this link privately. It works once and expires in 24 hours.', 'room-help');
  const copy = button('Copy link', async () => {
    try {
      await navigator.clipboard.writeText(link);
      copy.textContent = 'Copied';
    } catch {
      input.select();
      hint.textContent = 'Copy the selected link and send it privately.';
    }
  });
  box.replaceChildren(group('row', input, copy), hint);
}

function people(view, room, actions) {
  const { panel, owner, manage } = view;
  const roles = Object.keys(descriptions).filter(r => owner || r !== 'manager').map(r => [r, title(r)]);
  if (manage && room.origin) {
    const name = draft(view, 'invite', 'input', 'Partner’s name');
    name.required = true;
    name.maxLength = 80;
    const role = choices('Invite role', roles, view.inviteRole || 'collaborator');
    const help = el('p', descriptions[role.value], 'room-help');
    role.onchange = () => {
      view.inviteRole = role.value;
      help.textContent = descriptions[role.value];
    };
    view.inviteBox ??= group('');
    view.inviteBox.setAttribute('role', 'status');
    const [invite, save] = form('Create invite link', async () => {
      const value = name.value;
      const { link } = await actions.send({ op: 'invite', name: value.trim(), role: role.value });
      if (name.value === value) name.value = '';
      if (view.inviteBox) showLink(view.inviteBox, link);
    });
    invite.append(group('row room-invite', name, role), help, save);
    panel.append(el('h2', 'Invite someone'), invite, view.inviteBox, el('hr'));
  } else if (owner) {
    panel.append(el('h2', 'Invite someone'),
      el('p', 'Connect this room before creating an invite link.', 'room-help'),
      button('Connect', () => actions.connect(), 'primary'), el('hr'));
  }
  panel.append(el('h2', 'People with access'));
  for (const person of room.people) {
    const self = person.id === room.me.id;
    const name = self ? 'You' : person.name;
    const info = group('room-grow', el('strong', name, 'room-name'));
    if (person.pending) info.append(el('p', 'Invite pending'));
    if (person.expires) info.append(el('small', `Expires ${new Date(person.expires).toLocaleString()}`));
    const row = group('room-line', el('span', Array.from(name)[0]?.toUpperCase(), 'room-face'), info);
    if (!self && manage && roles.some(([role]) => person.role === role)) {
      const role = choices(`Role for ${name}`, roles, person.role);
      role.dataset.focus = `role-${person.id}`;
      role.onchange = async () => {
        role.disabled = true;
        try { await actions.send({ op: 'role', id: person.id, role: role.value }); }
        catch { role.value = person.role; }
        finally { role.disabled = false; }
      };
      const revoke = person.pending ? 'Cancel invite' : 'Revoke';
      row.append(role, operation(actions, revoke, 'revoke', person.id, `${revoke} for ${name}?`));
    } else row.append(el('small', title(person.role)));
    panel.append(row);
  }
}

function conversation(view, room, actions) {
  const { panel, owner, write } = view;
  const heading = group('room-line room-actions', el('h2', 'Conversation'));
  if (owner) heading.append(button('Add a session', () => actions.history()));
  const log = group('room-log');
  log.setAttribute('role', 'log');
  log.setAttribute('aria-label', 'Conversation');
  const kinds = {
    question: 'Asked the agent', agent: 'Agent reply', history: 'Shared history',
    pending: 'Agent is thinking…', waiting: 'Waiting for owner approval', error: 'Agent error',
  };
  if (!room.messages.length) log.append(el('p', 'Everyone in this room can read messages here.'));
  for (const msg of room.messages) {
    const meta = group('room-line room-meta', el('strong', msg.name, 'room-name'));
    if (kinds[msg.kind]) meta.append(el('small', kinds[msg.kind], msg.kind === 'error' ? 'room-error' : 'room-subtle'));
    const when = new Date(msg.at);
    if (!Number.isNaN(when.getTime())) {
      const time = el('time', when.toLocaleString(undefined, { dateStyle: 'short', timeStyle: 'short' }), 'muted');
      time.dateTime = when.toISOString();
      meta.append(time);
    }
    const entry = el('section');
    entry.append(meta, el('div', msg.text, 'room-pre'));
    if (owner && msg.kind === 'waiting') {
      entry.append(group('row', operation(actions, 'Approve', 'approve', msg.id),
        operation(actions, 'Decline', 'decline', msg.id)));
    }
    log.append(entry);
  }
  panel.append(heading, log);
  if (!write) return;
  const input = draft(view, 'message', 'textarea', 'Write a message or ask the agent');
  input.required = true;
  const ask = el('button', 'Ask agent');
  ask.type = 'submit';
  const [composer, send] = form('Send', async submitter => {
    const value = input.value;
    await actions.send({ op: submitter === ask ? 'ask' : 'message', text: value.trim() });
    if (input.value === value) input.value = '';
  });
  input.onkeydown = event => {
    if (event.key === 'Enter' && (event.metaKey || event.ctrlKey) && !event.isComposing) {
      event.preventDefault();
      composer.requestSubmit(send);
    }
  };
  composer.append(input, group('row', send, ask));
  if (!room.budget) composer.append(el('p', 'Agent questions wait for owner approval.', 'room-help'));
  panel.append(el('hr'), composer);
}

function files(view, room, actions) {
  const { panel, manage, write } = view;
  panel.append(el('h2', 'Files'));
  if (write) {
    const input = draft(view, 'file', 'input', 'File to share');
    input.type = 'file';
    input.className = 'room-file';
    input.required = true;
    const help = el('p', 'Up to 5 MiB per file. Everyone in this room can download it.');
    const [upload, save] = form('Upload file', async () => {
      const file = input.files[0];
      if (file.size > 5 * 1024 * 1024) {
        input.setCustomValidity('Choose a file of 5 MiB or less.');
        input.reportValidity();
        return;
      }
      await actions.upload(file);
      if (file === input.files[0]) input.value = '';
    }, 'row');
    input.onchange = () => input.setCustomValidity('');
    upload.append(input, save);
    panel.append(help, upload, el('hr'));
  }
  if (!room.files.length) panel.append(el('p', 'No shared files yet.'));
  for (const file of room.files) {
    const size = file.size < 1024 ? `${file.size} B` : `${(file.size / 1024).toFixed(1)} KiB`;
    const row = group('room-line', group('room-grow', el('strong', file.name, 'room-name'),
      el('p', `${size} · ${file.by}`)), button('Download', () => actions.download(file.id, file.name)));
    if (manage) row.append(operation(actions, 'Remove', 'remove_file', file.id, `Remove ${file.name} for everyone?`));
    panel.append(row);
  }
}

function notes(view, room, actions, tasks) {
  const { panel, manage, write } = view;
  const op = tasks ? 'task' : 'memory';
  const items = tasks ? room.tasks : room.memory;
  panel.append(el('h2', tasks ? 'Tasks' : 'Memory'));
  if (write) {
    const input = draft(view, op, 'textarea', tasks ? 'What needs doing?' : 'What should the room remember?');
    input.required = true;
    const assignees = room.people.filter(p => !p.pending).map(p => [p.name, p.name]);
    const assignee = choices('Assign to', [['', 'Unassigned'], ...assignees], view.assign || '');
    if (assignee.selectedIndex < 0) assignee.value = '';
    assignee.onchange = () => { view.assign = assignee.value; };
    const [editor, save] = form(tasks ? 'Add task' : 'Add memory', async () => {
      const value = input.value;
      const body = { op, text: value.trim() };
      if (tasks) body.assignee = assignee.value;
      await actions.send(body);
      if (input.value === value) input.value = '';
    });
    editor.append(input, tasks ? group('row', assignee, save) : group('row', save));
    panel.append(editor, el('hr'));
  }
  if (!items.length) panel.append(el('p', tasks ? 'No tasks yet.' : 'No shared memories yet.'));
  for (const item of items) {
    const row = group(tasks ? 'room-line room-task' : 'room-line');
    if (tasks) {
      const check = field('input', item.text);
      check.type = 'checkbox';
      check.dataset.focus = `task-${item.id}`;
      check.checked = item.done;
      check.disabled = !write;
      check.onchange = async () => {
        check.disabled = true;
        try { await actions.send({ op: 'toggle', id: item.id }); }
        catch { check.checked = item.done; }
        finally { check.disabled = false; }
      };
      row.append(check);
    }
    const assigned = tasks && item.assignee ? `Assigned to ${item.assignee} · ` : '';
    row.append(group('room-grow', el('div', item.text, 'room-pre'), el('p', `${assigned}Added by ${item.by}`)));
    if (tasks && item.board) row.append(el('small', `Sent to Code · ${item.board}`));
    if (tasks && !item.board && view.owner && room.mode === 'code') {
      row.append(button('Send to Code', async () => {
        const brief = window.prompt(`Review the brief for ${room.source}. The project’s agents may act on it and use your budget. Only this text will go to the board.`, item.text);
        if (brief?.trim()) {
          try { await actions.send({op:'handoff', id:item.id, brief}); }
          catch { /* shown by the transport */ }
        }
      }));
    }
    if (!tasks && manage) row.append(operation(actions, 'Remove', 'remove_memory', item.id, 'Remove this memory for everyone?'));
    panel.append(row);
  }
}

function agent(view, room, actions) {
  const { panel, owner } = view;
  panel.append(el('h2', 'Agent access'),
    el('p', 'Questions and recent shared text, including tasks and memories, go to the owner’s model provider. The agent can’t read uploaded files, open private sessions or use tools.'),
    el('hr'), el('h2', `${room.budget} automatic ${room.budget === 1 ? 'reply' : 'replies'} left`),
    el('p', 'Each automatic reply uses one call. At zero, new questions wait for the owner to approve or decline them in Conversation.'));
  if (!owner) return;
  const count = draft(view, 'budget', 'input', 'Remaining agent calls');
  count.type = 'number';
  count.min = 0;
  count.max = 100;
  count.required = true;
  if (!view.editingBudget) count.value = room.budget;
  count.oninput = () => { view.editingBudget = true; };
  const [editor, save] = form('Set budget', async () => {
    const budget = count.valueAsNumber;
    await actions.send({ op: 'budget', budget });
    if (count.valueAsNumber === budget) view.editingBudget = false;
  }, 'row');
  count.className = 'room-count';
  editor.append(count, save);
  panel.append(editor, el('p', 'Choose 0–100 calls. This replaces the remaining budget.', 'room-help'));
}

export function render(root, room, tab, actions) {
  let view = views.get(root);
  if (!view || !root.contains(view.panel) || view.id !== room.id || view.me !== room.me.id || view.role !== room.me.role) {
    view = shell(root, room, actions);
    views.set(root, view);
  }
  view.owner = room.me.role === 'owner';
  view.manage = view.owner || room.me.role === 'manager';
  view.write = room.me.role !== 'viewer';
  const { panel, nav } = view;
  const focus = panel.contains(document.activeElement) ? document.activeElement : null;
  const oldLog = panel.querySelector('.room-log');
  const top = oldLog && oldLog.scrollHeight - oldLog.clientHeight - oldLog.scrollTop > 30 ? oldLog.scrollTop : null;
  for (const b of nav.children) {
    if (b.dataset.tab === tab) b.setAttribute('aria-current', 'page');
    else b.removeAttribute('aria-current');
  }
  // A one-use link should not linger outside its invitation screen.
  if (tab !== 'people' || view.origin !== room.origin) view.inviteBox = null;
  view.origin = room.origin;
  panel.replaceChildren();
  switch (tab) {
    case 'people': people(view, room, actions); break;
    case 'files': files(view, room, actions); break;
    case 'tasks': case 'memory': notes(view, room, actions, tab === 'tasks'); break;
    case 'agent': agent(view, room, actions); break;
    default: conversation(view, room, actions);
  }
  const log = panel.querySelector('.room-log');
  if (log) log.scrollTop = top ?? log.scrollHeight;
  if (focus && view.tab === tab) {
    const target = panel.contains(focus) ? focus : Array.from(panel.querySelectorAll('[data-focus]'))
      .find(node => node.dataset.focus === focus.dataset.focus);
    target?.focus({ preventScroll: true });
  }
  view.tab = tab;
}
