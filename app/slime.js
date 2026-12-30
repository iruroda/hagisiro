/* 기다릴 때 보여 주는 슬라임 (앱·학생 상담 신청 페이지가 함께 씀). SLIME(크기, 멈춤 여부) → svg */
window.SLIME = (() => {
  const POS = [[0, 0], [34, 0], [34, 34], [0, 34]], SZ = 30, RX = 9, STEP = 450;
  const STEPS = []; for (let lap = 0; lap < 2; lap++) for (let k = 0; k < 4; k++) STEPS.push({ from: k, to: (k + 1) % 4, erase: !!lap });
  const TOTAL = STEPS.length * STEP;
  const bez = (x1, y1, x2, y2) => (t) => { let lo = 0, hi = 1, u = t; for (let i = 0; i < 24; i++) { u = (lo + hi) / 2; const x = 3 * (1 - u) * (1 - u) * u * x1 + 3 * (1 - u) * u * u * x2 + u * u * u; if (x < t) lo = u; else hi = u; } return 3 * (1 - u) * (1 - u) * u * y1 + 3 * (1 - u) * u * u * y2 + u * u * u; };
  const ease = bez(0.5, -0.12, 0.3, 1.1); // 살짝 당겼다가 튀어 나가고 조금 넘쳤다 돌아오는 쫀득한 곡선
  function frame(t) {
    const idx = Math.min(STEPS.length - 1, Math.floor(t / STEP));
    const cells = new Set([0]);
    for (let i = 0; i < idx; i++) { const x = STEPS[i]; if (x.erase) cells.delete(x.from); cells.add(x.to); }
    const x = STEPS[idx], u = (t - idx * STEP) / STEP;
    if (x.erase) cells.delete(x.from);
    const e = ease(u), d = 1e-3, v = (ease(Math.min(1, u + d)) - ease(Math.max(0, u - d))) / (2 * d);
    const dx = POS[x.to][0] - POS[x.from][0], dy = POS[x.to][1] - POS[x.from][1];
    const st = 1 + Math.min(0.5, Math.abs(v) * 0.16);
    const w = dx ? SZ * st : SZ / Math.sqrt(st), h = dx ? SZ / Math.sqrt(st) : SZ * st;
    const cx = POS[x.from][0] + dx * e + SZ / 2, cy = POS[x.from][1] + dy * e + SZ / 2;
    let o = '<g filter="url(#slGoo)" fill="url(#slG)">';
    cells.forEach((i) => { o += `<rect x="${POS[i][0]}" y="${POS[i][1]}" width="${SZ}" height="${SZ}" rx="${RX}"/>`; });
    return o + `<rect x="${cx - w / 2}" y="${cy - h / 2}" width="${w}" height="${h}" rx="${RX}"/></g>`;
  }
  const live = new Set(); let run = false;
  function loop(now) {
    live.forEach((n) => { if (!n.isConnected) { if (now - n._t0 > 400) live.delete(n); return; } n.innerHTML = frame(Math.max(0, now - n._t0) % TOTAL); });
    if (live.size) requestAnimationFrame(loop); else run = false;
  }
  return (size, still) => {
    if (!document.getElementById('slDefs')) {
      document.body.insertAdjacentHTML('beforeend', '<svg id="slDefs" width="0" height="0" style="position:absolute" aria-hidden="true"><defs><linearGradient id="slG" gradientUnits="userSpaceOnUse" x1="2" y1="2" x2="62" y2="62"><stop offset="0" stop-color="#6d4aff"/><stop offset=".5" stop-color="#2f6df6"/><stop offset="1" stop-color="#12c9b3"/></linearGradient><filter id="slGoo" x="-30%" y="-30%" width="160%" height="160%" color-interpolation-filters="sRGB"><feGaussianBlur in="SourceGraphic" stdDeviation="1.7" result="b"/><feColorMatrix in="b" values="1 0 0 0 0  0 1 0 0 0  0 0 1 0 0  0 0 0 22 -9"/></filter></defs></svg>');
    }
    const n = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
    n.setAttribute('viewBox', '-6 -6 76 76'); n.setAttribute('width', size); n.setAttribute('height', size); n.style.overflow = 'visible';
    n.innerHTML = frame(0);
    if (!still) { n._t0 = performance.now(); live.add(n); if (!run) { run = true; requestAnimationFrame(loop); } }
    return n;
  };
})();
