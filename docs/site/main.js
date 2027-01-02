{
const $ = (s, el = document) => el.querySelector(s);
const $$ = (s, el = document) => [...el.querySelectorAll(s)];
const root = document.documentElement;
const story = root.classList.contains('story');
const calm = matchMedia('(prefers-reduced-motion: reduce)').matches;
const time = s => (calm ? 0 : s);   // every tween keeps its end state, without the way there
const clamp = gsap.utils.clamp;
const part = (t, a, b) => clamp(0, 1, (t - a) / (b - a));
const inOut = p => (p < .5 ? 4 * p * p * p : 1 - (2 - 2 * p) ** 3 / 2);
gsap.registerPlugin(ScrollTrigger);
gsap.defaults({ ease: 'power3.out' });

/* ---------- one day, one state: every list, timer and chart on the page shows this ---------- */
const KEYS = ['lab', 'weeks', 'exercise', 'study', 'read', 'plan'];
const SESSION = 25 * 60, START = 256, BOOK = 352;
const S = { ticks: {}, elapsed: 0, pages: 0, own: {} };   // own: the visitor decided this one, so the story leaves it alone
const done = k => (k === 'study' ? S.elapsed >= SESSION : k === 'read' ? S.pages >= 5 : !!S.ticks[k]);
const count = () => KEYS.filter(done).length;
const share = () => count() / KEYS.length * 100;

/* The closing scene repeats the first shot, with the day the visitor made. */
['.p-list', '.p-timer', '.p-note'].forEach(s => $('#echo').append($(s).cloneNode(true)));
/* Lets the story type the report word by word. */
$$('#doc p').forEach(p => {
  const frag = document.createDocumentFragment();
  p.textContent.split(' ').forEach((w, i) => {
    if (i) frag.append(' ');
    const s = document.createElement('s');
    s.textContent = w;
    frag.append(s);
  });
  p.replaceChildren(frag);
});
const words = $$('#doc s');

const text = (els, v) => els.forEach(e => { if (e.textContent !== v) e.textContent = v; });
const boxes = $$('[data-k]'), els = {};
for (const n of ['time', 'left', 'study', 'read', 'share', 'n', 'msg', 'more', 'too', 'race', 'race-n', 'book', 'page', 'run']) els[n] = $$(`[data-${n}]`);
const width = (e, v) => { e.style.transform = `scaleX(${v})`; };
const live = { v: 0, rise: story ? 0 : 1 };
let shownPages = 0, turning = null, shownCount = -1, running = false, dockHour = '';

function drawToday() {
  const v = live.v * live.rise;
  $('#today-arc').setAttribute('stroke-dasharray', `${v} 100`);
  $('#today-ring').classList.toggle('good', v >= 80);
}
function render() {
  boxes.forEach(b => { const d = done(b.dataset.k); if (b.checked !== d) b.checked = d; });
  const s = Math.ceil(SESSION - S.elapsed), mm = n => String(n).padStart(2, '0');
  text(els.time, s ? `${mm(Math.floor(s / 60))}:${mm(s % 60)}` : 'Done');
  els.left.forEach(e => width(e, S.elapsed / SESSION));
  text(els.study, String(35 + Math.floor(S.elapsed / 60)));
  text(els.read, String(Math.min(S.pages, 5)));
  const n = count();
  if (n !== shownCount) {
    shownCount = n;
    text(els.n, String(n));
    text(els.msg, n === 6 ? 'Everything done. A full day.' : n === 5 ? 'Today is a good day.' : `${5 - n} more and today is a good day.`);
    text(els.more, n >= 5 ? ', a good day' : `, ${5 - n} more for a good day`);
    text(els.too, n >= 5 ? 'Today is one too.' : `${5 - n} more and today is one too.`);
    text(els['race-n'], S.ticks.weeks ? '1' : '0');
    els.race.forEach(e => width(e, S.ticks.weeks ? .5 : 0));
    $$('#threads path').forEach(p => p.classList.toggle('full', done(p.dataset.of)));   // what is done gives its line the full colour
    els.share.forEach(e => width(e, n / 6));
    gsap.to(live, { v: share(), duration: time(.55), overwrite: 'auto', onUpdate: drawToday });
    drawToday(); bits?.measure();
  }
  const page = START + S.pages, right = page + page % 2, read = S.pages;
  if (read !== shownPages || !render.once) {
    text([$('#pages-n')], String(read)); text([$('#f-page'), ...els.page], String(page)); els.book.forEach(e => width(e, page / BOOK)); text([$('#f-rout')], String(Math.min(read, 5))); text([$('#f-left')], String(BOOK - page));
    text([$('#pg-r')], String(right)); text([$('#pg-l')], String(right - 1));
    if (+$('#pages').value !== read) $('#pages').value = read;
    const to = (id, v) => gsap.to(id, { scaleX: v, duration: time(.35), overwrite: true });
    to('#f-book', page / BOOK); to('#f-goal', page / BOOK); to('#f-rbar', Math.min(read, 5) / 5); to('#edge-l', page / BOOK); to('#edge-r', 1 - page / BOOK);
    gsap.to('#f-done', { scale: read >= 5 ? 1 : .4, opacity: read >= 5 ? 1 : 0, duration: time(.3), ease: 'back.out(2)', overwrite: true });
    if (render.once && !calm && !turning?.isActive()) {
      const fwd = read > shownPages;
      turning = gsap.fromTo('#leaf', { visibility: 'visible', rotationY: fwd ? 0 : -180 }, { rotationY: fwd ? -180 : 0, duration: .42, ease: 'power2.inOut', onComplete: () => gsap.set('#leaf', { visibility: 'hidden' }) });
    }
    shownPages = read; render.once = true;
  }
  text([$('#dock-text')], dockHour || `${n} of 6`);
}
/* A line from each task and routine to the goal it helps, like on the Today page of the app. */
function thread() {
  const at = el => { let y = el.offsetHeight / 2; for (; el.id !== 'plan'; el = el.offsetParent) y += el.offsetTop; return y; };
  const rows = $$('#plan [data-goal]'), x = rows[0].offsetLeft + rows[0].offsetWidth + 6, aims = $('.aims'), to = aims.offsetLeft + 6, mid = (x + to) / 2;
  // Each goal stands beside the first row that helps it.
  for (const name of ['race', 'walden']) {
    const goal = $('#aim-' + name), label = $('b', goal);
    goal.style.top = at($(`#plan [data-goal=${name}]`)) - aims.offsetTop - label.offsetTop - 12 + 'px';
  }
  $('#threads').replaceChildren(...rows.map(r => {
    const p = document.createElementNS('http://www.w3.org/2000/svg', 'path'), y = at(r), g = at($(`#plan [data-goal=${r.dataset.goal}]`));
    p.setAttribute('d', `M${x} ${y}C${mid} ${y} ${mid} ${g} ${to} ${g}`); p.setAttribute('pathLength', 1); p.setAttribute('class', r.dataset.goal); p.dataset.of = $('input', r).dataset.k; p.classList.toggle('full', done(p.dataset.of));
    return p;
  }));
}
let fast = null, stamp = Date.now(), tick = null;
function runs(on) {
  if (running === on) return;
  running = on;
  els.run.forEach(b => { b.setAttribute('aria-label', on ? 'Pause' : b.classList.contains('go') ? 'Start the timer for Study' : 'Start'); $('use', b).setAttribute('href', on ? '#i-pause' : '#i-play'); });
  if (on) {
    stamp = Date.now();
    if (tick === null) {
      tick = setInterval(() => {
        const now = Date.now();
        if (running && !fast?.isActive()) { S.elapsed = Math.min(SESSION, S.elapsed + (now - stamp) / 1000); if (S.elapsed >= SESSION) runs(false); render(); }
        stamp = now;
      }, 250);
    }
  } else if (tick !== null) {
    clearInterval(tick);
    tick = null;
  }
}
boxes.forEach(b => b.addEventListener('change', () => {
  const k = b.dataset.k;
  S.own[k] = true;
  if (k === 'study') { fast?.kill(); runs(false); S.elapsed = b.checked ? SESSION : 0; }
  else if (k === 'read') S.pages = b.checked ? Math.max(S.pages, 5) : 0;
  else S.ticks[k] = b.checked;
  render();
}));
$('#pages').addEventListener('input', e => { S.own.read = true; S.pages = +e.target.value; render(); });

/* The timer runs in real time on the first screen. In its own chapter, 25 minutes take three seconds. */
els.run.forEach(b => b.addEventListener('click', () => {
  if (running) { fast?.kill(); runs(false); return; }
  if (S.elapsed >= SESSION) S.elapsed = 0;
  S.own.study = true; runs(true);
  if (!story || chapter !== 'hero') fast = gsap.to(S, { elapsed: SESSION, duration: time(3) * (1 - S.elapsed / SESSION), ease: 'none', onUpdate: render, onComplete: () => { runs(false); render(); } });
}));

/* ---------- quick capture: the same rule as parse_quick in src/tasks.rs ---------- */
function parseQuick(t) {
  const s = t.trim(), m = /^(.*\s|)!([1-4])$/s.exec(s), title = m ? m[1].trim() : s;
  return title ? { title, q: m ? +m[2] : 4 } : null;
}
const quick = $('#quick'), input = $('#quick-in'), SAMPLE = 'Call the dentist !1';
function aim() {
  const t = parseQuick(input.value);
  $$('.quad').forEach(q => q.classList.toggle('aim', !!t && +q.dataset.q === t.q && /!\d\s*$/.test(input.value)));
}
/* Position inside the desktop, before any 3D is applied to it. */
function spot(el) { let x = 0, y = 0; for (; el && el.id !== 'world' && el !== document.body; el = el.offsetParent) { x += el.offsetLeft; y += el.offsetTop; } return { x, y }; }
function addTask(t, q) {
  const list = $(`.quad[data-q="${q}"] ul`), li = document.createElement('li');
  li.innerHTML = `<label class="tick q${q}"><input type="checkbox"><span></span></label>`;
  $('span', li).textContent = t;
  list.prepend(li);
  while (list.children.length > 3) list.lastChild.remove();
  if (!calm) {
    const a = spot(input), b = spot(li);
    gsap.from(li, { x: a.x - b.x, y: a.y - b.y, duration: .7, ease: 'power3.inOut', clearProps: 'transform' });
    gsap.from(li, { backgroundColor: '#ffd43b', duration: 1.4, ease: 'power2.in', clearProps: 'backgroundColor' });
  }
  $('#quick-say').textContent = `${t} added to ${$('h3', list.parentNode).firstChild.textContent}`;
  return li;
}
input.addEventListener('input', () => { S.own.quick = true; aim(); });
input.addEventListener('focus', () => { if (!S.own.quick) { S.own.quick = true; input.select(); } });
quick.addEventListener('submit', e => {
  e.preventDefault(); S.own.quick = true;
  const t = parseQuick(input.value);
  if (!t) { input.focus(); return; }
  addTask(t.title, t.q); input.value = ''; aim();
});

/* ---------- the line at the top edge opens the list, wherever the visitor is ---------- */
const card = $('#dock-card'), tab = $('#dock-tab'), fill = $('#dock-fill');
let open = false;
function setCard(want, back) {
  if (open === want) return;
  open = want; tab.setAttribute('aria-expanded', open);
  gsap.killTweensOf(card);
  if (open) {
    card.hidden = false;
    gsap.fromTo(card, { scaleY: .05 }, { scaleY: 1, duration: time(.32), ease: 'expo.out' });
    $('input', card).focus({ preventScroll: true });
  } else {
    if (back) tab.focus({ preventScroll: true });
    gsap.to(card, { scaleY: .05, duration: time(.2), ease: 'power2.inOut', onComplete: () => { card.hidden = true; } });
  }
}
tab.addEventListener('click', () => setCard(!open));
$('#dock-close').addEventListener('click', () => setCard(false, true));
addEventListener('keydown', e => { if (e.key === 'Escape' && open) setCard(false, true); });

/* ---------- 2,016 squares: the rings of the week, then 4.0 MB, then the memory of a PC ---------- */
const canvas = $('#bits'), ctx = canvas.getContext('2d');
let bits = null;
function makeBits() {
  const N = 2016, WEEK = [100, 75, 100, 50, 75], rnd = Float32Array.from({ length: N * 2 }, (_, i) => { const s = Math.sin(i * 127.1 + 11.7) * 43758.5453; return s - Math.floor(s); });
  let W = 0, H = 0, tall = false, dpr = 1, week, digits, grid, chart = null, rings, cell, unit;
  const byX = pts => pts.sort((a, b) => a[0] - b[0] || a[1] - b[1]);
  /* N points along the rings, each ring filled as far as its day. */
  function along(rings) {
    const all = rings.reduce((sum, r, i) => sum + r.r * fillOf(i), 0), out = [];
    let k = 0, from = 0;
    for (let i = 0; i < N; i++) {
      const at = (i + .5) / N * all;
      while (k < rings.length - 1 && at > from + rings[k].r * fillOf(k)) { from += rings[k].r * fillOf(k); k++; }
      const c = rings[k], turn = (at - from) / c.r * Math.PI * 2, r = c.r * (1 + (i % 5 - 2) * .055);   // five rows of squares make the ring thick
      out.push([c.x + Math.sin(turn) * r, c.y - Math.cos(turn) * r]);
    }
    return out;
  }
  const fillOf = i => (i < 5 ? WEEK[i] : share()) / 100;
  function type() {
    const w = 900, h = 330, c = document.createElement('canvas'), x = c.getContext('2d', { willReadFrequently: true });
    c.width = w; c.height = h; x.font = '800 340px "Sofia Condensed",sans-serif';
    const size = 340 * Math.min(1, 860 / x.measureText('4.0 MB').width);
    x.font = `800 ${size}px "Sofia Condensed",sans-serif`; x.textAlign = 'center'; x.textBaseline = 'middle'; x.fillText('4.0 MB', w / 2, h / 2);
    const px = x.getImageData(0, 0, w, h).data, scan = s => { const o = []; for (let b = s / 2; b < h; b += s) for (let a = s / 2; a < w; a += s) if (px[((b | 0) * w + (a | 0)) * 4 + 3] > 127) o.push([a, b]); return o; };
    let lo = 3, hi = 14;   // the smallest lattice that needs no more than N squares
    for (let i = 0; i < 16; i++) { const m = (lo + hi) / 2; if (scan(m).length > N) lo = m; else hi = m; }
    const pts = scan(hi), k = Math.min(W * (tall ? .92 : .72) / 860, H * .5 / h);
    for (let i = 0, n = pts.length; pts.length < N; i++) pts.push(pts[i * 7 % n].slice());
    return { step: hi * k, pts: byX(pts.map(([a, b]) => [W / 2 + (a - w / 2) * k, H * (tall ? .42 : .43) + (b - h / 2) * k])) };
  }
  const self = {
    measure() {
      if (!W) return;
      // One row of seven, or four and three on a tall screen.
      const cols = tall ? 4 : 7, step = W * (tall ? .9 : .86) / cols, r = Math.min(step * .36, H * (tall ? .085 : .2));
      rings = Array.from({ length: 7 }, (_, i) => ({ x: W / 2 + (i % cols - ((i < 4 || !tall ? cols : 3) - 1) / 2) * step, y: tall ? H * (i < 4 ? .48 : .72) : H * .56, r }));
      week = along(rings.slice(0, 6));
    },
    size(w, h, t) {
      W = w; H = h; tall = t; unit = Math.min(w / (t ? 390 : 1440), h / (t ? 844 : 900));
      dpr = Math.min(devicePixelRatio, 1.5); canvas.width = Math.round(w * dpr); canvas.height = Math.round(h * dpr);
      self.measure(); digits = type();
      const cols = t ? 42 : 72, rows = N / cols, top = H * (story ? (t ? .3 : .27) : .02), room = H * (story ? (t ? .64 : .64) : .96);
      cell = Math.min(W * (story ? (t ? .92 : .84) : 1) / cols, room / rows);
      grid = byX(Array.from({ length: N }, (_, i) => [W / 2 + (i % cols - (cols - 1) / 2) * cell, top + (Math.floor(i / cols) + .5) * cell]));
      self.one = Math.floor(cols * .62) * rows + Math.floor(rows / 2);
      self.last = -1;
    },
    saturday: () => rings[5],
    /* Where the chart in the app window is on the screen right now. */
    follow() { chart = along($$('#rings svg').slice(0, 6).map(d => { const r = d.getBoundingClientRect(); return { x: r.left + r.width / 2, y: r.top + r.height / 2, r: r.width * .44 }; })); },
    draw(a, b, c, alpha) {
      const key = a * 1e6 + b * 1e4 + c * 100 + alpha + live.v / 1e4;
      if (key === self.last) return;
      self.last = key;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0); ctx.clearRect(0, 0, W, H);
      if (!alpha) return;
      const days = part(a, .55, 1) * (1 - part(b, 0, .3)) * alpha;
      if (days) {
        const k = Math.max(.8, unit);
        ctx.globalAlpha = days; ctx.textAlign = 'center';
        'Mon Tue Wed Thu Fri Sat Sun'.split(' ').forEach((d, i) => {
          const c = rings[i], did = [4, 3, 4, 2, 3, count()][i];
          ctx.strokeStyle = '#1d4f53'; ctx.lineWidth = c.r * .26; ctx.beginPath(); ctx.arc(c.x, c.y, c.r, 0, Math.PI * 2); ctx.stroke();
          ctx.fillStyle = '#dbe7e7'; ctx.font = `500 ${16 * k}px "Sofia Sans",sans-serif`; ctx.fillText(d, c.x, c.y + c.r * 1.2 + 24 * k);
          if (i < 6) { ctx.fillStyle = fillOf(i) >= .8 ? '#ffd43b' : '#dbe7e7'; ctx.font = `700 ${(tall ? 17 : 27) * k}px "Sofia Condensed",sans-serif`; ctx.fillText(`${did} of ${i < 5 ? 4 : 6}`, c.x, c.y + (tall ? 6 : 9) * k); }
        });
      }
      const from = chart || week, thin = 3.4 * Math.max(.8, unit), D = digits.step * .84, G = cell * .8, swell = Math.min(W, H) * .16;
      ctx.globalAlpha = alpha;
      const dim = part(c, .35, 1);
      ctx.fillStyle = dim ? gsap.utils.interpolate('#ffd43b', '#2b7377', dim) : '#ffd43b';
      for (let i = 0; i < N; i++) {
        if (i === self.one) continue;
        put(i);
      }
      ctx.fillStyle = '#ffd43b'; put(self.one);
      if (c > .8) {
        const [x, y] = grid[self.one], g = part(c, .8, 1);
        ctx.globalAlpha = g * alpha; ctx.font = `700 ${20 * Math.max(.85, unit)}px "Sofia Condensed",sans-serif`; ctx.textAlign = 'center';
        const w = ctx.measureText('Tasksteady').width + 26, h = 36 * Math.max(.85, unit);
        ctx.fillRect(x - w / 2, y - cell - h, w, h); ctx.fillStyle = '#12282a'; ctx.fillText('Tasksteady', x, y - cell - h * .32);
      }
      function put(i) {
        const lag = i / N * .4 + rnd[i] * .15, go = p => inOut(clamp(0, 1, (p - lag) / .45));
        let [x, y] = from[i], s = thin;
        if (a) { const p = inOut(a), w = week[i]; x += (w[0] - x) * p; y += (w[1] - y) * p; }
        if (b) { const p = go(b), d = digits.pts[i], f = Math.sin(p * Math.PI); x += (d[0] - x) * p + (rnd[i] - .5) * swell * f; y += (d[1] - y) * p + (rnd[i + N] - .5) * swell * 2 * f; s += (D - s) * p + f * 5 * rnd[i + N]; }
        if (c) { const p = go(c), d = grid[i], f = Math.sin(p * Math.PI); x += (d[0] - x) * p; y += (d[1] - y) * p + (rnd[i + N] - .5) * swell * f; s += (G - s) * p + f * 3 * rnd[i]; if (i === self.one) s += part(c, .7, 1) * cell * .3; }
        ctx.fillRect(x - s / 2, y - s / 2, s, s);
      }
    },
  };
  return self;
}

