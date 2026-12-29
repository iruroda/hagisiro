/* Hagisiro → 나이스 출결 입력 (일일출결관리 화면에서 실행하는 페이지 스크립트)
 *
 *   await HagisiroNeis.run(plan, { overwrite: false })
 *
 * plan  = [{ date: '2026-12-14', items: [{ no, name, kind: '질병지각', reason: '', slots: [0,1,2,99] }] }]
 *         slots: 앱의 교시 값 (0 조회, 1~7 교시, 99 종례)
 * 반환   = { done, same, skipped: [{date,no,name,why,neis}], failed: [{..., code: 'student'|'date'|'save'}], mismatch: [...] }
 *
 * 규칙: 출결마감은 절대 누르지 않는다. 날짜를 옮기기 전에 반드시 저장한다(나이스는 저장 안 하고 날짜를 옮기면 지워짐).
 * 나이스에서 칸을 누르면 기존 값에 합쳐지므로, 기존 값이 있는 학생은 건너뛰거나(overwrite=false) 지우고 다시 입력(overwrite=true)한다. */
(function () {
  const COLS = ['조회', '1교시', '2교시', '3교시', '4교시', '5교시', '6교시', '7교시', '종례'];
  const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
  const vis = (e) => e && e.offsetParent !== null;

  function ev(el, t) {
    const r = el.getBoundingClientRect();
    const o = { bubbles: true, cancelable: true, view: window, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, button: 0, pointerId: 1, pointerType: 'mouse', isPrimary: true };
    el.dispatchEvent(t.startsWith('pointer') ? new PointerEvent(t, o) : new MouseEvent(t, o));
  }
  const click = (el) => ['pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click'].forEach((t) => ev(el, t));
  async function until(fn, ms = 8000, step = 150) {
    const end = Date.now() + ms;
    for (;;) { const v = fn(); if (v) return v; if (Date.now() > end) return null; await sleep(step); }
  }
  const cells = () => [...document.querySelectorAll('[role=gridcell]')];
  const btn = (text) => [...document.querySelectorAll('button,[role=button],a')].find((x) => vis(x) && x.innerText && x.innerText.trim() === text);

  /* ---------- 읽기 ---------- */
  /* 화면에 보이는 표 제목들('3학년 7반 2026.12.21.(월)')의 날짜. 다른 탭 등에 옛 제목이 남아 있을 수 있어 전부 모은다 */
  function gridDates() {
    const out = [];
    document.querySelectorAll('*').forEach((e) => {
      if (e.children.length > 2 || !vis(e)) return;
      const m = (e.innerText || '').match(/\d+학년 \d+반 (\d{4})\.(\d{2})\.(\d{2})\./);
      if (m) out.push(`${m[1]}-${m[2]}-${m[3]}`);
    });
    return [...new Set(out)];
  }
  const gridDate = () => gridDates()[0] || null;
  /* 표 읽기: 머리줄의 열 이름 순서대로 각 줄의 칸을 맞춘다 (칸의 aria-label에는 열 이름이 없어서 쓰지 않음).
     값은 칸에 보이는 글자이고, 비어 있는 교시 칸에 흐리게 보이는 '미마감'은 빈 칸으로 본다 */
  const grid = () => { const gs = [...document.querySelectorAll('[role=grid]')].filter((g) => vis(g) && g.querySelector('[role=gridcell]')); return gs.find((g) => /일일출결/.test(g.getAttribute('aria-label') || '')) || gs[0] || null; };
  const cellVal = (c) => { const t = (c.innerText || '').replace(/\s+/g, ' ').trim(); return t === '미마감' ? '' : t; };
  function readRows() {
    const g = grid(); if (!g) return [];
    const hdr = [...g.querySelectorAll('[role=columnheader]')].map((h) => (h.innerText || '').trim());
    const out = [];
    g.querySelectorAll('[role=row]').forEach((rw) => {
      let cs = [...rw.querySelectorAll('[role=gridcell]')];
      if (!cs.length) return;
      if (cs.length > hdr.length) { const x = cs.findIndex((c) => !(c.getAttribute('aria-label') || '').trim()); if (x >= 0) cs.splice(x, 1); } /* 머리줄이 없는 아이콘 칸(aria-label 없음)은 뺀다 */
      const r = { row: out.length + 1, cells: Array(9).fill(''), el: {}, col: {} };
      cs.forEach((c, n) => {
        const k = hdr[n]; if (!k) return;
        const v = cellVal(c);
        r.col[k] = v; /* 그 밖의 열(사유 등)도 이름으로 보관 */
        if (k === '번호') r.no = v;
        else if (k === '성명') r.name = v;
        else if (k === '마감') { r.mg = v; r.el.mg = c; }
        else { const i = COLS.indexOf(k); if (i >= 0) { r.cells[i] = v; r.el[i] = c; } }
      });
      out.push(r);
    });
    return out;
  }

  const marks = (r) => r.cells.map((v, i) => (v ? i : -1)).filter((i) => i >= 0);
  const empty = (r) => !r.mg && !marks(r).length;

  /* ---------- 날짜 이동 ---------- */
  const dayNum = (ds) => Date.UTC(+ds.slice(0, 4), +ds.slice(5, 7) - 1, +ds.slice(8, 10)) / 86400000;
  async function inquire() {
    const b = btn('조회'); if (!b) throw new Error('조회 버튼 없음');
    click(b); await sleep(600);
    await until(() => readRows().length > 0, 10000);
  }
  /* 날짜 이동: 일자 칸 값과 표 제목(조회된 날짜)이 모두 목표일 때까지 확인한다. 조회 직후에는 표 제목이 옛 날짜로 남아 있으므로 바뀔 때까지 기다린다 */
  async function goDate(ds) {
    const input = document.querySelector('input[aria-label="일자"]');
    if (!input) throw new Error('일자 칸 없음');
    const fmt = () => input.value.replace(/\.$/, '').replace(/\./g, '-');
    if (fmt() === ds && gridDates().includes(ds)) return;
    const minus = document.querySelector('[aria-label="일자빼기"]'), plus = document.querySelector('[aria-label="일자더하기"]');
    if (!minus || !plus) throw new Error('− + 버튼 없음');
    const diff = dayNum(ds) - dayNum(fmt());
    if (Math.abs(diff) > 400) throw new Error('날짜 차이가 너무 큼');
    /* 한 번 누르고 일자 칸이 바뀔 때까지 기다린다 (빨리 연달아 누르면 나이스가 늦게 반영해 지나쳐 버린다). 지나치면 반대로 돌아온다 */
    let guard = Math.abs(diff) * 2 + 6;
    while (fmt() !== ds && guard-- > 0) {
      const before = fmt();
      click(dayNum(ds) < dayNum(before) ? minus : plus);
      await until(() => fmt() !== before, 2500, 50);
    }
    if (fmt() !== ds) throw new Error('날짜 이동 실패: ' + input.value);
    for (let t = 0; ; t++) {
      const b = btn('조회'); if (!b) throw new Error('조회 버튼 없음');
      click(b);
      if (await until(() => gridDates().includes(ds) && readRows().length > 0, 6000)) break;
      if (t >= 3) throw new Error('조회 날짜 불일치: ' + gridDates().join(','));
    }
    await sleep(400);
  }

  /* ---------- 출결구분 · 사유 · 기존 값 해제 ---------- */
  const combo = () => document.querySelector('[role=combobox][aria-label^="출석/결석"]');
  async function selectKind(label) {
    const cb = combo(); if (!cb) throw new Error('출결구분 콤보 없음');
    if (cb.innerText.trim() === label) return;
    const opts = () => [...document.querySelectorAll('[role=option]')].filter(vis);
    for (let t = 0; t < 3 && !opts().length; t++) { click(cb); await until(() => opts().length, 1800, 100); }
    const lb = opts()[0] && opts()[0].closest('[role=listbox]');
    if (!lb) throw new Error('목록 안 열림');
    const wheel = (dy) => { const r = lb.getBoundingClientRect(); lb.dispatchEvent(new WheelEvent('wheel', { bubbles: true, cancelable: true, deltaY: dy, deltaMode: 0, clientX: r.left + r.width / 2, clientY: r.top + r.height / 2, view: window })); };
    for (let i = 0; i < 12; i++) {
      const o = opts().find((x) => x.innerText.trim() === label);
      if (o) { click(o); await until(() => cb.innerText.trim() === label, 1800, 100); if (cb.innerText.trim() === label) return; }
      wheel(i < 6 ? -120 : 120); await sleep(150);
    }
    throw new Error('출결구분 선택 실패: ' + label);
  }
  async function setReason(text) {
    const inp = [...document.querySelectorAll('input')].find((i) => vis(i) && i.getAttribute('aria-label') === '사유' && /여러 학생/.test(i.title));
    if (!inp) throw new Error('사유 칸 없음');
    inp.focus(); inp.select();
    if (text) document.execCommand('insertText', false, text); else document.execCommand('delete');
    inp.dispatchEvent(new Event('input', { bubbles: true })); inp.dispatchEvent(new Event('change', { bubbles: true })); inp.blur();
    await sleep(150);
    if (inp.value !== (text || '')) throw new Error('사유 입력 실패');
  }
  const markPopup = () => [...document.querySelectorAll('*')].find((x) => vis(x) && x.children.length === 0 && x.innerText === '출결마감구분');
  /* 기존 값 해제: 출결구분을 '출석'으로 두고 표시된 칸을 다시 누르면 칸별로 해제된다('깨끗이'는 실제 마우스 입력이 필요해 쓰지 않는다).
     마감 칸의 종류 이름은 남지만, 이어서 새 종류를 입력하면 바뀐다. 호출한 쪽이 반드시 새 값을 입력해야 한다 */
  async function eraseRow(r) {
    await selectKind('출석');
    const cur = () => marks(readRows().find((x) => x.row === r.row));
    /* 조회 칸을 먼저 누르면 뒤따르는 칸 해제와 엮여 남는 경우가 있어 조회는 맨 마지막에 누르고, 남은 칸은 두 번까지 다시 누른다 */
    for (let pass = 0; pass < 3 && cur().length; pass++) {
      const order = cur().sort((x, y) => (x === 0) - (y === 0) || x - y);
      for (const i of order) {
        if (!cur().includes(i)) continue;
        click(readRows().find((x) => x.row === r.row).el[i]);
        await until(() => !cur().includes(i), 2500, 100);
      }
      await sleep(300);
    }
    if (markPopup()) { const c = btn('닫기'); if (c) click(c); throw new Error('출결마감구분 팝업이 열림(해제 실패)'); }
    if (cur().length) throw new Error('기존 값 해제 실패: ' + cur().map((i) => COLS[i]).join(','));
  }

  /* ---------- 교시 → 클릭 계획 ---------- */
  const toIdx = (s) => (s >= 99 ? 8 : s);
  function plan(kind, slots) {
    const cat = kind.replace(/(결석|지각|조퇴|결과)$/, ''), type = kind.slice(cat.length);
    const S = [...new Set(slots.map(toIdx))].filter((i) => i >= 0 && i <= 8).sort((a, b) => a - b); /* 나이스 칸 밖의 교시는 빼고 넣을 수 있는 만큼만 */
    if (!S.length) return null;
    const P = S.filter((i) => i !== 0 && i !== 8); // 수업 교시만
    /* 종류별로 한 번만 누르면 나이스가 나머지 칸을 채운다: 결석은 하루 전체, 지각은 조회부터, 조퇴는 종례까지.
       앱과 나이스의 교시 수가 달라도(방학식 등) 결석이 지각+조퇴로 쪼개지지 않게 종류를 기준으로 누른다 */
    if (type === '결석') return [{ kind, at: P.length ? P[0] : S[0] }];
    if (type === '지각') return [{ kind, at: P.length ? P[P.length - 1] : 0 }];
    if (type === '조퇴') return [{ kind, at: P.length ? P[0] : 8 }];
    return S.map((i) => ({ kind: cat + '결과', at: i }));
  }
  const expectMarks = (kind, slots) => [...new Set(slots.map(toIdx))].sort((a, b) => a - b);
  /* 나이스 표시와 앱 기록이 같은지. 방학식처럼 교시가 적은 날은 나이스에 뒷 교시 칸이 없어서, 결석·조퇴가 종례까지 이어지면 나이스에 있는 교시까지만 비교한다 */
  function sameMarks(kind, got, want) {
    if (JSON.stringify(got) === JSON.stringify(want)) return true;
    if (!/(결석|조퇴)$/.test(kind) || !got.includes(8) || !want.includes(8)) return false;
    const L = Math.max(...got.filter((i) => i !== 8), 0);
    if (L >= Math.max(...want.filter((i) => i !== 8), 0)) return false;
    return JSON.stringify(got) === JSON.stringify(want.filter((i) => i <= L || i === 8));
  }

  /* ---------- 저장 ---------- */
  async function save() {
    const b = btn('저장'); if (!b) throw new Error('저장 버튼 없음');
    click(b);
    const dlg = await until(() => [...document.querySelectorAll('*')].find((x) => vis(x) && x.children.length === 0 && /저장하시겠습니까/.test(x.innerText || '')), 4000);
    if (!dlg) throw new Error('저장 확인창 없음');
    const ok = () => [...document.querySelectorAll('button,[role=button]')].find((x) => vis(x) && x.innerText.trim() === '확인');
    click(await until(ok, 2000)); await sleep(500);
    const res = await until(() => [...document.querySelectorAll('*')].find((x) => vis(x) && x.children.length === 0 && /저장했습니다|존재합니다|오류|실패/.test(x.innerText || '')), 6000);
    const text = res ? res.innerText.trim() : '';
    const ok2 = await until(ok, 2000); if (ok2) click(ok2);
    await sleep(400);
    if (!/저장했습니다/.test(text)) throw new Error('저장 실패: ' + (text || '응답 없음'));
  }

  /* ---------- 실행 ---------- */
  /* ---------- 일일출결관리 화면 찾아가기: 학급담임 메뉴 → 학적 › 출결관리 → 왼쪽 메뉴 출결관리 → 일일출결관리(담임용) ---------- */
  const dateIn = () => { const i = document.querySelector('input[aria-label="일자"]'); return vis(i) ? i : null; };
  const txt = (e) => (e.innerText || '').replace(/\s+/g, ' ').trim();
  const navCat = (a) => { const li = a.closest('.cl-navigationbar-listitem-wrapper'); const up = li && li.parentElement && li.parentElement.closest('.cl-navigationbar-listitem-wrapper'); const f = up && up.querySelector(':scope > a'); return f ? txt(f) : ''; };
  async function openDaily() {
    if (dateIn()) return true;
    const sideLeaf = () => [...document.querySelectorAll('.cl-sidenavigation a.cl-leaf')].find((a) => vis(a) && /^출결관리\s*3단계/.test(txt(a)));
    const megaLeaf = () => [...document.querySelectorAll('a.cl-navigationbar-listitem')].find((a) => vis(a) && /^출결관리\s*2단계/.test(txt(a)) && navCat(a).startsWith('학적'));
    const top = () => [...document.querySelectorAll('a,[role=menuitem]')].find((a) => vis(a) && /^학급담임/.test(txt(a)));
    const tab = [...document.querySelectorAll('[role=tab]')].find((t) => vis(t) && txt(t).replace(/\s*×?$/, '') === '출결관리');
    if (tab) { click(tab); if (await until(dateIn, 4000)) return true; }
    if (!sideLeaf()) {
      if (!megaLeaf()) { const t = top(); if (!t) throw new Error('학급담임 메뉴 없음'); click(t); await until(megaLeaf, 5000); }
      const m = megaLeaf(); if (!m) throw new Error('학적 › 출결관리 메뉴 없음');
      click(m); await until(sideLeaf, 8000);
    }
    const l = sideLeaf(); if (!l) throw new Error('왼쪽 출결관리 메뉴 없음');
    click(l);
    if (!(await until(dateIn, 15000))) {
      const d = [...document.querySelectorAll('a,button,div')].find((e) => vis(e) && /^일일출결관리/.test(txt(e)) && e.children.length < 4);
      if (d) { click(d); await until(dateIn, 8000); }
    }
    if (!dateIn()) throw new Error('일일출결관리 화면을 열지 못함');
    await sleep(800);
    return true;
  }

  /* 접속유지시간 안내('접속시간을 연장하시겠습니까?')가 뜨면 입력하는 동안에만 '연장'을 눌러 둔다. 입력이 끝나면 멈춰서, 자리를 비웠을 때 나이스의 자동 종료는 그대로 둔다 */
  function keepAlive() {
    const msg = [...document.querySelectorAll('*')].find((x) => vis(x) && x.children.length < 3 && /접속시간을\s*연장/.test(x.innerText || ''));
    if (!msg) return false;
    let box = msg;
    for (let i = 0; i < 8 && box.parentElement; i++) { box = box.parentElement; if ([...box.querySelectorAll('a,button,[role=button]')].some((b) => vis(b) && (b.innerText || '').trim() === '연장')) break; }
    const b = [...box.querySelectorAll('a,button,[role=button]')].find((x) => vis(x) && (x.innerText || '').trim() === '연장');
    if (b) { click(b); return true; }
    return false;
  }
  async function run(planArr, opt = {}) {
    keepAlive();
    const keep = setInterval(() => { try { keepAlive(); } catch (e) { /* 무시 */ } }, 1000);
    try { return await run1(planArr, opt); } finally { clearInterval(keep); }
  }
  async function run1(planArr, opt) {
    const rep = { done: 0, same: 0, skipped: [], failed: [], mismatch: [] };
    await openDaily();
    for (const day of planArr) {
      try { await goDate(day.date); } catch (e) { day.items.forEach((it) => rep.failed.push({ date: day.date, no: it.no, name: it.name, why: e.message, code: 'date' })); continue; }
      const rows = readRows();
      const todo = [];
      for (const it of day.items) {
        const r = rows.find((x) => String(x.no) === String(it.no));
        if (!r || (it.name && r.name && r.name.replace(/\s/g, '') !== it.name.replace(/\s/g, ''))) { rep.failed.push({ date: day.date, no: it.no, name: it.name, why: '나이스에서 학생을 찾지 못함', code: 'student' }); continue; }
        const want = expectMarks(it.kind, it.slots);
        if (!plan(it.kind, it.slots)) { rep.skipped.push({ date: day.date, no: it.no, name: it.name, why: '나이스에 없는 교시', neis: '' }); continue; }
        if (!empty(r)) {
          const nz = (v) => String(v || '').replace(/\s/g, '');
          const sameKind = !r.mg || nz(r.mg) === nz(it.kind);
          const sameReason = '사유' in r.col ? nz(r.col['사유']) === nz(it.reason) : !opt.overwrite; /* 사유 열을 못 읽으면: 덮어쓰기는 다시 넣어 사유까지 맞추고, 건너뛰기는 같은 값으로 본다 */
          const same = sameKind && sameReason && sameMarks(it.kind, marks(r), want);
          if (same) { rep.same++; continue; }
          if (!opt.overwrite) { rep.skipped.push({ date: day.date, no: it.no, name: it.name, why: '나이스에 다른 값이 있음', neis: r.mg + ' ' + marks(r).map((i) => COLS[i]).join(',') }); continue; }
          if (opt.dryRun) { todo.push({ it, r }); continue; }
          try { await eraseRow(r); } catch (e) { rep.failed.push({ date: day.date, no: it.no, name: it.name, why: e.message, code: 'save' }); continue; }
        }
        todo.push({ it, r });
      }
      if (opt.dryRun) { todo.forEach(({ it }) => rep.done++); continue; }
      let applied = [];
      for (const { it, r } of todo) {
        try {
          await selectKind(plan(it.kind, it.slots)[0].kind); /* 출석 상태에서는 사유 칸이 막혀 있어 먼저 입력할 종류로 바꾼다 */
          await setReason(it.reason || '');
          const clicks = plan(it.kind, it.slots), want2 = expectMarks(it.kind, it.slots);
          const curMarks = () => marks(readRows().find((x) => x.row === r.row));
          for (const c of clicks) {
            await selectKind(c.kind);
            const cur = readRows().find((x) => x.row === r.row);
            click(cur.el[c.at]); await sleep(250);
          }
          /* 해제 직후 입력하면 일부 칸(조회 등)이 비어 있는 경우가 있다. 같은 클릭은 빈 칸만 채우므로 부족하면 한 번 더 누른다 */
          for (let t = 0; t < 2; t++) {
            await sleep(300);
            if (want2.every((i) => curMarks().includes(i)) || sameMarks(it.kind, curMarks(), want2)) break;
            for (const c of clicks) { await selectKind(c.kind); click(readRows().find((x) => x.row === r.row).el[c.at]); await sleep(250); }
          }
          applied.push(it);
        } catch (e) { rep.failed.push({ date: day.date, no: it.no, name: it.name, why: e.message, code: 'save' }); }
      }
      try { await setReason(''); } catch (e) { /* 무시 */ }
      if (applied.length) {
        try { await save(); await inquire(); } catch (e) { applied.forEach((it) => rep.failed.push({ date: day.date, no: it.no, name: it.name, why: e.message, code: 'save' })); continue; }
        const after = readRows();
        for (const it of applied) {
          const r = after.find((x) => String(x.no) === String(it.no));
          if (r && sameMarks(it.kind, marks(r), expectMarks(it.kind, it.slots))) rep.done++;
          else rep.mismatch.push({ date: day.date, no: it.no, name: it.name, neis: r ? r.mg + ' ' + marks(r).map((i) => COLS[i]).join(',') : '' });
        }
      }
    }
    return rep;
  }

  /* ---------- 로그인: 인증서 창을 열어 이름이 든 인증서를 고르고 비밀번호를 넣은 뒤 확인 ---------- */
  const loginBtn = () => [...document.querySelectorAll('a,button')].find((b) => vis(b) && /인증서\s*로그인/.test(b.innerText || ''));
  const pwBox = () => { const p = document.getElementById('certPassword'); return vis(p) ? p : null; };
  async function login(name, pw) {
    await until(() => loginBtn() || pwBox() || cells().length, 15000);
    if (!loginBtn() && !pwBox()) return 'already';
    window.__hgAlert = ''; window.alert = (m) => { window.__hgAlert = String(m || ' '); }; /* 나이스 알림창이 뜨면 스크립트가 멈추므로 내용만 받아 둔다 */
    /* 보안프로그램을 불러오는 동안에는 눌러도 반응이 없을 수 있어서, 인증서 창이 뜰 때까지 4초마다 다시 눌러요 (최대 40초) */
    for (let i = 0; i < 10 && !pwBox(); i++) { const b = loginBtn(); if (b) click(b); await until(pwBox, 4000); }
    if (!pwBox()) throw new Error('인증서 창이 열리지 않음');
    await sleep(500);
    const nm = String(name || '').replace(/\s/g, '');
    const rows = [...document.querySelectorAll('tr')].filter((r) => vis(r) && r.querySelector('td'));
    /* 이름이 든 인증서를 고르고, 없으면 이미 선택된 줄이나 하나뿐인 줄을 써요 */
    const row = rows.find((r) => nm && r.innerText.replace(/\s/g, '').includes(nm)) || rows.find((r) => /selected/.test(r.className)) || (rows.length === 1 ? rows[0] : null);
    if (!row) throw new Error('인증서 없음: ' + name);
    click(row.querySelector('td') || row); await sleep(300);
    const p = pwBox(); p.focus();
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(p, pw);
    ['input', 'change', 'keyup'].forEach((t) => p.dispatchEvent(new Event(t, { bubbles: true })));
    await sleep(200);
    const ok = [...document.querySelectorAll('button')].find((b) => vis(b) && b.innerText.trim() === '확인' && /kc-btn/.test(b.className));
    if (!ok) throw new Error('인증서 확인 버튼 없음');
    click(ok);
    return 'clicked';
  }
  const loginState = () => JSON.stringify({ login: !!(loginBtn() || pwBox()), alert: window.__hgAlert || '', title: document.title, url: location.href });

  window.HagisiroNeis = { run, openDaily, keepAlive, login, loginState, readRows, plan, gridDate, goDate, eraseRow, selectKind, save, inquire };
})();
