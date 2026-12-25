// course-service 前端公共工具
window.CS = {
  token() { return localStorage.getItem('cs_token') || ''; },
  setToken(t) {
    if (t) localStorage.setItem('cs_token', t);
    else localStorage.removeItem('cs_token');
  },
  headers(extra) {
    const h = Object.assign({}, extra || {});
    const t = window.CS.token();
    if (t) h['Authorization'] = 'Bearer ' + t;
    return h;
  },
  async api(url, opts) {
    opts = opts || {};
    opts.headers = window.CS.headers(opts.headers);
    const res = await fetch(url, opts);
    const type = res.headers.get('Content-Type') || '';
    const body = type.includes('json') ? await res.json() : await res.text();
    const code = body && body.code;
    if (!res.ok) {
      // 单设备登录：旧设备的 token 被新登录顶掉时，直接回登录页并提示。
      if (res.status === 401 && (code === 'session_kicked' || code === 'unauthorized')) {
        const path = location.pathname;
        const reason = code === 'session_kicked' ? 'kicked' : 'expired';
        if (path === '/teacher' || path === '/admin' || path === '/programming' || path === '/schools') {
          window.CS.setToken('');
          location.replace('/login?next=' + encodeURIComponent(path) + '&reason=' + reason);
        } else if (path === '/student' || path === '/oj/' || path === '/') {
          // 学生会话独立存储；登录失效或被顶下线都不能继续匿名看内容。
          localStorage.removeItem('cs_student_token');
          location.replace('/login?reason=' + reason);
        }
      }
      const err = new Error((body && body.error) || ('HTTP ' + res.status));
      err.code = code;
      err.status = res.status;
      throw err;
    }
    return body;
  },
  post(url, obj) {
    return window.CS.api(url, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(obj || {})
    });
  },
  patch(url, obj) {
    return window.CS.api(url, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(obj || {})
    });
  },
  del(url) { return window.CS.api(url, { method: 'DELETE' }); },
  fmtSize(n) {
    if (n == null) return '';
    if (n < 1024) return n + ' B';
    if (n < 1048576) return (n / 1024).toFixed(0) + ' KB';
    return (n / 1048576).toFixed(1) + ' MB';
  },
  fmtTime(s) {
    if (!s) return '';
    const d = new Date(s);
    const p = (x) => String(x).padStart(2, '0');
    return d.getFullYear() + '-' + p(d.getMonth() + 1) + '-' + p(d.getDate()) + ' ' + p(d.getHours()) + ':' + p(d.getMinutes());
  },
  kindLabel(k) {
    return { pdf: 'PDF', image: '图片', video: '视频', text: '文本', html: '网页', office: 'Office', archive: 'ZIP' }[k] || '文件';
  },
  esc(s) {
    return String(s == null ? '' : s).replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));
  },
  toast(msg) {
    let el = document.querySelector('.toast');
    if (!el) { el = document.createElement('div'); el.className = 'toast'; document.body.appendChild(el); }
    el.textContent = msg;
    el.classList.add('show');
    clearTimeout(el._t);
    el._t = setTimeout(() => el.classList.remove('show'), 2200);
  },

  // ---------------- 动效规则层 2026-12-21（《动效规则.txt》弹窗退场）----------------
  // 退场不回弹、比进场快一半：先加 ui-closing 播 200ms ease-in 沉底动画，结束后再移除 show。
  // 页面统一经此函数关闭 .modal；直接 remove('show') 的旧调用退场无动画但功能不受影响。
  reduceMotion() {
    return !!(window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches);
  },
  // 侧栏收起/展开的 Q 弹：侧栏轻弹、主区反向微移、箭头翻面带一次过冲；尊重 reduced-motion。
  sideSpring(sideEl, mainEl, collapsed, arrowEl) {
    if (window.CS.reduceMotion()) return;
    const can = function (el) { return el && typeof el.animate === 'function'; };
    if (can(sideEl)) {
      sideEl.animate([
        { transform: 'translateY(' + (collapsed ? '-3px' : '3px') + ') scale(.98)', opacity: .8 },
        { transform: 'translateY(1px) scale(1.012)', opacity: 1, offset: .58 },
        { transform: 'translateY(0) scale(1)', opacity: 1 }
      ], { duration: 460, easing: 'cubic-bezier(.34,1.56,.64,1)' });
    }
    if (can(mainEl)) {
      mainEl.animate([
        { transform: 'translateX(' + (collapsed ? '10px' : '-10px') + ')', opacity: .86 },
        { transform: 'translateX(-3px)', opacity: 1, offset: .62 },
        { transform: 'translateX(0)', opacity: 1 }
      ], { duration: 440, easing: 'cubic-bezier(.22,1.2,.36,1)' });
    }
    if (can(arrowEl)) {
      const from = collapsed ? -90 : 90;
      arrowEl.animate([
        { transform: 'rotate(' + from + 'deg) scale(.7)' },
        { transform: 'rotate(' + (-from * .12) + 'deg) scale(1.16)', offset: .6 },
        { transform: 'rotate(0deg) scale(1)' }
      ], { duration: 420, easing: 'cubic-bezier(.34,1.56,.64,1)' });
    }
  },
  closeModal(el) {
    if (!el || !el.classList || !el.classList.contains('show')) return;
    if (window.CS.reduceMotion()) { el.classList.remove('show'); return; }
    el.classList.add('ui-closing');
    clearTimeout(el._closeT);
    el._closeT = setTimeout(function () {
      el.classList.remove('show');
      el.classList.remove('ui-closing');
    }, 210);
  },

  // ---------------- 对话框：替掉原生 confirm / prompt ----------------
  // 原生弹窗样式割裂，部分内嵌浏览器还会拦截 prompt；这里统一成站内弹窗。
  _dlg(html, onMount) {
    return new Promise(function (resolve) {
      const mask = document.createElement('div');
      mask.className = 'modal dlg show';
      mask.innerHTML = '<div class="box narrow" role="dialog" aria-modal="true">' + html + '</div>';
      document.body.appendChild(mask);
      let done = false;
      function close(val) {
        if (done) return;
        done = true;
        document.removeEventListener('keydown', onKey);
        window.CS.closeModal(mask);
        setTimeout(function () { mask.remove(); }, window.CS.reduceMotion() ? 0 : 220);
        resolve(val);
      }
      function onKey(e) {
        if (e.key === 'Escape') { e.stopPropagation(); close(null); }
      }
      document.addEventListener('keydown', onKey);
      mask.addEventListener('mousedown', function (e) {
        if (e.target === mask) close(null);
      });
      onMount(mask, close);
      const focusEl = mask.querySelector('[data-autofocus]');
      if (focusEl) setTimeout(function () { focusEl.focus(); if (focusEl.select) focusEl.select(); }, 30);
    });
  },

  /// 确认框：返回 true 表示用户点了确定
  async confirm(opts) {
    const o = typeof opts === 'string' ? { body: opts } : (opts || {});
    const ok = o.okText || '确定';
    const cancel = o.cancelText || '取消';
    const v = await window.CS._dlg(
      '<div class="head"><span class="t">' + window.CS.esc(o.title || '请确认') + '</span></div>' +
      '<div class="pad"><p class="dlg-body">' + window.CS.esc(o.body || '') + '</p>' +
      '<div class="dlg-actions"><button class="btn gray" data-no>' + window.CS.esc(cancel) + '</button>' +
      '<button class="btn' + (o.danger ? ' danger-solid' : '') + '" data-yes data-autofocus>' + window.CS.esc(ok) + '</button></div></div>',
      function (mask, close) {
        mask.querySelector('[data-no]').onclick = function () { close(false); };
        mask.querySelector('[data-yes]').onclick = function () { close(true); };
      }
    );
    return v === true;
  },

  /// 输入框：返回字符串；取消返回 null
  async prompt(opts) {
    const o = typeof opts === 'string' ? { label: opts } : (opts || {});
    const v = await window.CS._dlg(
      '<div class="head"><span class="t">' + window.CS.esc(o.title || '请输入') + '</span></div>' +
      '<div class="pad">' +
      (o.label ? '<div class="field"><label>' + window.CS.esc(o.label) + '</label></div>' : '') +
      (o.multiline
        ? '<textarea class="textarea" data-input data-autofocus>' + window.CS.esc(o.value || '') + '</textarea>'
        : '<input class="input" data-input data-autofocus value="' + window.CS.esc(o.value || '') + '"' +
          (o.placeholder ? ' placeholder="' + window.CS.esc(o.placeholder) + '"' : '') + '>') +
      (o.hint ? '<p class="muted" style="margin:8px 0 0">' + window.CS.esc(o.hint) + '</p>' : '') +
      '<div class="dlg-actions"><button class="btn gray" data-no>取消</button>' +
      '<button class="btn" data-yes>' + window.CS.esc(o.okText || '确定') + '</button></div></div>',
      function (mask, close) {
        const input = mask.querySelector('[data-input]');
        mask.querySelector('[data-no]').onclick = function () { close(null); };
        function submit() { close(input.value); }
        mask.querySelector('[data-yes]').onclick = submit;
        if (!o.multiline) {
          input.addEventListener('keydown', function (e) {
            if (e.key === 'Enter') { e.preventDefault(); submit(); }
          });
        }
      }
    );
    return typeof v === 'string' ? v : null;
  },

  /// 骨架屏：列表加载时的占位，避免白屏
  skeleton(rows) {
    const n = rows || 3;
    let out = '<div class="skwrap">';
    for (let i = 0; i < n; i++) out += '<div class="skrow"><span class="skav"></span><span class="skline"></span></div>';
    return out + '</div>';
  },

  /// 流式文本：逐字从高斯模糊对焦到清晰，相邻字错开；超过上限则直接落文本，避免长代码卡顿
  streamText(el, text, opts) {
    if (!el) return;
    const s = String(text == null ? '' : text);
    const max = (opts && opts.max) || 700;
    const reduce = window.matchMedia && window.matchMedia('(prefers-reduced-motion: reduce)').matches;
    // 直接输出也必须使旧动画失效，避免旧清理定时器覆盖新结果。
    delete el.dataset.uiStreamToken;
    if (reduce || s.length > max) { el.textContent = s; return; }
    const chars = Array.from(s); // 按 Unicode 码点切分，避免 emoji 等代理对被拆开
    const token = String(Date.now()) + Math.random();
    el.dataset.uiStreamToken = token;
    el.textContent = '';
    const frag = document.createDocumentFragment();
    const step = Math.min(24, Math.max(1, 900 / Math.max(1, chars.length)));
    for (let i = 0; i < chars.length; i++) {
      const ch = chars[i];
      if (ch === '\n') { frag.appendChild(document.createElement('br')); continue; }
      const sp = document.createElement('span');
      sp.className = 'ui-char';
      sp.textContent = ch === ' ' ? '\u00a0' : ch;
      sp.style.animationDelay = (i * step).toFixed(1) + 'ms';
      frag.appendChild(sp);
    }
    el.appendChild(frag);
    setTimeout(function () {
      if (el.dataset.uiStreamToken === token) {
        el.textContent = s;
        delete el.dataset.uiStreamToken;
      }
    }, 900 + chars.length * step + 260);
  },

  debounce(fn, wait) {
    let t = null;
    return function () {
      const args = arguments, self = this;
      clearTimeout(t);
      t = setTimeout(function () { fn.apply(self, args); }, wait || 200);
    };
  },

  /// 本地草稿：按 key 存 JSON，带时间戳，方便提示“已恢复草稿”
  draft: {
    save(key, obj) {
      try { localStorage.setItem(key, JSON.stringify({ at: Date.now(), data: obj })); } catch (e) {}
    },
    load(key) {
      try {
        const raw = localStorage.getItem(key);
        if (!raw) return null;
        const parsed = JSON.parse(raw);
        return parsed && parsed.data ? parsed : null;
      } catch (e) { return null; }
    },
    clear(key) { try { localStorage.removeItem(key); } catch (e) {} }
  },

  /// 登录设备面板：本人会话列表 / 管理员全局会话。
  /// opts.all=true 走 /api/admin/sessions，否则走 /api/me/sessions。
  async sessionsPanel(opts) {
    const all = !!(opts && opts.all);
    const listUrl = all ? '/api/admin/sessions?limit=200' : '/api/me/sessions';
    const revokeBase = all ? '/api/admin/sessions/' : '/api/me/sessions/';
    const esc = window.CS.esc;
    const html =
      '<div class="head"><span class="t">' + (all ? '全部登录设备' : '登录设备') + '</span></div>' +
      '<div class="pad">' +
        '<p class="muted" style="margin:0 0 10px">' +
          (all ? '显示最近活跃的在线会话；可强制下线任意设备。' : '这些设备当前可以免密进入你的账号。发现陌生设备请立即下线并修改密码。') +
        '</p>' +
        '<div data-session-list>' + window.CS.skeleton(3) + '</div>' +
        '<div class="dlg-actions" style="margin-top:12px">' +
          (all ? '' : '<button class="btn gray" type="button" data-revoke-others>下线其他设备</button>') +
          '<button class="btn gray" type="button" data-close>关闭</button>' +
        '</div>' +
      '</div>';

    await window.CS._dlg(html, function (mask, close) {
      const listEl = mask.querySelector('[data-session-list]');
      const closeBtn = mask.querySelector('[data-close]');
      if (closeBtn) closeBtn.onclick = function () { close(true); };

      function row(s) {
        const badges = [];
        if (s.current) badges.push('<span style="background:#1f5d43;color:#fff;border-radius:999px;padding:1px 8px;font-size:12px">当前设备</span>');
        if (s.trusted) badges.push('<span style="background:#e9c46a;color:#143024;border-radius:999px;padding:1px 8px;font-size:12px">已信任</span>');
        if (s.remember_me) badges.push('<span style="background:#eef3ef;color:#1f5d43;border-radius:999px;padding:1px 8px;font-size:12px">记住登录</span>');
        const actions = [];
        if (!s.current) {
          actions.push('<button class="btn small gray" type="button" data-revoke="' + esc(s.sid) + '">下线</button>');
          if (!all) actions.push('<button class="btn small gray" type="button" data-trust="' + esc(s.sid) + '">信任 7 天</button>');
        }
        return '<div style="display:flex;gap:12px;align-items:flex-start;padding:10px 0;border-top:1px solid #e6ece8">' +
          '<div style="flex:1;min-width:0">' +
            '<div style="display:flex;gap:6px;align-items:center;flex-wrap:wrap">' +
              '<b>' + esc(s.device_label || '未知设备') + '</b>' + badges.join('') +
            '</div>' +
            '<div class="muted" style="font-size:13px;margin-top:3px">' +
              (all ? '账号 ' + esc(s.user_id) + ' · ' : '') +
              esc(s.ip || 'IP 未知') + ' · 最近活跃 ' + esc(window.CS.fmtTime(s.last_seen_at)) +
            '</div>' +
            '<div class="muted" style="font-size:12px">登录于 ' + esc(window.CS.fmtTime(s.created_at)) +
              ' · 到期 ' + esc(window.CS.fmtTime(s.expires_at)) + '</div>' +
          '</div>' +
          '<div style="display:flex;gap:6px;flex-shrink:0">' + actions.join('') + '</div>' +
        '</div>';
      }

      async function load() {
        try {
          const d = await window.CS.api(listUrl);
          const list = d.sessions || [];
          if (!list.length) {
            listEl.innerHTML = '<p class="muted">当前没有在线设备。</p>';
            return;
          }
          listEl.innerHTML = list.map(row).join('') +
            (all ? '' : '<p class="muted" style="font-size:12px;margin:8px 0 0">最多同时保留 ' + (d.max_devices || 3) + ' 台设备，超出会自动挤掉最久未活跃的一台。</p>');
          listEl.querySelectorAll('[data-revoke]').forEach(function (b) {
            b.onclick = async function () {
              if (!await window.CS.confirm('确认下线这台设备？该设备需要重新登录。')) return;
              try {
                await window.CS.api(revokeBase + encodeURIComponent(b.dataset.revoke), { method: 'DELETE' });
                window.CS.toast('已下线');
                load();
              } catch (e) { window.CS.toast(e.message || '下线失败'); }
            };
          });
          listEl.querySelectorAll('[data-trust]').forEach(function (b) {
            b.onclick = async function () {
              try {
                await window.CS.post('/api/me/sessions/' + encodeURIComponent(b.dataset.trust) + '/trust', { days: 7 });
                window.CS.toast('已信任 7 天');
                load();
              } catch (e) { window.CS.toast(e.message || '操作失败'); }
            };
          });
        } catch (e) {
          listEl.innerHTML = '<p class="muted">加载失败：' + esc(e.message || '未知错误') + '</p>';
        }
      }

      const others = mask.querySelector('[data-revoke-others]');
      if (others) others.onclick = async function () {
        if (!await window.CS.confirm('确认下线除当前设备外的所有设备？')) return;
        try {
          await window.CS.post('/api/me/sessions/revoke-others', {});
          window.CS.toast('已下线其他设备');
          load();
        } catch (e) { window.CS.toast(e.message || '操作失败'); }
      };

      load();
    });
  }
};