/* ---------- the story ---------- */
let chapter = 'hero';
const stage = $('#stage'), world = $('#world'), tilt = $('#tilt');
if (story) {
  $$('.ch').forEach(ch => {
    const cap = $('.cap', ch);
    cap.classList.add('c-' + ch.dataset.ch); cap.classList.toggle('dark', ch.classList.contains('dark'));
    $('#caps').append(cap);
    $$('.prop', ch).forEach(p => world.append(p));
  });
  $$('.line').forEach(l => { l.disabled = true; });
  $('.p-lines').before($('.p-doc'));
  const props = Object.fromEntries(['today', 'tasks', 'home', 'capture', 'timer', 'list', 'note', 'doc', 'lines', 'eve'].map(n => [n, $('.world .p-' + n)]));

  /* Windows fold into their line at the top edge of the desktop, by click or by the story. */
  const folds = {};
  for (const name of ['timer', 'list', 'note']) {
    const w = $('.win', props[name]), line = $('.l-' + name), f = folds[name] = { put: false };
    f.fold = (want, by) => {
      if (f.put === want) return;
      f.put = want;
      gsap.killTweensOf([w, line]);
      line.disabled = !want; w.classList.toggle('off', want); w.inert = want;
      if (want) {
        const p = props[name];
        gsap.to(w, { x: line.offsetLeft + line.offsetWidth / 2 - p.offsetLeft - w.offsetWidth / 2, y: -p.offsetTop, scaleY: 7 / w.offsetHeight, scaleX: line.offsetWidth / w.offsetWidth, duration: .55, ease: 'power3.inOut' });
        gsap.to(w, { opacity: 0, duration: .1, delay: .48 });
        gsap.fromTo(line, { opacity: 0 }, { opacity: 1, duration: .1, delay: .46 });
        if (by) line.focus({ preventScroll: true });
      } else {
        gsap.set(w, { opacity: 1 }); gsap.set(line, { opacity: 0 });
        gsap.to(w, { x: 0, y: 0, scale: 1, duration: .5, ease: 'expo.out' });
        if (by) $('.put', w).focus({ preventScroll: true });
      }
      moving(700);
    };
    $('.put', w).addEventListener('click', () => f.fold(true, true));
    line.addEventListener('click', () => f.fold(false, true));

    /* Dragging: the whole window with a mouse, its title bar on touch. */
    let from = null, z = 0;
    w.addEventListener('pointerdown', e => {
      if (e.button || e.target.closest('button,label') || (e.pointerType !== 'mouse' && !e.target.closest('.grip'))) return;
      gsap.killTweensOf(w); gsap.set(w, { scale: 1 });
      from = { px: e.clientX, py: e.clientY, x: gsap.getProperty(w, 'x'), y: gsap.getProperty(w, 'y') };
      w.setPointerCapture(e.pointerId); w.classList.add('drag');
    });
    w.addEventListener('pointermove', e => { if (from) { gsap.set(w, { x: from.x + (e.clientX - from.px) / cam.s, y: from.y + (e.clientY - from.py) / cam.s }); moving(); } });
    const drop = () => { from = null; w.classList.remove('drag'); };
    w.addEventListener('pointerup', drop); w.addEventListener('pointercancel', drop);
  }

  /* While things move the browser keeps its picture of each window; at rest it draws them sharp again. */
  let still = 0;
  function moving(ms = 220) { stage.classList.add('moving'); clearTimeout(still); still = setTimeout(() => stage.classList.remove('moving'), ms); }

  /* The camera looks at a point (fx, fy) of the desktop and shows it at (x, y) of the screen. */
  const cam = { fx: 0, fy: 0, x: 0, y: 0, s: 1, rx: 0, ry: 0, back: 0 };
  let W, H, tall, tl, T;
  const aimCam = () => { world.style.transform = `translate3d(${cam.x}px,${cam.y}px,${-cam.back}px) rotateX(${cam.rx}deg) rotateY(${cam.ry}deg) scale3d(${cam.s},${cam.s},${cam.s}) translate3d(${-cam.fx}px,${-cam.fy}px,0)`; };
  const fit = ([x, y, w, h], [x0, y0, x1, y1], rx = 0, ry = 0) => ({ fx: x + w / 2, fy: y + h / 2, x: (x0 + x1) / 2, y: (y0 + y1) / 2, s: Math.min((x1 - x0) / w, (y1 - y0) / h), rx, ry });

  /* When each scene has settled, in screens of scrolling. Between two of them the camera moves. */
  const AT = { hero: [0, .35], morning: [1.2, 2.3], capture: [3, 4.2], forenoon: [4.95, 6.05], noon: [6.75, 8.25], evening: [9.15, 10.35], night: [11.15, 12.25], week: [13.15, 13.65], digits: [14.55, 15.05], squares: [15.85, 16.45] };
  const HOURS = [[0, 4], [.35, 4.2], [1.2, 7.5], [2.3, 8], [3, 8.3], [4.2, 9], [4.95, 9.6], [6.05, 11], [6.75, 12.2], [8.25, 14], [9.15, 20], [10.35, 21.5], [11.15, 23], [12.25, 24.5], [13.65, 28]];
  const hourAt = t => { let i = 1; while (i < HOURS.length - 1 && t > HOURS[i][0]) i++; const [a, x] = HOURS[i - 1], [b, y] = HOURS[i]; return x + (y - x) * part(t, a, b); };

  function build() {
    const at = tl ? tl.scrollTrigger.progress : 0;
    tl?.scrollTrigger.kill(); tl?.kill();
    W = stage.clientWidth; H = $('#caps').clientHeight;
    tall = W < 900 || W / H < 1.15;
    root.classList.toggle('tall', tall); root.classList.toggle('wide', !tall);
    root.style.setProperty('--long', (AT.squares[1] * (tall ? 82 : 96) + 100).toFixed(0));
    stage.style.perspective = Math.max(W, H) * 1.15 + 'px';
    stage.style.perspectiveOrigin = `50% ${H / 2}px`;
    bits.size(W, H, tall); thread();
    T = AT.squares[1];
    const caps = Object.fromEntries(Object.keys(AT).map(n => [n, $('.c-' + n)]));
    const below = n => { const r = caps[n]; return r.offsetTop + r.offsetHeight + 16; };
    const plate = tall ? [-6, -6, 412, 652] : [0, 0, 1400, 860];
    const sat = bits.saturday();
    const cams = tall ? {
      hero: fit([0, 0, 400, 640], [W * .08, below('hero') + 14, W * 1.02, below('hero') + 14 + W * 1.45], 14, -17),
      morning: fit(plate, [6, below('morning'), W - 6, H - 8], 5, -4),
      capture: fit(plate, [6, below('capture') + 26, W - 6, H - 8], 5, -4),
      forenoon: fit([4, 40, 392, 480], [8, below('forenoon'), W - 8, H - 30], 5, 8),
      noon: fit(plate, [6, below('noon'), W - 6, H - 8]),
      evening: fit(plate, [6, below('evening'), W - 6, H - 8], 5, -4),
      night: fit(plate, [6, below('night'), W - 6, H - 8], 3, 3),
    } : {
      hero: fit(plate, [W * .475, H * .13, W * 1.03, H * .9], 9, -21),
      morning: fit([50, 60, 920, 690], [W * .35, 58, W * .985, H - 34], 5, -8),
      capture: fit([50, 14, 920, 736], [W * .35, 58, W * .985, H - 34], 4, -5),
      forenoon: fit([890, 74, 480, 480], [W * .03, 80, W * .615, H - 60], 4, 13),
      noon: fit(plate, [W * .05, below('noon') + 8, W * .95, H - 26]),
      evening: fit([105, 115, 1170, 625], [W * .36, 70, W * .90, H - 46], 9, -9),
      night: fit([50, 60, 920, 690], [W * .35, 58, W * .985, H - 34], 3, -6),
    };
    cams.week = { fx: plate[2] / 2, fy: plate[3] / 2, x: sat.x, y: sat.y, s: 30 / plate[2], rx: 0, ry: 0 };

    const sky = { hero: '#0a3b40', morning: '#a9d6d0', capture: '#c1e1dc', forenoon: '#d9ece8', noon: '#ffd43b', evening: '#1d6f73', night: '#072a2e', week: '#072a2e' };
    const land = { hero: '#062c30', morning: '#78b3ae', capture: '#95c5c0', forenoon: '#b2d6d1', noon: '#f2b91d', evening: '#0e5054', night: '#052124', week: '#072a2e' };
    const sun = tall ? { hero: [.74, 1.02, 1], morning: [.86, .3, .8], capture: [.7, .24, .75], forenoon: [.5, .2, .7], noon: [.5, .12, 1.3], evening: [.86, .93, 1.2], night: [.9, 1.5, 1.2] }
      : { hero: [.7, 1.0, 1.25], morning: [.4, .2, .7], capture: [.33, .17, .68], forenoon: [.62, .16, .66], noon: [.5, .02, 1.7], evening: [.95, .8, 1.35], night: [1, 1.6, 1.35] };
    const moon = tall ? { hero: [.9, .17], morning: [1.2, -.2], evening: [1.2, -.2], night: [1.2, .2], week: [1.2, .2] } : { hero: [.46, .17], morning: [.3, -.2], evening: [.6, -.2], night: [.91, .13], week: [.93, .09] };

    gsap.set([props.today, props.tasks, props.home, props.doc, props.eve, props.capture, props.timer, props.list, props.note, '#sun', '#moon'], { clearProps: 'all' });
    Object.assign(cam, cams.hero, { back: 0 });
    const spotSun = n => ({ x: sun[n][0] * W, y: sun[n][1] * H, scale: sun[n][2] }), spotMoon = n => ({ x: moon[n][0] * W, y: moon[n][1] * H });
    gsap.set('#sun', spotSun('hero')); gsap.set('#moon', spotMoon('hero'));
    gsap.set('#sky', { backgroundColor: sky.hero }); gsap.set('#ground', { backgroundColor: land.hero, y: 0 });
    gsap.set('#sun-noon', { opacity: 0 }); gsap.set('#plate-night', { opacity: .55 });
    gsap.set(props.today, { z: 40 }); gsap.set(props.tasks, { z: 40, opacity: 0 }); gsap.set(props.home, { z: 40, y: 900, opacity: 0 });
    gsap.set(props.timer, { z: 150 }); gsap.set(props.list, { z: 95 }); gsap.set(props.note, { z: 190 });
    gsap.set(props.capture, { z: tall ? 60 : 210, y: -260, opacity: 0 }); gsap.set(props.doc, { z: 85, y: 1000, opacity: 0 }); gsap.set(props.eve, { z: 50, y: 300, opacity: 0 }); gsap.set(props.lines, { z: 6 });
    gsap.set(tilt, { autoAlpha: 1 });
    gsap.set('.stage .cap', { autoAlpha: 0, y: 0 }); gsap.set(caps.hero, { autoAlpha: 1 }); gsap.set('.skip-story', { autoAlpha: 0 });

    tl = gsap.timeline({ defaults: { ease: 'power2.inOut' }, onUpdate: update });
    const names = Object.keys(AT);
    names.slice(1).forEach((n, i) => {
      const was = names[i], a = AT[was][1], b = AT[n][0], d = b - a;
      if (cams[n]) {
        tl.to(cam, { ...cams[n], duration: d }, a);
        if (n !== 'week') tl.to(cam, { back: Math.min(W, H) * .32, duration: d / 2, ease: 'sine.inOut' }, a).to(cam, { back: 0, duration: d / 2, ease: 'sine.inOut' }, a + d / 2);
        tl.to('#sky', { backgroundColor: sky[n], duration: d * .9 }, a).to('#ground', { backgroundColor: land[n], duration: d * .9 }, a);
        if (sun[n]) tl.to('#sun', { ...spotSun(n), duration: d, ease: n === 'morning' ? 'power2.out' : 'sine.inOut' }, a);
        if (moon[n]) tl.to('#moon', { ...spotMoon(n), duration: d * (n === 'morning' ? .5 : 1) }, a);
      }
      const gone = n === 'week' || n === 'digits' || n === 'squares' ? .3 : .24;
      tl.to(caps[was], { autoAlpha: 0, y: was === 'hero' ? -H * .22 : -30, duration: d * gone, ease: 'power1.in' }, a);
      tl.fromTo(caps[n], { autoAlpha: 0, y: 34 }, { autoAlpha: 1, y: 0, duration: d * .24, ease: 'power2.out' }, b - d * .22);
    });
    const out = tall ? 470 : 0;
    // dawn to morning: the desk wakes up, the lines run from the tasks to their goals
    tl.to('#plate-night', { opacity: 0, duration: .7 }, .4).to('.skip-story', { autoAlpha: 1, duration: .2 }, .7)
      .fromTo('#threads path', { strokeDasharray: '0 2' }, { strokeDasharray: '1 2', duration: .4, stagger: .12, ease: 'none' }, .95);
    if (tall) tl.to([props.timer, props.list, props.note], { x: out, duration: .55, stagger: .05 }, .4);
    // the same window on its Tasks page, and quick add drops in from the top edge
    tl.to(props.tasks, { opacity: 1, duration: .1, ease: 'none' }, 2.5).set(props.today, { opacity: 0 }, 2.6)
      .to(props.capture, { y: 0, opacity: 1, duration: .4, ease: 'power3.out' }, 2.6);
    // to the forenoon: timer and list come forward
    tl.to(props.capture, { y: -260, opacity: 0, duration: .35, ease: 'power2.in' }, 4.2);
    tl.to(props.timer, { x: 0, z: 190, duration: .7 }, 4.25).to(props.list, { x: 0, z: 130, duration: .7 }, 4.2);
    if (tall) tl.to(props.tasks, { z: -160, opacity: .45, duration: .6 }, 4.25);
    // noon: the report slides over the app
    tl.to(props.doc, { y: 0, opacity: 1, duration: .6, ease: 'power3.out' }, 6.1).to(props.tasks, { opacity: 0, z: -80, duration: .3 }, 6.5)
      .to([props.timer, props.list], { z: 120, duration: .6 }, 6.1).to(props.note, { x: 0, z: 150, duration: .5 }, 6.1)
      .to('#sun-noon', { opacity: 1, duration: .5 }, 6.2);
    // evening: the report leaves, the book opens
    tl.to(props.doc, { y: 900, rotationX: -30, opacity: 0, duration: .5, ease: 'power2.in' }, 8.25).to('#sun-noon', { opacity: 0, duration: .5 }, 8.35)
      .to('#plate-night', { opacity: 1, duration: .6 }, 8.5).to('.p-lines', { color: '#fff', duration: .3 }, 8.65)
      .to(props.eve, { y: 0, opacity: 1, duration: .5, ease: 'power3.out' }, 8.7)
      .fromTo('.stage .follows li', { x: tall ? 0 : 140, y: tall ? 50 : 0, opacity: 0 }, { x: 0, y: 0, opacity: 1, duration: .3, stagger: .08, ease: 'power3.out' }, 8.85)
      .fromTo('.wires path', { strokeDasharray: '0 2', opacity: 0 }, { strokeDasharray: '1 2', opacity: 1, duration: .3, stagger: .08, ease: 'none' }, 9);
    // night: the app comes back on its Home page
    tl.to(props.eve, { y: -420, z: 260, opacity: 0, duration: .45, ease: 'power2.in' }, 10.35)
      .to(props.home, { y: 0, opacity: 1, duration: .6, ease: 'power3.out' }, 10.55)
      .fromTo('#rings .past .arc', { strokeDashoffset: 100 }, { strokeDashoffset: 0, duration: .25, stagger: .05, ease: 'power2.inOut' }, 10.6)
      .fromTo(live, { rise: 0 }, { rise: 1, duration: .3, ease: 'power2.inOut' }, 10.85);
    // out: the desktop shrinks into Saturday's ring
    tl.to(tilt, { autoAlpha: 0, duration: .08, ease: 'none' }, 13.07);
    tl.to('#ground', { y: H * .4, duration: .6 }, 12.35);
    tl.set({}, {}, T);

    ScrollTrigger.create({ animation: tl, trigger: '#day', start: 'top top', end: 'bottom bottom', scrub: .45 });
    tl.progress(at); update();
  }

  const ACTS = [[1.7, 'plan'], [4.65, 'exercise'], [8.05, 'lab']];
  function update() {
    const t = tl.time();
    aimCam(); moving();
    /* What the story does, it does once. What the visitor touched stays as they left it. */
    ACTS.forEach(([when, k]) => { if (t >= when && !S.own[k]) S.ticks[k] = true; });
    if (t > 5.05 && !S.own.study) S.elapsed = Math.max(S.elapsed, part(t, 5.1, 5.95) * SESSION);
    if (t > 9.2 && !S.own.read) S.pages = Math.max(S.pages, Math.round(part(t, 9.25, 10.1) * 12));
    if (!S.own.quick) {
      const n = Math.round(part(t, 3.05, 3.6) * SAMPLE.length), typed = t >= 3.73;
      const v = typed ? '' : SAMPLE.slice(0, n);
      if (input.value !== v) { input.value = v; aim(); }
      if (typed && !update.task) update.task = addTask('Call the dentist', 1);
      else if (t < 3.65 && update.task) { update.task.remove(); update.task = null; }
    }
    const n = Math.round(part(t, 6.7, 8.05) * words.length);
    if (n !== update.words) { words.forEach((w, i) => { w.classList.toggle('w', i < n); w.classList.toggle('at', i === n - 1 && n < words.length); }); update.words = n; }
    [['timer', 7.05], ['list', 7.3], ['note', 7.55]].forEach(([k, when]) => { const f = folds[k], past = t > when; if (!!f.past !== past) { f.past = past; f.fold(past); } });
    drawToday();
    if (t > 11.55 && t < 12.3) bits.follow();
    bits.draw(part(t, 12.3, 13.1), part(t, 13.65, 14.55), part(t, 15.05, 15.85), part(t, 12.17, 12.27));

    chapter = Object.keys(AT).reduce((c, n) => (t >= (AT[n][0] + (AT[c][1])) / 2 ? n : c), 'hero');
    if (chapter !== update.chapter) {
      update.chapter = chapter;
      const on = { hero: ['today', 'timer', 'list', 'note', 'lines'], morning: ['today', 'timer', 'list', 'note', 'lines'], capture: ['tasks', 'capture', 'timer', 'list', 'note', 'lines'], forenoon: ['timer', 'list', 'note', 'lines'], noon: ['timer', 'list', 'note', 'doc', 'lines'], evening: ['eve', 'lines', 'timer', 'list', 'note'], night: ['home', 'lines', 'timer', 'list', 'note'] }[chapter] || [];
      for (const k in props) props[k].classList.toggle('off', !on.includes(k));
    }
    const h = hourAt(t), five = Math.round(h * 12) * 5;
    dockHour = t < T - .02 ? `${String(Math.floor(five / 60) % 24).padStart(2, '0')}:${String(five % 60).padStart(2, '0')}` : '';
    width(fill, (h - 4) / 24);
    render();
  }

  /* With the keyboard, the story goes to the window that has the focus. */
  const SEEN = { today: 2.2, tasks: 4.1, capture: 3.05, timer: 5.75, list: 5.75, note: 6.85, lines: 8.15, doc: 8.15, eve: 10.25, home: 12.15 };
  const goTo = t => scrollTo({ top: $('#day').offsetTop + t / T * ($('#day').offsetHeight - stage.offsetHeight), behavior: 'instant' });
  let byKey = false;
  addEventListener('keydown', e => { byKey = e.key === 'Tab'; }, true); addEventListener('pointerdown', () => { byKey = false; }, true);
  world.addEventListener('focusin', e => {
    const name = byKey && Object.keys(props).find(k => props[k].contains(e.target));
    if (name && props[name].classList.contains('off')) goTo(SEEN[name]);
  });
  $('#caps').addEventListener('focusin', e => { if (byKey && e.target.closest('.c-hero') && scrollY > H * .4) scrollTo({ top: 0, behavior: 'instant' }); });

  bits = makeBits();
  build();
  let size = innerWidth + 'x' + (matchMedia('(pointer: coarse)').matches ? '' : innerHeight);   // phones change their height while scrolling
  addEventListener('resize', () => {
    const now = innerWidth + 'x' + (matchMedia('(pointer: coarse)').matches ? '' : innerHeight);
    if (now === size) return;
    size = now; clearTimeout(build.wait); build.wait = setTimeout(() => { build(); ScrollTrigger.refresh(); }, 150);
  });
  document.fonts.ready.then(() => { build(); ScrollTrigger.refresh(); });

  /* The first shot: the desktop comes up from the depth, its windows drop out of the top edge. */
  if (scrollY < 40) {
    gsap.from(tilt, { z: -900, rotationY: 34, rotationX: -26, y: H * .24, transformOrigin: `${tall ? 50 : 72}% 50%`, duration: 2, ease: 'expo.out', onUpdate: moving });
    gsap.from('.p-today .app', { y: 260, opacity: 0, duration: 1.3, delay: .25, ease: 'expo.out' });
    ['timer', 'list', 'note'].forEach((n, i) => {
      const w = $('.win', props[n]);
      gsap.from(w, { y: -props[n].offsetTop, scaleY: .03, duration: 1.1, delay: .7 + i * .16, ease: 'expo.out' });
      gsap.from(w, { opacity: 0, duration: .05, delay: .7 + i * .16 });
    });
  }
  /* Then it follows the pointer a little. */
  if (matchMedia('(hover: hover) and (pointer: fine)').matches) {
    gsap.set(tilt, { transformOrigin: '60% 50%' });
    let ry, rx;
    gsap.delayedCall(2.1, () => { ry = gsap.quickTo(tilt, 'rotationY', { duration: .9 }); rx = gsap.quickTo(tilt, 'rotationX', { duration: .9 }); });
    stage.addEventListener('pointermove', e => {
      if (!ry) return;
      const k = chapter === 'hero' ? 1 : .3;
      ry((e.clientX / W - .5) * 9 * k); rx((.5 - e.clientY / H) * 6 * k); moving(1100);
    }, { passive: true });
  }
} else {
  // The same page without the story: the squares stand still, the line shows how far the page is read.
  bits = makeBits();
  $('#squares').append(canvas);
  const still = () => { const w = canvas.clientWidth, t = w < 700, h = t ? w * 50 / 42 * 1.04 : w * 30 / 70 * 1.04; canvas.style.height = h + 'px'; bits.size(w, h, t); bits.draw(1, 1, 1, 1); thread(); };
  document.fonts.ready.then(still); addEventListener('resize', still);
  words.forEach(w => w.classList.add('w'));
  S.elapsed = 0;
  const read = () => width(fill, scrollY / Math.max(1, root.scrollHeight - innerHeight));
  addEventListener('scroll', read, { passive: true }); read();
}
render(); drawToday();

