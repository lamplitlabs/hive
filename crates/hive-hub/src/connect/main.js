import { render } from './room.js';

const root = document.querySelector('#main');
const params = new URLSearchParams(location.search);
const id = params.get('room');
const key = `hive.room.${id}`;
const invite = new URLSearchParams(location.hash.slice(1)).get('invite');
if (invite) history.replaceState(null, '', location.pathname + location.search);
let token, guest, current, previous, timer;
let tab = 'conversation';
const el = (tag, text, cls) => {
  const node = document.createElement(tag);
  if (text != null) node.textContent = text;
  if (cls) node.className = cls;
  return node;
};
function row(...children) {
  const box = el('div', null, 'row');
  box.append(...children);
  return box;
}
function button(label, action, primary = false) {
  const b = el('button', label, primary ? 'primary' : '');
  b.onclick = async () => {
    b.disabled = true;
    try { await action(); } catch (error) { notice(error.message); }
    finally { b.disabled = false; }
  };
  return b;
}
const alert = el('div', '', 'notice');
alert.setAttribute('role', 'alert');
document.body.prepend(alert);
function notice(text) { alert.textContent = text; }
function page(title, back, label = 'Back') {
  clearInterval(timer);
  timer = null;
  generation++;
  const card = el('article');
  const header = el('header', null, 'room-head');
  const heading = el('div');
  heading.append(el('p', 'Hive Connect'), el('h1', title));
  header.append(heading);
  if (back) header.append(button(label, back));
  const replaced = root.childElementCount > 0;
  root.replaceChildren(header, card);
  document.title = `${title} · Hive Connect`;
  // The pressed button went with the old view; land on the new one's heading.
  if (replaced) arrive(header);
  return card;
}
function arrive(view) {
  const heading = view.querySelector('h1');
  heading.tabIndex = -1;
  heading.focus();
}
function input(label, value = '') {
  const field = el('input');
  field.setAttribute('aria-label', label);
  field.placeholder = label;
  field.value = value;
  return field;
}
function navigate(room) { location.href = room ? `?room=${encodeURIComponent(room)}` : '/connect/'; }
async function api(body) {
  let res;
  try {
    res = await fetch('/connect/api', {
      method: 'POST', headers: { 'Content-Type': 'application/json', 'X-Hive-Connect': '1', 'X-Room-Session': token || '' },
      credentials: 'omit', redirect: 'error', body: JSON.stringify({room: id, ...body}),
    });
  } catch { throw new Error('Hive is offline. Check that the owner’s machine and connection are on.'); }
  const data = await res.json().catch(() => ({}));
  if (res.status === 401 && body.op !== 'join') {
    localStorage.removeItem(key);
    document.title = 'Access ended · Hive Connect';
    page('Access ended');
    current = null;
  }
  if (!res.ok) throw new Error(data.error || 'Could not reach this room. Try again.');
  return data;
}
async function lobby() {
  const data = await api({op:'list'});
  const mode = params.get('mode');
  const source = params.get('source');
  const project = data.projects.find(p => p.mode === mode && p.source === source);
  const rooms = data.rooms.filter(r => !source || (r.mode === mode && r.source === source));
  if (source && rooms.length === 1) return navigate(rooms[0].id);
  const card = page(project?.name || 'Your rooms', () => { location.href = source ? '/connect/' : '/chat/'; }, source ? 'All rooms' : 'Back to Hive');
  card.append(el('h2','Create a room','room-sub'), el('p', 'Only the sessions, files and memories you choose to add will be shared.'));
  const select = el('select');
  select.setAttribute('aria-label', 'Space or project');
  const options = [{mode:'home',source:'',name:'Home'}, ...data.projects];
  for (const p of options) {
    const option = el('option', p.source ? `${p.mode === 'work' ? 'Work' : 'Code'} · ${p.name}` : 'Home');
    option.selected = p === project;
    select.append(option);
  }
  const name = input('Room name', project?.name);
  name.maxLength = 160;
  select.onchange = () => { name.value = select.selectedIndex ? options[select.selectedIndex].name : ''; };
  card.append(row(select, name, button('Create room', async () => {
    const r = await api({op:'create', ...options[select.selectedIndex], name:name.value});
    navigate(r.id);
  }, true)));
  if (rooms.length) card.append(el('hr'),el('h2','Open a room','room-sub'));
  for (const r of rooms) card.append(row(button(r.name, () => navigate(r.id)), el('small', r.mode)));
  card.append(el('hr'),el('h2','Guest connection','room-sub'),el('p',data.origin ? `On · ${data.origin}` : 'Off. Only you can use these rooms.'),row(button('Manage connection',connection)));
}
async function connection() {
  const state = await api({op:'state'});
  const card = page('Guest connection', id ? openRoom : lobby);
  if (state.origin) {
    const local = state.origin.startsWith('http:');
    card.append(el('h2',local ? 'Preview on this machine only' : 'Connected','room-sub'), el('p',state.origin),
      el('p',`Guest listener: 127.0.0.1:${state.port}. Only this port is for guests.`),
      row(button('Disconnect everyone', async () => { await api({op:'stop'}); await connection(); })));
    return;
  }
  const start = async (method, origin) => {
    notice('Starting the guest connection…');
    await api({op:'start',method,origin});
    notice('');
    if (id && method !== 'proxy') await openRoom(); else await connection();
  };
  card.append(el('h2','Share from this machine','room-sub'),el('p','Keep Hive running and this machine awake. Only the separate guest service goes online. Invitations are for one room. Disconnecting stops all guests, but does not revoke memberships.'),el('hr'),
    el('h2','Temporary HTTPS link','room-sub'),el('p','Requires cloudflared. Cloudflare handles guest traffic, including shared content. The address changes on restart; send new invites then.'),
    row(button('Connect via Cloudflare', () => start('quick'),true)),el('hr'),el('h2','Use your own HTTPS address','room-sub'),
    el('p','Use a dedicated domain. Configure your HTTPS proxy to forward only to the guest port shown after starting, never the console.'));
  const address = input('https://rooms.example.org');
  card.append(row(address, button('Start guest port', () => start('proxy',address.value))),el('hr'),
    el('h2','Try it privately','room-sub'),el('p','Preview links work only in browsers on this machine.'),row(button('Start local preview', () => start('local'))));
}
async function addHistory() {
  const card = page('Add a session', openRoom);
  const selection = el('select');
  selection.setAttribute('aria-label','Private session');
  const preview = el('textarea');
  preview.placeholder = 'Paste only the text you want to share';
  preview.setAttribute('aria-label','Shared excerpt');
  preview.maxLength = 64000;
  preview.rows = 16;
  card.append(el('p','Review and edit this copy before sharing. Everyone in the room and its agent can read it. Future replies, attachments and private memory stay private.'));
  if (current.source) {
    const {sessions} = await api({op:'history'});
    selection.append(el('option','Choose a session'));
    for (const session of sessions) selection.append(el('option',session.title || session.id));
    selection.onchange = async () => {
      if (!selection.selectedIndex) return;
      selection.disabled = true;
      try {
        const session = sessions[selection.selectedIndex-1];
        const {messages} = await api({op:'history',session:session.id});
        preview.value = messages.map(m => `${m.role === 'user' ? 'Owner' : 'Hive'}: ${m.text}`).join('\n\n');
        if (preview.value.length > 64000) notice('Shorten the excerpt to 64,000 characters.');
      } catch(error) {notice(error.message);} finally {selection.disabled = false;}
    };
    if (sessions.length) card.append(row(selection));
  }
  card.append(row(preview),row(button('Share this text',async () => {
    await api({op:'import',text:preview.value}); await openRoom();
  },true)));
}
let generation = 0;
async function refresh(force = false) {
  const request = ++generation;
  const data = await api({op:'read'});
  if (generation !== request || !root.isConnected) return;
  if (alert.dataset.offline) { notice(''); delete alert.dataset.offline; }
  const next = JSON.stringify(data);
  if (force || next !== previous) {
    current = data; previous = next;
    document.title = `${current.name} · Hive Connect`;
    const opened = !root.querySelector('.room-menu') && root.childElementCount > 0;
    render(root,current,tab,actions);
    if (opened) arrive(root);
  }
}
async function send(body) {
  notice('');
  try {
    const result = await api(body);
    if (timer) await refresh();
    return result;
  } catch(error) { notice(error.message); throw error; }
}
const actions = {
  tab(next) { tab = next; render(root,current,tab,actions); }, send,
  async home() {
    if (!guest) return navigate();
    if (!confirm('Sign out? You’ll need a new invite to return.')) return;
    try { await api({op:'leave'}); localStorage.removeItem(key); location.reload(); }
    catch(error) { notice(error.message); }
  },
  history: () => addHistory().catch(error => notice(error.message)),
  connect: () => connection().catch(error => notice(error.message)),
  async download(id,name) {
    try {
      const {data} = await api({op:'download', id});
      const blob = new Blob([Uint8Array.from(atob(data), c => c.charCodeAt(0))], {type:'application/octet-stream'});
      const a = el('a'); a.download = name; a.href = URL.createObjectURL(blob); a.click();
      setTimeout(() => URL.revokeObjectURL(a.href),60000);
    } catch(error) {notice(error.message);}
  },
  async upload(file) {
    if (file.size > 5242880) { notice('Choose a file up to 5 MB.'); return; }
    const reader = new FileReader();
    const data = await new Promise((resolve,reject) => {
      reader.onload = () => resolve(reader.result.split(',')[1]);
      reader.onerror = () => reject(reader.error);
      reader.readAsDataURL(file);
    });
    await send({op:'upload',name:file.name,data});
  },
};
async function openRoom() {
  clearInterval(timer);
  await refresh(true);
  timer = setInterval(() => {
    if (!document.hidden) refresh().catch(error => {alert.dataset.offline = '1'; notice(error.message);});
  },2500);
}
async function begin() {
  guest = (await api({op:'where'})).guest;
  if (!guest && !id) return lobby();
  if (guest) {
    token = localStorage.getItem(key);
    if (invite && id && token) {
      try { return await openRoom(); } catch { if (localStorage.getItem(key)) throw new Error('Connection interrupted. Reopen your invitation.'); }
      notice('');
    }
    if (invite && id) {
      const card = page('Join a room');
      card.append(el('p','Join only if you trust the sender. This invitation works once. This browser will stay signed in for up to 30 days.'),row(button('Join room',async () => {
        const result = await api({op:'join',invite});
        token = result.token; localStorage.setItem(key,token); await openRoom();
      },true)));
      return;
    }
    if (!id || !token) {page('Invite required').append(el('p','Ask the room owner for a new invitation.')); return;}
  }
  return openRoom();
}
begin().catch(error => notice(error.message));
