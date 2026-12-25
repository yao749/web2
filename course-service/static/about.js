/* 「关于平台 / 角色介绍」弹窗：视频 + 文字介绍，teacher/student/schools/platform 共用 */
(function () {
  'use strict';

  var ABOUT_CONFIG_URL = '/static/about/about-config.json';
  var ROLES = [];
  var ROLE_MAP = {};
  var aboutConfigPromise = null;
  var aboutConfigVersion = '';

  function normalizeRole(raw) {
    if (!raw || typeof raw !== 'object' || !raw.key) return null;
    var key = String(raw.key);
    return {
      key: key,
      name: String(raw.name || key),
      glyph: String(raw.glyph || String(raw.name || key).slice(0, 1)),
      tagline: String(raw.tagline || ''),
      video: String(raw.video || ('/static/about/' + key + '.mp4')),
      poster: String(raw.poster || ('/static/about/' + key + '.jpg')),
      summary: String(raw.summary || ''),
      highlights: Array.isArray(raw.highlights)
        ? raw.highlights.filter(function (x) { return x && x.title; }).map(function (x) { return { title: String(x.title), desc: String(x.desc || '') }; })
        : [],
      features: Array.isArray(raw.features) ? raw.features.map(String) : [],
      entry: String(raw.entry || '')
    };
  }

  function applyConfig(cfg) {
    var rawList = Array.isArray(cfg) ? cfg : (cfg && Array.isArray(cfg.roles) ? cfg.roles : []);
    var list = rawList.map(normalizeRole).filter(Boolean);
    if (!list.length) throw new Error('about-config.json 没有有效角色配置');
    ROLES = list;
    ROLE_MAP = {};
    ROLES.forEach(function (r) { ROLE_MAP[r.key] = r; });
    aboutConfigVersion = String((cfg && cfg.version) || '');
    return ROLES;
  }

  function loadAboutConfig() {
    if (!aboutConfigPromise) {
      aboutConfigPromise = fetch(ABOUT_CONFIG_URL, { cache: 'no-cache', credentials: 'same-origin' })
        .then(function (res) {
          if (!res.ok) throw new Error('HTTP ' + res.status);
          return res.json();
        })
        .then(applyConfig)
        .catch(function (err) {
          aboutConfigPromise = null;
          throw err;
        });
    }
    return aboutConfigPromise;
  }

  var mask = null;
  var video = null;
  var videoFrame = null;
  var previousFocus = null;
  var currentRole = null;
  var openSeq = 0;

  function esc(s) {
    return String(s == null ? '' : s).replace(/[&<>"']/g, function (c) {
      return { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c];
    });
  }

  function defaultRole() {
    var p = location.pathname || '';
    var b = document.body ? document.body.classList : null;
    if (p === '/student' || (b && b.contains('student-page'))) return 'student';
    if (p === '/schools' || (b && b.contains('schools-page'))) return 'school-admin';
    if (p === '/admin') return 'platform-admin';
    if (p === '/teacher' || (b && b.contains('teacher-page'))) return 'teacher';
    return 'teacher';
  }

  function ensureModal() {
    if (mask) return mask;
    mask = document.createElement('div');
    mask.className = 'about-mask';
    mask.id = 'aboutMask';
    mask.setAttribute('aria-hidden', 'true');
    mask.innerHTML =
      '<div class="about-box" role="dialog" aria-modal="true" aria-labelledby="aboutDialogTitle" tabindex="-1">' +
        '<div class="about-head">' +
          '<span class="about-title" id="aboutDialogTitle">关于课程中心</span>' +
          '<span class="about-sub">当前账号的角色功能介绍 · 视频、文字与功能亮点</span>' +
          '<button type="button" class="about-close" id="aboutClose">关闭</button>' +
        '</div>' +
        '<div class="about-body" id="aboutBody">' +
          '<div class="about-video-col">' +
            '<div class="about-video-frame" id="aboutVideoFrame">' +
              '<video id="aboutVideo" controls playsinline preload="metadata"></video>' +
              '<div class="about-video-fallback"><b id="aboutFallbackName">角色介绍</b><span>视频暂时无法播放，请直接查看右侧文字说明。</span></div>' +
            '</div>' +
            '<div class="about-video-cap" id="aboutVideoCap">角色介绍视频</div>' +
          '</div>' +
          '<div class="about-text-col" id="aboutTextPanel" role="tabpanel">' +
            '<div class="about-role-head">' +
              '<span class="about-glyph" id="aboutGlyph" aria-hidden="true"></span>' +
              '<div><h3 id="aboutRoleName"></h3><p id="aboutTagline"></p></div>' +
            '</div>' +
            '<p class="about-summary" id="aboutSummary"></p>' +
            '<div class="about-highlights" id="aboutHighlights"></div>' +
            '<h4 class="about-feature-title" id="aboutFeatureTitle">这个角色能做什么</h4>' +
            '<ul class="about-features" id="aboutFeatures"></ul>' +
            '<p class="about-entry" id="aboutEntry"></p>' +
          '</div>' +
        '</div>' +
      '</div>';
    document.body.appendChild(mask);
    video = mask.querySelector('#aboutVideo');
    videoFrame = mask.querySelector('#aboutVideoFrame');

    mask.querySelector('#aboutClose').addEventListener('click', close);
    mask.addEventListener('mousedown', function (e) { if (e.target === mask) close(); });

    video.addEventListener('loadeddata', function () {
      if (currentRole && video.dataset.roleKey === currentRole.key) videoFrame.classList.remove('no-video');
    });
    video.addEventListener('error', function () {
      if (currentRole && video.dataset.roleKey === currentRole.key) videoFrame.classList.add('no-video');
    });
    return mask;
  }

  function authHeaders() {
    var token = '';
    try { token = localStorage.getItem('cs_token') || localStorage.getItem('cs_student_token') || ''; } catch (_) {}
    return token ? { Authorization: 'Bearer ' + token } : {};
  }

  function apiGet(url) {
    return fetch(url, { credentials: 'same-origin', headers: authHeaders() })
      .then(function (res) { if (!res.ok) return null; return res.json(); })
      .catch(function () { return null; });
  }

  async function resolveRole() {
    var me = await apiGet('/api/auth/me');
    if (!me || !me.role) return null;
    var role = String(me.role).toUpperCase();
    if (role === 'STUDENT') return 'student';
    if (role === 'ADMIN') return 'platform-admin';
    if (role === 'INTERN') return 'intern';
    if (role === 'TEACHER') {
      var mine = await apiGet('/api/schools/my-school-admin-schools');
      if (mine && Array.isArray(mine.schools) && mine.schools.length > 0) return 'school-admin';
      return 'teacher';
    }
    return null;
  }

  function renderGuest() {
    ensureModal();
    currentRole = null;
    var body = mask.querySelector('#aboutBody');
    if (body) body.classList.add('single');
    mask.querySelector('#aboutGlyph').textContent = '?';
    mask.querySelector('#aboutRoleName').textContent = '未登录或会话已失效';
    mask.querySelector('#aboutTagline').textContent = '无法确认当前账号角色';
    mask.querySelector('#aboutSummary').textContent = '登录后可查看您当前角色的功能介绍与演示视频。';
    mask.querySelector('#aboutHighlights').innerHTML = '';
    mask.querySelector('#aboutFeatureTitle').style.display = 'none';
    mask.querySelector('#aboutFeatures').innerHTML = '';
    mask.querySelector('#aboutEntry').textContent = '请先登录平台后重试。';
    try { if (video) video.pause(); } catch (_) {}
  }

  function renderConfigError(err) {
    ensureModal();
    currentRole = null;
    var body = mask.querySelector('#aboutBody');
    if (body) body.classList.add('single');
    mask.querySelector('#aboutGlyph').textContent = '!';
    mask.querySelector('#aboutRoleName').textContent = '角色介绍加载失败';
    mask.querySelector('#aboutTagline').textContent = '版本化配置暂时不可用';
    mask.querySelector('#aboutSummary').textContent = '未能加载 /static/about/about-config.json，请刷新页面或稍后重试。';
    mask.querySelector('#aboutHighlights').innerHTML = '';
    mask.querySelector('#aboutFeatureTitle').style.display = 'none';
    mask.querySelector('#aboutFeatures').innerHTML = '';
    mask.querySelector('#aboutEntry').textContent = '错误：' + ((err && err.message) || err || '未知错误');
    try { if (video) video.pause(); } catch (_) {}
  }

  function render(roleKey) {
    ensureModal();
    var role = ROLE_MAP[roleKey];
    if (!role) { renderGuest(); return; }
    currentRole = role;
    var body = mask.querySelector('#aboutBody');
    if (body) body.classList.remove('single');
    mask.querySelector('#aboutGlyph').textContent = role.glyph;
    mask.querySelector('#aboutRoleName').textContent = role.name;
    mask.querySelector('#aboutTagline').textContent = role.tagline;
    mask.querySelector('#aboutSummary').textContent = role.summary;
    var highlights = mask.querySelector('#aboutHighlights');
    highlights.innerHTML = (role.highlights || []).map(function (item) {
      return '<div class="about-highlight"><b>' + esc(item.title) + '</b><span>' + esc(item.desc) + '</span></div>';
    }).join('');
    mask.querySelector('#aboutFallbackName').textContent = role.name + ' · 角色介绍';
    mask.querySelector('#aboutFeatureTitle').style.display = '';
    var list = mask.querySelector('#aboutFeatures');
    list.innerHTML = role.features.map(function (f) { return '<li>' + esc(f) + '</li>'; }).join('');
    mask.querySelector('#aboutEntry').textContent = role.entry;
    mask.querySelector('#aboutVideoCap').textContent = role.name + '视频介绍 · 约 12 秒';

    try { video.pause(); } catch (_) {}
    videoFrame.classList.remove('no-video');
    video.dataset.roleKey = role.key;
    video.poster = role.poster;
    video.src = role.video;
    try { video.load(); } catch (_) {}
  }

  async function open() {
    ensureModal();
    var seq = ++openSeq;
    var roleKey = await resolveRole();
    var cfgErr = null;
    if (roleKey) {
      try { await loadAboutConfig(); } catch (err) { cfgErr = err; }
    }
    if (seq !== openSeq) return;
    if (!mask.classList.contains('show')) {
      previousFocus = document.activeElement;
      document.body.style.overflow = 'hidden';
      mask.classList.add('show');
      mask.setAttribute('aria-hidden', 'false');
    }
    if (!roleKey) { renderGuest(); return; }
    if (cfgErr) { renderConfigError(cfgErr); return; }
    mask.dataset.contentVersion = aboutConfigVersion;
    render(roleKey);
  }

  function close() {
    if (!mask || !mask.classList.contains('show')) return;
    try { if (video) video.pause(); } catch (_) {}
    mask.classList.remove('show');
    mask.setAttribute('aria-hidden', 'true');
    document.body.style.overflow = '';
    if (previousFocus && typeof previousFocus.focus === 'function') {
      try { previousFocus.focus(); } catch (_) {}
    }
  }

  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && mask && mask.classList.contains('show')) {
      e.stopPropagation();
      close();
    }
  });

  function init() {
    var triggers = document.querySelectorAll('#btnAbout, #studentAbout, #schoolAbout, #platformAbout, [data-about-trigger]');
    triggers.forEach(function (btn) {
      if (btn.dataset.aboutBound === '1') return;
      btn.dataset.aboutBound = '1';
      btn.addEventListener('click', function () { open(); });
    });
    loadAboutConfig().catch(function () { /* 点击关于时再重试并展示错误 */ });
  }

  window.CSAbout = {
    open: open,
    close: close,
    loadConfig: loadAboutConfig,
    get roles() { return ROLES; },
    get configVersion() { return aboutConfigVersion; },
    get configLoaded() { return aboutConfigVersion !== ''; }
  };

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', init);
  else init();
})();