/* ---------- the pages of the app stand next to each other ---------- */
const figs = $$('#panels figure'), tabs = $('#tabs'), deck = $('#panels');
tabs.setAttribute('role', 'tablist');
let current = -1;
function pick(i) {
  current = clamp(0, figs.length - 1, i);
  figs.forEach((f, k) => {
    const d = k - current, far = Math.abs(d);
    f.style.setProperty('--d', clamp(-3, 3, d)); f.style.setProperty('--far', Math.min(far, 3));
    f.style.zIndex = 10 - far; f.style.opacity = far > 2 ? 0 : 1; f.setAttribute('aria-hidden', far > 0);
  });
  [...tabs.children].forEach((b, k) => { b.setAttribute('aria-selected', k === current); b.tabIndex = k === current ? 0 : -1; });
  const b = tabs.children[current];
  tabs.scrollTo({ left: b.offsetLeft - tabs.offsetLeft - 40, behavior: calm ? 'auto' : 'smooth' });
}
figs.forEach((f, i) => {
  const b = document.createElement('button');
  b.type = 'button'; b.textContent = f.dataset.tab; b.id = 't-' + f.id;
  b.setAttribute('role', 'tab'); b.setAttribute('aria-controls', f.id);
  f.setAttribute('role', 'tabpanel'); f.setAttribute('aria-labelledby', b.id);
  b.addEventListener('click', () => pick(i)); f.addEventListener('click', () => { if (i !== current) pick(i); });
  tabs.append(b);
});
tabs.addEventListener('keydown', e => {
  const to = { ArrowRight: current + 1, ArrowLeft: current - 1, Home: 0, End: figs.length - 1 }[e.key];
  if (to === undefined) return;
  e.preventDefault(); pick((to + figs.length) % figs.length); tabs.children[current].focus({ preventScroll: true });
});
let swipe = null;
deck.addEventListener('touchstart', e => { swipe = e.touches[0].clientX; }, { passive: true });
deck.addEventListener('touchend', e => { const d = e.changedTouches[0].clientX - swipe; if (Math.abs(d) > 40) pick(current - Math.sign(d)); }, { passive: true });
pick(0);

/* ---------- seven daily backups ---------- */
const copies = $('#copies');
let day = new Date(Date.UTC(2027, 0, 11));
if (!calm) gsap.from('#copies li', { y: 0, ease: 'none', scrollTrigger: { trigger: '.files', start: 'top 80%', end: 'top 30%', scrub: .4 } });
$('#next-day').addEventListener('click', () => {
  day = new Date(+day + 864e5);
  const li = document.createElement('li'), old = copies.lastElementChild;
  li.textContent = `tasksteady-${day.toISOString().slice(0, 10)}.db`;
  const items = [...copies.children];
  gsap.killTweensOf(items);
  copies.prepend(li);
  gsap.fromTo(li, { y: -55 }, { y: 0, duration: time(.4) });
  items.forEach((el, i) => gsap.to(el, { y: (i + 1) * 55, duration: time(.4), overwrite: true }));
  // Fast clicks can leave older rows on their way out, so count what stays.
  [...copies.children].slice(7).forEach(el => { el.setAttribute('aria-hidden', true); gsap.to(el, { opacity: 0, duration: time(.35), onComplete: () => el.remove() }); });
  $('#day-say').textContent = `New backup ${li.textContent}. The oldest, ${old.textContent}, is gone.`;
});

/* ---------- the closing scene: the first shot again, one day later ---------- */
if (!calm) {
  const st = { trigger: '#again', start: 'top 80%', end: 'top 5%', scrub: .5 };
  gsap.timeline({ scrollTrigger: st, defaults: { ease: 'power2.out' } })
    .from('#sun-2', { y: () => innerHeight * .5, duration: 1 }, 0)
    .from('#echo', { rotationY: -52, rotationX: 28, y: 160, duration: 1 }, 0)
    .from('#echo .win', { scaleY: .03, y: -60, duration: .5, stagger: .14 }, .4);
}
if (story) ScrollTrigger.refresh();
}
