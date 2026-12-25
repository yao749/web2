(function () {
  const $ = (id) => document.getElementById(id);
  let courses = [];
  let cur = null;
  let me = null;
  // 编程入口属于课程；仅服务端确认信息技术资格 + programming 能力后显示。
  let canUseProgramming = false;
  let scheduleData = null;
  let schedulePreviewUrl = '';
  let schedulePreviewKey = '';
  let schedSaveBusy = false;
  let schedDraft = [];
  let schedDirty = false;
  let schedEditIndex = -1;
  let schedEditNew = false;
  let schedSelectedColor = '';
  let schedOcrBusy = false;
  let schedWorker = null;

  // 课程教学班：当前课程已挂班级 + 教师名下所有班级
  let courseClasses = [];
  let teacherClasses = [];
  let liveClassId = '';

  // 证书库
  let certificates = [];
  let certCategories = [];
  let certFilterCat = '';
  let certPendingFile = null;
  let certThumbUrls = {};
  let certViewCert = null;
  let certViewUrl = '';
  let certThumbObserver = null;

  // 建议反馈
  let mySuggestions = [];
  let mySuggestPending = 0;
  let adminSuggestions = [];
  let adminSuggestPending = 0;

  // ---------------- 课程详情标签页 ----------------
  const TABS = ['overview', 'lessons', 'materials', 'classes', 'plan', 'board', 'growth', 'exams', 'discussion', 'settings'];
  let curTab = 'overview';

  /// 每门课记住上次停留的分区，换一门课不会被上一门课的页签带跑
  function savedTabFor(courseId) {
    const name = localStorage.getItem('teacher_tab_' + courseId);
    return TABS.indexOf(name) >= 0 ? name : 'overview';
  }

  function switchTab(name) {
    if (TABS.indexOf(name) < 0) name = 'overview';
    curTab = name;
    if (cur && cur.id) localStorage.setItem('teacher_tab_' + cur.id, name);
    $('tabBar').querySelectorAll('button').forEach(function (b) {
      const on = b.dataset.tab === name;
      b.classList.toggle('on', on);
      b.setAttribute('aria-selected', on ? 'true' : 'false');
      if (on && $('tabBar').scrollWidth > $('tabBar').clientWidth) {
        b.scrollIntoView({ block: 'nearest', inline: 'center' });
      }
    });
    document.querySelectorAll('#editPanel .tabpane').forEach(function (pane) {
      pane.classList.toggle('hidden', pane.dataset.pane !== name);
    });
    if (name === 'overview') renderOverview();
    if (name === 'classes') loadCourseClasses();
    if (name === 'board') loadBoard();
    if (name === 'growth') loadGrowth();
    if (name === 'exams') loadExams();
    if (name === 'discussion') loadDiscussion();
    if (name === 'settings') loadTransferPanel();
  }

  $('tabBar').querySelectorAll('button').forEach(function (b) {
    b.onclick = function () { switchTab(b.dataset.tab); };
  });

  /// 标签上的数字徽标：0 就隐藏，避免一排“0”噪音
  function setBadge(id, n, warn) {
    const el = $(id);
    if (!el) return;
    el.textContent = n > 0 ? String(n) : '';
    el.classList.toggle('hidden', !(n > 0));
    if (warn != null) el.classList.toggle('warn', !!warn);
  }

  /// 课程头部：标题/科目/副标题/资料数，右上是隐藏开关
  function renderCourseHeader() {
    if (!cur) return;
    const plans = (cur.files || []).filter(f => f.category === 'plan').length;
    const mats = (cur.files || []).filter(f => f.category === 'material').length;
    const cls = courseClasses.length;
    $('curTitle').innerHTML = (cur.subject ? '<em class="subjtag">' + CS.esc(cur.subject) + '</em>' : '') +
      CS.esc(cur.title);
    $('curMeta').textContent = (cur.subtitle || '未填副标题') + ' · 资料 ' + mats + ' · 教案 ' + plans +
      (cls ? ' · 班级 ' + cls : '') +
      (cur.visible === false ? ' · 已对学生隐藏' : '');
    $('curCount').textContent = '资料 ' + mats + ' · 教案 ' + plans + (cls ? ' · 班级 ' + cls : '');
    renderCourseProgrammingEntry();
  }

  /// 课件里的题目数：列表接口不带统计字段，前端按 editor_json 自己数一遍
  /// （兼容 v1 的 blocks 与 v2 的 pages 两种结构）
  function deckQCount(m) {
    if (!m || !m.editor_json) return 0;
    let doc;
    try { doc = JSON.parse(m.editor_json); } catch (e) { return 0; }
    if (!doc || typeof doc !== 'object') return 0;
    const pages = Array.isArray(doc.pages) && doc.pages.length
      ? doc.pages
      : [{ blocks: doc.blocks || [] }];
    const isQ = t => t === 'single' || t === 'multi' || t === 'fill' || t === 'qa';
    return pages.reduce(function (sum, p) {
      return sum + (Array.isArray(p && p.blocks) ? p.blocks.filter(b => b && isQ(b.type)).length : 0);
    }, 0);
  }

  /// 概览页：4 个统计卡 + 最近课时，让老师一进来就知道这门课的状态
  function renderOverview() {
    if (!cur) return;
    const files = (cur.files || []).filter(f => f.category === 'material');
    const plans = (cur.files || []).filter(f => f.category === 'plan');
    const decks = (materials || []).filter(m => m.kind === 'page' && m.editor_json);
    const pages = (materials || []).filter(m => m.kind === 'page' && !m.editor_json);
    const qCount = decks.reduce(function (n, m) { return n + deckQCount(m); }, 0);
    const missing = boardData && boardData.missing ? boardData.missing.length : 0;
    $('ovGrid').innerHTML =
      '<div class="ovcard"><b>' + (lessons || []).length + '</b><span>章节</span></div>' +
      '<div class="ovcard"><b>' + (materials || []).length + '</b><span>课件条目</span></div>' +
      '<div class="ovcard"><b>' + files.length + '</b><span>资料文件</span></div>' +
      '<div class="ovcard' + (missing ? ' warn' : '') + '"><b>' + (missing || '—') + '</b><span>看板未提交</span></div>';
    $('ovNote').textContent = '课堂课件 ' + decks.length + ' 份（含题目约 ' + qCount + ' 道） · 页面课件 ' +
      pages.length + ' 份 · 教案 ' + plans.length + ' 份';
    $('ovLessons').innerHTML = (lessons || []).slice(0, 6).map(function (l) {
      const cnt = matsOfLesson(l.id).length;
      return '<div class="lessonchip" data-ov="' + CS.esc(l.id) + '"><span class="lc-t">' +
        CS.esc(l.title) + '</span><span class="cnt">' + cnt + '</span></div>';
    }).join('') || '<div class="empty">还没有章节，去「章节」里新增</div>';
    $('ovLessons').querySelectorAll('[data-ov]').forEach(function (b) {
      b.onclick = function () {
        curLessonId = b.dataset.ov;
        renderLessons(); renderMaterials(); renderCourseBar();
        switchTab('lessons');
      };
    });
  }

  $('btnQuickDeck').onclick = function () { switchTab('lessons'); $('btnNewDeck').click(); };
  $('btnQuickPage').onclick = function () { switchTab('lessons'); $('btnNewPage').click(); };
  $('btnQuickUpload').onclick = function () { switchTab('materials'); $('drop').click(); };
  $('btnQuickBoard').onclick = function () { switchTab('board'); };
  $('btnQuickDisc').onclick = function () { switchTab('discussion'); };
  $('btnQuickProgramming').onclick = openCourseProgramming;
  $('courseProgrammingNav').onclick = openCourseProgramming;

  function showAuth() {
    // 统一登录入口；登录成功后由服务端返回的真实角色决定目标端。
    const next = encodeURIComponent(location.pathname + location.search);
    location.replace('/login?next=' + next);
  }
  // ================= 教师端个性化设计 =================
  const THEME_DEFAULTS = { fit: 'cover', dim: 18, accent_color: '#2f6b4f', button_color: '#2f6b4f', button_text_color: '#ffffff', key_scale: 24, font_scale: 100, card_radius: 12, sidebar_width: 296 };
  const THEME_PRESETS = [
    { name: '森林绿', accent: '#2f6b4f', button: '#2f6b4f', text: '#ffffff' },
    { name: '科技蓝', accent: '#2458a6', button: '#2458a6', text: '#ffffff' },
    { name: '活力橙', accent: '#c55a11', button: '#c55a11', text: '#ffffff' },
    { name: '优雅紫', accent: '#6d4aa2', button: '#6d4aa2', text: '#ffffff' },
    { name: '玫瑰红', accent: '#b83b5e', button: '#b83b5e', text: '#ffffff' },
    { name: '深空灰', accent: '#374151', button: '#374151', text: '#ffffff' },
    { name: '清新青', accent: '#087f8c', button: '#087f8c', text: '#ffffff' },
    { name: '金色', accent: '#9a6700', button: '#9a6700', text: '#ffffff' }
  ];
  let themeData = null;
  let themeLoaded = false;
  let themeBackgroundUrl = '';
  let themeKeyUrl = '';
  let themeDraftFile = null;
  let themeDraftUrl = '';
  let themeKeyDraftFile = null;
  let themeKeyDraftUrl = '';
  let themeSaving = false;

  function revokeBlobUrl(url) { if (url && url.indexOf('blob:') === 0) URL.revokeObjectURL(url); }
  function clampThemeNumber(value, min, max, fallback) {
    const n = Number(value); return Number.isFinite(n) ? Math.max(min, Math.min(max, n)) : fallback;
  }
  function safeCssColor(value, fallback) { return /^#[0-9a-f]{6}$/i.test(String(value || '')) ? value : fallback; }
  function themeRgbGroup(key) { return document.querySelector('.theme-rgb-group[data-color-key="' + key + '"]'); }
  function hexToRgb(hex) {
    const value = safeCssColor(hex, '#000000').slice(1);
    return { r: parseInt(value.slice(0, 2), 16), g: parseInt(value.slice(2, 4), 16), b: parseInt(value.slice(4, 6), 16) };
  }
  function rgbToHex(rgb) {
    return '#' + [rgb.r, rgb.g, rgb.b].map(function (n) {
      return Math.max(0, Math.min(255, Math.round(Number(n) || 0))).toString(16).padStart(2, '0');
    }).join('');
  }
  function readThemeRgb(key, fallback) {
    const group = themeRgbGroup(key);
    if (!group) return fallback;
    const rgb = {};
    ['r', 'g', 'b'].forEach(function (channel) {
      const input = group.querySelector('[data-rgb-channel="' + channel + '"]');
      rgb[channel] = clampThemeNumber(input ? input.value : 0, 0, 255, 0);
    });
    return rgbToHex(rgb);
  }
  function fillThemeRgb(key, hex) {
    const group = themeRgbGroup(key);
    if (!group) return;
    const rgb = hexToRgb(hex);
    const css = 'rgb(' + rgb.r + ', ' + rgb.g + ', ' + rgb.b + ')';
    ['r', 'g', 'b'].forEach(function (channel) {
      const input = group.querySelector('[data-rgb-channel="' + channel + '"]');
      if (input) input.value = rgb[channel];
      const output = input && input.parentNode.querySelector('output');
      if (output) output.textContent = rgb[channel];
    });
    const value = group.querySelector('.theme-rgb-value');
    if (value) value.textContent = css;
    const swatch = group.querySelector('.theme-rgb-swatch');
    if (swatch) swatch.style.background = css;
  }

  function renderThemePresets() {
    const box = $('themePresets');
    if (!box || box.childElementCount) return;
    THEME_PRESETS.forEach(function (preset) {
      const button = document.createElement('button');
      button.type = 'button'; button.className = 'theme-preset';
      button.dataset.accent = preset.accent; button.dataset.button = preset.button; button.dataset.text = preset.text;
      button.title = preset.name; button.setAttribute('aria-label', preset.name);
      button.style.background = preset.accent;
      button.innerHTML = '<span></span><b>' + CS.esc(preset.name) + '</b>';
      box.appendChild(button);
    });
  }

  function currentThemeDraft() {
    return {
      fit: $('themeFit').value === 'contain' ? 'contain' : 'cover',
      dim: clampThemeNumber($('themeDim').value, 0, 80, 18),
      accent_color: readThemeRgb('accent_color', THEME_DEFAULTS.accent_color),
      button_color: readThemeRgb('button_color', THEME_DEFAULTS.button_color),
      button_text_color: readThemeRgb('button_text_color', THEME_DEFAULTS.button_text_color),
      key_scale: clampThemeNumber($('themeKeyScale').value, 8, 80, 24),
      font_scale: clampThemeNumber($('themeFontScale').value, 80, 140, 100),
      card_radius: clampThemeNumber($('themeCardRadius').value, 0, 28, 12),
      sidebar_width: clampThemeNumber($('themeSidebarWidth').value, 240, 360, 296)
    };
  }

  function paintThemePreview(draft, backgroundUrl, keyUrl) {
    const p = $('themePreview');
    if (!p) return;
    if (backgroundUrl) p.style.setProperty('--theme-preview-image', 'url("' + backgroundUrl + '")');
    else p.style.removeProperty('--theme-preview-image');
    p.style.setProperty('--theme-preview-size', draft.fit === 'contain' ? 'contain' : 'cover');
    p.style.setProperty('--theme-preview-dim', String(draft.dim / 100));
    p.style.setProperty('--theme-preview-key-height', draft.key_scale + '%');
    p.style.setProperty('--preview-accent', draft.accent_color);
    p.style.setProperty('--preview-button', draft.button_color);
    p.style.setProperty('--preview-button-text', draft.button_text_color);
    p.style.setProperty('--preview-font-scale', String(draft.font_scale / 100));
    p.style.setProperty('--preview-card-radius', draft.card_radius + 'px');
    p.style.setProperty('--preview-sidebar-width', draft.sidebar_width + 'px');
    p.classList.toggle('has-key-image', !!keyUrl);
    const keyPreview = $('themeKeyPreview');
    if (keyPreview) {
      if (keyUrl) {
        keyPreview.classList.add('has-image');
        keyPreview.style.setProperty('--key-preview-image', 'url("' + keyUrl + '")');
        keyPreview.style.setProperty('--key-preview-height', draft.key_scale + '%');
      } else {
        keyPreview.classList.remove('has-image');
        keyPreview.style.removeProperty('--key-preview-image');
        keyPreview.style.removeProperty('--key-preview-height');
      }
    }
    const msg = $('themePreviewMsg');
    if (msg) { msg.style.display = backgroundUrl ? 'none' : ''; msg.textContent = '默认界面 · 可上传背景图片'; }
  }

  function applyPersonalization(theme, backgroundUrl, keyUrl) {
    const hasCustomTheme = !!(theme && (theme.has_background || theme.accent_color || theme.button_color || theme.has_key_image || theme.font_scale != null || theme.card_radius != null || theme.sidebar_width != null));
    document.body.classList.toggle('theme-custom', hasCustomTheme);
    document.body.classList.toggle('theme-custom-keys', !!(theme && theme.has_key_image));
    if (!theme) {
      ['--theme-bg-image', '--theme-bg-size', '--theme-dim', '--theme-accent', '--theme-button', '--theme-button-text', '--theme-key-image', '--theme-key-scale', '--theme-font-scale', '--theme-card-radius', '--theme-sidebar-width'].forEach(function (key) { document.body.style.removeProperty(key); });
      return;
    }
    const accent = safeCssColor(theme.accent_color, THEME_DEFAULTS.accent_color);
    const button = safeCssColor(theme.button_color, THEME_DEFAULTS.button_color);
    const text = safeCssColor(theme.button_text_color, THEME_DEFAULTS.button_text_color);
    document.body.style.setProperty('--theme-accent', accent);
    document.body.style.setProperty('--theme-button', button);
    document.body.style.setProperty('--theme-button-text', text);
    document.body.style.setProperty('--theme-key-scale', clampThemeNumber(theme.key_scale, 8, 80, 24) + '%');
    document.body.style.setProperty('--theme-font-scale', String(clampThemeNumber(theme.font_scale, 80, 140, 100) / 100));
    document.body.style.setProperty('--theme-card-radius', clampThemeNumber(theme.card_radius, 0, 28, 12) + 'px');
    document.body.style.setProperty('--theme-sidebar-width', clampThemeNumber(theme.sidebar_width, 240, 360, 296) + 'px');
    if (theme.has_background && backgroundUrl) {
      document.body.style.setProperty('--theme-bg-image', 'url("' + backgroundUrl + '")');
      document.body.style.setProperty('--theme-bg-size', theme.fit === 'contain' ? 'contain' : 'cover');
      document.body.style.setProperty('--theme-dim', String(clampThemeNumber(theme.dim, 0, 80, 18) / 100));
    } else {
      document.body.style.removeProperty('--theme-bg-image');
      document.body.style.removeProperty('--theme-bg-size');
      document.body.style.removeProperty('--theme-dim');
    }
    if (theme.has_key_image && keyUrl) document.body.style.setProperty('--theme-key-image', 'url("' + keyUrl + '")');
    else document.body.style.removeProperty('--theme-key-image');
  }

  async function fetchThemeImage(kind) {
    const url = kind === 'key' ? '/api/teacher/theme/key/raw' : '/api/teacher/theme/raw';
    const res = await fetch(url, { headers: CS.headers(), cache: 'no-store' });
    if (!res.ok) {
      const body = await res.json().catch(function () { return {}; });
      throw new Error(body.error || ('HTTP ' + res.status));
    }
    return URL.createObjectURL(await res.blob());
  }

  async function loadTeacherTheme() {
    try {
      const data = await CS.api('/api/teacher/theme');
      themeData = data.theme || null;
      themeLoaded = true;
      if (!themeData) { applyPersonalization(null, '', ''); return; }
      const images = await Promise.all([
        themeData.has_background ? fetchThemeImage('background') : Promise.resolve(''),
        themeData.has_key_image ? fetchThemeImage('key') : Promise.resolve('')
      ]);
      if (themeBackgroundUrl) revokeBlobUrl(themeBackgroundUrl);
      if (themeKeyUrl) revokeBlobUrl(themeKeyUrl);
      themeBackgroundUrl = images[0]; themeKeyUrl = images[1];
      applyPersonalization(themeData, themeBackgroundUrl, themeKeyUrl);
    } catch (e) {
      themeLoaded = true;
      console.warn('读取教师个性化设计失败：', e.message);
    }
  }

  function fillThemeForm(theme) {
    const t = theme || THEME_DEFAULTS;
    $('themeFit').value = t.fit === 'contain' ? 'contain' : 'cover';
    $('themeDim').value = clampThemeNumber(t.dim, 0, 80, 18);
    fillThemeRgb('accent_color', safeCssColor(t.accent_color, THEME_DEFAULTS.accent_color));
    fillThemeRgb('button_color', safeCssColor(t.button_color, THEME_DEFAULTS.button_color));
    fillThemeRgb('button_text_color', safeCssColor(t.button_text_color, THEME_DEFAULTS.button_text_color));
    $('themeKeyScale').value = clampThemeNumber(t.key_scale, 8, 80, 24);
    $('themeFontScale').value = clampThemeNumber(t.font_scale, 80, 140, 100);
    $('themeCardRadius').value = clampThemeNumber(t.card_radius, 0, 28, 12);
    $('themeSidebarWidth').value = clampThemeNumber(t.sidebar_width, 240, 360, 296);
  }

  function renderThemePanel() {
    const draft = currentThemeDraft();
    $('themeDimVal').textContent = draft.dim + '%';
    $('themeKeyScaleVal').textContent = draft.key_scale + '%';
    $('themeFontScaleVal').textContent = draft.font_scale + '%';
    $('themeCardRadiusVal').textContent = draft.card_radius + 'px';
    $('themeSidebarWidthVal').textContent = draft.sidebar_width + 'px';
    $('themeFileName').textContent = themeDraftFile ? themeDraftFile.name + '（待上传）' : (themeData && themeData.has_background ? '当前：' + (themeData.original_name || '已设置背景') : '未选择图片');
    $('themeReset').disabled = !themeData && !themeDraftFile && !themeKeyDraftFile;
    document.querySelectorAll('.theme-preset').forEach(function (button) {
      button.classList.toggle('on', button.dataset.accent.toLowerCase() === draft.accent_color.toLowerCase() && button.dataset.button.toLowerCase() === draft.button_color.toLowerCase());
    });
    paintThemePreview(draft, themeDraftUrl || themeBackgroundUrl, themeKeyDraftUrl || themeKeyUrl);
  }

  function clearThemeDrafts() {
    if (themeDraftUrl) revokeBlobUrl(themeDraftUrl);
    if (themeKeyDraftUrl) revokeBlobUrl(themeKeyDraftUrl);
    themeDraftFile = null; themeDraftUrl = ''; themeKeyDraftFile = null; themeKeyDraftUrl = '';
    $('themeFile').value = ''; $('themeKeyFile').value = '';
  }

  function openThemePanel() {
    if (!me) return;
    clearThemeDrafts();
    fillThemeForm(themeData);
    renderThemePresets();
    $('themeModal').classList.add('show');
    renderThemePanel();
    if (!themeLoaded || (themeData && ((themeData.has_background && !themeBackgroundUrl) || (themeData.has_key_image && !themeKeyUrl)))) {
      loadTeacherTheme().then(function () { if ($('themeModal').classList.contains('show')) { fillThemeForm(themeData); renderThemePanel(); } });
    }
  }

  function closeThemePanel() { $('themeModal').classList.remove('show'); clearThemeDrafts(); fillThemeForm(themeData); renderThemePanel(); }

  function pickThemeImage(kind) { $(kind === 'key' ? 'themeKeyFile' : 'themeFile').click(); }

  function onThemeFileChange(kind) {
    const input = $(kind === 'key' ? 'themeKeyFile' : 'themeFile');
    const file = input.files && input.files[0];
    if (!file) return;
    if (!/\.(png|jpe?g|webp|gif|bmp)$/i.test(file.name)) { CS.toast('图片只支持 png/jpg/jpeg/webp/gif/bmp'); input.value = ''; return; }
    const max = kind === 'key' ? 2 : 12;
    if (file.size > max * 1024 * 1024) { CS.toast((kind === 'key' ? '按键图片' : '背景图') + '不能超过 ' + max + 'MB'); input.value = ''; return; }
    if (kind === 'key') {
      if (themeKeyDraftUrl) revokeBlobUrl(themeKeyDraftUrl);
      themeKeyDraftFile = file; themeKeyDraftUrl = URL.createObjectURL(file);
    } else {
      if (themeDraftUrl) revokeBlobUrl(themeDraftUrl);
      themeDraftFile = file; themeDraftUrl = URL.createObjectURL(file);
    }
    renderThemePanel();
  }

  async function refreshThemeImages() {
    const images = await Promise.all([
      themeData && themeData.has_background ? fetchThemeImage('background') : Promise.resolve(''),
      themeData && themeData.has_key_image ? fetchThemeImage('key') : Promise.resolve('')
    ]);
    if (themeBackgroundUrl) revokeBlobUrl(themeBackgroundUrl);
    if (themeKeyUrl) revokeBlobUrl(themeKeyUrl);
    themeBackgroundUrl = images[0]; themeKeyUrl = images[1];
  }

  async function savePersonalization() {
    if (themeSaving) return;
    themeSaving = true;
    const btn = $('themeApply'); const oldText = btn.textContent;
    btn.disabled = true; btn.textContent = '保存中…';
    try {
      const draft = currentThemeDraft();
      if (themeDraftFile) {
        const fd = new FormData();
        fd.append('file', themeDraftFile, themeDraftFile.name); fd.append('fit', draft.fit); fd.append('dim', String(draft.dim));
        const data = await CS.api('/api/teacher/theme/upload', { method: 'POST', body: fd }); themeData = data.theme || themeData;
      }
      if (themeKeyDraftFile) {
        const fd = new FormData(); fd.append('file', themeKeyDraftFile, themeKeyDraftFile.name);
        const data = await CS.api('/api/teacher/theme/key-image', { method: 'POST', body: fd }); themeData = data.theme || themeData;
      }
      const data = await CS.api('/api/teacher/theme/settings', {
        method: 'PUT', headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ fit: draft.fit, dim: draft.dim, accent_color: draft.accent_color, button_color: draft.button_color, button_text_color: draft.button_text_color, key_scale: draft.key_scale, font_scale: draft.font_scale, card_radius: draft.card_radius, sidebar_width: draft.sidebar_width })
      });
      themeData = data.theme || themeData; themeLoaded = true;
      await refreshThemeImages();
      applyPersonalization(themeData, themeBackgroundUrl, themeKeyUrl);
      clearThemeDrafts(); fillThemeForm(themeData); renderThemePanel();
      CS.toast('个性化设计已保存并应用');
    } catch (e) { CS.toast('保存个性化设计失败：' + e.message); }
    finally { themeSaving = false; btn.disabled = false; btn.textContent = oldText; }
  }

  async function removeThemeImage(kind) {
    try {
      const data = await CS.api('/api/teacher/theme/' + (kind === 'key' ? 'key-image' : 'background'), { method: 'DELETE' });
      themeData = data.theme || themeData;
      if (kind === 'key') { themeKeyDraftFile = null; themeKeyDraftUrl = ''; $('themeKeyFile').value = ''; }
      else { themeDraftFile = null; themeDraftUrl = ''; $('themeFile').value = ''; }
      await refreshThemeImages(); applyPersonalization(themeData, themeBackgroundUrl, themeKeyUrl); renderThemePanel();
      CS.toast(kind === 'key' ? '已清除按键图片' : '已清除背景图片');
    } catch (e) { CS.toast('清除失败：' + e.message); }
  }

  async function resetPersonalization() {
    if (!themeData && !themeDraftFile && !themeKeyDraftFile) { CS.toast('当前已经是默认设计'); return; }
    const btn = $('themeReset'); btn.disabled = true;
    try {
      await CS.del('/api/teacher/theme');
      themeData = null; themeLoaded = true;
      if (themeBackgroundUrl) revokeBlobUrl(themeBackgroundUrl); if (themeKeyUrl) revokeBlobUrl(themeKeyUrl);
      themeBackgroundUrl = ''; themeKeyUrl = ''; clearThemeDrafts();
      applyPersonalization(null, '', ''); fillThemeForm(null); renderThemePanel(); CS.toast('已恢复默认设计');
    } catch (e) { CS.toast('恢复默认失败：' + e.message); }
    finally { btn.disabled = !themeData && !themeDraftFile && !themeKeyDraftFile; }
  }

  function setPwdMsg(msg) {
    $('pwdMsg').textContent = msg || '';
  }

  function openPwdModal() {
    $('pwdOld').value = '';
    $('pwdNew').value = '';
    $('pwdConfirm').value = '';
    setPwdMsg('');
    $('pwdModal').classList.add('show');
    setTimeout(function () { $('pwdOld').focus(); }, 50);
  }

  function closePwdModal() {
    $('pwdModal').classList.remove('show');
    setPwdMsg('');
  }

  async function submitPwdChange(e) {
    if (e) e.preventDefault();
    const oldPwd = $('pwdOld').value;
    const newPwd = $('pwdNew').value;
    const confirmPwd = $('pwdConfirm').value;
    if (!oldPwd) { setPwdMsg('请输入原密码'); $('pwdOld').focus(); return; }
    if (newPwd.length < 6 || newPwd.length > 64) {
      setPwdMsg('新密码需为 6~64 位'); $('pwdNew').focus(); return;
    }
    if (newPwd === oldPwd) {
      setPwdMsg('新密码不能与原密码相同'); $('pwdNew').focus(); return;
    }
    if (newPwd !== confirmPwd) {
      setPwdMsg('两次输入的新密码不一致'); $('pwdConfirm').focus(); return;
    }
    const btn = $('pwdSave');
    const oldText = btn.textContent;
    btn.disabled = true;
    btn.textContent = '修改中…';
    setPwdMsg('');
    try {
      await CS.post('/api/auth/change-password', {
        old_password: oldPwd,
        new_password: newPwd
      });
      closePwdModal();
      CS.toast('密码已修改，请重新登录');
      setTimeout(function () { if ($('btnLogout')) $('btnLogout').click(); }, 900);
    } catch (err) {
      setPwdMsg('修改失败：' + err.message);
      btn.disabled = false;
      btn.textContent = oldText;
    }
  }

  if ($('pwdClose')) $('pwdClose').onclick = closePwdModal;
  if ($('pwdCancel')) $('pwdCancel').onclick = closePwdModal;
  if ($('pwdForm')) $('pwdForm').onsubmit = submitPwdChange;
  if ($('pwdModal')) $('pwdModal').onclick = function (e) { if (e.target === $('pwdModal')) closePwdModal(); };

  if ($('themeClose')) $('themeClose').onclick = closeThemePanel;
  if ($('themePick')) $('themePick').onclick = function () { pickThemeImage('background'); };
  if ($('themeKeyPick')) $('themeKeyPick').onclick = function () { pickThemeImage('key'); };
  if ($('themeFile')) $('themeFile').onchange = function () { onThemeFileChange('background'); };
  if ($('themeKeyFile')) $('themeKeyFile').onchange = function () { onThemeFileChange('key'); };
  if ($('themeFit')) $('themeFit').onchange = renderThemePanel;
  if ($('themeDim')) $('themeDim').oninput = renderThemePanel;
  if ($('themeKeyScale')) $('themeKeyScale').oninput = renderThemePanel;
  if ($('themeFontScale')) $('themeFontScale').oninput = renderThemePanel;
  if ($('themeCardRadius')) $('themeCardRadius').oninput = renderThemePanel;
  if ($('themeSidebarWidth')) $('themeSidebarWidth').oninput = renderThemePanel;
  document.querySelectorAll('.theme-rgb-group').forEach(function (group) {
    group.addEventListener('input', renderThemePanel);
  });
  if ($('themePresets')) $('themePresets').onclick = function (e) {
    const button = e.target.closest('.theme-preset'); if (!button) return;
    fillThemeRgb('accent_color', button.dataset.accent);
    fillThemeRgb('button_color', button.dataset.button);
    fillThemeRgb('button_text_color', button.dataset.text);
    renderThemePanel();
  };
  if ($('themeKeyRemove')) $('themeKeyRemove').onclick = function () { removeThemeImage('key'); };
  if ($('themeRemoveBackground')) $('themeRemoveBackground').onclick = function () { removeThemeImage('background'); };
  if ($('themeApply')) $('themeApply').onclick = savePersonalization;
  if ($('themeReset')) $('themeReset').onclick = resetPersonalization;
  if ($('themeModal')) $('themeModal').onclick = function (e) { if (e.target === $('themeModal')) closeThemePanel(); };

  const ADMIN_PANEL_IDS = ['adminPanel', 'schoolCapabilityPanel', 'internAdminPanel', 'closureAdminPanel', 'stuAdminPanel', 'platformCapabilityPanel', 'ojMappingPanel', 'aiAdminPanel', 'suggestAdminPanel'];
  let adminPanelCurrent = 'adminPanel';

  function showAdminPanel(panelId) {
    if (!me || me.role !== 'ADMIN' || ADMIN_PANEL_IDS.indexOf(panelId) < 0) return;
    adminPanelCurrent = panelId;
    document.body.classList.toggle('admin-mode', true);
    ['homePanel', 'schedulePanel', 'certPanel', 'suggestPanel', 'editPanel', 'newCoursePanel', 'stuImportPanel', 'gradePanel'].forEach(function (id) {
      if ($(id)) $(id).classList.add('hidden');
    });
    ADMIN_PANEL_IDS.forEach(function (id) {
      if ($(id)) $(id).classList.toggle('hidden', id !== panelId);
    });
    $('dash').classList.remove('home-mode');
    document.querySelectorAll('#adminSideNav [data-admin-panel]').forEach(function (button) {
      const active = button.dataset.adminPanel === panelId;
      button.classList.toggle('on', active);
      if (active) button.setAttribute('aria-current', 'page');
      else button.removeAttribute('aria-current');
    });
    if (panelId === 'stuAdminPanel') { loadStudents(); loadStuClasses(); loadAdminRetentions(); }
    if (panelId === 'schoolCapabilityPanel') loadSchoolCapabilityPanel();
    if (panelId === 'internAdminPanel') loadInternRequests();
    if (panelId === 'closureAdminPanel') loadClosureRequests();
    if (panelId === 'suggestAdminPanel') loadAdminSuggestions();
    window.scrollTo({ top: 0, behavior: 'smooth' });
  }

  let schoolCapabilitySeq = 0;
  let schoolCapabilityBusy = false;
  async function loadSchoolCapabilityPanel() {
    const box = $('schoolCapabilityList');
    const schoolId = $('schoolCapabilitySchool').value.trim();
    if (!box) return;
    if (!schoolId) { box.textContent = '请先填写学校编号，再刷新特批名单。'; return; }
    const seq = ++schoolCapabilitySeq;
    box.textContent = '正在加载特批名单…';
    try {
      const data = await CS.api('/api/schools/' + encodeURIComponent(schoolId) + '/capabilities');
      if (seq !== schoolCapabilitySeq || adminPanelCurrent !== 'schoolCapabilityPanel') return;
      const users = Array.isArray(data.user_ids) ? data.user_ids : [];
      const currentAllowed = !!data.can_add_existing_account;
      box.innerHTML = '<div>当前特批人数：' + users.length + ' 人' +
        (currentAllowed ? ' · 当前账号在本校已获特批' : ' · 当前账号在本校未获特批') + '</div>' +
        (users.length ? '<div class="muted">已授权账号：' + users.map(function (id) { return '<code>' + CS.esc(id) + '</code>'; }).join('、') + '</div>' : '<div class="muted">暂无已授权的小管理员。</div>');
    } catch (e) {
      if (seq !== schoolCapabilitySeq || adminPanelCurrent !== 'schoolCapabilityPanel') return;
      box.textContent = '加载失败：' + e.message;
    }
  }
  $('btnSchoolCapabilityRefresh').onclick = loadSchoolCapabilityPanel;
  $('schoolCapabilitySchool').addEventListener('change', loadSchoolCapabilityPanel);
  $('schoolCapabilitySchool').addEventListener('keydown', function (e) {
    if (e.key === 'Enter') { e.preventDefault(); loadSchoolCapabilityPanel(); }
  });
  $('btnSchoolCapabilitySave').onclick = async function () {
    if (schoolCapabilityBusy) return;
    const schoolId = $('schoolCapabilitySchool').value.trim();
    const userId = $('schoolCapabilityUser').value.trim();
    const grant = $('schoolCapabilityAction').value === 'grant';
    const reason = $('schoolCapabilityReason').value.trim();
    if (!schoolId || !userId) { CS.toast('请填写学校编号和小管理员账号'); return; }
    if (reason.length < 5 || reason.length > 500) { CS.toast('特批原因需为 5～500 字'); return; }
    if (!(await CS.confirm({
      title: grant ? '确认授予入校特批' : '确认撤销入校特批',
      body: (grant ? '将允许 ' : '将禁止 ') + userId + ' 在指定学校使用「已有平台账号加入本校」。日常师生导入不受影响。',
      okText: grant ? '确认授予' : '确认撤销',
      danger: !grant
    }))) return;
    const btn = $('btnSchoolCapabilitySave');
    const oldText = btn.textContent;
    schoolCapabilityBusy = true;
    btn.disabled = true;
    btn.textContent = '保存中…';
    const seq = ++schoolCapabilitySeq;
    try {
      await CS.post('/api/admin/schools/' + encodeURIComponent(schoolId) + '/capabilities', {
        user_id: userId,
        capability: 'add_existing_account',
        grant: grant,
        reason: reason
      });
      $('schoolCapabilityReason').value = '';
      CS.toast(grant ? '入校特批已授予' : '入校特批已撤销');
      await loadSchoolCapabilityPanel();
    } catch (e) {
      if (seq === schoolCapabilitySeq) CS.toast('保存失败：' + e.message);
    } finally {
      schoolCapabilityBusy = false;
      btn.disabled = false;
      btn.textContent = oldText;
    }
  };

  function internKindLabel(kind) { return kind === 'CONVERT' ? '申请转正' : '继续实习'; }
  function internDate(value) { return value ? String(value).replace('T', ' ').slice(0, 19) : '—'; }
  async function loadInternRequests() {
    const box = $('internAdminList');
    if (!box) return;
    try {
      const status = $('internStatusFilter').value;
      const data = await CS.api('/api/admin/intern-requests?status=' + encodeURIComponent(status));
      if (!data.requests.length) { box.innerHTML = '<div class="empty">暂无实习申请</div>'; return; }
      box.innerHTML = data.requests.map(function (r) {
        const actions = r.status === 'PENDING'
          ? '<button class="btn small" data-intern-approve="' + r.id + '" data-kind="' + CS.esc(r.kind) + '">批准</button> <button class="btn small gray" data-intern-reject="' + r.id + '">拒绝</button>' : '';
        return '<div class="fileitem"><div><b>' + CS.esc(r.real_name) + '</b> · ' + CS.esc(r.user_id) + ' · ' + CS.esc(internKindLabel(r.kind)) +
          '<p class="muted">学校：' + CS.esc(r.school) + ' · 当前期限：' + CS.esc(internDate(r.current_expires_at)) +
          (r.kind === 'RENEW' ? ' · 申请期限：' + CS.esc(internDate(r.requested_expires_at)) : '') + '</p>' +
          '<p class="muted">说明：' + CS.esc(r.reason) + '</p><p class="muted">申请时间：' + CS.esc(internDate(r.created_at)) +
          ' · 状态：' + CS.esc(r.status) + (r.review_note ? ' · 审批备注：' + CS.esc(r.review_note) : '') + '</p></div><div>' + actions + '</div></div>';
      }).join('');
      box.querySelectorAll('[data-intern-approve]').forEach(function (button) {
        button.onclick = async function () {
          let approvedExpiresAt = null;
          if (button.dataset.kind === 'RENEW') {
            const suggested = (data.requests.find(function (r) { return String(r.id) === button.dataset.internApprove; }) || {}).requested_expires_at || '';
            const value = await CS.prompt({ title: '批准继续实习', label: '确认新的使用期限（UTC，格式 YYYY-MM-DDTHH:MM:SSZ）', value: suggested });
            if (value == null) return;
            approvedExpiresAt = String(value).trim();
            if (!approvedExpiresAt || !Number.isFinite(Date.parse(approvedExpiresAt))) { CS.toast('请填写有效到期时间'); return; }
            approvedExpiresAt = new Date(approvedExpiresAt).toISOString();
          } else if (!(await CS.confirm({ title: '批准转为正式教师', body: '批准后取消实习期限，账号角色变为教师，确认继续？', okText: '批准转正' }))) return;
          try {
            await CS.post('/api/admin/intern-requests/' + button.dataset.internApprove + '/review', { approve: true, approvedExpiresAt: approvedExpiresAt });
            CS.toast('已批准并更新账号'); await loadInternRequests();
          } catch (e) { CS.toast('操作失败：' + e.message); }
        };
      });
      box.querySelectorAll('[data-intern-reject]').forEach(function (button) {
        button.onclick = async function () {
          try { await CS.post('/api/admin/intern-requests/' + button.dataset.internReject + '/review', { approve: false, note: '管理员拒绝' }); CS.toast('已拒绝申请'); await loadInternRequests(); }
          catch (e) { CS.toast('操作失败：' + e.message); }
        };
      });
    } catch (e) { box.innerHTML = '<div class="empty">加载失败：' + CS.esc(e.message) + '</div>'; }
  }
  $('btnInternRefresh').onclick = loadInternRequests;
  $('internStatusFilter').onchange = loadInternRequests;

  async function loadClosureRequests() {
    const box = $('closureAdminList');
    if (!box) return;
    try {
      const status = $('closureStatusFilter').value;
      const data = await CS.api('/api/admin/account-closures?status=' + encodeURIComponent(status));
      if (!data.requests.length) { box.innerHTML = '<div class="empty">暂无注销申请</div>'; return; }
      box.innerHTML = data.requests.map(function (r) {
        const actions = r.status === 'PENDING'
          ? '<button class="btn small" data-closure-approve="' + r.id + '">批准并清理</button> <button class="btn small gray" data-closure-reject="' + r.id + '">拒绝</button>' : '';
        return '<div class="fileitem"><div><b>' + CS.esc(r.real_name) + '</b> · ' + CS.esc(r.user_id) +
          '<p class="muted">原因：' + CS.esc(r.reason) + '</p><p class="muted">申请时间：' + CS.esc(r.created_at || '') +
          ' · 状态：' + CS.esc(r.status) + '</p></div><div>' + actions + '</div></div>';
      }).join('');
      box.querySelectorAll('[data-closure-approve]').forEach(function (button) {
        button.onclick = async function () {
          if (!(await CS.confirm({ title: '批准注销并删除资料', body: '此操作不可恢复，确认继续？', okText: '批准并清理', danger: true }))) return;
          try { await CS.post('/api/admin/account-closures/' + button.dataset.closureApprove + '/review', { approve: true }); CS.toast('账号已注销，私有资料已清理'); await loadClosureRequests(); }
          catch (e) { CS.toast('操作失败：' + e.message); }
        };
      });
      box.querySelectorAll('[data-closure-reject]').forEach(function (button) {
        button.onclick = async function () {
          try { await CS.post('/api/admin/account-closures/' + button.dataset.closureReject + '/review', { approve: false, note: '管理员拒绝' }); CS.toast('已拒绝申请'); await loadClosureRequests(); }
          catch (e) { CS.toast('操作失败：' + e.message); }
        };
      });
    } catch (e) { box.innerHTML = '<div class="empty">加载失败：' + CS.esc(e.message) + '</div>'; }
  }
  $('btnClosureRefresh').onclick = loadClosureRequests;
  $('btnClosureRetryFiles').onclick = async function () {
    try {
      const data = await CS.post('/api/admin/account-closures/retry-files', {});
      CS.toast('本次成功删除 ' + data.deleted + ' 个遗留文件');
    } catch (e) { CS.toast('重试失败：' + e.message); }
  };
  $('closureStatusFilter').onchange = loadClosureRequests;
  $('btnClosurePreview').onclick = async function () {
    const id = $('directClosureId').value.trim();
    if (!id) { CS.toast('请填写教师工号'); return; }
    try {
      const data = await CS.api('/api/admin/accounts/' + encodeURIComponent(id) + '/closure-preview');
      const s = data.summary;
      $('directClosureSummary').innerHTML = '将删除：' + s.courses + ' 门课程、' + s.course_files + ' 个课件文件、' + s.exams + ' 场考试、' + s.programming_problems + ' 道编程题、' + s.certificates + ' 张证书、' + s.schedules + ' 份课表、' + s.suggestions + ' 条建议；吊销 ' + s.active_sessions + ' 个在线会话。已转让课程与学校共享名册保留。';
    } catch (e) { $('directClosureSummary').textContent = '查询失败：' + e.message; }
  };
  $('btnDirectClosure').onclick = async function () {
    const id = $('directClosureId').value.trim();
    const reason = $('directClosureReason').value.trim();
    if (!id || reason.length < 5) { CS.toast('请填写工号和至少 5 个字的注销原因'); return; }
    if (!(await CS.confirm({ title: '不可恢复的账号注销', body: '确认注销 ' + id + ' 并删除其私有资料？', okText: '确认注销', danger: true }))) return;
    try { await CS.post('/api/admin/accounts/' + encodeURIComponent(id) + '/close', { reason: reason }); CS.toast('账号已注销，私有资料已清理'); $('directClosureSummary').textContent = ''; await loadClosureRequests(); }
    catch (e) { CS.toast('注销失败：' + e.message); }
  };

  document.querySelectorAll('#adminSideNav [data-admin-panel]').forEach(function (button) {
    button.onclick = function () { showAdminPanel(button.dataset.adminPanel); };
  });

  function showDash() {
    $('authBox').classList.add('hidden');
    $('dash').classList.remove('hidden');
    $('btnProfile').classList.remove('hidden');
    $('btnLogout').classList.remove('hidden');
    const isAdmin = !!(me && me.role === 'ADMIN');
    const previewRole = $('themePreviewRole');
    if (previewRole) previewRole.textContent = isAdmin ? '管理员工作台' : '教师工作台';
    $('btnSchoolApply').classList.remove('hidden');
    $('btnSchoolApply').textContent = isAdmin ? '学校管理' : '学校管理 / 学科申请';
    $('brandTitle').textContent = isAdmin ? '课程中心 · 管理员端' : '课程中心 · 教师端';
    document.title = isAdmin ? '课程中心 · 管理员端' : '课程中心 · 教师端';
    $('sideWho').textContent = me
      ? ((me.real_name || me.user_id) + (me.role === 'ADMIN' ? ' · 管理员' : (me.role === 'INTERN' ? ' · 实习生' : '')) + (me.access_expires_at ? ' · 至 ' + String(me.access_expires_at).slice(0, 10) : ''))
      : '未登录';

    $('teacherSideTools').classList.toggle('hidden', isAdmin);
    $('teacherSideNav').classList.toggle('hidden', isAdmin);
    $('adminSideNav').classList.toggle('hidden', !isAdmin);
    $('btnSideNew').classList.toggle('hidden', isAdmin);
    $('btnHomeNew').classList.toggle('hidden', isAdmin);
    $('adminPanel').classList.add('hidden');
    $('stuImportPanel').classList.toggle('hidden', isAdmin);
    $('schoolAdminCard').classList.toggle('hidden', isAdmin);
    $('stuAdminPanel').classList.add('hidden');
    $('platformCapabilityPanel').classList.add('hidden');
    // 平台侧栏不再提供编程入口；能力结果只控制当前课程内的编程按钮。
    canUseProgramming = false;
    renderCourseProgrammingEntry();
    if (!isAdmin && me) {
      const currentId = me.user_id;
      CS.api('/api/auth/my-platform-capabilities').then(data => {
        if (!me || me.user_id !== currentId) return;
        canUseProgramming = Array.isArray(data.capabilities)
          && data.capabilities.some(g => g.capability_key === 'programming')
          && Array.isArray(data.subjects) && data.subjects.some(s => s.subject === '信息技术');
        renderCourseProgrammingEntry();
      }).catch(() => {
        if (!me || me.user_id !== currentId) return;
        canUseProgramming = false;
        renderCourseProgrammingEntry();
      });
    }
    $('ojMappingPanel').classList.add('hidden');
    if (isAdmin) {
      loadOjMappings();
      refreshAdminSuggestionBadge();
    } else {
      renderAdminSuggestionBadge(0);
    }
    $('aiAdminPanel').classList.add('hidden');
    if (!isAdmin) {
      CS.api('/api/ai/my-school').then(function (scope) {
        return CS.api('/api/schools/' + encodeURIComponent(scope.school_id) + '/ai-config');
      })
        .then(function () {
          $('schoolAdminCard').classList.remove('hidden');
          $('schoolAdminKicker').textContent = '学校管理 · 小管理员';
          $('schoolAdminSub').textContent = '审批本校教师、导入与管理本校师生、处理建议和课程转让，配置本校 AI；小管理员任命与平台级授权由大管理员负责。';
        })
        .catch(function () { $('schoolAdminCard').classList.add('hidden'); });
    }
    document.querySelector('.sbtitle').textContent = isAdmin ? '管理员工作台' : '教师工作台';
    if (isAdmin) {
      loadAdminImportSchools();
      loadPending(); loadStuPending(); loadStudents(); loadStuClasses(); loadTfAdmin(); loadAiConfig(); loadAdminRetentions();
      adminPanelCurrent = 'schoolCapabilityPanel';
      showAdminPanel(adminPanelCurrent);
    } else {
      loadStuImports();
      loadTeaClasses();
      loadTeaClassOptions();
      loadTeacherRetentionSchools();
      loadTeacherRetention();
      loadAll();
    }
    loadTeacherTheme();
    if (!isAdmin) loadTeacherAiOverview(false);
  }

  let capabilityScope = '';
  let capabilityRequest = 0;
  async function loadTeacherCapabilities() {
    const id = $('capabilityTeacherId').value.trim();
    const seq = ++capabilityRequest;
    capabilityScope = '';
    $('capabilityGrantControls').classList.add('hidden');
    if (!id) return;
    try {
      const [data, catalog] = await Promise.all([
        CS.api('/api/admin/teachers/' + encodeURIComponent(id) + '/platform-capabilities'),
        CS.api('/api/admin/platform-capabilities')
      ]);
      if (seq !== capabilityRequest || id !== $('capabilityTeacherId').value.trim()) return;
      capabilityScope = id;
      const mapped = await CS.api('/api/admin/teachers/' + encodeURIComponent(id) + '/oj-identity');
      if (seq !== capabilityRequest || id !== $('capabilityTeacherId').value.trim()) return;
      $('capabilityTeacherState').replaceChildren();
      const overview = document.createElement('div');
      overview.textContent = '教师 ' + id + ' · OJ账号：' + (mapped.oj_user_id || '未绑定');
      $('capabilityTeacherState').append(overview);
      const subjectRows = document.createElement('div');
      subjectRows.style.cssText = 'display:flex;gap:8px;flex-wrap:wrap;margin-top:6px';
      for (const q of data.subjects) {
        const row = document.createElement('span');
        row.className = 'tag';
        row.textContent = q.subject;
        const revoke = document.createElement('button');
        revoke.className = 'btn small gray'; revoke.type = 'button'; revoke.textContent = '撤销';
        revoke.onclick = async () => {
          if (!await CS.confirm('确认撤销教师 ' + id + ' 的学科资格「' + q.subject + '」？')) return;
          if (id !== capabilityScope || id !== $('capabilityTeacherId').value.trim()) return;
          try { await CS.post('/api/admin/teachers/' + encodeURIComponent(id) + '/subject-qualifications', {subject:q.subject, qualified:false}); await loadTeacherCapabilities(); }
          catch(e) { CS.toast(e.message); }
        };
        row.append(' ', revoke); subjectRows.append(row);
      }
      if (!data.subjects.length) subjectRows.textContent = '尚无学科资格';
      const capabilitySummary = document.createElement('div');
      capabilitySummary.className = 'muted';
      capabilitySummary.style.marginTop = '6px';
      capabilitySummary.textContent = '已授权能力：' + data.capabilities.map(g => g.capability_key).join('、');
      $('capabilityTeacherState').append(subjectRows, capabilitySummary);
      $('capabilityOjUserId').value = mapped.oj_user_id || '';
      $('capabilityCatalog').replaceChildren();
      for (const cap of catalog.capabilities) {
        const granted = data.capabilities.some(g => g.capability_key === cap.key);
        const button = document.createElement('button');
        button.className = 'btn small gray';
        button.textContent = cap.title + (granted ? ' · 撤销' : ' · 授予');
        button.onclick = async () => {
          if (!await CS.confirm('确认对教师 ' + id + (granted ? ' 撤销 ' : ' 授予 ') + cap.title + '？')) return;
          if (capabilityScope !== id || id !== $('capabilityTeacherId').value.trim()) return;
          button.disabled = true;
          try {
            await CS.api('/api/admin/teachers/' + encodeURIComponent(id) + '/platform-capabilities/' + encodeURIComponent(cap.key), {method:'PUT', headers:{'Content-Type':'application/json'}, body:JSON.stringify({granted:!granted})});
            await loadTeacherCapabilities();
          } catch(e) { CS.toast(e.message); } finally { button.disabled = false; }
        };
        $('capabilityCatalog').append(button);
      }
      $('capabilityGrantControls').classList.remove('hidden');
    } catch(e) { if (seq === capabilityRequest) $('capabilityTeacherState').textContent = e.message; }
  }
  $('btnCapabilityLoad').onclick = loadTeacherCapabilities;
  $('btnCapabilityInspect').onclick = loadTeacherCapabilities;
  $('capabilityTeacherId').oninput = () => { capabilityScope = ''; ++capabilityRequest; $('capabilityGrantControls').classList.add('hidden'); };
  async function saveOjIdentity(ojUserId) {
    const id = capabilityScope;
    if (!id) return;
    if (!await CS.confirm(ojUserId ? '确认把课程平台教师 ' + id + ' 显式绑定到 OJ 账号 ' + ojUserId + '？请先人工核实身份。' : '确认解除教师 ' + id + ' 的 OJ 身份映射？')) return;
    if (id !== capabilityScope || id !== $('capabilityTeacherId').value.trim()) return;
    try {
      await CS.api('/api/admin/teachers/' + encodeURIComponent(id) + '/oj-identity', {method:'PUT', headers:{'Content-Type':'application/json'}, body:JSON.stringify({oj_user_id:ojUserId || null})});
      await loadTeacherCapabilities();
    } catch(e) { CS.toast(e.message); }
  }
  $('btnOjIdentitySave').onclick = () => saveOjIdentity($('capabilityOjUserId').value.trim());
  $('btnOjIdentityClear').onclick = () => saveOjIdentity('');
  $('btnSubjectGrant').onclick = async () => {
    const id = capabilityScope;
    const subject = $('capabilitySubject').value.trim();
    if (!id || !subject) return;
    if (!await CS.confirm('确认授予教师 ' + id + ' 的学科资格：' + subject + '？')) return;
    if (id !== capabilityScope || id !== $('capabilityTeacherId').value.trim()) return;
    try {
      await CS.post('/api/admin/teachers/' + encodeURIComponent(id) + '/subject-qualifications', {subject, qualified:true});
      $('capabilitySubject').value = '';
      await loadTeacherCapabilities();
    } catch(e) { CS.toast(e.message); }
  };

  // ---- AI 解题分析接口配置（管理员）----
  function aiForm() {
    return {
      enabled: $('aiEnabled').checked,
      base_url: $('aiBaseUrl').value.trim(),
      api_key: $('aiKey').value,
      model: $('aiModel').value.trim(),
      system_prompt: $('aiPrompt').value
    };
  }
  function paintAiState(enabled) {
    const on = !!enabled;
    const tag = $('aiStateTag');
    const state = $('aiEnabledState');
    const input = $('aiEnabled');
    tag.textContent = on ? '已启用' : '未启用';
    tag.style.background = on ? '#e7f4ec' : '#f0f1f3';
    tag.style.color = on ? '#1f7a4d' : '#8a9099';
    if (state) state.textContent = on ? '已开启' : '已关闭';
    if (input) input.setAttribute('aria-checked', String(on));
  }
  $('aiEnabled').onchange = function () { paintAiState(this.checked); };
  async function loadAiConfig() {
    try {
      const d = await CS.api('/api/admin/ai-config');
      $('aiBaseUrl').value = d.base_url || '';
      $('aiModel').value = d.model || '';
      $('aiPrompt').value = d.system_prompt || '';
      $('aiEnabled').checked = !!d.enabled;
      $('aiKey').value = '';
      $('aiKeyHint').textContent = d.has_key ? ('已存 ' + d.api_key_masked) : '（尚未设置）';
      paintAiState(d.enabled);
    } catch (e) { /* 面板隐藏时忽略 */ }
  }
  async function saveAi(test) {
    const msg = $('aiMsg');
    const body = aiForm();
    if (!body.base_url || !body.model) { msg.textContent = '请先填写接口地址与模型名称'; msg.style.color = '#c0392b'; return; }
    msg.textContent = test ? '正在测试连接…' : '正在保存…'; msg.style.color = '#8a9099';
    try {
      const d = await CS.api('/api/admin/ai-config', {
        method: 'PUT', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body)
      });
      $('aiKey').value = '';
      $('aiKeyHint').textContent = d.has_key ? ('已存 ' + d.api_key_masked) : '（尚未设置）';
      paintAiState(d.enabled);
      if (test) {
        await CS.post('/api/admin/ai-config/test', body);
        msg.textContent = '连接成功，接口可用'; msg.style.color = '#1f7a4d';
      } else {
        msg.textContent = '已保存'; msg.style.color = '#1f7a4d';
      }
    } catch (e) {
      msg.textContent = '失败：' + e.message; msg.style.color = '#c0392b';
    }
  }
  $('btnAiSave').onclick = function () { saveAi(false); };
  $('btnAiTest').onclick = function () { saveAi(true); };

  function setTeacherNav(page) {
    document.querySelectorAll('#teacherSideNav [data-teacher-page]').forEach(function (button) {
      const active = button.dataset.teacherPage === page;
      button.classList.toggle('on', active);
      if (active) button.setAttribute('aria-current', 'page');
      else button.removeAttribute('aria-current');
    });
  }
  function hideTeacherWorkspacePanels() {
    ['homePanel', 'schedulePanel', 'certPanel', 'suggestPanel', 'editPanel', 'newCoursePanel', 'adminPanel', 'stuAdminPanel', 'gradePanel'].forEach(function (id) {
      const box = $(id);
      if (box) box.classList.add('hidden');
    });
    renderCourseProgrammingEntry();
  }
  function showClassesPanel() {
    if (!me || me.role === 'ADMIN') return;
    const show = function () {
      hideTeacherWorkspacePanels();
      $('stuImportPanel').classList.remove('hidden');
      $('dash').classList.add('home-mode');
      setTeacherNav('classes');
      loadTeaClasses();
      window.scrollTo({ top: 0, behavior: 'smooth' });
    };
    if (deckDirty || pageDirty) {
      CS.confirm({
        title: '查看我的班级？',
        body: '当前有未保存的课件编辑，离开后会放弃这些改动。',
        okText: '放弃并查看',
        danger: true
      }).then(function (ok) { if (ok) show(); });
      return;
    }
    show();
  }
  // ===== 成绩管理：台账导入 / 水平比较（班内·全校名次·班级平均分全校排名）/ 垂直比较（进退步） =====
  let gradeClasses = [];
  let gradeExams = [];
  let gradeClassId = '';
  let gradeExamKey = '';
  let gradeAnalysis = null;
  let gradeTrend = null;
  let gradeReqSeq = 0;
  let gradeFilterText = '';

  function grdRate(rate) {
    if (rate == null || rate === '' || isNaN(Number(rate))) return '—';
    return (Number(rate) * 100).toFixed(1) + '%';
  }
  function grdScore(v) {
    if (v == null || v === '' || isNaN(Number(v))) return '—';
    return String(Math.round(Number(v) * 100) / 100);
  }
  function grdDeltaText(delta) {
    if (delta == null || isNaN(Number(delta))) return '—';
    const pts = Number(delta) * 100;
    return (pts > 0 ? '+' : '') + pts.toFixed(1) + ' 个百分点';
  }
  function grdProgBadge(progress, delta) {
    if (progress === 'up') return '<span class="grdprog grdprog-up">↑ ' + (delta == null ? '进步' : ('进步 ' + grdDeltaText(delta))) + '</span>';
    if (progress === 'down') return '<span class="grdprog grdprog-down">↓ ' + (delta == null ? '退步' : ('退步 ' + grdDeltaText(delta))) + '</span>';
    if (progress === 'flat') return '<span class="grdprog grdprog-flat">持平</span>';
    return '<span class="grdprog grdprog-first">首次</span>';
  }
  function grdRelationLabel(c) {
    const map = { head_teacher: '班主任', owner: '班级负责人', teacher: '任课', school_admin: '小管理员', admin: '管理员' };
    return (c.relations || []).map(function (r) { return map[r] || r; }).join(' / ');
  }
  function grdEsc(v) { return CS.esc(v == null ? '' : String(v)); }
  function grdExamKey(e) { return [e.exam_name || '', e.subject || '', e.exam_date || ''].join('|'); }

  function showGradesPanel() {
    if (!me || me.role === 'ADMIN') return;
    const show = function () {
      hideTeacherWorkspacePanels();
      $('stuImportPanel').classList.add('hidden');
      $('schedulePanel').classList.add('hidden');
      $('certPanel').classList.add('hidden');
      $('suggestPanel').classList.add('hidden');
      $('gradePanel').classList.remove('hidden');
      $('dash').classList.add('home-mode');
      setTeacherNav('grades');
      loadGradePanel();
      window.scrollTo({ top: 0, behavior: 'smooth' });
    };
    if (deckDirty || pageDirty) {
      CS.confirm({
        title: '查看成绩管理？',
        body: '当前有未保存的课件编辑，离开后会放弃这些改动。',
        okText: '放弃并查看',
        danger: true
      }).then(function (ok) { if (ok) show(); });
      return;
    }
    show();
  }

  function grdPrefillSubject() {
    const subj = $('grdImpSubject');
    if (!subj || subj.value.trim()) return;
    const c = gradeClasses.find(function (x) { return x.id === gradeClassId; });
    if (c && Array.isArray(c.subjects) && c.subjects.length) subj.value = c.subjects[0];
  }

  async function loadGradePanel(forceClass) {
    const sel = $('grdClassSelect');
    const fail = function (text) {
      $('grdExamCount').textContent = '0 场';
      $('grdExamList').innerHTML = '<div class="grdempty">' + grdEsc(text) + '</div>';
      $('grdAnalysisTitle').textContent = '成绩分析';
      $('grdSourceTag').classList.add('hidden');
      $('grdAnalysisBody').innerHTML = '<div class="grdempty">暂无可分析班级。</div>';
    };
    try {
      const d = await CS.api('/api/teacher/grades/classes');
      gradeClasses = Array.isArray(d.classes) ? d.classes : [];
    } catch (e) {
      gradeClasses = [];
      sel.innerHTML = '<option value="">加载失败</option>';
      fail('成绩班级加载失败：' + e.message);
      CS.toast('成绩班级加载失败：' + e.message);
      return;
    }
    if (!gradeClasses.length) {
      sel.innerHTML = '<option value="">暂无可管理班级</option>';
      fail('当前账号还没有「班主任 / 任课 / 班级负责人」的班级。先到「我的班级」绑定班级，或联系管理员指派班主任。');
      return;
    }
    if (forceClass && gradeClasses.some(function (c) { return c.id === forceClass; })) gradeClassId = forceClass;
    if (!gradeClassId || !gradeClasses.some(function (c) { return c.id === gradeClassId; })) gradeClassId = gradeClasses[0].id;
    sel.innerHTML = gradeClasses.map(function (c) {
      const rel = grdRelationLabel(c);
      return '<option value="' + grdEsc(c.id) + '">' + grdEsc(c.class_name) + ' · ' + (c.student_count || 0) + ' 人' + (rel ? '（' + grdEsc(rel) + '）' : '') + '</option>';
    }).join('');
    sel.value = gradeClassId;
    grdPrefillSubject();
    await loadGradeExams();
  }

  async function loadGradeExams(preferKey) {
    const seq = ++gradeReqSeq;
    gradeExamKey = '';
    gradeAnalysis = null;
    gradeTrend = null;
    $('grdExamList').innerHTML = '<div class="grdempty">正在读取考试批次…</div>';
    $('grdExamCount').textContent = '…';
    $('grdAnalysisTitle').textContent = '成绩分析';
    $('grdSourceTag').classList.add('hidden');
    $('grdAnalysisBody').innerHTML = '<div class="grdempty">先选择一场考试。</div>';
    try {
      const d = await CS.api('/api/teacher/grades/exams?class_id=' + encodeURIComponent(gradeClassId));
      if (seq !== gradeReqSeq) return;
      gradeExams = Array.isArray(d.exams) ? d.exams.slice() : [];
      gradeExams.sort(function (x, y) {
        const dx = x.exam_date || '', dy = y.exam_date || '';
        if (dx !== dy) return dx < dy ? 1 : -1;
        return String(x.exam_name || '').localeCompare(String(y.exam_name || ''));
      });
    } catch (e) {
      if (seq !== gradeReqSeq) return;
      gradeExams = [];
      $('grdExamCount').textContent = '0 场';
      $('grdExamList').innerHTML = '<div class="grdempty">考试批次读取失败：' + grdEsc(e.message) + '</div>';
      return;
    }
    renderGradeExams();
    if (!gradeExams.length) {
      $('grdAnalysisBody').innerHTML = '<div class="grdempty">这个班还没有成绩记录，先在线考试或导入一份线下成绩。</div>';
      return;
    }
    const keep = preferKey && gradeExams.some(function (e) { return grdExamKey(e) === preferKey; });
    await selectGradeExam(keep ? preferKey : grdExamKey(gradeExams[0]));
  }

  function renderGradeExams() {
    const box = $('grdExamList');
    $('grdExamCount').textContent = gradeExams.length + ' 场';
    if (!gradeExams.length) {
      box.innerHTML = '<div class="grdempty">这个班还没有成绩记录。在线考试交卷判分后自动写入；线下成绩在右侧用 Excel 导入。</div>';
      return;
    }
    box.innerHTML = gradeExams.map(function (e) {
      const key = grdExamKey(e);
      const on = key === gradeExamKey;
      const src = e.source === 'online' ? '<span class="grdsrc grdsrc-online">在线</span>' : '<span class="grdsrc grdsrc-offline">线下</span>';
      const sub = [e.exam_date || '未填日期', e.subject || '未填科目', '满分 ' + grdScore(e.full_score), (e.student_count || 0) + ' 人'].join(' · ');
      return '<button type="button" class="grdexam' + (on ? ' on' : '') + '" data-grd-exam="' + grdEsc(key) + '" aria-pressed="' + (on ? 'true' : 'false') + '">' +
        '<span class="grdexam-main"><b>' + grdEsc(e.exam_name) + src + '</b><small>' + grdEsc(sub) + '</small></span>' +
        '<span class="grdexam-rate">' + grdRate(e.avg_score_rate) + '</span></button>';
    }).join('');
  }

  async function selectGradeExam(key) {
    const exam = gradeExams.find(function (e) { return grdExamKey(e) === key; });
    if (!exam) return;
    gradeExamKey = key;
    gradeFilterText = '';
    gradeAnalysis = null;
    gradeTrend = null;
    renderGradeExams();
    $('grdAnalysisTitle').textContent = exam.exam_name + (exam.subject ? ' · ' + exam.subject : '');
    $('grdSourceTag').classList.remove('hidden');
    $('grdSourceTag').textContent = exam.source === 'online' ? '在线考试' : '线下导入';
    $('grdAnalysisBody').innerHTML = '<div class="grdempty">正在读取「' + grdEsc(exam.exam_name) + '」的成绩分析…</div>';
    const seq = ++gradeReqSeq;
    const q = 'class_id=' + encodeURIComponent(gradeClassId) +
      '&exam_name=' + encodeURIComponent(exam.exam_name || '') +
      '&subject=' + encodeURIComponent(exam.subject || '') +
      '&exam_date=' + encodeURIComponent(exam.exam_date || '');
    try {
      const results = await Promise.all([
        CS.api('/api/teacher/grades/analysis?' + q),
        CS.api('/api/teacher/grades/trend?class_id=' + encodeURIComponent(gradeClassId) + '&subject=' + encodeURIComponent(exam.subject || '')).catch(function () { return null; })
      ]);
      if (seq !== gradeReqSeq) return;
      gradeAnalysis = results[0];
      gradeTrend = results[1];
      renderGradeAnalysis();
    } catch (e) {
      if (seq !== gradeReqSeq) return;
      $('grdAnalysisBody').innerHTML = '<div class="grdempty">成绩分析读取失败：' + grdEsc(e.message) + '</div>';
    }
  }

  function renderGradeAnalysis() {
    const box = $('grdAnalysisBody');
    const a = gradeAnalysis;
    if (!a) { box.innerHTML = '<div class="grdempty">先选择班级和一场考试。</div>'; return; }
    const cls = a.class || {};
    const ex = a.exam || {};
    const students = Array.isArray(a.students) ? a.students : [];
    const classes = Array.isArray(a.classes) ? a.classes : [];
    const summary =
      '<div class="grdsummary">' +
        '<div class="grdstat"><span>班级平均得分率</span><b>' + grdRate(cls.avg_score_rate) + '</b></div>' +
        '<div class="grdstat"><span>班级平均分</span><b>' + grdScore(cls.avg_score) + ' / ' + grdScore(ex.full_score) + '</b></div>' +
        '<div class="grdstat"><span>全校班级平均分排名</span><b>' + (cls.rank_in_school ? ('第 ' + cls.rank_in_school + ' / ' + (cls.school_class_total || classes.length || '—') + ' 名') : '—') + '</b></div>' +
        '<div class="grdstat"><span>本班 / 全校参考人数</span><b>' + students.length + ' / ' + ((a.school && a.school.student_total) || '—') + ' 人</b></div>' +
      '</div>';
    const maxRate = classes.reduce(function (m, c) { return Math.max(m, Number(c.avg_score_rate) || 0); }, 0.0001);
    const classBars = classes.length ? '<div class="grdbars">' + classes.map(function (c) {
      const cur = c.class_id === cls.id;
      const w = Math.max(2, Math.min(100, (Number(c.avg_score_rate) || 0) / maxRate * 100));
      return '<div class="grdbar-row">' +
        '<div class="lbl">' + (cur ? '<b>' : '') + '#' + c.rank + ' ' + grdEsc(c.class_name) + (cur ? '（本班）</b>' : '') + '</div>' +
        '<div class="grdbar-track"><div class="grdbar-fill" style="width:' + w.toFixed(1) + '%"></div></div>' +
        '<div class="grdbar-val">' + grdRate(c.avg_score_rate) + ' · ' + (c.student_count || 0) + '人</div></div>';
    }).join('') + '</div>' : '<div class="grdempty">全校暂无其它班级在同一场考试的成绩。</div>';
    box.innerHTML = summary +
      '<h4 class="grdsub">水平比较 · 班级平均分全校排名 <small>同一场考试，全校所有班级按平均得分率排名</small></h4>' + classBars +
      '<h4 class="grdsub">水平比较 · 学生成绩与名次 <small>班内名次 + 全校名次 + 较上次进退步</small></h4>' +
      '<div class="grdfilter"><label for="grdStudentSearch">筛选学生</label>' +
      '<input class="input" id="grdStudentSearch" placeholder="学号或姓名…" autocomplete="off" aria-label="筛选学生">' +
      '<span id="grdStudentCount" class="muted"></span></div>' +
      '<div class="grdtablewrap"><table class="grdtable"><thead><tr>' +
      '<th>学号</th><th>姓名</th><th class="num">分数</th><th class="num">得分率</th><th class="num">班内名次</th><th class="num">全校名次</th><th class="num">上次得分率</th><th>较上次</th>' +
      '</tr></thead><tbody id="grdStudentRows"></tbody></table></div>' +
      '<div id="grdTrendBox"></div>';
    const search = $('grdStudentSearch');
    if (search) {
      search.value = gradeFilterText;
      search.oninput = function () { gradeFilterText = search.value; renderGradeStudents(); };
    }
    renderGradeStudents();
    renderGradeTrend();
  }

  function renderGradeStudents() {
    const tbody = $('grdStudentRows');
    if (!tbody || !gradeAnalysis) return;
    const q = (gradeFilterText || '').trim().toLowerCase();
    const all = Array.isArray(gradeAnalysis.students) ? gradeAnalysis.students : [];
    const list = q ? all.filter(function (s) {
      return String(s.student_key || '').toLowerCase().indexOf(q) >= 0 || String(s.student_name || '').toLowerCase().indexOf(q) >= 0;
    }) : all;
    const cnt = $('grdStudentCount');
    if (cnt) cnt.textContent = q ? ('筛出 ' + list.length + ' / ' + all.length + ' 人') : ('共 ' + all.length + ' 人');
    if (!list.length) {
      tbody.innerHTML = '<tr><td colspan="8"><div class="grdempty">没有匹配的学生</div></td></tr>';
      return;
    }
    tbody.innerHTML = list.map(function (s) {
      const classRank = s.class_rank ? ('第 ' + s.class_rank) : '—';
      const schoolRank = s.school_rank ? ('第 ' + s.school_rank + ' / ' + (s.school_total || '—')) : '—';
      return '<tr>' +
        '<td>' + grdEsc(s.student_key || '') + '</td>' +
        '<td>' + grdEsc(s.student_name || '') + '</td>' +
        '<td class="num">' + grdScore(s.score) + ' / ' + grdScore(s.full_score) + '</td>' +
        '<td class="num">' + grdRate(s.score_rate) + '</td>' +
        '<td class="num">' + classRank + '</td>' +
        '<td class="num">' + schoolRank + '</td>' +
        '<td class="num">' + (s.prev_rate == null ? '—' : grdRate(s.prev_rate)) + '</td>' +
        '<td>' + grdProgBadge(s.progress, s.delta) + '</td></tr>';
    }).join('');
  }

  function renderGradeTrend() {
    const box = $('grdTrendBox');
    if (!box) return;
    const t = gradeTrend;
    if (!t) {
      box.innerHTML = '<h4 class="grdsub">垂直比较 · 进退步趋势</h4><div class="grdempty">趋势数据暂不可用。</div>';
      return;
    }
    const points = Array.isArray(t.points) ? t.points : [];
    const students = Array.isArray(t.students) ? t.students.slice() : [];
    const maxRate = points.reduce(function (m, p) { return Math.max(m, Number(p.avg_score_rate) || 0); }, 0.0001);
    const bars = points.length ? '<div class="grdbars">' + points.map(function (p) {
      const w = Math.max(2, Math.min(100, (Number(p.avg_score_rate) || 0) / maxRate * 100));
      const d = Number(p.delta || 0);
      const deltaCls = p.delta == null ? '' : (d > 0.000001 ? ' up' : (d < -0.000001 ? ' down' : ''));
      const deltaTxt = p.delta == null ? '' : (' · ' + grdDeltaText(p.delta));
      return '<div class="grdbar-row">' +
        '<div class="lbl" title="' + grdEsc(p.exam_name || '') + '">' + grdEsc(p.exam_name || '') + '<small>' + grdEsc(p.exam_date || '') + '</small></div>' +
        '<div class="grdbar-track"><div class="grdbar-fill" style="width:' + w.toFixed(1) + '%"></div></div>' +
        '<div class="grdbar-val' + deltaCls + '">' + grdRate(p.avg_score_rate) + deltaTxt + '</div></div>';
    }).join('') + '</div>' : '<div class="grdempty">暂无跨批次成绩，无法看趋势。</div>';
    const order = { up: 0, flat: 1, first: 2, down: 3 };
    students.sort(function (x, y) {
      const ox = order[x.progress] == null ? 9 : order[x.progress];
      const oy = order[y.progress] == null ? 9 : order[y.progress];
      if (ox !== oy) return ox - oy;
      if (ox === 0 || ox === 3) return (Number(y.recent_delta) || 0) - (Number(x.recent_delta) || 0);
      return 0;
    });
    const shown = students.slice(0, 40);
    const rows = shown.length ? shown.map(function (s) {
      const rates = Array.isArray(s.rates) ? s.rates : [];
      const trail = rates.map(function (r) { return grdRate(r); }).join(' → ');
      return '<tr><td>' + grdEsc(s.student_key || '') + '</td><td>' + grdEsc(s.student_name || '') + '</td>' +
        '<td class="num">' + (rates.length ? grdRate(rates[rates.length - 1]) : '—') + '</td>' +
        '<td class="num">' + grdDeltaText(s.recent_delta) + '</td>' +
        '<td>' + grdProgBadge(s.progress, null) + '</td>' +
        '<td>' + grdEsc(trail || '—') + '</td></tr>';
    }).join('') : '<tr><td colspan="6"><div class="grdempty">暂无学生跨批次数据。</div></td></tr>';
    box.innerHTML = '<h4 class="grdsub">垂直比较 · 班级平均分趋势 <small>同科目跨考试批次，括号内为较上一场变化</small></h4>' + bars +
      '<h4 class="grdsub">垂直比较 · 学生个人进退步 <small>进步在前、退步在后' + (students.length > 40 ? '，仅显示前 40 人 / 共 ' + students.length + ' 人' : '') + '</small></h4>' +
      '<div class="grdtablewrap"><table class="grdtable"><thead><tr>' +
      '<th>学号</th><th>姓名</th><th class="num">最近得分率</th><th class="num">较上次</th><th>趋势</th><th>历次得分率</th>' +
      '</tr></thead><tbody>' + rows + '</tbody></table></div>';
  }

  async function importGrades() {
    const msg = $('grdImpMsg');
    const fileInput = $('grdImpFile');
    const file = fileInput.files && fileInput.files[0];
    const fail = function (text) { msg.className = 'grdmsg err'; msg.textContent = text; };
    const ok = function (text) { msg.className = 'grdmsg ok'; msg.textContent = text; };
    if (!gradeClassId) return fail('请先选择班级');
    if (!file) return fail('请选择成绩 Excel 文件（.xlsx）');
    const fd = new FormData();
    fd.append('class_id', gradeClassId);
    fd.append('exam_name', $('grdImpExam').value.trim());
    fd.append('subject', $('grdImpSubject').value.trim());
    fd.append('exam_date', $('grdImpDate').value.trim());
    fd.append('full_score', $('grdImpFull').value.trim());
    fd.append('file', file, file.name);
    const btn = $('btnGrdImport');
    btn.disabled = true;
    msg.className = 'grdmsg';
    msg.textContent = '正在导入并写入成绩台账…';
    try {
      const res = await CS.api('/api/teacher/grades/import', { method: 'POST', body: fd });
      const errs = Array.isArray(res.errors) ? res.errors : [];
      ok('导入成功：写入 ' + (res.written || 0) + ' 条（' + (res.class_name || '') + ' · ' + (res.exam_name || '') +
        (res.subject ? ' · ' + res.subject : '') + ' · ' + (res.exam_date || '') + '）' +
        (errs.length ? '；跳过 ' + errs.length + ' 行：' + errs.slice(0, 3).join('；') : ''));
      fileInput.value = '';
      const key = [res.exam_name || '', res.subject || '', res.exam_date || ''].join('|');
      await loadGradeExams(key);
    } catch (e) {
      fail('导入失败：' + e.message);
    } finally {
      btn.disabled = false;
    }
  }

  $('grdClassSelect').onchange = function () {
    gradeClassId = $('grdClassSelect').value;
    gradeExams = [];
    grdPrefillSubject();
    loadGradeExams();
  };
  $('btnGrdRefresh').onclick = function () { loadGradePanel(gradeClassId); };
  $('btnGrdImport').onclick = importGrades;
  $('grdExamList').onclick = function (ev) {
    const btn = ev.target && ev.target.closest ? ev.target.closest('[data-grd-exam]') : null;
    if (!btn) return;
    selectGradeExam(btn.getAttribute('data-grd-exam'));
  };

  document.querySelectorAll('#teacherSideNav [data-teacher-page]').forEach(function (button) {
    button.onclick = async function () {
      if (!me || me.role !== 'TEACHER') return;
      const page = button.dataset.teacherPage;
      if (page === 'home') { showHome(); return; }
      if (page === 'schedule') { if (await openSchedulePanel()) setTeacherNav(page); return; }
      if (page === 'cert') { if (await openCertPanel(false)) setTeacherNav(page); return; }
      if (page === 'suggest') { if (await openSuggestPanel(false)) setTeacherNav(page); return; }
      if (page === 'classes') { showClassesPanel(); return; }
      if (page === 'grades') { showGradesPanel(); return; }
    };
  });
  $('btnSideLogout').onclick = function () { $('btnLogout').click(); };
  // 工作台收起：状态存本地，刷新后保持；教员/管理员同一侧栏共用。
  const SIDEBAR_COLLAPSE_KEY = 'cs_sidebar_collapsed';
  function applySidebarCollapsed(collapsed, animate) {
    document.body.classList.toggle('sidebar-collapsed', collapsed);
    const btn = $('btnSideToggle');
    if (!btn) return;
    btn.setAttribute('aria-expanded', collapsed ? 'false' : 'true');
    btn.setAttribute('aria-label', collapsed ? '展开工作台' : '收起工作台');
    btn.title = collapsed ? '展开工作台' : '收起工作台';
    const arrow = btn.firstElementChild;
    if (arrow) arrow.textContent = collapsed ? '›' : '‹';
    else btn.textContent = collapsed ? '›' : '‹';
    if (animate && window.CS && typeof CS.sideSpring === 'function') {
      CS.sideSpring(
        document.querySelector('aside.sidebar'),
        document.querySelector('.workbench > main, main'),
        collapsed,
        arrow || btn
      );
    }
  }
  applySidebarCollapsed(localStorage.getItem(SIDEBAR_COLLAPSE_KEY) === '1', false);
  $('btnSideToggle').onclick = function () {
    const next = !document.body.classList.contains('sidebar-collapsed');
    localStorage.setItem(SIDEBAR_COLLAPSE_KEY, next ? '1' : '0');
    applySidebarCollapsed(next, true);
  };
  $('btnSideNew').onclick = function () { newCourseFlow(); };
  const homeNewBtn = $('btnHomeNew');
  if (homeNewBtn) homeNewBtn.onclick = function () { newCourseFlow(); };
  $('btnToggleNew').onclick = function () {
    const b = $('newCourseBody');
    const hidden = b.classList.toggle('hidden');
    $('btnToggleNew').textContent = hidden ? '展开' : '收起';
    if (!hidden) $('newTitle').focus();
  };

  function openReg() { $('regModal').classList.add('show'); setTimeout(function () { $('regId').focus(); }, 50); }
  function closeReg() { $('regModal').classList.remove('show'); }
  $('linkReg').onclick = openReg;
  $('regClose').onclick = closeReg;
  $('regModal').onclick = function (e) { if (e.target === $('regModal')) closeReg(); };
  document.addEventListener('keydown', function (e) {
    if (e.key !== 'Escape') return;
    if ($('regModal').classList.contains('show')) { closeReg(); return; }
    if ($('pwdModal').classList.contains('show')) { closePwdModal(); return; }
    if ($('themeModal').classList.contains('show')) { closeThemePanel(); return; }
    if ($('profileModal').classList.contains('show')) { closeProfile(); return; }
    if ($('assetModal').classList.contains('show')) { $('assetModal').classList.remove('show'); return; }
    if ($('rosterModal').classList.contains('show')) { $('rosterModal').classList.remove('show'); return; }
    if ($('modal').classList.contains('show')) { closePreview(); }
  });
  $('loginPwd').addEventListener('keydown', function (e) { if (e.key === 'Enter') $('btnLogin').click(); });
  $('regPwd').addEventListener('keydown', function (e) { if (e.key === 'Enter') $('btnRegister').click(); });

  let adminImportSchoolsLoaded = false;
  async function loadAdminImportSchools() {
    if (adminImportSchoolsLoaded) return;
    adminImportSchoolsLoaded = true;
    const selects = [$('tImportSchool'), $('stuImportSchool'), $('stuExportSchool')].filter(Boolean);
    try {
      const data = await CS.api('/api/auth/schools');
      const schools = Array.isArray(data.schools) ? data.schools : [];
      selects.forEach(function (select) {
        schools.forEach(function (school) {
          if (!school || !school.active || !school.school_id || !school.name) return;
          const option = document.createElement('option');
          option.value = String(school.school_id);
          option.textContent = school.name + '（' + school.school_id + '）';
          select.appendChild(option);
        });
      });
      selects.forEach(function (select) {
        if (select === $('stuExportSchool')) select.dispatchEvent(new Event('change'));
      });
      if (!schools.length) CS.toast('暂无启用学校，请先在学校管理中创建并启用');
    } catch (e) {
      adminImportSchoolsLoaded = false;
      CS.toast('加载学校目录失败：' + e.message);
    }
  }

  function adminImportSchool(selectId) {
    const select = $(selectId);
    const schoolId = select ? select.value.trim() : '';
    if (!schoolId) { CS.toast('管理员导入前必须选择学校'); return ''; }
    return schoolId;
  }

  async function loadPending() {
    const box = $('pendingList');
    const hint = $('pendingHint');
    box.innerHTML = '';
    try {
      const d = await CS.api('/api/admin/teachers/pending');
      const list = d.teachers || [];
      if (!list.length) {
        hint.textContent = '暂无待审核的注册申请';
        hint.classList.remove('hidden');
        return;
      }
      hint.classList.add('hidden');
      list.forEach(function (t) {
        const row = document.createElement('div');
        row.className = 'filerow';
        const meta = document.createElement('div');
        meta.className = 'meta';
        const name = document.createElement('div');
        name.className = 'name';
        name.textContent = (t.real_name || t.user_id) + '（' + t.user_id + '）';
        const sub = document.createElement('div');
        sub.className = 'sub';
        sub.textContent = t.school || '未填写学校';
        meta.appendChild(name);
        meta.appendChild(sub);

        const ops = document.createElement('div');
        ops.className = 'ops';
        const ok = document.createElement('button');
        ok.className = 'btn small';
        ok.textContent = '批准';
        ok.onclick = function () { review(t.user_id, true); };
        const no = document.createElement('button');
        no.className = 'btn small gray';
        no.textContent = '拒绝';
        no.onclick = function () { review(t.user_id, false); };
        ops.appendChild(ok);
        ops.appendChild(no);

        row.appendChild(meta);
        row.appendChild(ops);
        box.appendChild(row);
      });
    } catch (e) { CS.toast('加载待审核列表失败：' + e.message); }
  }

  async function review(uid, approve) {
    try {
      await CS.post('/api/admin/teachers/' + encodeURIComponent(uid) + (approve ? '/approve' : '/reject'), {});
      CS.toast((approve ? '已批准 ' : '已拒绝 ') + uid);
      loadPending();
    } catch (e) { CS.toast('操作失败：' + e.message); }
  }

  $('btnRefreshPending').onclick = loadPending;

  // 管理员：Excel 批量导入教师
  $('btnTImp').onclick = async function () {
    const input = $('tImpFile');
    const f = input.files && input.files[0];
    if (!f) { CS.toast('请先选择 .xlsx 文件'); return; }
    const schoolId = adminImportSchool('tImportSchool');
    if (!schoolId) return;
    const fd = new FormData();
    fd.append('file', f);
    fd.append('school_id', schoolId);
    try {
      const res = await fetch('/api/admin/teachers/import', { method: 'POST', headers: CS.headers(), body: fd });
      const d = await res.json().catch(function () { return {}; });
      if (!res.ok) throw new Error(d.error || ('HTTP ' + res.status));
      let html = '新建 ' + d.created.length + ' 人' + (d.created.length ? '：' + CS.esc(d.created.join('、')) : '');
      if (d.skipped.length) html += '<br>已存在跳过 ' + d.skipped.length + ' 人：' + CS.esc(d.skipped.join('、'));
      if (d.errors.length) html += '<br><span style="color:#b91c1c">失败：' + CS.esc(d.errors.join('；')) + '</span>';
      if (d.used_default_password) html += '<br>部分账号用了默认口令 <b>' + CS.esc(d.default_password) + '</b>，请通知教师登录后修改';
      $('tImpResult').innerHTML = html;
      input.value = '';
      CS.toast('导入完成：新建 ' + d.created.length + ' 人');
    } catch (e) { CS.toast('导入失败：' + e.message); }
  };

  // ================= 学生名册 Excel 导入 / 审批 =================
  function stuStatusText(s) {
    return s === 'APPROVED' ? '已批准入库' : (s === 'REJECTED' ? '已拒绝' : '待管理员审批');
  }

  async function loadStuImports() {
    const box = $('stuImportList');
    box.innerHTML = '';
    try {
      const d = await CS.api('/api/teacher/students/imports');
      const list = d.imports || [];
      if (!list.length) {
        box.innerHTML = '<div class="muted">还没有提交过导入。下载模板填好后上传即可。</div>';
        return;
      }
      list.forEach(function (b) {
        const row = document.createElement('div');
        row.className = 'filerow';
        row.innerHTML =
          '<div class="meta"><div class="name">' + CS.esc(b.file_name) + '（' + b.row_count + ' 人）</div>' +
          '<div class="sub">' + CS.fmtTime(b.created_at) + ' · ' + stuStatusText(b.status) +
          (b.review_note ? ' · 备注：' + CS.esc(b.review_note) : '') + '</div></div>';
        box.appendChild(row);
      });
    } catch (e) { CS.toast('加载导入记录失败：' + e.message); }
  }

  async function stuUpload(inputId, url, schoolId) {
    const input = $(inputId);
    const f = input.files && input.files[0];
    if (!f) { CS.toast('请先选择 .xlsx 文件'); return; }
    if (!/\.xlsx$/i.test(f.name)) { CS.toast('只支持 .xlsx 格式'); return; }
    if (url === '/api/admin/students/import') {
      schoolId = adminImportSchool('stuImportSchool');
      if (!schoolId) return;
    }
    const fd = new FormData();
    fd.append('file', f);
    if (schoolId) fd.append('school_id', schoolId);
    try {
      const res = await fetch(url, { method: 'POST', headers: CS.headers(), body: fd });
      const d = await res.json().catch(function () { return {}; });
      if (!res.ok) throw new Error(d.error || ('HTTP ' + res.status));
      CS.toast('已提交：' + d.row_count + ' 人' + (d.status === 'APPROVED' ? '，已直接入库' : '，等待管理员审批'));
      input.value = '';
      loadStuImports();
      if (me && me.role === 'ADMIN') { loadStuPending(); loadStudents(); }
    } catch (e) { CS.toast('上传失败：' + e.message); }
  }

  $('btnStuUpload').onclick = function () { stuUpload('stuFile', '/api/teacher/students/imports'); };
  $('btnStuDirect').onclick = function () { stuUpload('stuAdminFile', '/api/admin/students/import'); };
  $('btnStuRefresh').onclick = function () { loadStuImports(); loadTeaClasses(); };
  $('btnStuAdminRefresh').onclick = function () { loadStuPending(); loadStudents(); };

  async function loadStuPending() {
    const box = $('stuPendingList');
    const hint = $('stuPendingHint');
    box.innerHTML = '';
    try {
      const d = await CS.api('/api/admin/students/imports?status=all');
      const list = d.imports || [];
      hint.classList.toggle('hidden', list.length > 0);
      list.forEach(function (b) {
        const wrap = document.createElement('div');
        wrap.className = 'filerow';
        wrap.style.flexWrap = 'wrap';
        let ops = '';
        if (b.status === 'PENDING') {
          ops = '<div class="ops">' +
            '<button class="btn small" data-ok="' + b.id + '">批准入库</button>' +
            '<button class="btn small gray" data-no="' + b.id + '">拒绝</button></div>';
        }
        wrap.innerHTML =
          '<div class="meta"><div class="name">' + CS.esc(b.teacher_name || b.teacher_id) + ' · ' +
          CS.esc(b.file_name) + '（' + b.row_count + ' 人）</div>' +
          '<div class="sub">' + CS.fmtTime(b.created_at) + ' · ' + stuStatusText(b.status) +
          (b.review_note ? ' · ' + CS.esc(b.review_note) : '') + '</div></div>' + ops;
        const preview = (b.rows_preview || []).slice(0, 200);
        if (preview.length) {
          const det = document.createElement('details');
          det.style.cssText = 'flex-basis:100%;margin-top:6px';
          let html = '<summary class="muted" style="cursor:pointer;font-size:12.5px">预览前 ' + preview.length + ' 行</summary>' +
            '<table style="width:100%;font-size:12.5px;border-collapse:collapse;margin-top:6px">' +
            '<thead><tr><th style="text-align:left;padding:4px 8px">学号</th><th style="text-align:left;padding:4px 8px">姓名</th><th style="text-align:left;padding:4px 8px">入学年份</th><th style="text-align:left;padding:4px 8px">班级</th></tr></thead><tbody>';
          preview.forEach(function (r) {
            html += '<tr><td style="padding:3px 8px">' + CS.esc(r.student_no) + '</td><td style="padding:3px 8px">' +
              CS.esc(r.student_name) + '</td><td style="padding:3px 8px">' + r.enrollment_year + '</td><td style="padding:3px 8px">' +
              CS.esc(r.class_name) + '</td></tr>';
          });
          html += '</tbody></table>';
          det.innerHTML = html;
          wrap.appendChild(det);
        }
        box.appendChild(wrap);
      });
      box.querySelectorAll('[data-ok]').forEach(function (btn) {
        btn.onclick = function () { reviewStu(btn.dataset.ok, true); };
      });
      box.querySelectorAll('[data-no]').forEach(function (btn) {
        btn.onclick = function () { reviewStu(btn.dataset.no, false); };
      });
    } catch (e) { CS.toast('加载导入审批失败：' + e.message); }
  }

  async function reviewStu(id, approve) {
    let note = '';
    if (!approve) {
      note = prompt('拒绝原因（可留空，会展示给提交教师）') || '';
    }
    try {
      await CS.post('/api/admin/students/imports/' + id + (approve ? '/approve' : '/reject'), { note: note });
      CS.toast(approve ? '已批准，学生已入库' : '已拒绝该批次');
      loadStuPending(); loadStudents(); loadStuImports();
    } catch (e) { CS.toast('审批失败：' + e.message); }
  }

  let ojMapState = null;
  let ojMapScope = '';
  let ojScopeRequest = 0;
  let ojUserRequest = 0;
  let ojClassRequest = 0;
  function ojOptions(rows, key, label) {
    return '<option value="">请显式选择</option>' + rows.map(r => '<option value="' + CS.esc(r[key]) + '">' + CS.esc(label(r)) + '</option>').join('');
  }
  function clearOjPreview() { $('ojSyncPreview').classList.add('hidden'); $('ojSyncPreview').replaceChildren(); }
  async function loadOjUsers() {
    const request = ++ojUserRequest;
    const keyword = $('ojUserSearch').value;
    const selected = $('ojUserSelect').value;
    const d = await CS.api('/api/admin/oj-mappings/oj-users?keyword=' + encodeURIComponent(keyword));
    if (request !== ojUserRequest || keyword !== $('ojUserSearch').value) return;
    $('ojUserSelect').innerHTML = ojOptions(d.users || [], 'user_id', r => r.user_id + ' · ' + r.real_name);
    if ((d.users || []).some(r => r.user_id === selected)) $('ojUserSelect').value = selected;
    if (d.has_more) CS.toast('账号超过 200 条，请缩小搜索范围');
  }
  async function loadOjClasses() {
    const request = ++ojClassRequest;
    const keyword = $('ojClassSearch').value;
    const selected = $('ojClassSelect').value;
    const d = await CS.api('/api/admin/oj-mappings/oj-classes?keyword=' + encodeURIComponent(keyword));
    if (request !== ojClassRequest || keyword !== $('ojClassSearch').value) return;
    $('ojClassSelect').innerHTML = ojOptions(d.classes || [], 'class_id', r => '#' + r.class_id + ' · ' + r.class_name + ' · 教师 ' + r.teacher_id);
    if ((d.classes || []).some(r => String(r.class_id) === selected)) $('ojClassSelect').value = selected;
    if (d.has_more) CS.toast('班级超过 200 条，请缩小搜索范围');
  }
  async function loadOjScope() {
    const request = ++ojScopeRequest;
    clearOjPreview();
    ojMapState = null;
    $('ojStudentMappingList').textContent = '正在加载所选班级名册…';
    $('ojMappingAudit').replaceChildren();
    $('ojMappingStats').textContent = '正在加载…';
    $('ojClassMappingList').replaceChildren();
    $('courseStudentSelect').replaceChildren();
    $('ojUserSelect').value = '';
    ojMapScope = $('ojMappingPanel').dataset.courseClassId || '';
    const scope = ojMapScope;
    if (!scope) { $('ojStudentMappingList').textContent = '请选择课程班级'; $('ojMappingStats').textContent = ''; return; }
    const d = await CS.api('/api/admin/oj-mappings?course_class_id=' + encodeURIComponent(scope));
    if (request !== ojScopeRequest || scope !== ($('ojMappingPanel').dataset.courseClassId || '')) return;
    ojMapState = d;
    $('courseStudentSelect').innerHTML = ojOptions(d.students || [], 'id', r => '#' + r.id + ' · ' + r.student_no + ' · ' + r.student_name);
    $('courseStudentSelect').onchange = () => { const student=(d.students||[]).find(r=>String(r.id)===$('courseStudentSelect').value); $('ojUserSelect').value=''; if(student&&student.oj_user_id) CS.toast('该名册记录已关联 OJ 账号 ' + student.oj_user_id); };
    $('ojUserSelect').value = '';
    $('courseStudentSelect').value = '';
    const rosterHtml = (d.students || []).map(r => '<div class="fileitem"><span>#' + CS.esc(r.id) + ' · ' + CS.esc(r.student_no) + ' · ' + CS.esc(r.student_name) + ' → ' + CS.esc(r.oj_user_id || '未映射') + '</span>' + (r.oj_user_id ? ' <button class="btn small gray" data-unmap-student="' + CS.esc(r.id) + '">解除</button>' : '') + '</div>').join('');
    $('ojStudentMappingList').innerHTML = '<p class="muted">课程名册（#ID · 学号 · 姓名 · 映射账号）</p>' + (rosterHtml || '<p class="muted">该班级暂无学生</p>');
    $('ojStudentMappingList').querySelectorAll('[data-unmap-student]').forEach(b => b.onclick = async () => {
      if (!await CS.confirm('解除该学生身份映射？现有 OJ 成员不立即变更，须另行预览同步。')) return;
      try { await CS.del('/api/admin/oj-mappings/students/' + b.dataset.unmapStudent); await loadOjScope(); } catch(e) { CS.toast(e.message); }
    });
    $('ojClassMappingList').innerHTML = '<p>当前课程班级：' + CS.esc(scope || '未选择') + ' → OJ ' + CS.esc(d.oj_class_id == null ? '未绑定' : '#' + d.oj_class_id) + '</p><button class="btn small gray" id="btnUnmapOjClass" type="button">解除班级映射</button> <button class="btn small" id="btnPreviewOjSync" type="button">预览名册同步</button>';
    $('ojMappingAudit').innerHTML = (d.audit || []).map(a => '<div class="fileitem"><span>' + CS.esc(a.created_at) + ' · ' + CS.esc(a.actor_id) + ' · ' + CS.esc(a.action) + '</span><details><summary>查看详情</summary><pre>' + CS.esc(a.details) + '</pre></details></div>').join('') || '<p class="muted">暂无映射审计记录</p>';
    const total = (d.students || []).length, mapped = (d.students || []).filter(s => s.oj_user_id).length;
    $('ojMappingStats').innerHTML = [[total,'名册学生'],[mapped,'已关联账号'],[total-mapped,'待关联账号'],[d.oj_class_id == null ? '未关联' : '#' + d.oj_class_id,'目标 OJ 班级']].map(([value,label]) => '<div class="oj-stat"><strong>' + CS.esc(value) + '</strong><span>' + label + '</span></div>').join('');
    $('btnUnmapOjClass').disabled = d.oj_class_id == null;
    $('btnUnmapOjClass').onclick = async () => {
      if (!scope || !await CS.confirm('解除班级映射？平台原先同步的成员须另行预览同步才能清理，人工成员不会清理。')) return;
      if (scope !== ($('ojMappingPanel').dataset.courseClassId || '')) return CS.toast('当前班级已切换，请重新选择操作');
      try { await CS.del('/api/admin/oj-mappings/classes/' + encodeURIComponent(scope)); if (scope === ($('ojMappingPanel').dataset.courseClassId || '')) await loadOjScope(); } catch(e) { CS.toast(e.message); }
    };
    $('btnPreviewOjSync').onclick = async () => {
      if (!scope) return CS.toast('先选择课程班级');
      try {
        const p = (await CS.api('/api/admin/oj-mappings/classes/' + encodeURIComponent(scope) + '/preview')).preview;
        if (scope !== ($('ojMappingPanel').dataset.courseClassId || '')) return;
        const box = $('ojSyncPreview'); box.classList.remove('hidden');
        box.innerHTML = '<h4>同步预览 · 确认后才会生效</h4><div class="oj-map-stats">' + [[p.add.length,'新增成员'],[p.remove.length,'移除平台成员'],[p.manual_preserved_count || 0,'保留人工成员'],[p.unmapped_students.length,'尚未映射学生']].map(([value,label]) => '<div class="oj-stat"><strong>' + CS.esc(value) + '</strong><span>' + label + '</span></div>').join('') + '</div><p class="muted">考试配置保持不变，准入将使用同步后的班级成员；提交与成绩不受修改。</p><details><summary>展开成员变化与考试范围明细</summary><pre>' + CS.esc(JSON.stringify(p, null, 2)) + '</pre></details><div class="ai-actions"><button class="btn" id="btnConfirmOjSync" type="button">确认应用本次预览</button></div>';
        $('btnConfirmOjSync').onclick = async function () {
          if (!await CS.confirm({title:'确认名册同步',body:'新增 ' + p.add.length + ' 人；移除 ' + p.remove.length + ' 条平台同步成员关系；人工成员保留 ' + (p.manual_preserved_count || 0) + ' 条。此操作可能改变相关考试准入，但不会修改提交、成绩或考试配置。',okText:'应用同步'})) return;
          if (scope !== ($('ojMappingPanel').dataset.courseClassId || '')) { clearOjPreview(); return CS.toast('当前班级已切换，请重新预览后确认'); }
          this.disabled = true;
          try { await CS.post('/api/admin/oj-mappings/classes/' + encodeURIComponent(scope) + '/sync', {fingerprint:p.fingerprint}); CS.toast('同步已完成'); if (scope === ($('ojMappingPanel').dataset.courseClassId || '')) await loadOjScope(); }
          catch(e) { clearOjPreview(); CS.toast(e.message + '；请重新预览'); }
          finally { this.disabled = false; }
        };
      } catch(e) { CS.toast(e.message); }
    };
  }
  async function loadOjMappings() {
    try {
      const d = await CS.api('/api/admin/oj-mappings/course-classes');
      const old = $('ojMappingPanel').dataset.courseClassId || '';
      const validClasses = d.classes || [];
      $('ojCourseClassSelect').innerHTML = ojOptions(validClasses, 'id', r => r.id + ' · ' + r.class_name + ' · ' + r.enrollment_year + ' · ' + r.status + (r.valid ? '' : '（已过期，同步仅清理平台成员）'));
      if (validClasses.some(r => r.id === old)) $('ojCourseClassSelect').value = old;
      if (!$('ojCourseClassSelect').value && validClasses.length) $('ojCourseClassSelect').value = validClasses[0].id;
      $('ojMappingPanel').dataset.courseClassId = $('ojCourseClassSelect').value;
      await Promise.all([loadOjUsers(), loadOjClasses()]);
      if ($('ojCourseClassSelect').value) await loadOjScope();
      else { ojMapState = null; clearOjPreview(); $('courseStudentSelect').replaceChildren(); $('ojStudentMappingList').textContent = '暂无课程班级，请先导入课程名册'; $('ojClassMappingList').textContent = ''; $('ojMappingAudit').replaceChildren(); $('ojMappingStats').textContent = '暂无班级关联数据'; }
    } catch(e) { $('ojClassMappingList').textContent = e.message; }
  }
  $('btnOjMappingRefresh').onclick = loadOjMappings;
  $('ojCourseClassSelect').onchange = function () { $('ojMappingPanel').dataset.courseClassId = this.value; loadOjScope().catch(e => CS.toast(e.message)); };
  let ojSearchTimer;
  $('ojUserSearch').oninput = function () { clearTimeout(ojSearchTimer); ojSearchTimer = setTimeout(() => loadOjUsers().catch(e => CS.toast(e.message)), 300); };
  $('ojClassSearch').onchange = () => loadOjClasses().catch(e => CS.toast(e.message));
  $('btnSaveOjStudentMap').onclick = async function () {
    const scope = $('ojMappingPanel').dataset.courseClassId || '';
    const student = $('courseStudentSelect').value, user = $('ojUserSelect').value;
    if (!ojMapState || !scope || !(ojMapState.students || []).some(s => String(s.id) === student)) return CS.toast('请等待当前班级名册加载完成');
    if (!student || !user) return CS.toast('请显式选择名册学生与 OJ 账号');
    if (!await CS.confirm('确认将名册 #' + student + ' 映射到 OJ 账号 ' + user + '？请核实确为同一学生。')) return;
    if (scope !== ($('ojMappingPanel').dataset.courseClassId || '') || !ojMapState) return CS.toast('当前班级已切换，请重新选择操作');
    this.disabled = true;
    try {
      await CS.post('/api/admin/oj-mappings/students', {roster_student_id:Number(student),oj_user_id:user});
      if (scope === ($('ojMappingPanel').dataset.courseClassId || '')) await loadOjScope();
    } catch(e) { CS.toast(e.message); }
    finally { this.disabled = false; }
  };
  $('btnSaveOjClassMap').onclick = async function () {
    const course = $('ojCourseClassSelect').value, oj = $('ojClassSelect').value;
    if (!course || !oj) return CS.toast('请显式选择课程班级与 OJ 班级');
    if (!await CS.confirm('确认将课程班级 ' + course + ' 映射到 OJ 班级 #' + oj + '？只保存映射，不立即同步成员。')) return;
    if (course !== ($('ojMappingPanel').dataset.courseClassId || '')) return CS.toast('当前班级已切换，请重新选择操作');
    this.disabled = true;
    try { await CS.post('/api/admin/oj-mappings/classes', {course_class_id:course,oj_class_id:Number(oj)}); if (course === ($('ojMappingPanel').dataset.courseClassId || '')) await loadOjScope(); } catch(e) { CS.toast(e.message); }
    finally { this.disabled = false; }
  };

  async function loadStudents() {
    const box = $('stuList');
    try {
      const kw = encodeURIComponent($('stuSearch').value.trim());
      const d = await CS.api('/api/admin/students?limit=50&keyword=' + kw);
      $('stuTotal').textContent = '共 ' + d.total + ' 人' + (d.total > 50 ? '（显示前 50，可导出 CSV 查看完整筛选结果）' : '');
      const list = d.students || [];
      if (!list.length) { box.innerHTML = '<div class="muted">学生库还是空的，先导入一批吧。</div>'; return; }
      let html = '<table style="width:100%;font-size:13px;border-collapse:collapse">' +
        '<thead><tr><th style="text-align:left;padding:5px 8px">学号</th><th style="text-align:left;padding:5px 8px">姓名</th><th style="text-align:left;padding:5px 8px">入学年份</th><th style="text-align:left;padding:5px 8px">班级</th><th></th></tr></thead><tbody>';
      list.forEach(function (s) {
        html += '<tr style="border-top:1px solid rgba(0,0,0,.06)"><td style="padding:4px 8px">' + CS.esc(s.student_no) +
          '</td><td style="padding:4px 8px">' + CS.esc(s.student_name) + '</td><td style="padding:4px 8px">' + s.enrollment_year +
          '</td><td style="padding:4px 8px">' + CS.esc(s.class_name) +
          '</td><td style="padding:4px 8px;text-align:right"><button class="btn small gray" data-del="' + s.id + '">删除</button></td></tr>';
      });
      html += '</tbody></table>';
      box.innerHTML = html;
      box.querySelectorAll('[data-del]').forEach(function (btn) {
        btn.onclick = async function () {
          if (!confirm('确定从学生库删除这条记录？')) return;
          try {
            await CS.post('/api/admin/students/delete', { ids: [parseInt(btn.dataset.del, 10)] });
            CS.toast('已删除');
            loadStudents();
          } catch (e) { CS.toast('删除失败：' + e.message); }
        };
      });
    } catch (e) { CS.toast('加载学生库失败：' + e.message); }
  }

  $('btnStuSearch').onclick = loadStudents;
  $('stuSearch').addEventListener('keydown', function (e) { if (e.key === 'Enter') loadStudents(); });
  $('stuExportSchool').onchange = loadStuClassOptions;
  $('stuExportClass').onchange = loadStudents;
  $('stuExportYear').addEventListener('keydown', function (e) { if (e.key === 'Enter') loadStudents(); });

  // ================= 班级一年有效期 / 到期解绑 / 管理员重调 =================
  function fmtDay(iso) { return iso ? String(iso).slice(0, 10) : '—'; }
  let stuClassList = [];
  function headTeacherCell(c) {
    return c.head_teacher_id
      ? CS.esc(c.head_teacher_name || c.head_teacher_id) + ' <span class="muted" style="font-size:12px">' + CS.esc(c.head_teacher_id) + '</span>'
      : '<span class="muted">未指派</span>';
  }
  function classTable(list, withAdmin) {
    if (!list.length) return '<div class="muted">还没有班级。导入学生名册后自动建班。</div>';
    let html = '<table style="width:100%;font-size:13px;border-collapse:collapse">' +
      '<thead><tr><th style="text-align:left;padding:5px 8px">班级</th><th style="text-align:left;padding:5px 8px">年份</th><th style="text-align:left;padding:5px 8px">归属</th><th style="text-align:left;padding:5px 8px">班主任</th><th style="text-align:left;padding:5px 8px">人数</th><th style="text-align:left;padding:5px 8px">到期日</th><th style="text-align:left;padding:5px 8px">状态</th>' + (withAdmin ? '<th></th>' : '') + '</tr></thead><tbody>';
    list.forEach(function (c) {
      const expired = c.status === 'expired';
      const badge = expired
        ? '<span style="color:#b91c1c;font-weight:600">已到期解绑</span>'
        : '<span style="color:#15803d;font-weight:600">活跃</span>';
      html += '<tr style="border-top:1px solid rgba(0,0,0,.06)"><td style="padding:4px 8px">' + CS.esc(c.class_name) +
        '</td><td style="padding:4px 8px">' + c.enrollment_year +
        '</td><td style="padding:4px 8px">' + (c.owner_id ? '科任 ' + CS.esc(c.owner_id) : '全校') +
        '</td><td style="padding:4px 8px">' + headTeacherCell(c) +
        '</td><td style="padding:4px 8px">' + c.student_count +
        '</td><td style="padding:4px 8px">' + fmtDay(c.expires_at) +
        '</td><td style="padding:4px 8px">' + badge + '</td>';
      if (withAdmin) {
        html += '<td style="padding:4px 8px;text-align:right;white-space:nowrap">' +
          (c.status === 'active'
            ? '<button class="btn small' + (c.head_teacher_id ? ' gray' : '') + '" data-ctea="' + CS.esc(c.id) + '">' + (c.head_teacher_id ? '更换班主任' : '指派班主任') + '</button>' +
              (c.head_teacher_id ? '<button class="btn small gray" data-ctea-clear="' + CS.esc(c.id) + '">取消班主任</button>' : '')
            : '') +
          '<input type="file" accept=".xlsx" data-cfile="' + CS.esc(c.id) + '" style="font-size:12px;max-width:150px">' +
          '<button class="btn small gray" data-cup="' + CS.esc(c.id) + '">上传Excel</button></td>';
      }
      html += '</tr>';
    });
    return html + '</tbody></table>';
  }
  // 平台管理员指派/取消班主任：候选教师来自本校在职教师（/api/schools/:id/teachers）
  async function openHeadTeacherDlg(cls) {
    if (!cls) return;
    if (!cls.school_id) { CS.toast('该班级未关联学校，无法指派班主任'); return; }
    let teachers = [];
    try {
      const d = await CS.api('/api/schools/' + encodeURIComponent(cls.school_id) + '/teachers');
      teachers = d.teachers || [];
    } catch (e) { CS.toast('加载教师列表失败：' + e.message); return; }
    if (!teachers.length) { CS.toast('本校还没有可选的在职教师'); return; }
    const opts = '<option value="">未指派</option>' + teachers.map(function (t) {
      return '<option value="' + CS.esc(t.user_id) + '"' + (t.user_id === cls.head_teacher_id ? ' selected' : '') + '>' +
        CS.esc(t.real_name || t.user_id) + '（' + CS.esc(t.user_id) + '）</option>';
    }).join('');
    await CS._dlg(
      '<div class="head"><span class="t">指派班主任</span></div>' +
      '<div class="pad">' +
        '<p class="muted" style="margin:0 0 10px">班级：' + CS.esc(cls.class_name) + ' · 只能从本校在职教师中选择，一个班一位班主任。</p>' +
        '<div class="field"><label for="htSelect">班主任</label><select class="input" id="htSelect">' + opts + '</select></div>' +
        '<div class="dlg-actions"><button type="button" class="btn gray" id="htCancel">取消</button>' +
        '<button type="button" class="btn" id="htSave">保存</button></div>' +
      '</div>',
      function (mask, close) {
        mask.querySelector('#htCancel').onclick = function () { close(null); };
        mask.querySelector('#htSave').onclick = async function () {
          const tid = mask.querySelector('#htSelect').value || null;
          this.disabled = true;
          try {
            await CS.api('/api/admin/classes/' + encodeURIComponent(cls.id) + '/head-teacher', {
              method: 'PUT', headers: { 'Content-Type': 'application/json' },
              body: JSON.stringify({ teacher_id: tid })
            });
            close(true);
            CS.toast(tid ? '已指派班主任' : '已取消班主任');
            await loadStuClasses();
          } catch (e) { this.disabled = false; CS.toast('保存失败：' + e.message); }
        };
      }
    );
  }
  function bindClassUpload(box) {
    box.querySelectorAll('[data-ctea]').forEach(function (btn) {
      btn.onclick = function () {
        const cid = btn.dataset.ctea;
        openHeadTeacherDlg(stuClassList.find(function (x) { return x.id === cid; }));
      };
    });
    box.querySelectorAll('[data-ctea-clear]').forEach(function (btn) {
      btn.onclick = async function () {
        const cid = btn.dataset.cteaClear;
        const c = stuClassList.find(function (x) { return x.id === cid; });
        if (!(await CS.confirm({
          title: '取消班主任',
          body: '取消「' + (c ? c.class_name : cid) + '」的班主任指派？取消后该教师不能再按班主任身份查看本班。',
          okText: '取消指派', danger: true
        }))) return;
        btn.disabled = true;
        try {
          await CS.api('/api/admin/classes/' + encodeURIComponent(cid) + '/head-teacher', {
            method: 'PUT', headers: { 'Content-Type': 'application/json' },
            body: JSON.stringify({ teacher_id: null })
          });
          CS.toast('已取消班主任');
          await loadStuClasses();
        } catch (e) { btn.disabled = false; CS.toast('操作失败：' + e.message); }
      };
    });
    box.querySelectorAll('[data-cup]').forEach(function (btn) {
      btn.onclick = async function () {
        const cid = btn.dataset.cup;
        const input = box.querySelector('[data-cfile="' + cid + '"]');
        const f = input && input.files && input.files[0];
        if (!f) { CS.toast('先选择该班级要更新的 Excel'); return; }
        const fd = new FormData(); fd.append('file', f);
        try {
          const res = await fetch('/api/admin/classes/' + cid + '/members', { method: 'POST', headers: CS.headers(), body: fd });
          const r = await res.json();
          if (!res.ok) throw new Error(r.error || ('HTTP ' + res.status));
          CS.toast('已更新 ' + r.updated + ' 名成员');
          loadStuClasses(); loadStudents();
        } catch (e) { CS.toast('更新失败：' + e.message); }
      };
    });
  }
  async function loadStuClasses() {
    const box = $('stuClassBox'); if (!box) return;
    try {
      const d = await CS.api('/api/admin/classes');
      stuClassList = d.classes || [];
      box.innerHTML = classTable(stuClassList, true);
      bindClassUpload(box);
    } catch (e) { box.innerHTML = '<div class="muted">加载班级失败：' + CS.esc(e.message) + '</div>'; }
  }
  async function loadStuClassOptions() {
    const select = $('stuExportClass');
    if (!select) return;
    const schoolId = $('stuExportSchool').value;
    select.innerHTML = '<option value="">全部班级</option>';
    try {
      const url = schoolId ? '/api/admin/classes?school_id=' + encodeURIComponent(schoolId) : '/api/admin/classes';
      const d = await CS.api(url);
      (d.classes || []).forEach(function (c) {
        if (c.status !== 'active') return;
        const option = document.createElement('option');
        option.value = c.id;
        option.textContent = c.class_name + '（' + c.enrollment_year + ' 级）';
        select.appendChild(option);
      });
    } catch (e) { CS.toast('加载筛选班级失败：' + e.message); }
  }
  async function downloadCsv(url, filename) {
    try {
      const res = await fetch(url, { headers: CS.headers() });
      if (!res.ok) {
        const data = await res.json().catch(function () { return {}; });
        throw new Error(data.error || data.message || ('HTTP ' + res.status));
      }
      const blob = await res.blob();
      const objectUrl = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = objectUrl;
      a.download = filename || 'students.csv';
      document.body.appendChild(a);
      a.click();
      a.remove();
      URL.revokeObjectURL(objectUrl);
    } catch (e) { CS.toast('导出失败：' + e.message); }
  }
  async function loadTeaClasses() {
    const box = $('teaClassBox'); if (!box) return;
    try {
      const d = await CS.api('/api/teacher/classes');
      teacherClasses = Array.isArray(d.classes) ? d.classes : [];
      box.innerHTML = classTable(teacherClasses, false);
    } catch (e) { box.innerHTML = '<div class="muted">加载班级失败：' + CS.esc(e.message) + '</div>'; }
  }

  // ================= 教师个人中心 =================
  async function loadTeaClassOptions() {
    const select = $('retentionTargetClass');
    if (!select) return;
    const schoolId = $('retentionTeaSchool').value;
    const current = select.value;
    select.innerHTML = '<option value="">' + (schoolId ? '加载行政班…' : '先选择学校') + '</option>';
    if (!schoolId) return;
    try {
      const d = await CS.api('/api/schools/' + encodeURIComponent(schoolId) + '/teacher/classes');
      const classes = (d.classes || []).filter(function (c) {
        return c.status === 'active' && c.class_type === 'homeroom';
      });
      if ($('retentionTeaSchool').value !== schoolId) return;
      classes.forEach(function (c) {
        const option = document.createElement('option');
        option.value = c.id;
        option.textContent = c.class_name + '（' + c.enrollment_year + ' 级）';
        select.appendChild(option);
      });
      select.value = classes.some(function (c) { return c.id === current; }) ? current : '';
    } catch (e) { CS.toast('加载目标行政班失败：' + e.message); }
  }

  async function loadTeacherRetentionSchools() {
    const select = $('retentionTeaSchool');
    if (!select) return;
    const current = select.value;
    select.innerHTML = '<option value="">请选择学校</option>';
    try {
      const d = await CS.api('/api/schools/my-teacher-schools');
      const schools = d.schools || [];
      schools.forEach(function (s) {
        const option = document.createElement('option');
        option.value = s.school_id;
        option.textContent = s.name;
        select.appendChild(option);
      });
      select.value = schools.length === 1 ? schools[0].school_id : (schools.some(function (s) { return s.school_id === current; }) ? current : '');
      await loadTeaClassOptions();
    } catch (e) { CS.toast('加载教师学校失败：' + e.message); }
  }

  function retentionStatusLabel(status) {
    return { PENDING: '待审批', APPROVED: '已批准', REJECTED: '已驳回' }[status] || status;
  }

  function retentionCard(a, canReview) {
    const reviewed = a.reviewer_name || a.review_note || a.reviewed_at;
    return '<div class="admin-list-row" style="padding:12px 0;border-bottom:1px solid var(--line)">' +
      '<div style="display:flex;justify-content:space-between;gap:12px;flex-wrap:wrap"><b>' + CS.esc(a.student_name || '未填写姓名') + ' · ' + CS.esc(a.student_no) + '</b>' +
      '<span class="tag">' + CS.esc(retentionStatusLabel(a.status)) + '</span></div>' +
      '<div class="muted" style="margin-top:5px">申请教师：' + CS.esc(a.applicant_name || a.applicant_id) + ' · ' + CS.esc(a.current_cohort) + ' 届 → ' + CS.esc(a.target_cohort) + ' 届 · 目标班：' + CS.esc(a.target_class_name || a.target_class_id) + '</div>' +
      '<div style="margin-top:6px">原因：' + CS.esc(a.reason) + '</div>' +
      (reviewed ? '<div class="muted" style="margin-top:6px">审批：' + CS.esc(a.reviewer_name || a.reviewer_id || '') + ' · ' + CS.esc(a.review_note || '无备注') + ' · ' + CS.esc(a.reviewed_at || '') + '</div>' : '') +
      (canReview && a.status === 'PENDING' ? '<div class="admin-head-actions" style="margin-top:9px"><button class="btn small" data-retention-approve="' + a.id + '">批准并调整届别/行政班</button><button class="btn small danger" data-retention-reject="' + a.id + '">驳回</button></div>' : '') +
      '</div>';
  }

  async function loadTeacherRetention() {
    const box = $('teaRetentionList');
    if (!box) return;
    try {
      const d = await CS.api('/api/teacher/retentions');
      box.innerHTML = (d.retentions || []).map(function (a) { return retentionCard(a, false); }).join('') || '<div class="muted">暂无留级申请记录。</div>';
    } catch (e) { box.innerHTML = '<div class="muted">加载失败：' + CS.esc(e.message) + '</div>'; }
  }

  async function loadAdminRetentions() {
    const box = $('adminRetentionList');
    if (!box) return;
    try {
      const d = await CS.api('/api/admin/retentions');
      const list = d.retentions || [];
      box.innerHTML = list.map(function (a) { return retentionCard(a, true); }).join('') || '<div class="muted">暂无留级特批申请。</div>';
      box.querySelectorAll('[data-retention-approve]').forEach(function (b) {
        b.onclick = function () { reviewRetention(b, true); };
      });
      box.querySelectorAll('[data-retention-reject]').forEach(function (b) {
        b.onclick = function () { reviewRetention(b, false); };
      });
    } catch (e) { box.innerHTML = '<div class="muted">加载失败：' + CS.esc(e.message) + '</div>'; }
  }

  async function reviewRetention(button, approve) {
    if (approve && !await CS.confirm('批准后将立即调整该学生的当前届别和行政班，原始入学年份保留。确认批准？')) return;
    if (!approve && !await CS.confirm('确认驳回该留级申请？学生档案不会改变。')) return;
    const id = Number(button.dataset.retentionApprove || button.dataset.retentionReject);
    button.disabled = true;
    try {
      await CS.post('/api/admin/retentions/' + id + (approve ? '/approve' : '/reject'), { note: approve ? '' : '管理员驳回' });
      CS.toast(approve ? '已批准并完成调整' : '已驳回');
      await Promise.all([loadAdminRetentions(), loadStudents(), loadStuClasses()]);
    } catch (e) { CS.toast('审批失败：' + e.message); button.disabled = false; }
  }

  $('retentionTeaSchool').onchange = loadTeaClassOptions;
  $('btnRetentionApply').onclick = async function () {
    const schoolId = $('retentionTeaSchool').value;
    const studentNo = $('retentionStudentNo').value.trim();
    const cohortText = $('retentionTargetCohort').value.trim();
    const targetClassId = $('retentionTargetClass').value;
    const reason = $('retentionReason').value.trim();
    const targetCohort = Number(cohortText);
    if (!schoolId) { CS.toast('请选择学校'); return; }
    if (!studentNo) { CS.toast('请输入本校学生学号'); $('retentionStudentNo').focus(); return; }
    if (!cohortText || !Number.isInteger(targetCohort) || targetCohort < 2000 || targetCohort > 2100) { CS.toast('请输入有效的目标届别'); return; }
    if (!targetClassId) { CS.toast('请选择目标行政班'); return; }
    if (!reason) { CS.toast('请填写留级原因'); return; }
    this.disabled = true;
    try {
      await CS.post('/api/teacher/retentions', { school_id: schoolId, student_no: studentNo, target_cohort: targetCohort, target_class_id: targetClassId, reason: reason });
      $('retentionStudentNo').value = ''; $('retentionTargetCohort').value = ''; $('retentionReason').value = '';
      CS.toast('申请已提交，等待平台管理员审批');
      await loadTeacherRetention();
    } catch (e) { CS.toast('申请失败：' + e.message); }
    finally { this.disabled = false; }
  };

  $('btnStuExport').onclick = async function () {
    const school = $('stuExportSchool').value;
    const year = $('stuExportYear').value.trim();
    const classId = $('stuExportClass').value;
    if (year && (!/^\d{4}$/.test(year) || Number(year) < 2000 || Number(year) > 2100)) { CS.toast('入学年份应为 2000～2100 的四位数字'); return; }
    const params = new URLSearchParams();
    if (school) params.set('school_id', school);
    if (year) params.set('enrollment_year', year);
    if (classId) params.set('class_id', classId);
    this.disabled = true;
    try { await downloadCsv('/api/admin/students/export.csv?' + params.toString(), '学生名册.csv'); }
    finally { this.disabled = false; }
  };
  $('btnRetentionAdminRefresh').onclick = loadAdminRetentions;

  function closeProfile() {
    $('profileModal').classList.remove('show');
  }

  function openProfile() {
    if (!me) return;
    const schedCount = scheduleData && Array.isArray(scheduleData.entries) ? scheduleData.entries.length : 0;
    const isAdminProfile = me.role === 'ADMIN';
    const certCount = certificates.length;
    const sugCount = mySuggestions.length;
    const name = me.real_name || me.user_id || '教师';
    const avatar = String(name).slice(0, 1);
    const school = me.school || '课程中心';
    $('profileBody').innerHTML =
      '<div class="profilehero">' +
        '<div class="pavatar">' + CS.esc(avatar) + '</div>' +
        '<div class="pinfo"><h3>' + CS.esc(name) + '</h3>' +
          '<p>' + CS.esc(me.user_id || '') + ' · ' + CS.esc(school) + '</p></div>' +
        '<span class="ptag">' + (me.role === 'ADMIN' ? '管理员' : (me.role === 'INTERN' ? '实习生' : '教师')) + '</span>' +
      '</div>' +
      '<div class="profiletiles">' +
        '<button type="button" class="profiletile" data-pf="schedule">' +
          '<b>我的课表</b><span>' + (schedCount ? '已排 ' + schedCount + ' 节' : '还没有上传课表') + '</span><em>管理课表</em></button>' +
        (!isAdminProfile ? '<button type="button" class="profiletile" data-pf="cert">' +
          '<b>我的证书</b><span>' + (certCount ? '已存 ' + certCount + ' 张' : '还没有证书') + '</span><em>证书归档</em></button>' : '') +
        '<button type="button" class="profiletile" data-pf="suggest">' +
          '<b>建议反馈</b><span>' + (sugCount ? '已提交 ' + sugCount + ' 条' : '还没有建议') + '</span><em>查看记录</em></button>' +
        (!isAdminProfile ? '<button type="button" class="profiletile" data-pf="classes">' +
          '<b>我的班级</b><span id="profileClassCount">查看名册与有效期</span><em>班级管理</em></button>' : '') +
        '<button type="button" class="profiletile" data-pf="password">' +
          '<b>修改密码</b><span>更换当前账号的登录口令</span><em>安全设置</em></button>' +
        '<button type="button" class="profiletile" data-pf="sessions">' +
          '<b>登录设备</b><span id="profileSessionCount">查看在线设备</span><em>会话管理</em></button>' +
        (me.role === 'ADMIN'
          ? '<button type="button" class="profiletile" data-pf="allsessions">' +
              '<b>全部会话</b><span>查看全校在线设备</span><em>管理员视图</em></button>'
          : '') +
      '</div>' +
      '<button type="button" class="profiletile profiletile-wide" data-pf="theme">' +
        '<b>个性化设计</b><span>' + (themeData ? '已保存背景、颜色或按键设计' : '设置背景、RGB 颜色与按键图片') + '</span><em>进入个性化设计</em></button>' +
      '<div class="profileaccount">' +
        '<div><span>账号</span><b>' + CS.esc(me.user_id || '—') + '</b></div>' +
        '<div><span>角色</span><b>' + (me.role === 'ADMIN' ? '管理员' : (me.role === 'INTERN' ? '实习生' : '教师')) + '</b></div>' +
        (me.access_expires_at ? '<div><span>使用期限</span><b>' + CS.esc(me.access_expires_at) + '</b></div>' : '') +
        '<div><span>学校</span><b>' + CS.esc(school) + '</b></div>' +
        '<div><span>课程</span><b>' + courses.length + ' 门</b></div>' +
      '</div>' +
      '<p class="profiletip">' + (isAdminProfile ? '个人中心用于账号、安全和会话管理。' : '个人中心把课表、证书、建议和班级集中在一处；课程内容仍在「我的课程」里。') + '</p>' +
      (me.role === 'INTERN' ? '<button type="button" class="profiletile profiletile-wide" data-pf="intern-convert"><b>申请转为正式教师</b><span>提交申请，管理员批准后取消实习期限</span><em>申请转正</em></button><button type="button" class="profiletile profiletile-wide" data-pf="intern-renew"><b>申请继续实习</b><span>填写期望到期日，管理员批准后延长使用期限</span><em>申请续期</em></button>' : '') +
      (!isAdminProfile ? '<button type="button" class="profiletile profiletile-wide" data-pf="closure"><b>申请注销账号</b><span>提交后由平台管理员审批；批准后删除账号私有资料</span><em>提交申请</em></button>' : '') +
      '<div class="profilefoot"><button class="btn small gray" id="profileLogout" type="button">退出登录</button></div>';
    $('profileModal').classList.add('show');

    $('profileBody').querySelectorAll('[data-pf]').forEach(function (b) {
      b.onclick = async function () {
        const act = b.dataset.pf;
        closeProfile();
        if (act === 'schedule') { if (await openSchedulePanel()) setTeacherNav('schedule'); return; }
        if (act === 'cert') { if (await openCertPanel(false)) setTeacherNav('cert'); return; }
        if (act === 'suggest') { if (await openSuggestPanel(false)) setTeacherNav('suggest'); return; }
        if (act === 'classes') { showClassesPanel(); return; }
        if (act === 'theme') { openThemePanel(); return; }
        if (act === 'password') { openPwdModal(); return; }
        if (act === 'sessions') { CS.sessionsPanel({}); return; }
        if (act === 'allsessions') { CS.sessionsPanel({ all: true }); return; }
        if (act === 'intern-convert' || act === 'intern-renew') {
          const convert = act === 'intern-convert';
          const reason = await CS.prompt({ title: convert ? '申请转为正式教师' : '申请继续实习', label: '请填写申请说明（5~500 字）', value: '' });
          if (reason == null) return;
          const payload = { kind: convert ? 'CONVERT' : 'RENEW', reason: String(reason).trim() };
          if (!convert) {
            const expiry = await CS.prompt({ title: '继续实习', label: '期望使用期限（UTC，格式 YYYY-MM-DDTHH:MM:SSZ）', value: me.access_expires_at || '' });
            if (expiry == null) return;
            const date = new Date(String(expiry).trim());
            if (!String(expiry).trim() || !Number.isFinite(date.getTime())) { CS.toast('请填写有效到期时间'); return; }
            payload.requestedExpiresAt = date.toISOString();
          }
          try {
            await CS.post('/api/account/intern-request', payload);
            CS.toast('申请已提交，等待管理员审批');
            const data = await CS.api('/api/account/intern-requests');
            const pending = (data.requests || []).find(function (r) { return r.status === 'PENDING'; });
            if (pending) CS.toast('当前申请状态：等待管理员审批（申请 #' + pending.id + '）');
          } catch (e) { CS.toast('提交失败：' + e.message); }
          return;
        }
        if (act === 'closure') {
          const reason = await CS.prompt({ title: '申请注销账号', label: '请填写注销原因（5~500 字）。批准后将删除你的课程、课件等私有资料。', value: '' });
          if (reason == null) return;
          try {
            await CS.post('/api/account/closure-request', { reason: String(reason).trim() });
            CS.toast('注销申请已提交，审批通过后才会删除资料');
            const data = await CS.api('/api/account/closure-requests');
            const pending = (data.requests || []).find(function (r) { return r.status === 'PENDING'; });
            if (pending) CS.toast('当前申请状态：等待管理员审批（申请 #' + pending.id + '）');
          } catch (e) { CS.toast('提交失败：' + e.message); }
          return;
        }
      };
    });
    const out = $('profileLogout');
    if (out) out.onclick = function () { closeProfile(); $('btnLogout').click(); };
    if (!isAdminProfile) CS.api('/api/teacher/classes').then(function (d) {
      const n = (d.classes || []).length;
      const el = $('profileClassCount');
      if (el) el.textContent = n ? ('名下 ' + n + ' 个班级') : '还没有班级';
    }).catch(function () {});
    CS.api('/api/me/sessions').then(function (d) {
      const n = (d.sessions || []).length;
      const el = $('profileSessionCount');
      if (el) el.textContent = n ? (n + ' 台设备在线') : '当前无在线设备';
    }).catch(function () {});
  }

  if ($('btnProfile')) $('btnProfile').onclick = openProfile;
  if ($('profileClose')) $('profileClose').onclick = closeProfile;

  function classStatusText(s) {
    return s === 'active' ? '使用中' : '已到期';
  }

  function renderCourseClassSelect() {
    const sel = $('courseClassSelect');
    if (!sel) return;
    const linked = {};
    courseClasses.forEach(function (c) { linked[c.id] = true; });
    const available = (teacherClasses || []).filter(function (c) {
      return c.status === 'active' && !linked[c.id];
    });
    if (!teacherClasses.length) {
      sel.innerHTML = '<option value="">还没有可挂的班级（本人名下或本校活跃班级）</option>';
      sel.disabled = true;
      if ($('btnCourseClassAdd')) $('btnCourseClassAdd').disabled = true;
      return;
    }
    if (!available.length) {
      sel.innerHTML = '<option value="">所有班级都已挂到本课程</option>';
      sel.disabled = true;
      if ($('btnCourseClassAdd')) $('btnCourseClassAdd').disabled = true;
      return;
    }
    sel.disabled = false;
    if ($('btnCourseClassAdd')) $('btnCourseClassAdd').disabled = false;
    sel.innerHTML = available.map(function (c) {
      return '<option value="' + CS.esc(c.id) + '">' + CS.esc(c.class_name) +
        ' · ' + c.student_count + ' 人</option>';
    }).join('');
  }

  function renderCourseClasses() {
    const box = $('courseClassList');
    setBadge('tbClasses', courseClasses.length);
    if (!box) return;
    if (!courseClasses.length) {
      box.innerHTML = '<div class="courseclassempty"><b>还没有挂班级</b>' +
        '<span>先从上方选择一个本人名下或本校的活跃教学班，挂上来后学生名单和看板仍按整门课汇总。</span></div>';
      renderCourseClassSelect();
      return;
    }
    box.innerHTML = courseClasses.map(function (c) {
      return '<div class="courseclasscard">' +
        '<div class="cchead"><span class="ccname">' + CS.esc(c.class_name) + '</span>' +
          '<span class="ccstatus ' + (c.status === 'active' ? 'on' : 'off') + '">' + classStatusText(c.status) + '</span></div>' +
        '<div class="ccmeta">' + (c.enrollment_year || '—') + ' 级 · ' + (c.student_count || 0) + ' 人 · 到期 ' +
          String(c.expires_at || '').slice(0, 10) + '</div>' +
        '<div class="ccacts"><button class="btn small danger" data-remove-class="' + CS.esc(c.id) + '" type="button">移出课程</button></div>' +
        '</div>';
    }).join('');
    box.querySelectorAll('[data-remove-class]').forEach(function (b) {
      b.onclick = async function () {
        const cid = b.dataset.removeClass;
        const c = courseClasses.find(function (x) { return x.id === cid; });
        if (!cid || !(await CS.confirm({
          title: '移出课程？',
          body: '把「' + (c ? c.class_name : cid) + '」从当前课程移出。班级本身和学生名单不会被删除。',
          okText: '移出课程', danger: true
        }))) return;
        b.disabled = true;
        try {
          const d = await CS.del('/api/teacher/courses/' + encodeURIComponent(cur.id) +
            '/classes/' + encodeURIComponent(cid));
          courseClasses = d.classes || [];
          CS.toast('已移出课程');
          renderCourseClasses();
          renderCourseHeader();
          renderLiveClassSelect();
        } catch (e) {
          b.disabled = false;
          CS.toast('移出失败：' + e.message);
        }
      };
    });
    renderCourseClassSelect();
  }

  async function loadCourseClasses() {
    if (!cur) return;
    const box = $('courseClassList');
    if (box && !courseClasses.length) box.innerHTML = '<div class="muted">读取中……</div>';
    try {
      const d = await CS.api('/api/teacher/courses/' + encodeURIComponent(cur.id) + '/classes');
      courseClasses = d.classes || [];
      renderLiveClassSelect();
      if (!teacherClasses.length) {
        // 放开 owner 限制：本人名下 + 所在学校（在职教师/小管理员）全部活跃班级都可挂
        const t = await CS.api('/api/teacher/classes/attachable');
        teacherClasses = t.classes || [];
        renderLiveClassSelect();
      }
      renderCourseClasses();
      renderCourseHeader();
    } catch (e) {
      if (box) box.innerHTML = '<div class="muted">加载课程班级失败：' + CS.esc(e.message) + '</div>';
    }
  }

  if ($('btnCourseClassRefresh')) $('btnCourseClassRefresh').onclick = function () {
    teacherClasses = [];
    loadCourseClasses();
  };
  if ($('btnCourseClassRoster')) $('btnCourseClassRoster').onclick = function () {
    showHome();
    setTimeout(function () {
      const box = $('stuImportPanel');
      if (box) box.scrollIntoView({ behavior: 'smooth', block: 'start' });
    }, 60);
  };
  if ($('btnCourseClassAdd')) $('btnCourseClassAdd').onclick = async function () {
    if (!cur) return;
    const sel = $('courseClassSelect');
    const cid = sel ? sel.value : '';
    if (!cid) { CS.toast('先选择一个班级'); return; }
    this.disabled = true;
    try {
      const d = await CS.post('/api/teacher/courses/' + encodeURIComponent(cur.id) + '/classes', { class_id: cid });
      courseClasses = d.classes || [];
      CS.toast('班级已挂到本课程');
      renderCourseClasses();
      renderCourseHeader();
      renderLiveClassSelect();
    } catch (e) {
      this.disabled = false;
      CS.toast('添加失败：' + e.message);
    }
  };
  $('btnClassRefresh').onclick = loadStuClasses;
  $('btnClassSweep').onclick = async function () {
    try {
      const r = await CS.post('/api/admin/classes/sweep', {});
      CS.toast('清扫完成：' + r.expired + ' 个班级到期，解绑 ' + r.unbound + ' 人');
      loadStuClasses(); loadStudents();
    } catch (e) { CS.toast('清扫失败：' + e.message); }
  };
  $('btnStuAdminRefresh').onclick = function () { loadStuPending(); loadStudents(); loadStuClasses(); };

  // ================= 课程转让（教师发起 + 管理员审批） =================
  function tfStatusText(s) {
    return s === 'APPROVED' ? '已批准' : s === 'REJECTED' ? '已拒绝' : '待审批';
  }
  function tfStatusColor(s) {
    return s === 'APPROVED' ? '#15803d' : s === 'REJECTED' ? '#b91c1c' : '#b45309';
  }
  async function loadTransferPanel() {
    if (!cur) return;
    try {
      const d = await CS.api('/api/teachers/directory');
      const sel = $('tfTo');
      sel.innerHTML = (d.teachers || []).map(function (t) {
        return '<option value="' + CS.esc(t.id) + '">' + CS.esc(t.name) + '（' + CS.esc(t.id) + '）</option>';
      }).join('') || '<option value="">暂无其他已审批教师</option>';
    } catch (e) { /* 名录加载失败不阻塞 */ }
    loadTfMine();
  }
  async function loadTfMine() {
    const box = $('tfMine'); if (!box) return;
    try {
      const d = await CS.api('/api/teacher/transfers');
      const list = d.transfers || [];
      if (!list.length) { box.innerHTML = '<div class="muted">还没有转让申请。</div>'; return; }
      box.innerHTML = list.map(function (t) {
        const dir = t.from_teacher === (me && me.id) ? '转出 → ' + CS.esc(t.to_name) : '转入 ← ' + CS.esc(t.from_name);
        return '<div style="border-top:1px solid rgba(0,0,0,.06);padding:6px 0;font-size:13px">' +
          '<b>' + CS.esc(t.course_title) + '</b> · ' + dir +
          ' · <span style="color:' + tfStatusColor(t.status) + ';font-weight:600">' + tfStatusText(t.status) + '</span>' +
          (t.review_note ? '<div class="muted">审批备注：' + CS.esc(t.review_note) + '</div>' : '') + '</div>';
      }).join('');
    } catch (e) { box.innerHTML = '<div class="muted">加载失败：' + CS.esc(e.message) + '</div>'; }
  }
  $('btnTransfer').onclick = async function () {
    if (!cur) { CS.toast('先选一门课'); return; }
    const to = $('tfTo').value;
    if (!to) { CS.toast('请选择接收教师'); return; }
    try {
      await CS.post('/api/teacher/courses/' + cur.id + '/transfer', { to_teacher: to, note: $('tfNote').value.trim() });
      CS.toast('转让申请已提交，等管理员审批');
      $('tfNote').value = '';
      loadTfMine();
    } catch (e) { CS.toast('提交失败：' + e.message); }
  };
  async function loadTfAdmin() {
    const box = $('tfAdminList'); if (!box) return;
    try {
      const d = await CS.api('/api/admin/transfers');
      const list = d.transfers || [];
      if (!list.length) { box.innerHTML = '<div class="muted">暂无转让申请。</div>'; return; }
      box.innerHTML = list.map(function (t) {
        const ops = t.status === 'PENDING'
          ? '<button class="btn small" data-tfok="' + CS.esc(t.id) + '">批准</button> ' +
            '<button class="btn small danger" data-tfno="' + CS.esc(t.id) + '">拒绝</button>'
          : '';
        return '<div style="border-top:1px solid rgba(0,0,0,.06);padding:6px 0;font-size:13px;display:flex;gap:8px;align-items:center;flex-wrap:wrap">' +
          '<span style="flex:1"><b>' + CS.esc(t.course_title) + '</b> · ' + CS.esc(t.from_name) + ' → ' + CS.esc(t.to_name) +
          ' · <span style="color:' + tfStatusColor(t.status) + ';font-weight:600">' + tfStatusText(t.status) + '</span>' +
          (t.note ? '<div class="muted">说明：' + CS.esc(t.note) + '</div>' : '') + '</span>' + ops + '</div>';
      }).join('');
      box.querySelectorAll('[data-tfok]').forEach(function (b) {
        b.onclick = async function () {
          try { await CS.post('/api/admin/transfers/' + b.dataset.tfok + '/approve', {}); CS.toast('已批准，课程归属已变更'); loadTfAdmin(); loadAll(); }
          catch (e) { CS.toast('批准失败：' + e.message); }
        };
      });
      box.querySelectorAll('[data-tfno]').forEach(function (b) {
        b.onclick = async function () {
          const note = prompt('拒绝备注（可选）：') || '';
          try { await CS.post('/api/admin/transfers/' + b.dataset.tfno + '/reject', { note: note }); CS.toast('已拒绝'); loadTfAdmin(); }
          catch (e) { CS.toast('拒绝失败：' + e.message); }
        };
      });
    } catch (e) { box.innerHTML = '<div class="muted">加载失败：' + CS.esc(e.message) + '</div>'; }
  }
  $('btnTfRefresh').onclick = loadTfAdmin;

  // ================= 成长曲线（班级 + 个人） =================
  let growthData = null;

  function trendInfo(t) {
    if (t == null) return { text: '数据不足（少于 4 次作答）', color: '#6b7280' };
    if (t >= 5) return { text: '↑ 进步 +' + t.toFixed(1) + ' 个百分点', color: '#15803d' };
    if (t <= -5) return { text: '↓ 退步 ' + t.toFixed(1) + ' 个百分点', color: '#b91c1c' };
    return { text: '→ 平稳（' + (t >= 0 ? '+' : '') + t.toFixed(1) + '）', color: '#6b7280' };
  }

  /// 纯 SVG 折线图：rates 里 null 断开（没作答的课件留缺口）
  function svgLine(rates, points, color) {
    const W = 640, H = 240, L = 42, R = 14, T = 14, B = 30;
    const n = rates.length;
    const x = function (i) { return n <= 1 ? (L + (W - L - R) / 2) : L + i * (W - L - R) / (n - 1); };
    const y = function (v) { return T + (100 - v) * (H - T - B) / 100; };
    let s = '<svg viewBox="0 0 ' + W + ' ' + H + '" style="width:100%;display:block" xmlns="http://www.w3.org/2000/svg">';
    [0, 25, 50, 75, 100].forEach(function (v) {
      s += '<line x1="' + L + '" y1="' + y(v) + '" x2="' + (W - R) + '" y2="' + y(v) + '" stroke="rgba(0,0,0,.08)"/>' +
        '<text x="' + (L - 6) + '" y="' + (y(v) + 4) + '" text-anchor="end" font-size="10" fill="#6b7280">' + v + '%</text>';
    });
    // 分段折线：null 处断开
    let seg = [];
    const flush = function () {
      if (seg.length > 1) s += '<polyline points="' + seg.join(' ') + '" fill="none" stroke="' + color + '" stroke-width="2.5" stroke-linejoin="round"/>';
      seg = [];
    };
    rates.forEach(function (v, i) {
      if (v == null) { flush(); return; }
      seg.push(x(i).toFixed(1) + ',' + y(v).toFixed(1));
    });
    flush();
    rates.forEach(function (v, i) {
      const p = points[i];
      const tip = (i + 1) + '. ' + (p.lesson_title ? p.lesson_title + ' · ' : '') + p.title +
        (v == null ? '：未作答' : '：' + v.toFixed(1) + '%');
      if (v != null) {
        s += '<circle cx="' + x(i) + '" cy="' + y(v) + '" r="4" fill="' + color + '"><title>' + CS.esc(tip) + '</title></circle>';
      } else {
        s += '<circle cx="' + x(i) + '" cy="' + y(0) + '" r="3" fill="none" stroke="#9ca3af"><title>' + CS.esc(tip) + '</title></circle>';
      }
      s += '<text x="' + x(i) + '" y="' + (H - 8) + '" text-anchor="middle" font-size="10" fill="#6b7280">' + (i + 1) + '</text>';
    });
    s += '</svg>';
    return s;
  }

  async function loadGrowth() {
    if (!cur) return;
    try {
      const d = await CS.api('/api/teacher/courses/' + cur.id + '/growth');
      growthData = d;
      const has = d.points && d.points.length > 0;
      $('growthWrap').classList.toggle('hidden', has);
      $('growthBody').classList.toggle('hidden', !has);
      $('growthMeta').textContent = has ? (d.points.length + ' 份课件 · ' + d.students.length + ' 名学生') : '';
      if (!has) return;
      // 班级
      const valid = d.class_rates.filter(function (v) { return v != null; });
      const avg = valid.length ? valid.reduce(function (a, b) { return a + b; }, 0) / valid.length : 0;
      const ct = classTrend(d.class_rates);
      const ci = trendInfo(ct);
      $('growthClassNote').innerHTML = '平均正确率 ' + avg.toFixed(1) + '% · <span style="color:' + ci.color + '">' + ci.text + '</span>';
      $('growthClassChart').innerHTML = svgLine(d.class_rates, d.points, '#1d4ed8');
      // 学生下拉
      const sel = $('growthStudent');
      const prev = sel.value;
      sel.innerHTML = d.students.map(function (s) {
        return '<option value="' + CS.esc(s.key) + '">' + CS.esc(s.name || s.key) + '（' + s.answered + ' 题）</option>';
      }).join('');
      if (prev && d.students.some(function (s) { return s.key === prev; })) sel.value = prev;
      renderGrowthStudent(sel.value);
      // 榜单
      const withTrend = d.students.filter(function (s) { return s.trend != null; });
      const up = withTrend.filter(function (s) { return s.trend >= 5; }).sort(function (a, b) { return b.trend - a.trend; }).slice(0, 3);
      const down = withTrend.filter(function (s) { return s.trend <= -5; }).sort(function (a, b) { return a.trend - b.trend; }).slice(0, 3);
      const rankRow = function (s) {
        const ti = trendInfo(s.trend);
        return '<div class="filerow" data-gkey="' + CS.esc(s.key) + '" style="cursor:pointer"><div class="meta">' +
          '<div class="name">' + CS.esc(s.name || s.key) + '</div>' +
          '<div class="sub" style="color:' + ti.color + '">' + ti.text + ' · 总正确率 ' + s.accuracy + '%</div></div></div>';
      };
      $('growthUp').innerHTML = up.length ? up.map(rankRow).join('') : '<div class="muted">暂无明显进步的学生</div>';
      $('growthDown').innerHTML = down.length ? down.map(rankRow).join('') : '<div class="muted">暂无明显退步的学生</div>';
      document.querySelectorAll('[data-gkey]').forEach(function (el) {
        el.onclick = function () { sel.value = el.dataset.gkey; renderGrowthStudent(sel.value); };
      });
      // 横轴对照
      $('growthLegend').innerHTML = d.points.map(function (p, i) {
        return (i + 1) + '. ' + CS.esc(p.lesson_title ? p.lesson_title + ' · ' : '') + CS.esc(p.title) +
          '（' + p.students + ' 人作答）';
      }).join('<br>');
    } catch (e) { CS.toast('加载成长曲线失败：' + e.message); }
  }

  function classTrend(rates) {
    const vals = rates.filter(function (v) { return v != null; });
    if (vals.length < 4) return null;
    const mid = Math.floor(vals.length / 2);
    const avg = function (a) { return a.reduce(function (x, y) { return x + y; }, 0) / a.length; };
    return avg(vals.slice(mid)) - avg(vals.slice(0, mid));
  }

  function renderGrowthStudent(key) {
    if (!growthData) return;
    const s = growthData.students.find(function (x) { return x.key === key; });
    if (!s) return;
    const ti = trendInfo(s.trend);
    $('growthStuNote').innerHTML = '已答 ' + s.answered + ' 题 · 总正确率 ' + s.accuracy +
      '% · <span style="color:' + ti.color + ';font-weight:600">' + ti.text + '</span>';
    $('growthStuChart').innerHTML = svgLine(s.rates, growthData.points, '#0f766e');
  }

  $('growthStudent').onchange = function () { renderGrowthStudent(this.value); };
  $('btnGrowthReload').onclick = loadGrowth;

  $('btnLogin').onclick = async function () {
    try {
      const r = await CS.post('/api/auth/login', { user_id: $('loginId').value.trim(), password: $('loginPwd').value });
      CS.setToken(r.token);
      me = r.teacher;
      CS.toast('欢迎，' + (r.teacher.real_name || r.teacher.user_id));
      showDash();
    } catch (e) { CS.toast('登录失败：' + e.message); }
  };

  $('btnRegister').onclick = async function () {
    const uid = $('regId').value.trim();
    try {
      const r = await CS.post('/api/auth/register', {
        user_id: uid,
        password: $('regPwd').value,
        real_name: $('regName').value.trim(),
        school: $('regSchool').value.trim()
      });
      // 注册不再直接登录：等管理员批准后本人再登录
      CS.toast(r.message || '注册已提交，等待管理员审核');
      closeReg();
      ['regId', 'regName', 'regSchool', 'regPwd'].forEach(function (id) { $(id).value = ''; });
      $('loginId').value = uid;
      $('loginPwd').focus();
    } catch (e) { CS.toast('注册失败：' + e.message); }
  };

  $('btnLogout').onclick = function () {
    // 清掉文件直链的 HttpOnly cookie，退出后直接 URL 也打不开文件。
    fetch('/api/auth/logout', { method: 'POST', headers: CS.headers(), keepalive: true }).catch(function () {});
    if (live && live.stage_fullscreen) setLiveStageFlag(false);
    closeLiveStage();
    closeEditors();
    closeCertView();
    CS.setToken('');
    cur = null; live = null; lessons = []; materials = []; me = null; canUseProgramming = false;
    courseClasses = []; teacherClasses = []; liveClassId = '';
    scheduleData = null;
    certificates = []; certCategories = []; certFilterCat = '';
    certPendingFile = null;
    gradeClasses = []; gradeExams = []; gradeClassId = ''; gradeExamKey = '';
    gradeAnalysis = null; gradeTrend = null; gradeFilterText = '';
    gradeReqSeq++;
    mySuggestions = []; mySuggestPending = 0;
    adminSuggestions = []; adminSuggestPending = 0;
    if (certThumbObserver) { certThumbObserver.disconnect(); certThumbObserver = null; }
    Object.keys(certThumbUrls).forEach(function (id) { URL.revokeObjectURL(certThumbUrls[id]); });
    certThumbUrls = {};
    $('certPanel').classList.add('hidden');
    $('suggestPanel').classList.add('hidden');
    $('gradePanel').classList.add('hidden');
    $('grdImpMsg').textContent = '';
    $('certFile').value = '';
    $('certTitle').value = '';
    $('certCategory').value = '';
    paintCertDrop();
    setCertState('');
    $('suggestContent').value = '';
    updateSuggestCharCount();
    $('suggestSubmitState').textContent = '';
    if (typeof resetTeacherAiChat === 'function') resetTeacherAiChat();
    else if ($('aiChatMessages')) $('aiChatMessages').innerHTML = '';
    $('schedAlert').classList.remove('show');
    closeThemePanel();
    closePwdModal();
    themeData = null;
    themeLoaded = false;
    if (themeBackgroundUrl) revokeBlobUrl(themeBackgroundUrl);
    if (themeKeyUrl) revokeBlobUrl(themeKeyUrl);
    themeBackgroundUrl = ''; themeKeyUrl = '';
    applyPersonalization(null, '', '');
    $('profileModal').classList.remove('show');
    $('adminPanel').classList.add('hidden');
    $('stuImportPanel').classList.add('hidden');
    $('stuAdminPanel').classList.add('hidden');
    showAuth();
  };

  async function loadAll() {
    try {
      const data = await CS.api('/api/teacher/courses');
      courses = data.courses || [];
      const canCreateCourse = !!data.can_create_course && !(me && me.role === 'ADMIN');
      ['btnSideNew', 'btnHomeNew'].forEach(function (id) {
        const el = $(id);
        if (el) el.classList.toggle('hidden', !canCreateCourse);
      });
    } catch (e) {
      if (/未登录/.test(e.message)) { CS.setToken(''); showAuth(); return; }
      CS.toast('加载失败：' + e.message);
      return;
    }
    try {
      await loadSchedule();
    } catch (e) {
      if (/未登录/.test(e.message)) { CS.setToken(''); showAuth(); return; }
      scheduleData = null;
      renderScheduleCard();
      CS.toast('课表加载失败：' + e.message);
    }
    try {
      await loadCertificates();
    } catch (e) {
      if (/未登录/.test(e.message)) { CS.setToken(''); showAuth(); return; }
      certificates = [];
      certCategories = [];
      renderCertCard();
      CS.toast('证书加载失败：' + e.message);
    }
    if (!(me && me.role === 'ADMIN')) {
      try {
        await loadMySuggestions();
      } catch (e) {
        if (/未登录/.test(e.message)) { CS.setToken(''); showAuth(); return; }
        mySuggestions = []; mySuggestPending = 0;
        renderSuggestCard();
        CS.toast('建议记录加载失败：' + e.message);
      }
    }
    renderTabs();
    if (!courses.length) { $('editPanel').classList.add('hidden'); showHome(); return; }
    // 从课程编程题库返回时恢复原课程；AI 草稿预览链接带 course_id + open_material。
    const params = new URLSearchParams(location.search);
    const returnCourse = params.get('course_id') || params.get('course');
    if (returnCourse && courses.some(c => String(c.id) === returnCourse)) {
      await selectCourse(returnCourse);
      const nextTab = params.get('tab');
      if (nextTab && TABS.indexOf(nextTab) >= 0) switchTab(nextTab);
      const openMaterial = params.get('open_material');
      if (openMaterial) {
        const m = materials.find(x => String(x.id) === openMaterial);
        if (m) {
          curLessonId = m.lesson_id || '';
          renderLessons();
          renderMaterials();
          renderCourseBar();
          await openDeck(m);
          if (parseDraftMarker(m)) CS.toast('已打开 AI 草稿：先预览确认，无误后点「保存并发布」');
        } else {
          CS.toast('找不到要打开的课件材料：' + openMaterial);
        }
      }
      return;
    }
    showHome();
  }

  function courseCardSub(c) {
    return '章节 ' + (c.lesson_count || 0) + ' · 学生 ' + (c.student_count || 0) +
      ' · 班级 ' + (c.class_count || 0) + ' · 文件 ' + (c.file_count || 0);
  }

  function courseCardLast(c) {
    return c.last_live_at ? '最近上课 ' + CS.fmtTime(c.last_live_at) : '还没上过课';
  }

  const SUBJECT_ORDER = ['数学', '物理', '化学', '生物', '科学', '信息技术', '语文', '英语',
    '历史', '地理', '道德与法治', '体育', '音乐', '美术', '综合实践', '其他'];

  let sideFilter = '';
  let sideSubject = '';

  function subjectOf(c) {
    const s = c && c.subject ? String(c.subject).trim() : '';
    return s || '其他';
  }

  function subjectRank(k) {
    const i = SUBJECT_ORDER.indexOf(k);
    return i < 0 ? 99 : i;
  }

  /// 科目 chip：侧栏与首页工作台各渲染一份，共用同一个筛选状态
  function subjectChipsHtml() {
    const counts = {};
    courses.forEach(function (c) {
      const s = subjectOf(c);
      counts[s] = (counts[s] || 0) + 1;
    });
    const keys = Object.keys(counts).sort(function (a, b) {
      return subjectRank(a) - subjectRank(b) || a.localeCompare(b, 'zh');
    });
    let html = '<button class="subjchip' + (sideSubject ? '' : ' on') + '" data-s="">全部 <i>' +
      courses.length + '</i></button>';
    return html + keys.map(function (k) {
      return '<button class="subjchip' + (sideSubject === k ? ' on' : '') + '" data-s="' + CS.esc(k) + '">' +
        CS.esc(k) + ' <i>' + counts[k] + '</i></button>';
    }).join('');
  }

  function renderSubjectChips() {
    const html = subjectChipsHtml();
    ['sideSubjects', 'homeSubjects'].forEach(function (id) {
      const box = $(id);
      if (!box) return;
      box.innerHTML = html;
      box.querySelectorAll('button').forEach(function (b) {
        b.onclick = function () {
          sideSubject = b.dataset.s || '';
          renderTabs();
          renderHome();
        };
      });
    });
  }

  function renderTabs() {
    const now = cur ? cur.id : '';
    const raw = (sideFilter || '').trim();
    const q = raw.toLowerCase();
    let list = courses;
    if (sideSubject) list = list.filter(c => subjectOf(c) === sideSubject);
    if (q) list = list.filter(c => String(c.title || '').toLowerCase().indexOf(q) >= 0);
    $('tabs').innerHTML = list.map(function (c) {
      const on = now === c.id ? ' on' : '';
      return '<button type="button" class="sideitem' + on + '" data-id="' + CS.esc(c.id) + '"' + (on ? ' aria-current="true"' : '') + '>' +
        '<span class="si-t">' + CS.esc(c.title) +
        '<em class="si-subj">' + CS.esc(subjectOf(c)) + '</em>' +
        (c.visible === false ? '<em class="si-hide">隐藏</em>' : '') + '</span>' +
        '<span class="si-m">' + courseCardSub(c) + '</span>' +
        '<span class="si-m si-last">' + courseCardLast(c) + '</span></button>';
    }).join('') || '<div class="muted sideempty">' +
      (q ? '没有匹配「' + CS.esc(raw) + '」的课程'
        : (sideSubject ? '「' + CS.esc(sideSubject) + '」下还没有课程' : '还没有课程，点下面“新建课程”')) + '</div>';
    $('sideCount').textContent = list.length === courses.length
      ? String(courses.length) : list.length + ' / ' + courses.length;
    renderSubjectChips();
    $('tabs').querySelectorAll('button').forEach(function (b) {
      b.onclick = function () { selectCourse(b.dataset.id); };
    });
    const onEl = $('tabs').querySelector('.sideitem.on');
    if (onEl) onEl.scrollIntoView({ block: 'nearest' });
  }

  // ---------- 首页工作台（学习通式课程卡片墙） ----------
  const SUBJECT_COLORS = {
    '数学': ['#1f5d43', '#3f9a6e'], '物理': ['#17406b', '#2f7bb5'],
    '化学': ['#5e2b73', '#9b5cc0'], '生物': ['#1f6b34', '#4fa85f'],
    '科学': ['#245c4f', '#4b9382'], '信息技术': ['#0d4a54', '#1f8a99'],
    '语文': ['#7a2b33', '#b8553f'], '英语': ['#8a5200', '#c98a1f'],
    '历史': ['#5b3a23', '#90693c'], '地理': ['#2b4a6b', '#4d7fa8'],
    '道德与法治': ['#6b2c46', '#a35377'], '体育': ['#2d5f2d', '#5f9c3a'],
    '音乐': ['#4a2d6b', '#8a63b8'], '美术': ['#6b3a1f', '#b07a3a']
  };

  function subjectColors(s) {
    return SUBJECT_COLORS[s] || ['#33454a', '#5d7a80'];
  }

  // ---------------- 教师课表：上传、手动补节次、课前提醒 ----------------
  const SCHED_WEEK = ['', '周一', '周二', '周三', '周四', '周五', '周六', '周日'];
  const SCHED_FULL = ['', '星期一', '星期二', '星期三', '星期四', '星期五', '星期六', '星期日'];
  const SCHED_SOURCE = { excel: 'Excel 课表', image: '图片课表', manual: '手动课表' };
  const SCHED_SLOTS = [
    { label: '第1节', start: '08:00', end: '08:40' },
    { label: '第2节', start: '09:10', end: '09:50' },
    { label: '第3节', start: '10:05', end: '10:45' },
    { label: '第4节', start: '11:00', end: '11:40' },
    { label: '第5节', start: '14:05', end: '14:45' },
    { label: '第6节', start: '15:00', end: '15:40' },
    { label: '第7节', start: '15:55', end: '16:35' },
    { label: '第8节', start: '16:50', end: '17:30' },
    { label: '晚一', start: '19:00', end: '19:40' }
  ];
  const SCHED_PALETTE = [
    { name: '绿', color: '#2f6b4f' }, { name: '蓝', color: '#2f6f9f' },
    { name: '橙', color: '#b06a2e' }, { name: '紫', color: '#7655a3' },
    { name: '红', color: '#b0455a' }, { name: '青', color: '#2f8c86' },
    { name: '金', color: '#9d7b18' }, { name: '灰蓝', color: '#556b78' }
  ];

  function schedPad(n) { return String(n).padStart(2, '0'); }
  function schedDateKey(d) {
    return d.getFullYear() + '-' + schedPad(d.getMonth() + 1) + '-' + schedPad(d.getDate());
  }
  function schedWeekday(d) { return d.getDay() === 0 ? 7 : d.getDay(); }
  function schedMins(t) {
    const m = /^(\d{1,2}):(\d{2})$/.exec(String(t || '').trim());
    if (!m) return null;
    const h = Number(m[1]), mi = Number(m[2]);
    if (h > 23 || mi > 59) return null;
    return h * 60 + mi;
  }
  function schedClock(t) {
    const m = schedMins(t);
    return m == null ? '' : schedPad(Math.floor(m / 60)) + ':' + schedPad(m % 60);
  }
  function schedTimeText(e) {
    if (!e || !e.start_time) return '时间待补';
    return e.start_time + (e.end_time ? '–' + e.end_time : '');
  }
  function schedEntryKey(e) {
    return [e.weekday, e.start_time || '', e.title || ''].join('|');
  }
  function schedNextDate(e, now) {
    const m = schedMins(e.start_time);
    if (m == null) return null;
    const off = (Number(e.weekday || 1) - schedWeekday(now) + 7) % 7;
    const d = new Date(now.getFullYear(), now.getMonth(), now.getDate() + off,
      Math.floor(m / 60), m % 60, 0, 0);
    if (d.getTime() <= now.getTime()) d.setDate(d.getDate() + 7);
    return d;
  }
  function schedNextEntry(now) {
    const entries = (scheduleData && scheduleData.entries) || [];
    let best = null;
    entries.forEach(function (e) {
      const d = schedNextDate(e, now);
      if (!d) return;
      if (!best || d.getTime() < best.d.getTime()) best = { e: e, d: d };
    });
    return best;
  }
  function schedNextLabel(d, now) {
    const day0 = new Date(now.getFullYear(), now.getMonth(), now.getDate());
    const diff = Math.round((new Date(d.getFullYear(), d.getMonth(), d.getDate()) - day0) / 86400000);
    if (diff === 0) return '今天';
    if (diff === 1) return '明天';
    return SCHED_WEEK[schedWeekday(d)];
  }
  function schedSourceName(kind) { return SCHED_SOURCE[kind] || '课表'; }

  function renderScheduleCard() {
    const titleEl = $('schedTodayTitle');
    if (!titleEl) return;
    const subEl = $('schedTodaySub'), listEl = $('schedTodayList'), nextEl = $('schedNext');
    const now = new Date();
    const wd = schedWeekday(now), nowM = now.getHours() * 60 + now.getMinutes();
    const entries = (scheduleData && Array.isArray(scheduleData.entries)) ? scheduleData.entries : [];
    const today = entries.filter(function (e) { return Number(e.weekday) === wd; })
      .slice().sort(function (a, b) {
        return (schedMins(a.start_time) == null ? 9999 : schedMins(a.start_time)) -
          (schedMins(b.start_time) == null ? 9999 : schedMins(b.start_time));
      });
    const current = today.find(function (e) {
      const s = schedMins(e.start_time), en = schedMins(e.end_time);
      return s != null && en != null && nowM >= s && nowM < en;
    });
    const next = schedNextEntry(now);

    if (!scheduleData) {
      titleEl.textContent = '还没有课表';
      subEl.textContent = '上传 Excel 或课表图片，按上课时间提醒你';
      listEl.innerHTML = '';
      nextEl.textContent = '';
      updateSchedNotifyButtons();
      return;
    }
    if (!entries.length) {
      titleEl.textContent = '课表已保存，还缺上课时间';
      subEl.textContent = '图片课表可到管理页点“识别图片成课表”，识别后逐格修改';
      listEl.innerHTML = '';
      nextEl.textContent = schedSourceName(scheduleData.source_kind) + ' · ' + (scheduleData.title || '我的课表');
      updateSchedNotifyButtons();
      return;
    }
    if (current) {
      titleEl.textContent = '正在上课：' + current.title;
      subEl.textContent = schedTimeText(current) + (current.location ? ' · ' + current.location : '') +
        (current.class_name ? ' · ' + current.class_name : '');
    } else if (today.length) {
      titleEl.textContent = '今天有 ' + today.length + ' 节课';
      subEl.textContent = '课前 ' + (scheduleData.remind_minutes || 0) + ' 分钟提醒 · ' +
        (scheduleData.title || '我的课表');
    } else {
      titleEl.textContent = '今天没有课';
      subEl.textContent = '下一节课会在这里提醒你 · ' + (scheduleData.title || '我的课表');
    }
    listEl.innerHTML = today.slice(0, 4).map(function (e) {
      return '<span class="schedchip"><b>' + CS.esc(e.start_time || '待补') + '</b>' +
        '<span class="schedchipt">' + CS.esc(e.title) + '</span>' +
        (e.location ? '<em>' + CS.esc(e.location) + '</em>' : '') + '</span>';
    }).join('');
    if (current) {
      nextEl.textContent = '本节 ' + schedTimeText(current) +
        (current.location ? ' · ' + current.location : '');
    } else if (next) {
      nextEl.textContent = '下一节：' + schedNextLabel(next.d, now) + ' ' + next.e.start_time +
        ' · ' + next.e.title + (next.e.location ? ' · ' + next.e.location : '');
    } else {
      nextEl.textContent = '所有节次都缺开始时间，补上后自动排提醒';
    }
    updateSchedNotifyButtons();
  }

  function setSchedRemind(v) {
    const sel = $('schedRemind');
    if (!sel) return;
    const value = String(v == null ? 15 : v);
    if (!Array.prototype.some.call(sel.options, function (o) { return o.value === value; })) {
      const opt = document.createElement('option');
      opt.value = value;
      opt.textContent = '提前 ' + value + ' 分钟';
      sel.appendChild(opt);
    }
    sel.value = value;
  }

  function schedCloneEntries(list) {
    return (Array.isArray(list) ? list : []).map(function (e) {
      return {
        weekday: Number(e.weekday) || 1,
        start_time: e.start_time || '',
        end_time: e.end_time || '',
        title: e.title || '',
        location: e.location || '',
        class_name: e.class_name || '',
        note: e.note || '',
        period: e.period || '',
        color: e.color || ''
      };
    });
  }

  function schedSlotOfEntry(e) {
    const period = String(e.period || '');
    let m = /第\s*(\d{1,2})\s*节/.exec(period);
    if (!m) m = /^\s*(\d{1,2})\s*(?:节|$|-)/.exec(period);
    if (m) {
      const n = Number(m[1]) - 1;
      if (n >= 0 && n < SCHED_SLOTS.length) return n;
    }
    if (/晚/.test(period)) return SCHED_SLOTS.length - 1;
    const mins = schedMins(e.start_time);
    if (mins == null) return 0;
    let best = 0, diff = 1e9;
    SCHED_SLOTS.forEach(function (slot, i) {
      const d = Math.abs((schedMins(slot.start) || 0) - mins);
      if (d < diff) { diff = d; best = i; }
    });
    return best;
  }

  function schedHashColor(title) {
    let h = 0;
    String(title || '').split('').forEach(function (ch) {
      h = ((h << 5) - h + ch.charCodeAt(0)) | 0;
    });
    return SCHED_PALETTE[Math.abs(h) % SCHED_PALETTE.length].color;
  }

  function schedEntryColor(e) {
    return (e && /^#[0-9a-f]{6}$/i.test(e.color || '')) ? e.color : schedHashColor(e && e.title);
  }

  function schedTint(hex, alpha) {
    const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex || '');
    if (!m) return 'rgba(47,107,79,' + alpha + ')';
    return 'rgba(' + parseInt(m[1], 16) + ',' + parseInt(m[2], 16) + ',' +
      parseInt(m[3], 16) + ',' + alpha + ')';
  }

  function schedEntryTime(e) {
    if (e.start_time) return e.start_time + (e.end_time ? '–' + e.end_time : '');
    return '时间待定';
  }

  function renderScheduleGrid() {
    const body = $('schedWeekBody');
    if (!body) return;
    const list = schedDraft;
    let html = '';
    SCHED_SLOTS.forEach(function (slot, si) {
      html += '<tr><th class="schedslotth"><b>' + CS.esc(slot.label) + '</b><span>' +
        CS.esc(slot.start) + '</span></th>';
      for (let day = 1; day <= 7; day++) {
        const cellItems = [];
        list.forEach(function (e, idx) {
          if (Number(e.weekday) === day && schedSlotOfEntry(e) === si) cellItems.push({ e: e, idx: idx });
        });
        html += '<td class="schedweekcell' + (cellItems.length ? ' filled' : '') +
          '" data-day="' + day + '" data-slot="' + si + '">';
        cellItems.forEach(function (item) {
          const e = item.e;
          const color = schedEntryColor(e);
          const sub = [e.class_name, e.location].filter(Boolean).join(' · ');
          html += '<button class="schedcourse" type="button" data-idx="' + item.idx + '"' +
            ' style="background:' + schedTint(color, '.14') + ';border-left-color:' + color + '"' +
            ' title="' + CS.esc((e.title || '') + ' ' + schedEntryTime(e) + (e.note ? ' · ' + e.note : '')) + '">' +
            '<b>' + CS.esc(e.title || '未命名课程') + '</b>' +
            '<span>' + CS.esc(schedEntryTime(e)) + '</span>' +
            (sub ? '<em>' + CS.esc(sub) + '</em>' : '') +
            '</button>';
        });
        html += '<button class="schedaddcell" type="button" data-add="1" data-day="' + day +
          '" data-slot="' + si + '" aria-label="添加课程">＋</button></td>';
      }
      html += '</tr>';
    });
    body.innerHTML = html;
    $('schedEmpty').classList.toggle('hidden', list.length > 0);
    $('schedGridMeta').textContent = list.length
      ? '已排 ' + list.length + ' 节 · 点格子编辑'
      : '还没有课程 · 点空白格子添加';
    renderSchedLegend();
  }

  function renderSchedLegend() {
    const el = $('schedLegend');
    if (!el) return;
    const seen = {};
    const items = [];
    schedDraft.forEach(function (e) {
      const color = schedEntryColor(e);
      const key = color + '|' + (e.title || '');
      if (seen[key]) return;
      seen[key] = 1;
      items.push({ color: color, title: e.title || '未命名' });
    });
    const shown = items.slice(0, 10);
    el.innerHTML = shown.map(function (it) {
      return '<span class="schedlegenditem"><i style="background:' + it.color + '"></i><span>' +
        CS.esc(it.title) + '</span></span>';
    }).join('') + (items.length > 10 ? '<span class="schedlegendmore">+' + (items.length - 10) + '</span>' : '');
  }

  function renderSchedulePanel() {
    if (!$('schedulePanel')) return;
    const has = !!scheduleData;
    $('btnSchedDelete').disabled = !has;
    $('schedTitle').value = has ? (scheduleData.title || '') : '';
    const kind = has ? schedSourceName(scheduleData.source_kind) : '未上传';
    $('schedKindTag').textContent = kind;
    $('schedPanelMeta').textContent = has
      ? kind + (scheduleData.original_name ? ' · ' + scheduleData.original_name : '') +
        ' · 更新于 ' + CS.fmtTime(scheduleData.updated_at)
      : '还没有上传课表';
    if (!has) {
      $('schedTitle').value = '我的课表';
      $('schedPanelMeta').textContent = '还没有上传课表';
    }
    setSchedRemind(has ? scheduleData.remind_minutes : 15);
    $('schedUploadState').textContent = has ? '已保存，可重新上传覆盖' : '未上传课表';
    $('schedUploadState').className = 'scheduploadstate';

    const showFile = !!(has && scheduleData.has_file);
    $('schedPreviewWrap').classList.toggle('hidden', !showFile);
    $('btnSchedDownload').classList.toggle('hidden', !showFile);
    if (showFile) {
      $('schedPreviewName').textContent = (scheduleData.original_name || '课表') +
        ' · ' + CS.fmtSize(scheduleData.file_size);
      const isImg = scheduleData.source_kind === 'image';
      $('schedPreviewImg').classList.toggle('hidden', !isImg);
      $('schedPreviewFile').classList.toggle('hidden', isImg);
      if (isImg) {
        loadSchedulePreview();
      } else {
        $('schedPreviewFile').innerHTML = '<b>Excel 已解析</b><span>共 ' +
          ((scheduleData.entries || []).length) + ' 节，可在周课表里调整</span>';
      }
    }
    const canOcr = !!(has && scheduleData.source_kind === 'image' && scheduleData.has_file);
    $('btnSchedOcr').disabled = !canOcr || schedOcrBusy;
    $('btnSchedOcr').textContent = schedOcrBusy ? '识别中…' : '识别图片成课表';
    if (!schedOcrBusy) $('schedOcrState').textContent = '';
    schedDraft = has ? schedCloneEntries(scheduleData.entries) : [];
    schedDirty = false;
    renderScheduleGrid();
    schedSaveState('saved', has ? '已保存，可继续编辑' : '保存后生成课表');
  }

  function schedSaveState(mode, text) {
    const el = $('schedSaveState');
    if (!el) return;
    el.textContent = text;
    el.className = mode || '';
  }

  function markSchedDirty() {
    schedDirty = true;
    schedSaveState('dirty', '有未保存的修改');
  }

  function schedFillSlotSelect() {
    const sel = $('schedCellSlot');
    sel.innerHTML = SCHED_SLOTS.map(function (slot, i) {
      return '<option value="' + i + '">' + CS.esc(slot.label + '　' + slot.start + '–' + slot.end) + '</option>';
    }).join('');
    sel.setAttribute('data-prev', sel.value);
  }

  function renderSchedSwatches() {
    const box = $('schedSwatches');
    if (!box || box.getAttribute('data-built') === '1') return;
    box.setAttribute('data-built', '1');
    box.innerHTML = '<button type="button" class="schedswatch auto" data-color="" title="按课程名自动配色">自动</button>' +
      SCHED_PALETTE.map(function (p) {
        return '<button type="button" class="schedswatch" data-color="' + p.color +
          '" title="' + p.name + '" style="background:' + p.color + '"></button>';
      }).join('');
    box.addEventListener('click', function (ev) {
      const btn = ev.target.closest('[data-color]');
      if (!btn) return;
      schedSelectedColor = btn.getAttribute('data-color') || '';
      box.querySelectorAll('.schedswatch').forEach(function (b) {
        b.classList.toggle('on', (b.getAttribute('data-color') || '') === schedSelectedColor);
      });
    });
  }

  function schedSlotDefaults(slot) {
    const s = SCHED_SLOTS[Math.max(0, Math.min(SCHED_SLOTS.length - 1, slot))];
    return { start: s.start, end: s.end, label: s.label };
  }

  function openSchedCell(idx, day, slot) {
    schedEditIndex = Number.isInteger(idx) ? idx : -1;
    schedEditNew = schedEditIndex < 0;
    let e;
    if (schedEditNew) {
      const def = schedSlotDefaults(slot);
      e = {
        weekday: Number(day) || schedWeekday(new Date()),
        start_time: def.start, end_time: def.end, title: '',
        location: '', class_name: '', note: '', period: def.label, color: ''
      };
    } else {
      e = schedDraft[schedEditIndex];
    }
    $('schedCellTitle').textContent = schedEditNew ? '添加课程' : '编辑课程';
    $('schedCellCourse').value = e.title || '';
    $('schedCellDay').value = String(Number(e.weekday) || 1);
    schedFillSlotSelect();
    $('schedCellSlot').value = String(schedSlotOfEntry(e));
    $('schedCellSlot').setAttribute('data-prev', $('schedCellSlot').value);
    $('schedCellStart').value = schedClock(e.start_time);
    $('schedCellEnd').value = schedClock(e.end_time);
    $('schedCellRoom').value = e.location || '';
    $('schedCellClass').value = e.class_name || '';
    $('schedCellNote').value = e.note || '';
    schedSelectedColor = e.color || '';
    renderSchedSwatches();
    $('schedSwatches').querySelectorAll('.schedswatch').forEach(function (b) {
      b.classList.toggle('on', (b.getAttribute('data-color') || '') === schedSelectedColor);
    });
    $('btnSchedCellDelete').classList.toggle('hidden', schedEditNew);
    $('schedCellErr').textContent = '';
    $('schedCellModal').classList.add('show');
    setTimeout(function () { $('schedCellCourse').focus(); }, 40);
  }

  function closeSchedCell() {
    $('schedCellModal').classList.remove('show');
    schedEditIndex = -1;
    schedEditNew = false;
    $('schedCellErr').textContent = '';
  }

  $('schedCellSlot').addEventListener('change', function () {
    const prev = Number(this.getAttribute('data-prev'));
    const slot = Number(this.value);
    const old = schedSlotDefaults(prev), next = schedSlotDefaults(slot);
    if (schedEditNew || ($('schedCellStart').value === old.start && $('schedCellEnd').value === old.end)) {
      $('schedCellStart').value = next.start;
      $('schedCellEnd').value = next.end;
    }
    this.setAttribute('data-prev', String(slot));
  });

  function saveSchedCell() {
    const title = $('schedCellCourse').value.trim();
    const start = $('schedCellStart').value;
    const end = $('schedCellEnd').value;
    const slot = Number($('schedCellSlot').value);
    if (!title) { $('schedCellErr').textContent = '请填写课程名称'; $('schedCellCourse').focus(); return; }
    if ((start && !end) || (!start && end)) { $('schedCellErr').textContent = '开始和结束时间要一起填'; return; }
    if (start && end && start >= end) { $('schedCellErr').textContent = '开始时间要早于结束时间'; return; }
    const e = {
      weekday: Number($('schedCellDay').value) || 1,
      start_time: start,
      end_time: end,
      title: title,
      location: $('schedCellRoom').value.trim(),
      class_name: $('schedCellClass').value.trim(),
      note: $('schedCellNote').value.trim(),
      period: SCHED_SLOTS[slot] ? SCHED_SLOTS[slot].label : '',
      color: schedSelectedColor
    };
    if (schedEditNew) schedDraft.push(e);
    else schedDraft[schedEditIndex] = e;
    closeSchedCell();
    renderScheduleGrid();
    markSchedDirty();
  }

  function deleteSchedCell() {
    if (!schedEditNew && schedEditIndex >= 0) {
      schedDraft.splice(schedEditIndex, 1);
      closeSchedCell();
      renderScheduleGrid();
      markSchedDirty();
    } else {
      closeSchedCell();
    }
  }

  // ---------------- 课表图片识别（浏览器本地 OCR，不上传第三方） ----------------
  function schedOcrSay(text, mode) {
    const el = $('schedOcrState');
    if (!el) return;
    el.textContent = text || '';
    el.className = 'scheduploadstate schedocrstate' + (mode ? ' ' + mode : '');
  }

  function schedImageFromBlob(blob) {
    return new Promise(function (resolve, reject) {
      const url = URL.createObjectURL(blob);
      const img = new Image();
      img.onload = function () { URL.revokeObjectURL(url); resolve(img); };
      img.onerror = function () { URL.revokeObjectURL(url); reject(new Error('图片无法读取')); };
      img.src = url;
    });
  }

  async function schedGetWorker() {
    if (schedWorker) return schedWorker;
    if (!window.Tesseract) throw new Error('OCR 组件还没加载好，请刷新页面再试');
    schedWorker = await Tesseract.createWorker('chi_sim', 1, {
      workerPath: '/static/ocr/worker.min.js',
      corePath: '/static/ocr/tesseract-core-simd-lstm.wasm.js',
      langPath: '/static/ocr/lang',
      logger: function (m) {
        if (m.status && typeof m.progress === 'number') {
          schedOcrSay(m.status + ' ' + Math.round(m.progress * 100) + '%');
        }
      }
    });
    await schedWorker.setParameters({
      tessedit_pageseg_mode: Tesseract.PSM.SPARSE_TEXT,
      preserve_interword_spaces: '1'
    });
    return schedWorker;
  }

  function schedCanvasFromImage(img) {
    let w = img.naturalWidth || img.width, h = img.naturalHeight || img.height;
    const maxSide = 1900;
    const scale = Math.min(1, maxSide / Math.max(w, h));
    w = Math.max(1, Math.round(w * scale));
    h = Math.max(1, Math.round(h * scale));
    const cv = document.createElement('canvas');
    cv.width = w; cv.height = h;
    const cx = cv.getContext('2d', { willReadFrequently: true });
    cx.fillStyle = '#fff';
    cx.fillRect(0, 0, w, h);
    cx.drawImage(img, 0, 0, w, h);
    return { canvas: cv, ctx: cx, w: w, h: h };
  }

  function schedVerticalCandidates(ctx, w, h) {
    const data = ctx.getImageData(0, 0, w, h).data;
    const y0 = Math.floor(h * 0.08), y1 = Math.floor(h * 0.92);
    const step = Math.max(1, Math.floor((y1 - y0) / 500));
    const cov = new Float32Array(w);
    for (let x = 2; x < w - 1; x++) {
      let hit = 0, total = 0;
      for (let y = y0; y < y1; y += step) {
        const i = (y * w + x) * 4, j = (y * w + x - 2) * 4;
        const diff = Math.abs(data[i] - data[j]) + Math.abs(data[i + 1] - data[j + 1]) +
          Math.abs(data[i + 2] - data[j + 2]);
        if (diff > 48) hit++;
        total++;
      }
      cov[x] = hit / Math.max(1, total);
    }
    const raw = [];
    for (let x = 3; x < w - 3; x++) {
      if (cov[x] > 0.48 && cov[x] >= cov[x - 1] && cov[x] >= cov[x + 1]) {
        raw.push({ x: x, score: cov[x] });
      }
    }
    const groups = [];
    raw.forEach(function (c) {
      const g = groups[groups.length - 1];
      if (g && c.x - g[g.length - 1].x <= 7) g.push(c);
      else groups.push([c]);
    });
    const peaks = groups.map(function (g) {
      let best = g[0];
      g.forEach(function (c) { if (c.score > best.score) best = c; });
      return best.x;
    });
    if (peaks.length && peaks[0] > 8) peaks.unshift(0);
    if (peaks.length && peaks[peaks.length - 1] < w - 8) peaks.push(w - 1);
    return peaks;
  }

  function schedHorizontalCandidates(ctx, w, h) {
    const data = ctx.getImageData(0, 0, w, h).data;
    const x0 = Math.floor(w * 0.1), x1 = Math.floor(w * 0.94);
    const step = Math.max(1, Math.floor((x1 - x0) / 700));
    const cov = new Float32Array(h);
    for (let y = 2; y < h - 1; y++) {
      let hit = 0, total = 0;
      for (let x = x0; x < x1; x += step) {
        const i = (y * w + x) * 4, j = ((y - 2) * w + x) * 4;
        const diff = Math.abs(data[i] - data[j]) + Math.abs(data[i + 1] - data[j + 1]) +
          Math.abs(data[i + 2] - data[j + 2]);
        if (diff > 48) hit++;
        total++;
      }
      cov[y] = hit / Math.max(1, total);
    }
    const raw = [];
    for (let y = 3; y < h - 3; y++) {
      if (cov[y] > 0.46 && cov[y] >= cov[y - 1] && cov[y] >= cov[y + 1]) {
        raw.push({ y: y, score: cov[y] });
      }
    }
    const groups = [];
    raw.forEach(function (c) {
      const g = groups[groups.length - 1];
      if (g && c.y - g[g.length - 1].y <= 7) g.push(c);
      else groups.push([c]);
    });
    return groups.map(function (g) {
      let best = g[0];
      g.forEach(function (c) { if (c.score > best.score) best = c; });
      return best.y;
    });
  }

  function schedWeekdayOfHeader(text) {
    const m = /星期([一二三四五六日天])/.exec(String(text || ''));
    if (!m) return null;
    return { '一': 1, '二': 2, '三': 3, '四': 4, '五': 5, '六': 6, '日': 7, '天': 7 }[m[1]] || null;
  }

  function schedCellStats(ctx, x0, x1, y0, y1) {
    const data = ctx.getImageData(x0, y0, Math.max(1, x1 - x0), Math.max(1, y1 - y0)).data;
    let color = 0, dark = 0, total = 0, sr = 0, sg = 0, sb = 0;
    for (let i = 0; i < data.length; i += 8) {
      const r = data[i], g = data[i + 1], b = data[i + 2];
      const mx = Math.max(r, g, b), mn = Math.min(r, g, b);
      const lum = r * .299 + g * .587 + b * .114;
      if (mx - mn > 18 && mx > 125 && lum > 135) {
        color++; sr += r; sg += g; sb += b;
      }
      if (lum < 132) dark++;
      total++;
    }
    return {
      colorRatio: color / Math.max(1, total),
      darkRatio: dark / Math.max(1, total),
      hasColor: color / Math.max(1, total) > 0.1,
      hasText: dark / Math.max(1, total) > 0.018,
      avg: color ? [Math.round(sr / color), Math.round(sg / color), Math.round(sb / color)] : null
    };
  }

  function schedRgbHsl(r, g, b) {
    r /= 255; g /= 255; b /= 255;
    const mx = Math.max(r, g, b), mn = Math.min(r, g, b), d = mx - mn;
    const l = (mx + mn) / 2;
    if (d === 0) return { h: 0, s: 0, l: l };
    const s = d / (1 - Math.abs(2 * l - 1));
    let h;
    if (mx === r) h = ((g - b) / d) % 6;
    else if (mx === g) h = (b - r) / d + 2;
    else h = (r - g) / d + 4;
    h *= 60;
    if (h < 0) h += 360;
    return { h: h, s: s, l: l };
  }

  function schedHexHsl(hex) {
    const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(hex || '');
    if (!m) return { h: 0, s: 0, l: 0 };
    return schedRgbHsl(parseInt(m[1], 16), parseInt(m[2], 16), parseInt(m[3], 16));
  }

  function schedNearestPalette(rgb) {
    if (!rgb) return '';
    const src = schedRgbHsl(rgb[0], rgb[1], rgb[2]);
    let best = SCHED_PALETTE[0].color, dist = 1e9;
    SCHED_PALETTE.forEach(function (p) {
      const t = schedHexHsl(p.color);
      let dh = Math.abs(src.h - t.h);
      if (dh > 180) dh = 360 - dh;
      const ds = Math.abs(src.s - t.s), dl = Math.abs(src.l - t.l);
      const d = (dh / 180) * (dh / 180) + ds * ds * .10 + dl * dl * .04;
      if (d < dist) { dist = d; best = p.color; }
    });
    return best;
  }

  function schedCleanOcrText(raw) {
    return String(raw || '')
      .replace(/\s+/g, '')
      .replace(/[|｜]/g, '')
      .replace(/[–－]/g, '—')
      .replace(/^[·.、]+/, '')
      .trim();
  }

  function schedOcrCellCanvas(ctx, x0, y0, x1, y1) {
    const w = Math.max(1, x1 - x0), h = Math.max(1, y1 - y0);
    const scale = Math.max(1.8, Math.min(3.2, 780 / w));
    const pad = 12;
    const cv = document.createElement('canvas');
    cv.width = Math.round(w * scale + pad * 2);
    cv.height = Math.round(h * scale + pad * 2);
    const cx = cv.getContext('2d', { willReadFrequently: true });
    cx.fillStyle = '#fff';
    cx.fillRect(0, 0, cv.width, cv.height);
    cx.drawImage(ctx.canvas, x0, y0, w, h, pad, pad, w * scale, h * scale);
    const im = cx.getImageData(0, 0, cv.width, cv.height);
    const d = im.data;
    for (let i = 0; i < d.length; i += 4) {
      const g = d[i] * .299 + d[i + 1] * .587 + d[i + 2] * .114;
      const v = g > 166 ? 255 : 0;
      d[i] = d[i + 1] = d[i + 2] = v;
      d[i + 3] = 255;
    }
    cx.putImageData(im, 0, 0);
    return cv;
  }

  function schedParseTimeLabel(text) {
    const norm = String(text || '').replace(/：/g, ':').replace(/．/g, '.');
    const found = [];
    const re = /(\d{1,2})\s*[:.]\s*(\d{2})/g;
    let m;
    while ((m = re.exec(norm)) && found.length < 2) {
      let h = Number(m[1]), mi = Number(m[2]);
      if (!(h >= 0 && h <= 23 && mi >= 0 && mi <= 59)) continue;
      if ((/下午|晚上/.test(norm)) && h > 0 && h < 12) h += 12;
      found.push(schedPad(h) + ':' + schedPad(mi));
    }
    return found;
  }

  async function schedOcrSchedule(blob) {
    const img = await schedImageFromBlob(blob);
    const page = schedCanvasFromImage(img);
    const ctx = page.ctx, w = page.w, h = page.h;
    const worker = await schedGetWorker();
    schedOcrSay('正在读课表结构…');
    await worker.setParameters({ tessedit_pageseg_mode: Tesseract.PSM.SPARSE_TEXT, preserve_interword_spaces: '1' });
    const whole = await worker.recognize(page.canvas);
    const lines = (whole.data && whole.data.lines) || [];
    const headers = [];
    lines.forEach(function (l) {
      const wd = schedWeekdayOfHeader(l.text);
      if (!wd) return;
      const x0 = l.bbox.x0, x1 = l.bbox.x1;
      headers.push({ weekday: wd, center: (x0 + x1) / 2, y1: l.bbox.y1 });
    });
    headers.sort(function (a, b) { return a.center - b.center; });
    if (headers.length < 3) throw new Error('没找到星期表头，请上传清晰的课表图片');
    const vpeaks = schedVerticalCandidates(ctx, w, h);
    if (vpeaks.length < 3) throw new Error('没找到课表竖线，请换一张更清晰的图片');
    const dayCols = [];
    headers.forEach(function (hd) {
      let left = 0, right = w - 1;
      vpeaks.forEach(function (x) {
        if (x <= hd.center - 8 && x > left) left = x;
        if (x >= hd.center + 8 && x < right) right = x;
      });
      if (right - left < 45) {
        left = Math.max(0, hd.center - 120);
        right = Math.min(w - 1, hd.center + 120);
      }
      dayCols.push({ weekday: hd.weekday, left: left, right: right, center: hd.center });
    });
    const gridTop = Math.max.apply(null, headers.map(function (x) { return x.y1; })) + 7;
    let gridBottom = Math.floor(h * 0.9);
    lines.forEach(function (l) {
      if (/图例|备注/.test(l.text)) gridBottom = Math.min(gridBottom, l.bbox.y0 - 8);
    });
    const hcands = schedHorizontalCandidates(ctx, w, h);
    const ys = [gridTop];
    hcands.forEach(function (y) { if (y > gridTop + 8 && y < gridBottom - 8) ys.push(y); });
    ys.push(gridBottom);
    ys.sort(function (a, b) { return a - b; });
    const leftLimit = dayCols[0].left;
    const timeLabels = [];
    lines.forEach(function (l) {
      if (l.bbox.x0 >= leftLimit) return;
      const yc = (l.bbox.y0 + l.bbox.y1) / 2;
      const parts = schedParseTimeLabel(l.text);
      if (parts.length) timeLabels.push({ y: yc, text: l.text, start: parts[0], end: parts[1] || '' });
    });
    const bands = [];
    for (let i = 1; i < ys.length; i++) {
      const top = ys[i - 1], bottom = ys[i];
      if (bottom - top < 40) continue;
      let content = false, avg = null;
      dayCols.forEach(function (c) {
        const st = schedCellStats(ctx, c.left + 5, c.right - 5, top + 4, bottom - 4);
        if (st.hasColor || st.hasText) content = true;
        if (st.hasColor && !avg) avg = st.avg;
      });
      if (!content) {
        const hasTime = timeLabels.some(function (t) {
          return t.y >= top - 4 && t.y <= bottom + 4;
        });
        if (hasTime) content = true;
      }
      if (!content) continue;
      bands.push({ top: top, bottom: bottom, color: schedNearestPalette(avg) });
    }
    const entries = [];
    await worker.setParameters({ tessedit_pageseg_mode: Tesseract.PSM.SINGLE_LINE, preserve_interword_spaces: '0' });
    for (let bi = 0; bi < bands.length && entries.length < 300; bi++) {
      const band = bands[bi];
      const def = schedSlotDefaults(bi);
      let start = def.start, end = def.end;
      const label = timeLabels.find(function (t) {
        return t.y >= band.top - 6 && t.y <= band.bottom + 6;
      });
      if (label) {
        start = label.start || start;
        end = label.end || end;
      }
      const period = SCHED_SLOTS[bi] ? SCHED_SLOTS[bi].label : ('第' + (bi + 1) + '节');
      for (let ci = 0; ci < dayCols.length; ci++) {
        const c = dayCols[ci];
        const st = schedCellStats(ctx, c.left + 6, c.right - 6, band.top + 4, band.bottom - 4);
        if (!st.hasColor && !st.hasText) continue;
        schedOcrSay('识别第 ' + (bi + 1) + ' 节 · ' + SCHED_WEEK[c.weekday] + '…');
        const cell = schedOcrCellCanvas(ctx, c.left + 3, band.top + 2, c.right - 3, band.bottom - 2);
        const res = await worker.recognize(cell);
        let text = schedCleanOcrText(res.data && res.data.text);
        if (!text.replace(/[^\u4e00-\u9fa5A-Za-z0-9]/g, '').length) text = '';
        if (!text && !st.hasColor) continue;
        entries.push({
          weekday: c.weekday,
          start_time: start,
          end_time: end,
          title: text || '待编辑课程',
          location: '',
          class_name: '',
          note: text ? '图片识别，请核对' : '识别未出文字，请编辑',
          period: period,
          color: schedNearestPalette(st.avg) || band.color || ''
        });
      }
    }
    await worker.setParameters({ tessedit_pageseg_mode: Tesseract.PSM.SPARSE_TEXT });
    return entries;
  }

  async function runScheduleOcr() {
    if (schedOcrBusy) return;
    if (!scheduleData || scheduleData.source_kind !== 'image' || !scheduleData.has_file) {
      CS.toast('先上传一张课表图片');
      return;
    }
    if (schedDraft.length && !(await CS.confirm({
      title: '用识别结果替换当前课表？',
      body: '识别会生成新的周课表草稿，当前格子里未保存的内容会被替换。',
      okText: '开始识别',
      danger: true
    }))) return;
    schedOcrBusy = true;
    $('btnSchedOcr').disabled = true;
    $('btnSchedOcr').textContent = '识别中…';
    schedOcrSay('准备识别…');
    try {
      const res = await fetch('/api/teacher/schedule/raw', { headers: { Authorization: 'Bearer ' + CS.token() } });
      if (!res.ok) throw new Error('原图读取失败 HTTP ' + res.status);
      const blob = await res.blob();
      if (!/^image\//.test(blob.type || '')) throw new Error('当前文件不是图片');
      const entries = await schedOcrSchedule(blob);
      if (!entries.length) throw new Error('没有识别到课程格子，请换一张更清晰的图片，或手动编辑');
      schedDraft = entries;
      schedDirty = true;
      renderScheduleGrid();
      schedSaveState('dirty', '识别完成，检查后保存');
      schedOcrSay('识别完成：' + entries.length + ' 节。请逐格核对后点“保存课表”。', 'ok');
      CS.toast('识别完成，共 ' + entries.length + ' 节');
    } catch (e) {
      schedOcrSay('识别失败：' + e.message, 'err');
      CS.toast('识别失败：' + e.message);
    } finally {
      schedOcrBusy = false;
      $('btnSchedOcr').disabled = false;
      $('btnSchedOcr').textContent = '识别图片成课表';
    }
  }

  async function loadSchedule() {
    if (!CS.token()) { scheduleData = null; renderScheduleCard(); return; }
    const d = await CS.api('/api/teacher/schedule');
    scheduleData = d.schedule || null;
    renderScheduleCard();
    if (!$('schedulePanel').classList.contains('hidden')) renderSchedulePanel();
    syncSchedReminder();
  }

  async function loadSchedulePreview() {
    if (!scheduleData || !scheduleData.has_file) return;
    const key = String(scheduleData.updated_at || '') + '|' + (scheduleData.original_name || '');
    const img = $('schedPreviewImg');
    if (key === schedulePreviewKey && schedulePreviewUrl) { img.src = schedulePreviewUrl; return; }
    try {
      const res = await fetch('/api/teacher/schedule/raw', { headers: { Authorization: 'Bearer ' + CS.token() } });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const blob = await res.blob();
      if (!/^image\//.test(blob.type || '')) throw new Error('不是图片');
      if (schedulePreviewUrl) URL.revokeObjectURL(schedulePreviewUrl);
      schedulePreviewUrl = URL.createObjectURL(blob);
      schedulePreviewKey = key;
      img.src = schedulePreviewUrl;
      img.classList.remove('hidden');
      $('schedPreviewFile').classList.add('hidden');
    } catch (e) {
      img.classList.add('hidden');
      $('schedPreviewFile').classList.remove('hidden');
      $('schedPreviewFile').innerHTML = '<b>原图加载失败</b><span>可点“下载原文件”查看</span>';
    }
  }

  async function downloadScheduleFile() {
    if (!scheduleData || !scheduleData.has_file) return;
    try {
      const res = await fetch('/api/teacher/schedule/raw?download=true',
        { headers: { Authorization: 'Bearer ' + CS.token() } });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const blob = await res.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = scheduleData.original_name || '课表';
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(function () { URL.revokeObjectURL(url); }, 1500);
    } catch (e) { CS.toast('下载失败：' + e.message); }
  }

  async function uploadScheduleFile(file) {
    if (!file) return;
    if (file.size > 20 * 1024 * 1024) { CS.toast('文件太大，上限 20MB'); return; }
    const state = $('schedUploadState');
    state.textContent = '正在上传并解析…';
    state.className = 'scheduploadstate';
    const fd = new FormData();
    fd.append('file', file, file.name);
    const title = $('schedTitle').value.trim();
    if (title) fd.append('title', title);
    try {
      const d = await CS.api('/api/teacher/schedule/upload', { method: 'POST', body: fd });
      scheduleData = d.schedule || null;
      schedulePreviewKey = '';
      renderScheduleCard();
      renderSchedulePanel();
      state.textContent = d.schedule && d.schedule.source_kind === 'image'
        ? '图片已保存。点周课表右上角“识别图片成课表”，会自动生成可编辑草稿。'
        : '上传成功，已解析 ' + ((d.schedule && d.schedule.entries || []).length) + ' 节课。';
      state.className = 'scheduploadstate ok';
      syncSchedReminder();
      CS.toast('课表已上传');
    } catch (e) {
      state.textContent = '上传失败：' + e.message;
      state.className = 'scheduploadstate err';
      CS.toast('上传失败：' + e.message);
    } finally {
      $('schedFile').value = '';
    }
  }

  async function saveSchedule() {
    if (schedSaveBusy) return;
    const draft = schedCloneEntries(schedDraft);
    const bad = draft.find(function (e) {
      return e.start_time && e.end_time && e.start_time >= e.end_time;
    });
    if (bad) {
      CS.toast('「' + (bad.title || '未命名课程') + '」的开始时间必须早于结束时间');
      return;
    }
    const missing = draft.find(function (e) { return !String(e.title || '').trim(); });
    if (missing) { CS.toast('有课程还没填名称'); return; }
    const entries = draft;
    const remind = Number($('schedRemind').value);
    schedSaveBusy = true;
    $('btnSchedSave').disabled = true;
    schedSaveState('dirty', '保存中…');
    try {
      const d = await CS.api('/api/teacher/schedule', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({
          title: $('schedTitle').value.trim(),
          entries: entries,
          remind_minutes: isNaN(remind) ? 15 : remind
        })
      });
      scheduleData = d.schedule || null;
      schedulePreviewKey = '';
      renderScheduleCard();
      renderSchedulePanel();
      syncSchedReminder();
      CS.toast('课表已保存');
    } catch (e) {
      schedSaveState('dirty', '保存失败：' + e.message);
      CS.toast('保存失败：' + e.message);
    } finally {
      schedSaveBusy = false;
      $('btnSchedSave').disabled = false;
    }
  }

  async function deleteSchedule() {
    if (!scheduleData) return;
    if (!(await CS.confirm({
      title: '清空课表？',
      body: '会删除课表记录和原文件，上课提醒也会停止。',
      okText: '清空课表',
      danger: true
    }))) return;
    try {
      await CS.del('/api/teacher/schedule');
      scheduleData = null;
      schedulePreviewKey = '';
      if (schedulePreviewUrl) { URL.revokeObjectURL(schedulePreviewUrl); schedulePreviewUrl = ''; }
      renderScheduleCard();
      renderSchedulePanel();
      $('schedAlert').classList.remove('show');
      CS.toast('课表已清空');
    } catch (e) { CS.toast('清空失败：' + e.message); }
  }

  function schedNotifySupported() { return typeof window.Notification === 'function'; }
  function schedNotifyEnabled() { return localStorage.getItem('cs_sched_notify') === '1'; }
  function updateSchedNotifyButtons() {
    const supported = schedNotifySupported();
    const enabled = schedNotifyEnabled();
    const perm = supported ? Notification.permission : 'denied';
    const card = $('btnSchedNotify'), panel = $('btnSchedNotify2');
    if (!supported) {
      if (card) { card.textContent = '浏览器不支持系统提醒'; card.disabled = true; }
      if (panel) { panel.textContent = '不支持'; panel.disabled = true; }
      if ($('schedNotifyState')) $('schedNotifyState').textContent = '仅站内横幅';
      return;
    }
    if (card) {
      card.textContent = enabled && perm === 'granted' ? '系统提醒已开启'
        : (perm === 'denied' ? '通知权限被拒绝' : '开启系统提醒');
      card.disabled = perm === 'denied' && !enabled;
    }
    if (panel) {
      panel.disabled = perm === 'denied' && !enabled;
      panel.textContent = enabled ? '关闭' : (perm === 'denied' ? '已拒绝' : '开启');
    }
    if ($('schedNotifyState')) {
      $('schedNotifyState').textContent = enabled && perm === 'granted' ? '已开启 · 浏览器通知'
        : (perm === 'denied' ? '浏览器已拒绝通知' : '未开启（仅站内横幅）');
    }
  }

  async function toggleSchedNotify() {
    if (!schedNotifySupported()) { CS.toast('当前浏览器不支持系统通知'); return; }
    if (schedNotifyEnabled()) {
      localStorage.removeItem('cs_sched_notify');
      updateSchedNotifyButtons();
      CS.toast('已关闭系统通知，站内横幅仍会提醒');
      return;
    }
    if (Notification.permission === 'denied') {
      CS.toast('浏览器已拒绝本站通知，请在浏览器设置中允许');
      updateSchedNotifyButtons();
      return;
    }
    let perm = Notification.permission;
    if (perm !== 'granted') {
      try { perm = await Notification.requestPermission(); }
      catch (e) { CS.toast('无法请求通知权限：' + e.message); return; }
    }
    if (perm === 'granted') {
      localStorage.setItem('cs_sched_notify', '1');
      updateSchedNotifyButtons();
      CS.toast('系统提醒已开启');
      try { new Notification('上课提醒已开启', { body: '上课前会在这里提醒你' }); } catch (e) { /* 忽略 */ }
    } else {
      updateSchedNotifyButtons();
      CS.toast('没有获得通知权限，站内横幅仍会提醒');
    }
  }

  function schedMap(key) {
    try {
      const v = JSON.parse(localStorage.getItem(key) || '{}');
      return (v && v.d === schedDateKey(new Date())) ? (v.k || []) : [];
    } catch (e) { return []; }
  }
  function schedIsDismissed(token) { return schedMap('cs_sched_dismiss').indexOf(token) >= 0; }
  function schedIsNotified(token) { return schedMap('cs_sched_notified').indexOf(token) >= 0; }
  function schedMark(key, token) {
    const list = schedMap(key);
    if (list.indexOf(token) < 0) list.push(token);
    const keep = list.slice(-30);
    try { localStorage.setItem(key, JSON.stringify({ d: schedDateKey(new Date()), k: keep })); } catch (e) { /* 忽略 */ }
  }
  function schedDismissCurrent() {
    const key = $('schedAlert').getAttribute('data-key');
    if (key) schedMark('cs_sched_dismiss', key);
    $('schedAlert').classList.remove('show');
  }

  function schedEligible(now) {
    if (!scheduleData) return null;
    const entries = (scheduleData.entries || []).filter(function (e) {
      return Number(e.weekday) === schedWeekday(now) && schedMins(e.start_time) != null;
    });
    const nowM = now.getHours() * 60 + now.getMinutes();
    const remind = Math.max(0, Math.min(120, Number(scheduleData.remind_minutes) || 0));
    let best = null;
    entries.forEach(function (e) {
      const diff = schedMins(e.start_time) - nowM;
      if (diff < -2 || diff > remind) return;
      if (!best || diff < best.diff) best = { e: e, diff: diff };
    });
    return best;
  }

  function syncSchedReminder() {
    const box = $('schedAlert');
    if (!box) return;
    if (!CS.token() || !scheduleData) { box.classList.remove('show'); return; }
    const now = new Date();
    const best = schedEligible(now);
    if (!best) { box.classList.remove('show'); return; }
    const e = best.e;
    const token = schedEntryKey(e);
    if (schedIsDismissed(token)) { box.classList.remove('show'); return; }
    box.setAttribute('data-key', token);
    $('schedAlertTitle').textContent = (best.diff <= 0 ? '上课时间到：' : '即将上课：') + e.title;
    const parts = [];
    parts.push(best.diff <= 0 ? '已经上课' : '还有 ' + best.diff + ' 分钟');
    parts.push(schedTimeText(e));
    if (e.location) parts.push(e.location);
    if (e.class_name) parts.push(e.class_name);
    $('schedAlertText').textContent = parts.join(' · ');
    box.classList.add('show');
    if (schedNotifyEnabled() && schedNotifySupported() &&
        Notification.permission === 'granted' && !schedIsNotified(token)) {
      try {
        const n = new Notification('上课提醒：' + e.title, {
          body: schedTimeText(e) + (e.location ? ' · ' + e.location : '') + '，准备上课。',
          tag: 'sched-' + token
        });
        n.onclick = function () { window.focus(); openSchedulePanel(); n.close(); };
        schedMark('cs_sched_notified', token);
      } catch (err) { /* 浏览器不允许时只保留站内横幅 */ }
    }
  }

  async function openSchedulePanel() {
    if (!me || me.role !== 'TEACHER') return false;
    if (deckDirty || pageDirty) {
      if (!(await CS.confirm({
        title: '去看课表？',
        body: '当前有未保存的课件编辑，去看课表会放弃这些改动。',
        okText: '放弃并查看',
        danger: true
      }))) return false;
    }
    closeEditors();
    $('editPanel').classList.add('hidden');
    $('homePanel').classList.add('hidden');
    $('stuImportPanel').classList.add('hidden');
    $('stuAdminPanel').classList.add('hidden');
    $('certPanel').classList.add('hidden');
    $('suggestPanel').classList.add('hidden');
    $('gradePanel').classList.add('hidden');
    $('schedulePanel').classList.remove('hidden');
    $('dash').classList.add('home-mode');
    renderSchedulePanel();
    window.scrollTo({ top: 0, behavior: 'smooth' });
    return true;
  }

  function closeSchedulePanel() {
    $('schedulePanel').classList.add('hidden');
    showHome();
  }

  $('btnSchedManage').onclick = openSchedulePanel;
  $('btnSchedBack').onclick = closeSchedulePanel;
  $('btnSchedNotify').onclick = toggleSchedNotify;
  $('btnSchedNotify2').onclick = toggleSchedNotify;
  $('btnSchedDownload').onclick = downloadScheduleFile;
  $('btnSchedDelete').onclick = deleteSchedule;
  $('btnSchedSave').onclick = saveSchedule;
  $('schedTitle').addEventListener('input', markSchedDirty);
  $('schedRemind').addEventListener('change', markSchedDirty);
  $('btnSchedAdd').onclick = function () {
    const today = schedWeekday(new Date());
    let day = today, slot = 0;
    let found = false;
    for (let s = 0; s < SCHED_SLOTS.length && !found; s++) {
      for (let d = 1; d <= 7; d++) {
        const used = schedDraft.some(function (e) {
          return Number(e.weekday) === d && schedSlotOfEntry(e) === s;
        });
        if (!used) { day = d; slot = s; found = true; break; }
      }
    }
    openSchedCell(-1, day, slot);
  };
  $('schedWeekBody').addEventListener('click', function (e) {
    const course = e.target.closest('[data-idx]');
    if (course) {
      openSchedCell(Number(course.getAttribute('data-idx')), 0, 0);
      return;
    }
    const add = e.target.closest('[data-add]');
    if (add) {
      openSchedCell(-1, Number(add.getAttribute('data-day')), Number(add.getAttribute('data-slot')));
    }
  });
  $('btnSchedOcr').onclick = runScheduleOcr;
  $('btnSchedCellClose').onclick = closeSchedCell;
  $('btnSchedCellCancel').onclick = closeSchedCell;
  $('btnSchedCellSave').onclick = saveSchedCell;
  $('btnSchedCellDelete').onclick = deleteSchedCell;
  $('schedCellModal').addEventListener('click', function (e) {
    if (e.target === this) closeSchedCell();
  });
  $('schedDrop').onclick = function () { $('schedFile').click(); };
  $('schedDrop').addEventListener('keydown', function (e) {
    if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); $('schedFile').click(); }
  });
  $('schedFile').addEventListener('change', function () {
    uploadScheduleFile(this.files && this.files[0]);
  });
  ['dragenter', 'dragover'].forEach(function (ev) {
    $('schedDrop').addEventListener(ev, function (e) {
      e.preventDefault(); e.stopPropagation(); $('schedDrop').classList.add('drag');
    });
  });
  ['dragleave', 'drop'].forEach(function (ev) {
    $('schedDrop').addEventListener(ev, function (e) {
      e.preventDefault(); e.stopPropagation(); $('schedDrop').classList.remove('drag');
      if (ev === 'drop' && e.dataTransfer && e.dataTransfer.files) uploadScheduleFile(e.dataTransfer.files[0]);
    });
  });
  $('btnSchedAlertGo').onclick = function () {
    openSchedulePanel().then(function (ok) { if (ok) schedDismissCurrent(); });
  };
  $('btnSchedAlertClose').onclick = schedDismissCurrent;
  document.addEventListener('visibilitychange', function () {
    if (!document.hidden) syncSchedReminder();
  });
  setInterval(syncSchedReminder, 20000);

  // ---------------- 教师证书库 ----------------
  function certById(id) {
    for (let i = 0; i < certificates.length; i++) {
      if (certificates[i].id === id) return certificates[i];
    }
    return null;
  }

  function certCategoryList() {
    let cats = Array.isArray(certCategories) ? certCategories.slice() : [];
    if (!cats.length) {
      certificates.forEach(function (c) {
        if (c.category && cats.indexOf(c.category) < 0) cats.push(c.category);
      });
    }
    return cats;
  }

  function certAllowed(name) {
    return /\.(png|jpe?g|webp|gif|bmp|pdf)$/i.test(String(name || ''));
  }

  function renderCertCard() {
    if (!$('certCard')) return;
    const cats = certCategoryList();
    const imgs = certificates.filter(function (c) { return c.kind === 'image'; }).length;
    const pdfs = certificates.filter(function (c) { return c.kind === 'pdf'; }).length;
    $('certCardTitle').textContent = certificates.length
      ? '已存放 ' + certificates.length + ' 份证书'
      : '还没有证书';
    $('certCardSub').textContent = certificates.length
      ? '共 ' + cats.length + ' 个分类 · 图片 ' + imgs + ' 份' + (pdfs ? ' · PDF ' + pdfs + ' 份' : '')
      : '上传证书图片或 PDF，按分类存放，随时下载原文件';
    let chips = cats.slice(0, 4).map(function (cat) {
      const n = certificates.filter(function (c) { return c.category === cat; }).length;
      return '<span class="certchip">' + CS.esc(cat) + ' <b>' + n + '</b></span>';
    }).join('');
    if (cats.length > 4) chips += '<span class="certchip certchipmore">+' + (cats.length - 4) + '</span>';
    if (!chips) chips = '<span class="certcardhint">支持图片 / PDF · 按分类归档</span>';
    $('certCardCats').innerHTML = chips;
  }

  async function loadCertificates() {
    const data = await CS.api('/api/teacher/certificates');
    certificates = data.certificates || [];
    certCategories = data.categories || [];
    if (certFilterCat && certCategories.indexOf(certFilterCat) < 0) certFilterCat = '';
    renderCertCard();
    if ($('certPanel') && !$('certPanel').classList.contains('hidden')) renderCertPanel();
  }

  function renderCertDatalist() {
    if (!$('certCatList')) return;
    $('certCatList').innerHTML = certCategoryList().map(function (cat) {
      return '<option value="' + CS.esc(cat) + '"></option>';
    }).join('');
  }

  function renderCertFilter() {
    if (!$('certFilter')) return;
    const counts = {};
    certificates.forEach(function (c) { counts[c.category] = (counts[c.category] || 0) + 1; });
    let html = '<button class="certfilterchip' + (certFilterCat ? '' : ' on') +
      '" type="button" data-cert-filter="">全部 <i>' + certificates.length + '</i></button>';
    certCategoryList().forEach(function (cat) {
      html += '<button class="certfilterchip' + (certFilterCat === cat ? ' on' : '') +
        '" type="button" data-cert-filter="' + CS.esc(cat) + '">' + CS.esc(cat) +
        ' <i>' + (counts[cat] || 0) + '</i></button>';
    });
    $('certFilter').innerHTML = html;
  }

  function certCardHtml(c) {
    const kind = c.kind === 'pdf' ? 'PDF' : (c.kind === 'image' ? '图片' : '文件');
    let thumb = '';
    if (c.kind === 'image') {
      thumb = '<span class="certthumbwait">图片</span>' +
        '<img data-cert-thumb="' + CS.esc(c.id) + '" alt="' + CS.esc(c.title) + '" hidden>';
    } else {
      thumb = '<span class="certfileicon">' + kind + '</span>';
    }
    const size = c.file_size == null ? '' : CS.fmtSize(c.file_size);
    return '<article class="certitem" data-id="' + CS.esc(c.id) + '">' +
      '<div class="certthumb' + (c.kind === 'pdf' ? ' certthumbpdf' : '') + '"' +
        ' role="button" tabindex="0" data-cert-open="' + CS.esc(c.id) + '"' +
        ' aria-label="查看证书 ' + CS.esc(c.title) + '">' +
        thumb + '<span class="certkind">' + kind + '</span></div>' +
      '<div class="certitemmain">' +
        '<b class="certitemtitle" title="' + CS.esc(c.title) + '">' + CS.esc(c.title) + '</b>' +
        '<div class="certmeta"><span class="certcategory">' + CS.esc(c.category) + '</span>' +
          (size ? '<span>' + size + '</span>' : '') +
          '<span>' + CS.fmtTime(c.created_at) + '</span></div>' +
        '<div class="certops">' +
          '<button class="btn small gray" type="button" data-cert-act="view">查看</button>' +
          '<button class="btn small gray" type="button" data-cert-act="download">下载</button>' +
          '<button class="btn small gray" type="button" data-cert-act="edit">编辑</button>' +
          '<button class="btn small danger" type="button" data-cert-act="delete">删除</button>' +
        '</div>' +
      '</div></article>';
  }

  function renderCertGrid() {
    if (!$('certGrid')) return;
    const list = certFilterCat
      ? certificates.filter(function (c) { return c.category === certFilterCat; })
      : certificates;
    $('certGrid').innerHTML = list.map(certCardHtml).join('');
    const empty = $('certEmpty');
    empty.classList.toggle('hidden', list.length > 0);
    if (!list.length) {
      empty.querySelector('b').textContent = certificates.length ? '这个分类下还没有证书' : '还没有证书';
      empty.querySelector('span').textContent = certificates.length
        ? '切换到“全部”，或上传一份新的证书到这个分类。'
        : '先在上方选择证书图片或 PDF，填写一个分类再上传。';
    }
    observeCertThumbs();
  }

  function renderCertPanel() {
    if (!$('certPanel')) return;
    const imgs = certificates.filter(function (c) { return c.kind === 'image'; }).length;
    const pdfs = certificates.filter(function (c) { return c.kind === 'pdf'; }).length;
    const cats = certCategoryList();
    $('certPanelMeta').textContent = certificates.length
      ? '共 ' + certificates.length + ' 份 · ' + cats.length + ' 个分类 · 图片 ' + imgs +
        (pdfs ? ' · PDF ' + pdfs : '')
      : '还没有证书';
    $('certPanelCount').textContent = certificates.length + ' 份';
    renderCertDatalist();
    renderCertFilter();
    renderCertGrid();
    paintCertDrop();
  }

  function paintCertDrop() {
    if (!$('certDropTitle')) return;
    if (certPendingFile) {
      $('certDropTitle').textContent = certPendingFile.name;
      $('certDropSub').textContent = CS.fmtSize(certPendingFile.size) + ' · 点击更换文件';
    } else {
      $('certDropTitle').textContent = '点击选择证书，或拖到这里';
      $('certDropSub').textContent = 'png / jpg / jpeg / webp / gif / bmp，或 PDF';
    }
    $('btnCertDoUpload').disabled = !certPendingFile;
  }

  function setCertState(text, kind) {
    const el = $('certUploadState');
    if (!el) return;
    el.textContent = text || '';
    el.className = 'certuploadstate' + (kind ? ' ' + kind : '');
  }

  function chooseCertFile(file) {
    if (!file) return;
    if (!certAllowed(file.name)) {
      CS.toast('只支持图片（png/jpg/jpeg/webp/gif/bmp）或 PDF');
      return;
    }
    if (file.size > 20 * 1024 * 1024) {
      CS.toast('证书文件不能超过 20MB');
      return;
    }
    certPendingFile = file;
    if (!$('certTitle').value.trim()) {
      $('certTitle').value = String(file.name).replace(/\.[^.]+$/, '').slice(0, 80);
    }
    setCertState('');
    paintCertDrop();
  }

  async function uploadCertificate() {
    if (!certPendingFile) { CS.toast('请先选择证书文件'); return; }
    const btn = $('btnCertDoUpload');
    btn.disabled = true;
    setCertState('正在上传…');
    const fd = new FormData();
    fd.append('file', certPendingFile, certPendingFile.name);
    fd.append('title', $('certTitle').value.trim());
    fd.append('category', $('certCategory').value.trim());
    try {
      const data = await CS.api('/api/teacher/certificates/upload', { method: 'POST', body: fd });
      const cert = data.certificate;
      certPendingFile = null;
      $('certFile').value = '';
      $('certTitle').value = '';
      certFilterCat = '';
      await loadCertificates();
      paintCertDrop();
      setCertState('已上传：' + cert.title + ' · ' + cert.category, 'ok');
      CS.toast('证书已上传');
    } catch (e) {
      setCertState('上传失败：' + e.message, 'err');
      CS.toast('上传失败：' + e.message);
      btn.disabled = !certPendingFile;
    }
  }

  async function editCertificate(c) {
    if (!c) return;
    const title = await CS.prompt({
      title: '编辑证书',
      label: '证书名称',
      value: c.title,
      placeholder: '例如 教师资格证',
      okText: '下一步'
    });
    if (title == null) return;
    if (!title.trim()) { CS.toast('证书名称不能为空'); return; }
    const category = await CS.prompt({
      title: '设置分类',
      label: '分类（留空归到未分类）',
      value: c.category === '未分类' ? '' : c.category,
      placeholder: '例如 资格证书 / 荣誉证书',
      okText: '保存'
    });
    if (category == null) return;
    try {
      await CS.patch('/api/teacher/certificates/' + encodeURIComponent(c.id), {
        title: title.trim(),
        category: category.trim()
      });
      await loadCertificates();
      CS.toast('证书信息已更新');
    } catch (e) { CS.toast('保存失败：' + e.message); }
  }

  async function deleteCertificate(c) {
    if (!c) return;
    const ok = await CS.confirm({
      title: '删除证书？',
      body: '将删除“' + c.title + '”及它的原文件，删除后不可恢复。',
      okText: '删除',
      danger: true
    });
    if (!ok) return;
    try {
      await CS.api('/api/teacher/certificates/' + encodeURIComponent(c.id), { method: 'DELETE' });
      if (certViewCert && certViewCert.id === c.id) closeCertView();
      if (certThumbUrls[c.id]) {
        URL.revokeObjectURL(certThumbUrls[c.id]);
        delete certThumbUrls[c.id];
      }
      await loadCertificates();
      CS.toast('证书已删除');
    } catch (e) { CS.toast('删除失败：' + e.message); }
  }

  async function downloadCertificate(c) {
    if (!c) return;
    try {
      const res = await fetch('/api/teacher/certificates/' + encodeURIComponent(c.id) + '/raw?download=true', {
        headers: CS.headers()
      });
      if (!res.ok) {
        let msg = 'HTTP ' + res.status;
        try { const j = await res.json(); if (j && j.error) msg = j.error; } catch (err) {}
        throw new Error(msg);
      }
      const blob = await res.blob();
      const url = URL.createObjectURL(blob);
      const a = document.createElement('a');
      a.href = url;
      a.download = c.original_name || c.title || '证书';
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(function () { URL.revokeObjectURL(url); }, 1200);
    } catch (e) { CS.toast('下载失败：' + e.message); }
  }

  function closeCertView() {
    if (certViewUrl) {
      URL.revokeObjectURL(certViewUrl);
      certViewUrl = '';
    }
    certViewCert = null;
    if ($('certViewBody')) $('certViewBody').innerHTML = '';
    if ($('certViewModal')) $('certViewModal').classList.remove('show');
  }

  async function openCertView(id) {
    const c = certById(id);
    if (!c) return;
    closeCertView();
    certViewCert = c;
    $('certViewTitle').textContent = c.title;
    $('certViewBody').innerHTML = '<div class="certviewloading">正在加载原文件…</div>';
    $('certViewModal').classList.add('show');
    try {
      const res = await fetch('/api/teacher/certificates/' + encodeURIComponent(c.id) + '/raw', {
        headers: CS.headers()
      });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const blob = await res.blob();
      if (!certViewCert || certViewCert.id !== c.id) return;
      certViewUrl = URL.createObjectURL(blob);
      if (c.kind === 'image') {
        $('certViewBody').innerHTML = '<img class="certviewimg" alt="' + CS.esc(c.title) + '">';
        $('certViewBody').querySelector('img').src = certViewUrl;
      } else if (c.kind === 'pdf') {
        $('certViewBody').innerHTML = '<div class="certviewpdf"><iframe title="' + CS.esc(c.title) +
          '" src="' + certViewUrl + '"></iframe><div class="certviewhint">如果 PDF 预览空白，请点右上角“下载原文件”。</div></div>';
      } else {
        $('certViewBody').innerHTML = '<div class="certviewloading">该文件不支持预览，请下载原文件。</div>';
      }
    } catch (e) {
      if (certViewCert && certViewCert.id === c.id) {
        $('certViewBody').innerHTML = '<div class="certviewloading">加载失败：' + CS.esc(e.message) + '</div>';
      }
    }
  }

  function observeCertThumbs() {
    if (!$('certGrid')) return;
    if (certThumbObserver) {
      certThumbObserver.disconnect();
      certThumbObserver = null;
    }
    const imgs = Array.prototype.slice.call($('certGrid').querySelectorAll('img[data-cert-thumb]'));
    imgs.forEach(function (img) {
      if (!paintCertThumb(img)) loadCertThumb(img);
    });
  }

  function showCertThumb(img) {
    img.removeAttribute('hidden');
    img.classList.remove('hidden');
    const wait = img.parentElement.querySelector('.certthumbwait');
    if (wait) wait.classList.add('hidden');
  }

  function paintCertThumb(img) {
    const id = img.dataset.certThumb;
    if (!certThumbUrls[id]) return false;
    img.onload = function () { showCertThumb(img); };
    img.src = certThumbUrls[id];
    if (img.complete && img.naturalWidth) showCertThumb(img);
    return true;
  }

  function loadCertThumb(img) {
    const id = img.dataset.certThumb;
    const c = certById(id);
    if (!c) return;
    fetch('/api/teacher/certificates/' + encodeURIComponent(id) + '/raw', { headers: CS.headers() })
      .then(function (res) {
        if (!res.ok) throw new Error('HTTP ' + res.status);
        return res.blob();
      })
      .then(function (blob) {
        const url = URL.createObjectURL(blob);
        certThumbUrls[id] = url;
        if (!img.isConnected) return;
        img.onload = function () { showCertThumb(img); };
        img.onerror = function () {
          const wait = img.parentElement.querySelector('.certthumbwait');
          if (wait) wait.textContent = '加载失败';
        };
        img.src = url;
      })
      .catch(function () {
        const wait = img.parentElement.querySelector('.certthumbwait');
        if (wait) wait.textContent = '加载失败';
      });
  }

  async function openCertPanel(focusUpload) {
    if (!me || me.role !== 'TEACHER') return false;
    if (deckDirty || pageDirty) {
      if (!(await CS.confirm({
        title: '去看证书？',
        body: '当前有未保存的课件编辑，去看证书会放弃这些改动。',
        okText: '放弃并查看',
        danger: true
      }))) return false;
    }
    closeEditors();
    $('editPanel').classList.add('hidden');
    $('homePanel').classList.add('hidden');
    $('schedulePanel').classList.add('hidden');
    $('adminPanel').classList.add('hidden');
    $('newCoursePanel').classList.add('hidden');
    $('stuImportPanel').classList.add('hidden');
    $('stuAdminPanel').classList.add('hidden');
    $('suggestPanel').classList.add('hidden');
    $('gradePanel').classList.add('hidden');
    $('certPanel').classList.remove('hidden');
    $('dash').classList.add('home-mode');
    renderCertPanel();
    window.scrollTo({ top: 0, behavior: 'smooth' });
    if (focusUpload) setTimeout(function () { $('certDrop').focus(); }, 320);
    return true;
  }

  function closeCertPanel() {
    $('certPanel').classList.add('hidden');
    showHome();
  }

  function certGridClick(e) {
    const act = e.target.closest('[data-cert-act]');
    if (act) {
      const item = act.closest('.certitem');
      const c = item ? certById(item.dataset.id) : null;
      if (!c) return;
      const action = act.dataset.certAct;
      if (action === 'view') openCertView(c.id);
      else if (action === 'download') downloadCertificate(c);
      else if (action === 'edit') editCertificate(c);
      else if (action === 'delete') deleteCertificate(c);
      return;
    }
    const open = e.target.closest('[data-cert-open]');
    if (open) openCertView(open.dataset.certOpen);
  }

  function certGridKey(e) {
    if (e.key !== 'Enter' && e.key !== ' ') return;
    const open = e.target.closest('[data-cert-open]');
    if (!open) return;
    e.preventDefault();
    openCertView(open.dataset.certOpen);
  }

  if ($('certGrid')) $('certGrid').addEventListener('click', certGridClick);
  if ($('certGrid')) $('certGrid').addEventListener('keydown', certGridKey);
  if ($('certFilter')) {
    $('certFilter').addEventListener('click', function (e) {
      const b = e.target.closest('[data-cert-filter]');
      if (!b) return;
      certFilterCat = b.dataset.certFilter || '';
      renderCertFilter();
      renderCertGrid();
    });
  }
  if ($('btnCertUpload')) $('btnCertUpload').onclick = function () { openCertPanel(true); };
  if ($('btnCertManage')) $('btnCertManage').onclick = function () { openCertPanel(false); };
  if ($('btnCertBack')) $('btnCertBack').onclick = closeCertPanel;
  if ($('btnCertDoUpload')) $('btnCertDoUpload').onclick = uploadCertificate;
  if ($('certFile')) {
    $('certFile').onchange = function () { chooseCertFile(this.files && this.files[0]); };
  }
  if ($('certDrop')) {
    $('certDrop').onclick = function () { $('certFile').click(); };
    $('certDrop').onkeydown = function (e) {
      if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); $('certFile').click(); }
    };
    ['dragenter', 'dragover'].forEach(function (ev) {
      $('certDrop').addEventListener(ev, function (e) {
        e.preventDefault();
        $('certDrop').classList.add('drag');
      });
    });
    ['dragleave', 'drop'].forEach(function (ev) {
      $('certDrop').addEventListener(ev, function (e) {
        e.preventDefault();
        $('certDrop').classList.remove('drag');
      });
    });
    $('certDrop').addEventListener('drop', function (e) {
      if (e.dataTransfer && e.dataTransfer.files && e.dataTransfer.files[0]) {
        chooseCertFile(e.dataTransfer.files[0]);
      }
    });
  }
  if ($('certViewClose')) $('certViewClose').onclick = closeCertView;
  if ($('certViewDownload')) {
    $('certViewDownload').onclick = function () {
      if (certViewCert) downloadCertificate(certViewCert);
    };
  }
  if ($('certViewModal')) {
    $('certViewModal').addEventListener('mousedown', function (e) {
      if (e.target === this) closeCertView();
    });
  }
  document.addEventListener('keydown', function (e) {
    if (e.key === 'Escape' && $('certViewModal') && $('certViewModal').classList.contains('show')) {
      closeCertView();
    }
  });

  // ---- 建议反馈：教师提交给管理员 ----
  function suggestStatusText(status) { return status === 'HANDLED' ? '已处理' : '待处理'; }
  function suggestStatusClass(status) { return status === 'HANDLED' ? 'handled' : 'pending'; }

  function renderSuggestCard() {
    const card = $('suggestCard');
    if (!card) return;
    const isAdmin = !!(me && me.role === 'ADMIN');
    card.classList.toggle('hidden', isAdmin);
    if (isAdmin) return;
    const n = mySuggestions.length;
    if (!n) {
      $('suggestCardTitle').textContent = '有建议可以直接提给管理员';
      $('suggestCardSub').textContent = '功能建议、课程与教学、使用问题都可以提交';
    } else if (mySuggestPending > 0) {
      $('suggestCardTitle').textContent = '已提交 ' + n + ' 条建议';
      $('suggestCardSub').textContent = mySuggestPending + ' 条待管理员处理，其余已处理';
    } else {
      $('suggestCardTitle').textContent = '已提交 ' + n + ' 条建议';
      $('suggestCardSub').textContent = '全部建议已处理，还可以继续提交新的建议';
    }
    $('btnSuggestHistory').textContent = n ? '查看记录 (' + n + ')' : '查看记录';
  }

  async function loadMySuggestions() {
    const d = await CS.api('/api/teacher/suggestions');
    mySuggestions = d.suggestions || [];
    mySuggestPending = Number(d.pending_count || 0);
    renderSuggestCard();
    if ($('suggestPanel') && !$('suggestPanel').classList.contains('hidden')) renderSuggestPanel();
  }

  function updateSuggestCharCount() {
    const ta = $('suggestContent');
    if (!ta || !$('suggestCharCount')) return;
    $('suggestCharCount').textContent = Array.from(ta.value).length;
  }

  function renderSuggestPanel() {
    if (!$('suggestMineList')) return;
    $('suggestPanelCount').textContent = mySuggestions.length + ' 条' +
      (mySuggestPending ? ' · ' + mySuggestPending + ' 待处理' : '');
    $('suggestMineEmpty').classList.toggle('hidden', mySuggestions.length > 0);
    $('suggestMineList').innerHTML = mySuggestions.map(function (s) {
      return '<div class="suggestitem">' +
        '<div class="suggestitemhead">' +
          '<span class="suggestcat">' + CS.esc(s.category || '其他') + '</span>' +
          '<span class="suggestrecipient">' + (s.recipient_scope === 'SCHOOL_ADMIN' ? '提交给小管理员' : '提交给大管理员') + '</span>' +
          '<span class="suggeststatus ' + suggestStatusClass(s.status) + '">' + suggestStatusText(s.status) + '</span>' +
          '<span class="spacer"></span>' +
          '<span class="muted">' + CS.esc(CS.fmtTime(s.created_at)) + ' 提交</span>' +
        '</div>' +
        '<div class="suggestcontent">' + CS.esc(s.content || '') + '</div>' +
        (s.status === 'HANDLED' && s.handled_at
          ? '<div class="suggestitemfoot muted">' + CS.esc(CS.fmtTime(s.handled_at)) + ' 已处理</div>' : '') +
      '</div>';
    }).join('');
    updateSuggestCharCount();
  }

  async function openSuggestPanel(focusForm) {
    if (!me || me.role !== 'TEACHER') return false;
    if (deckDirty || pageDirty) {
      if (!(await CS.confirm({
        title: '去看建议反馈？',
        body: '当前有未保存的课件编辑，去看建议反馈会放弃这些改动。',
        okText: '放弃并查看',
        danger: true
      }))) return false;
    }
    closeEditors();
    $('editPanel').classList.add('hidden');
    $('homePanel').classList.add('hidden');
    $('schedulePanel').classList.add('hidden');
    $('certPanel').classList.add('hidden');
    $('adminPanel').classList.add('hidden');
    $('newCoursePanel').classList.add('hidden');
    $('stuImportPanel').classList.add('hidden');
    $('stuAdminPanel').classList.add('hidden');
    $('gradePanel').classList.add('hidden');
    $('suggestPanel').classList.remove('hidden');
    $('dash').classList.add('home-mode');
    $('suggestSubmitState').textContent = '';
    renderSuggestPanel();
    window.scrollTo({ top: 0, behavior: 'smooth' });
    try { await loadMySuggestions(); } catch (e) { CS.toast('建议记录加载失败：' + e.message); }
    renderSuggestPanel();
    setTimeout(function () {
      if (focusForm) $('suggestContent').focus();
      else window.scrollTo({ top: document.body.scrollHeight, behavior: 'smooth' });
    }, 320);
    return true;
  }

  function closeSuggestPanel() {
    $('suggestPanel').classList.add('hidden');
    showHome();
  }

  async function submitSuggestion() {
    const content = ($('suggestContent').value || '').trim();
    if (!content) { CS.toast('先写点建议内容'); $('suggestContent').focus(); return; }
    if (Array.from(content).length > 2000) { CS.toast('建议内容不能超过 2000 个字'); return; }
    const category = $('suggestCategory').value || '其他';
    const recipientScope = $('suggestRecipient').value === 'SCHOOL_ADMIN' ? 'SCHOOL_ADMIN' : 'PLATFORM_ADMIN';
    const recipientName = recipientScope === 'SCHOOL_ADMIN' ? '小管理员' : '大管理员';
    const btn = $('btnSuggestSubmit');
    btn.disabled = true;
    $('suggestSubmitState').textContent = '提交中…';
    try {
      await CS.post('/api/teacher/suggestions', { category: category, content: content, recipient_scope: recipientScope });
      $('suggestContent').value = '';
      updateSuggestCharCount();
      $('suggestSubmitState').textContent = '已提交给' + recipientName + '，仅所选接收方可见';
      CS.toast('建议已提交给' + recipientName);
    } catch (e) {
      $('suggestSubmitState').textContent = '';
      CS.toast('提交失败：' + e.message);
      btn.disabled = false;
      return;
    }
    btn.disabled = false;
    try { await loadMySuggestions(); } catch (e) { /* 已提交成功，刷新失败不报失败 */ }
    renderSuggestPanel();
  }

  // ---- 管理员：查看教师建议并标记处理 ----
  function renderAdminSuggestionBadge(count) {
    ['adminSuggestionBadge', 'adminSuggestionNavBadge'].forEach(function (id) {
      const badge = $(id);
      if (!badge) return;
      const n = Math.max(0, Number(count) || 0);
      badge.textContent = n > 99 ? '99+' : String(n);
      badge.classList.toggle('hidden', n <= 0);
      badge.setAttribute('aria-label', n + ' 条未读反馈');
    });
  }

  async function refreshAdminSuggestionBadge() {
    if (!me || me.role !== 'ADMIN' || !CS.token()) return;
    try {
      const d = await CS.api('/api/admin/suggestions/unread-count');
      renderAdminSuggestionBadge(d.unread_count);
    } catch (e) { /* 网络抖动不清除已有红点，下次轮询重试 */ }
  }

  async function loadAdminSuggestions() {
    const box = $('suggestAdminList');
    if (!box) return;
    try {
      const d = await CS.api('/api/admin/suggestions?status=all');
      adminSuggestions = d.suggestions || [];
      adminSuggestPending = Number(d.unread_count || 0);
      renderAdminSuggestions();
      renderAdminSuggestionBadge(adminSuggestPending);
    } catch (e) {
      box.innerHTML = '<div class="muted">建议加载失败：' + CS.esc(e.message) + '</div>';
    }
  }

  function renderAdminSuggestions() {
    const box = $('suggestAdminList');
    if (!box) return;
    $('suggestAdminPending').textContent = '未读 ' + adminSuggestPending;
    if (!adminSuggestions.length) {
      box.innerHTML = '<div class="suggestempty">还没有提交给大管理员的建议。</div>';
      return;
    }
    box.innerHTML = adminSuggestions.map(function (s) {
      const next = s.status === 'HANDLED' ? 'PENDING' : 'HANDLED';
      const btnText = s.status === 'HANDLED' ? '重新打开' : '标记已处理';
      return '<div class="suggestadminitem ' + suggestStatusClass(s.status) + '">' +
        '<div class="suggestadminhead">' +
          '<b>' + CS.esc(s.teacher_name || s.teacher_id || '教师') + '</b>' +
          '<span class="suggestcat">' + CS.esc(s.category || '其他') + '</span>' +
          '<span class="suggeststatus ' + suggestStatusClass(s.status) + '">' + suggestStatusText(s.status) + '</span>' +
          '<span class="spacer"></span>' +
          '<span class="muted">' + CS.esc(CS.fmtTime(s.created_at)) + '</span>' +
        '</div>' +
        '<div class="suggestcontent">' + CS.esc(s.content || '') + '</div>' +
        '<div class="suggestadminfoot">' +
          (s.status === 'HANDLED' && s.handled_at
            ? '<span class="muted">' + CS.esc(CS.fmtTime(s.handled_at)) + ' 已处理</span>' : '<span></span>') +
          '<button class="btn small ' + (s.status === 'HANDLED' ? 'gray' : 'primary') + '" ' +
            'data-suggest-id="' + CS.esc(s.id) + '" data-suggest-status="' + next + '" type="button">' +
            btnText + '</button>' +
        '</div>' +
      '</div>';
    }).join('');
    box.querySelectorAll('[data-suggest-id]').forEach(function (b) {
      b.onclick = async function () {
        b.disabled = true;
        try {
          await CS.post('/api/admin/suggestions/' + encodeURIComponent(b.dataset.suggestId) + '/status',
            { status: b.dataset.suggestStatus });
          CS.toast(b.dataset.suggestStatus === 'HANDLED' ? '已标记为已处理' : '已重新打开');
          await loadAdminSuggestions();
        } catch (e) {
          CS.toast('操作失败：' + e.message);
          b.disabled = false;
        }
      };
    });
  }

  if ($('btnSuggestOpen')) $('btnSuggestOpen').onclick = function () { openSuggestPanel(true); };
  if ($('btnSuggestHistory')) $('btnSuggestHistory').onclick = function () { openSuggestPanel(false); };
  if ($('btnSuggestBack')) $('btnSuggestBack').onclick = closeSuggestPanel;
  if ($('btnSuggestRefresh')) $('btnSuggestRefresh').onclick = function () {
    $('btnSuggestRefresh').disabled = true;
    loadMySuggestions().then(function () {
      CS.toast('已刷新');
    }).catch(function (e) {
      CS.toast('刷新失败：' + e.message);
    }).finally(function () { $('btnSuggestRefresh').disabled = false; });
  };
  if ($('suggestContent')) $('suggestContent').addEventListener('input', updateSuggestCharCount);
  if ($('btnSuggestSubmit')) $('btnSuggestSubmit').onclick = submitSuggestion;
  if ($('btnAdminSuggestRefresh')) $('btnAdminSuggestRefresh').onclick = loadAdminSuggestions;
  setInterval(function () {
    if (!document.hidden) refreshAdminSuggestionBadge();
  }, 20000);

  function showHome() {
    setTeacherNav('home');
    if (me && me.role === 'ADMIN') {
      showAdminPanel('schoolCapabilityPanel');
      return;
    }
    document.body.classList.remove('admin-mode');
    hideTeacherWorkspacePanels();
    $('homePanel').classList.remove('hidden');
    $('dash').classList.add('home-mode');
    renderCourseProgrammingEntry();
    if (me) {
      $('stuImportPanel').classList.add('hidden');
      if (me.role === 'ADMIN') {
        showAdminPanel(adminPanelCurrent);
        return;
      }
    }
    renderHome();
    renderScheduleCard();
    window.scrollTo({ top: 0 });
  }

  function renderHome() {
    if (!$('homePanel') || !$('homeGrid')) return;
    const raw = (sideFilter || '').trim();
    const q = raw.toLowerCase();
    let list = courses;
    if (sideSubject) list = list.filter(c => subjectOf(c) === sideSubject);
    if (q) list = list.filter(function (c) {
      return (String(c.title || '') + ' ' + String(c.subtitle || '')).toLowerCase().indexOf(q) >= 0;
    });

    const lessonTotal = courses.reduce(function (s, c) { return s + (c.lesson_count || 0); }, 0);
    const studentTotal = courses.reduce(function (s, c) { return s + (c.student_count || 0); }, 0);
    const classTotal = courses.reduce(function (s, c) { return s + (c.class_count || 0); }, 0);
    $('homeWho').textContent = (me ? (me.real_name || me.user_id) : '—') +
      ' · 共 ' + courses.length + ' 门课 · ' + classTotal + ' 个教学班 · ' +
      (me && me.school ? me.school : '课程中心');
    $('homeStats').innerHTML =
      '<div class="hstat"><b>' + courses.length + '</b><span>课程</span></div>' +
      '<div class="hstat"><b>' + lessonTotal + '</b><span>章节</span></div>' +
      '<div class="hstat"><b>' + studentTotal + '</b><span>参与学生</span></div>' +
      '<div class="hstat"><b>' + classTotal + '</b><span>教学班</span></div>';

    function cardHtml(c) {
      const subj = subjectOf(c);
      const col = subjectColors(subj);
      return '<div class="kcard" role="button" tabindex="0" data-id="' + CS.esc(c.id) + '" aria-label="进入课程 ' + CS.esc(c.title) + '">' +
        '<div class="kcover" style="background:linear-gradient(135deg,' + col[0] + ',' + col[1] + ')">' +
          '<span class="kcsubj">' + CS.esc(subj) + '</span>' +
          (c.visible === false ? '<em class="kchide">隐藏</em>' : '') +
          '<span class="kctitle">' + CS.esc(c.title) + '</span>' +
        '</div>' +
        '<div class="kbody">' +
          '<div class="ksub">' + CS.esc(c.subtitle || '还没有副标题') + '</div>' +
          '<div class="kstats">' +
            '<span>章节 <b>' + (c.lesson_count || 0) + '</b></span>' +
            '<span>学生 <b>' + (c.student_count || 0) + '</b></span>' +
            '<span>班级 <b>' + (c.class_count || 0) + '</b></span>' +
            '<span>文件 <b>' + (c.file_count || 0) + '</b></span>' +
          '</div>' +
          '<div class="kfoot"><span class="muted">' + courseCardLast(c) + '</span>' +
            '<span class="btn small" data-go="1">进入课程</span></div>' +
        '</div></div>';
    }

    // 学习通式：课程先按学科分组，组内再铺课程卡
    const groups = {};
    list.forEach(function (c) {
      const s = subjectOf(c);
      (groups[s] = groups[s] || []).push(c);
    });
    const groupKeys = Object.keys(groups).sort(function (a, b) {
      return subjectRank(a) - subjectRank(b) || a.localeCompare(b, 'zh');
    });
    let grouped = groupKeys.map(function (subj) {
      const cards = groups[subj].map(cardHtml).join('');
      return '<section class="coursegroup">' +
        '<div class="cgrouphead"><h3>' + CS.esc(subj) + '</h3>' +
          '<span>' + groups[subj].length + ' 门课程</span>' +
          '<i>按学科</i></div>' +
        '<div class="kgrid cgroupgrid">' + cards + '</div>' +
        '</section>';
    }).join('');
    grouped += '<div class="newcoursebar"><button class="kcard knew" id="homeNewCard">' +
      '<span class="kplus">＋</span><span>新建课程</span></button></div>' +
      (list.length ? '' : '<div class="empty" style="padding:10px 0 18px">' +
        (q ? '没有匹配「' + CS.esc(raw) + '」的课程'
          : (sideSubject ? '「' + CS.esc(sideSubject) + '」下还没有课程' : '还没有课程，先建一门')) + '</div>');

    $('homeGrid').innerHTML = grouped;

    renderSubjectChips();
    $('homeGrid').querySelectorAll('.kcard[data-id]').forEach(function (el) {
      el.onclick = function () { selectCourse(el.dataset.id); };
      el.addEventListener('keydown', function (e) {
        if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); selectCourse(el.dataset.id); }
      });
    });
    const nb = $('homeNewCard');
    if (nb) nb.onclick = function () { newCourseFlow(); };
    renderScheduleCard();
    renderCertCard();
    renderSuggestCard();
  }

  function newCourseFlow() {
    $('newCoursePanel').classList.remove('hidden');
    $('newCourseBody').classList.remove('hidden');
    $('btnToggleNew').textContent = '收起';
    if (cur) {
      // 从课程详情点“新建课程”时，先回工作台再展开表单
      showHome();
    }
    $('newCoursePanel').scrollIntoView({ behavior: 'smooth', block: 'start' });
    setTimeout(function () { $('newTitle').focus(); }, 350);
  }

  $('sideSearch').oninput = function () {
    sideFilter = this.value;
    if ($('homeSearch') && $('homeSearch').value !== sideFilter) $('homeSearch').value = sideFilter;
    renderTabs();
    renderHome();
  };

  const hSearch = $('homeSearch');
  if (hSearch) hSearch.oninput = function () {
    sideFilter = this.value;
    if ($('sideSearch').value !== sideFilter) $('sideSearch').value = sideFilter;
    renderTabs();
    renderHome();
  };

  $('btnBackHome').onclick = async function () {
    const wasOpen = !$('deckEditor').classList.contains('hidden') || !$('pageEditor').classList.contains('hidden');
    if (wasOpen && !(await CS.confirm({
      title: '还有没保存的编辑',
      body: '课件编辑器里有改动没保存，返回课程列表会丢掉。继续？',
      okText: '丢弃并返回', danger: true
    }))) return;
    closeEditors();
    showHome();
  };

  /// 关闭两个编辑器并丢弃编辑态（切换课程/退出时用），返回是否本来开着
  function closeEditors() {
    const de = $('deckEditor'), pe = $('pageEditor');
    const wasOpen = !de.classList.contains('hidden') || !pe.classList.contains('hidden');
    de.classList.add('hidden');
    pe.classList.add('hidden');
    $('deckPreviewWrap').classList.add('hidden');
    $('deckStats').classList.add('hidden');
    $('pagePreview').classList.add('hidden');
    deckEditingId = '';
    deckDraftPublish = false;
    deckDraftMeta = null;
    deckDraftRolledBackTo = 0;
    deckDirty = false;
    if (typeof closeDeckDraftHistory === 'function') closeDeckDraftHistory();
    if (typeof renderDeckDraftUI === 'function') renderDeckDraftUI();
    undoStack = [];
    deck = null;
    if (typeof resetTeacherAiChat === 'function') resetTeacherAiChat();
    editingId = '';
    pageDirty = false;
    if (typeof syncEditorSaveDock === 'function') syncEditorSaveDock();
    return wasOpen;
  }

  function renderCourseProgrammingEntry() {
    const tab = $('courseProgrammingNav');
    const quick = $('btnQuickProgramming');
    const allowed = !!(canUseProgramming && cur && subjectOf(cur) === '信息技术' && !$('editPanel').classList.contains('hidden'));
    [tab, quick].forEach(function (button) {
      if (button) button.classList.toggle('hidden', !allowed);
    });
  }

  async function openCourseProgramming() {
    if (!canUseProgramming || !cur || subjectOf(cur) !== '信息技术') {
      CS.toast('当前课程或账号未开放编程题库');
      return;
    }
    const wasOpen = !$('deckEditor').classList.contains('hidden') || !$('pageEditor').classList.contains('hidden');
    if ((deckDirty || pageDirty) && !(await CS.confirm({
      title: '进入编程题库？',
      body: '课件还有未保存的修改，进入编程题库会放弃这些修改。',
      okText: '放弃并进入', danger: true
    }))) return;
    if (wasOpen) closeEditors();
    localStorage.setItem('teacher_last_course', cur.id);
    window.location.href = '/programming?course_id=' + encodeURIComponent(cur.id)
      + '&tab=' + encodeURIComponent(curTab || 'overview');
  }

  async function selectCourse(id, keep) {
    const summary = courses.find(c => c.id === id);
    if (!summary) return;
    if (!keep && (deckDirty || pageDirty)) {
      if (!(await CS.confirm({
        title: '切换课程？',
        body: '当前有未保存的课件编辑，切换课程会放弃这些改动。',
        okText: '放弃并切换', danger: true
      }))) {
        renderCourseBar();
        return;
      }
    }
    if (live && live.course_id && live.course_id !== id) {
      setLiveStageFlag(false);
      closeLiveStage();
    }
    closeEditors();
    courseClasses = [];
    teacherClasses = [];
    liveClassId = '';
    try {
      const detail = await CS.api('/api/teacher/courses/' + id);
      cur = detail;
    } catch (e) { CS.toast('打开课程失败：' + e.message); return; }
    $('dash').classList.remove('home-mode');
    $('homePanel').classList.add('hidden');
    $('schedulePanel').classList.add('hidden');
    $('certPanel').classList.add('hidden');
    $('stuImportPanel').classList.add('hidden');
    $('stuAdminPanel').classList.add('hidden');
    $('suggestPanel').classList.add('hidden');
    $('editPanel').classList.remove('hidden');
    renderCourseProgrammingEntry();
    window.scrollTo({ top: 0 });
    localStorage.setItem('teacher_last_course', id);
    renderTabs();
    renderCourseHeader();
    loadCourseClasses();
    $('cTitle').value = cur.title || '';
    $('cSubject').value = cur.subject || '';
    $('cSubtitle').value = cur.subtitle || '';
    $('cDesc').value = cur.description || '';
    $('cUrl').value = cur.interactive_url || '';
    renderFiles();
    if (!keep) $('progress').textContent = '';
    curLessonId = '';
    curTab = savedTabFor(cur.id);
    switchTab(curTab);
    await loadTeaching();
  }

  /// 主区顶部的“课程 / 章节”两级筛选条
  function renderCourseBar() {
    const cSel = $('cbCourse'), lSel = $('cbLesson');
    if (!cSel || !lSel) return;
    cSel.innerHTML = (function () {
      const groups = {};
      courses.forEach(function (c) {
        const s = subjectOf(c);
        (groups[s] = groups[s] || []).push(c);
      });
      return Object.keys(groups).sort(function (a, b) {
        return subjectRank(a) - subjectRank(b) || a.localeCompare(b, 'zh');
      }).map(function (k) {
        return '<optgroup label="' + CS.esc(k) + '（' + groups[k].length + '）">' +
          groups[k].map(function (c) {
            return '<option value="' + CS.esc(c.id) + '">' + CS.esc(c.title) + '</option>';
          }).join('') + '</optgroup>';
      }).join('');
    })();
    if (cur) cSel.value = cur.id;
    let opts = '<option value="">课程资料区（不分章节）</option>';
    opts += lessons.map(function (l) {
      return '<option value="' + CS.esc(l.id) + '">' + CS.esc(l.title) + '</option>';
    }).join('');
    lSel.innerHTML = opts;
    lSel.value = curLessonId || '';
    const lessonTitle = curLessonId && lessonOf(curLessonId) ? lessonOf(curLessonId).title : '课程资料区';
    $('cbPath').textContent = (cur ? cur.title : '—') + ' › ' + lessonTitle;
  }

  $('cbCourse').onchange = function () { selectCourse(this.value); };
  $('cbLesson').onchange = function () {
    curLessonId = this.value;
    renderLessons();
    renderMaterials();
    renderCourseBar();
  };

  function fileStateBadge(f, isPlan) {
    if (isPlan) return '<span class="fpriv">仅教师可见</span>';
    return f.visible !== false
      ? '<span class="fpub">学生可下载</span>'
      : '<span class="fhided">已对学生隐藏</span>';
  }

  function fileRowHtml(f, isPlan) {
    const vis = f.visible !== false;
    return '<div class="filerow" data-fid="' + CS.esc(f.id) + '">' +
      '<div class="icon ' + CS.esc(f.kind) + '">' + CS.kindLabel(f.kind) + '</div>' +
      '<div class="meta"><div class="name">' + CS.esc(f.name) + '</div>' +
      '<div class="sub">' + CS.fmtSize(f.size) + ' · ' + CS.fmtTime(f.created_at) + ' · ' +
      fileStateBadge(f, isPlan) + '</div></div>' +
      '<div class="ops">' +
        '<button class="btn small gray" data-p>打开</button>' +
        '<button class="btn small gray" data-dl>下载</button>' +
        (isPlan ? '' : '<button class="btn small gray" data-t>' + (vis ? '隐藏' : '放出') + '</button>') +
        '<button class="btn small danger" data-del>删除</button>' +
      '</div></div>';
  }

  function bindFileOps(box, isPlan) {
    const fileOf = (btn) => cur.files.find(x => x.id === btn.closest('.filerow').dataset.fid);
    box.querySelectorAll('[data-del]').forEach(function (b) {
      b.onclick = async function () {
        const f = fileOf(b);
        if (!f) return;
        if (!(await CS.confirm({
          title: '删除文件', body: '确定删除「' + f.name + '」？删除后学生也下载不到了。',
          okText: '删除', danger: true
        }))) return;
        try { await CS.del('/api/teacher/files/' + f.id); CS.toast('已删除'); await refreshCur(); }
        catch (e) { CS.toast('删除失败：' + e.message); }
      };
    });
    box.querySelectorAll('[data-t]').forEach(function (b) {
      b.onclick = async function () {
        const f = fileOf(b);
        if (!f) return;
        try {
          await CS.patch('/api/teacher/files/' + f.id, { visible: !(f.visible !== false) });
          CS.toast(f.visible !== false ? '已对学生隐藏' : '已放出，学生可以下载');
          await refreshCur();
        } catch (e) { CS.toast('操作失败：' + e.message); }
      };
    });
    box.querySelectorAll('[data-p]').forEach(function (b) {
      b.onclick = function () { const f = fileOf(b); if (f) openPreview(f); };
    });
    box.querySelectorAll('[data-dl]').forEach(function (b) {
      b.onclick = function () { const f = fileOf(b); if (f) downloadFile(f); };
    });
  }

  function renderFiles() {
    const all = cur.files || [];
    const plans = all.filter(f => f.category === 'plan');
    const mats = all.filter(f => f.category === 'material');
    $('plans').innerHTML = plans.length
      ? plans.map(f => fileRowHtml(f, true)).join('')
      : '<div class="empty">还没有教案。点右上角「上传教案」放教学设计、导学案。</div>';
    $('files').innerHTML = mats.length
      ? mats.map(f => fileRowHtml(f, false)).join('')
      : '<div class="empty">还没有资料。把资料拖到上面，学生就能下载。</div>';
    bindFileOps($('plans'), true);
    bindFileOps($('files'), false);
  }

  /// 下载：教案/隐藏文件走教师鉴权路由，不能直接命中学生路由
  async function downloadFile(f) {
    try {
      const res = await fetch('/api/teacher/files/' + f.id + '/download', {
        headers: { Authorization: 'Bearer ' + CS.token() }
      });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      const blob = await res.blob();
      const a = document.createElement('a');
      a.href = URL.createObjectURL(blob);
      a.download = f.name;
      document.body.appendChild(a);
      a.click();
      a.remove();
      setTimeout(function () { URL.revokeObjectURL(a.href); }, 3000);
    } catch (e) { CS.toast('下载失败：' + e.message); }
  }

  // 预览：教师能看隐藏课件，所以走带 token 的 /api/teacher/files/:id/raw，
  // 取回 blob 后在页内弹窗展示（不跳新标签页，回到列表时状态不丢）。
  let previewBlobUrl = '';

  function releasePreview() {
    if (previewBlobUrl) { URL.revokeObjectURL(previewBlobUrl); previewBlobUrl = ''; }
    $('modalBody').innerHTML = '';
  }

  function closePreview() {
    $('modal').classList.remove('show');
    releasePreview();
  }

  async function openPreview(f) {
    releasePreview();
    $('modalTitle').textContent = f.name;
    $('modalDownload').onclick = async function () {
      try {
        const res = await fetch('/api/teacher/files/' + f.id + '/raw', { headers: CS.headers() });
        if (!res.ok) throw new Error('HTTP ' + res.status);
        const blob = await res.blob();
        const tmp = URL.createObjectURL(blob);
        const a = document.createElement('a');
        a.href = tmp; a.download = f.name;
        document.body.appendChild(a); a.click(); a.remove();
        setTimeout(() => URL.revokeObjectURL(tmp), 4000);
      } catch (e) { CS.toast('下载失败：' + e.message); }
    };
    $('modalBody').innerHTML = '<div class="unsupported">读取中……</div>';
    $('modal').classList.add('show');
    try {
      const res = await fetch('/api/teacher/files/' + f.id + '/raw', { headers: CS.headers() });
      if (!res.ok) throw new Error('HTTP ' + res.status);
      if (f.kind === 'text') {
        const text = await res.text();
        const pre = document.createElement('pre');
        pre.textContent = text;
        $('modalBody').innerHTML = '';
        $('modalBody').appendChild(pre);
        return;
      }
      if (f.kind === 'html') {
        const blob = await res.blob();
        previewBlobUrl = URL.createObjectURL(blob);
        $('modalBody').innerHTML = '';
        const el = document.createElement('iframe');
        el.src = previewBlobUrl;
        // 沙箱里执行：脚本可运行，但拿不到本站登录态
        el.setAttribute('sandbox', 'allow-scripts allow-forms allow-popups allow-modals allow-downloads');
        $('modalBody').appendChild(el);
        return;
      }
      if (f.kind === 'pdf' || f.kind === 'image' || f.kind === 'video') {
        const blob = await res.blob();
        previewBlobUrl = URL.createObjectURL(blob);
        $('modalBody').innerHTML = '';
        let el;
        if (f.kind === 'pdf') { el = document.createElement('iframe'); el.src = previewBlobUrl; }
        else if (f.kind === 'image') { el = document.createElement('img'); el.src = previewBlobUrl; el.alt = f.name; }
        else { el = document.createElement('video'); el.src = previewBlobUrl; el.controls = true; }
        $('modalBody').appendChild(el);
        return;
      }
      $('modalBody').innerHTML = '<div class="unsupported">这个格式不能在线预览，请点右上角下载。</div>';
    } catch (e) {
      $('modalBody').innerHTML = '<div class="unsupported">打开失败：' + CS.esc(e.message) + '</div>';
    }
  }

  $('modalClose').onclick = closePreview;
  $('modal').onclick = function (e) { if (e.target.id === 'modal') closePreview(); };

  // ---- 导入 HTML 章节课件源码编辑（平台内直接改并保存） ----
  let htmlSourceTarget = null;
  let htmlSourceDirty = false;
  function closeHtmlSourceEditor(force) {
    if (!force && htmlSourceDirty && !window.confirm('HTML 源码有改动还没保存，确定关闭并丢弃修改？')) return;
    const modal = $('htmlSourceModal');
    if (modal) CS.closeModal(modal);
    const ta = $('htmlSourceText');
    if (ta) ta.value = '';
    htmlSourceTarget = null;
    htmlSourceDirty = false;
  }
  async function openHtmlSourceEditor(m) {
    if (!m || !m.file || !m.file.id) { CS.toast('找不到课件文件'); return; }
    const ta = $('htmlSourceText');
    $('htmlSourceTitle').textContent = '编辑 HTML 课件 · ' + (m.title || m.file.name || '');
    $('htmlSourceMeta').textContent = '正在读取课件源码…';
    $('htmlSourceStatus').textContent = '';
    $('htmlSourceSave').disabled = true;
    ta.value = '';
    htmlSourceDirty = false;
    htmlSourceTarget = m;
    $('htmlSourceModal').classList.add('show');
    try {
      const res = await fetch('/api/teacher/files/' + m.file.id + '/raw', { headers: CS.headers(), cache: 'no-store' });
      if (!res.ok) {
        const body = await res.json().catch(function () { return {}; });
        throw new Error(body.error || ('HTTP ' + res.status));
      }
      const html = await res.text();
      if (htmlSourceTarget !== m) return;
      ta.value = html;
      $('htmlSourceMeta').textContent = '直接修改下方 HTML 源码（如文字、题目、颜色、脚本），保存后立即对学生端和投屏生效。文件：' + (m.file.name || m.title || '');
      $('htmlSourceStatus').textContent = '共 ' + html.length + ' 个字符';
      $('htmlSourceSave').disabled = false;
    } catch (e) {
      $('htmlSourceMeta').textContent = '';
      $('htmlSourceStatus').textContent = '读取失败：' + e.message;
    }
  }
  async function saveHtmlSource() {
    const m = htmlSourceTarget;
    if (!m || !m.file || !m.file.id) return;
    const content = $('htmlSourceText').value;
    if (!content.trim()) { CS.toast('HTML 源码不能为空'); return; }
    const btn = $('htmlSourceSave');
    btn.disabled = true;
    btn.textContent = '保存中…';
    $('htmlSourceStatus').textContent = '正在保存并更新课件…';
    try {
      const data = await CS.api('/api/teacher/files/' + m.file.id + '/source', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ content: content })
      });
      m.file.size = data.size;
      m.file.sha256 = data.sha256;
      htmlSourceDirty = false;
      $('htmlSourceText').value = '';
      closeHtmlSourceEditor(true);
      await loadTeaching();
      CS.toast('课件已更新，学生端和投屏已生效');
    } catch (e) {
      $('htmlSourceStatus').textContent = '保存失败：' + e.message;
      CS.toast('保存失败：' + e.message);
    } finally {
      if ($('htmlSourceSave')) { btn.disabled = false; btn.textContent = '保存并更新'; }
    }
  }
  if ($('htmlSourceModal')) {
    $('htmlSourceClose').onclick = function () { closeHtmlSourceEditor(false); };
    $('htmlSourceCancel').onclick = function () { closeHtmlSourceEditor(false); };
    $('htmlSourceSave').onclick = saveHtmlSource;
    $('htmlSourceText').addEventListener('input', function () {
      htmlSourceDirty = true;
      $('htmlSourceStatus').textContent = '已修改，尚未保存 · 共 ' + $('htmlSourceText').value.length + ' 个字符';
    });
    $('htmlSourceModal').addEventListener('click', function (e) { if (e.target.id === 'htmlSourceModal') closeHtmlSourceEditor(false); });
  }

  async function refreshCur() {
    if (!cur) return;
    const detail = await CS.api('/api/teacher/courses/' + cur.id);
    cur = detail;
    // 侧栏卡片与下拉都读 courses 里的副本，改标题/科目后必须同步，否则要刷新页面才更新
    courses = courses.map(c => c.id === cur.id ? Object.assign({}, c, {
      title: cur.title, subject: cur.subject, subtitle: cur.subtitle, description: cur.description,
      visible: cur.visible, discussion_open: cur.discussion_open,
      file_count: (cur.files || []).filter(f => f.category !== 'courseware').length,
      file_size: (cur.files || []).filter(f => f.category !== 'courseware').reduce((s, f) => s + f.size, 0)
    }) : c);
    $('cSubject').value = cur.subject || '';
    renderCourseHeader();
    renderFiles(); renderTabs(); renderCourseBar(); renderOverview();
  }

  // 上传
  const drop = $('drop'), fileInput = $('file');
  const planInput = $('planFile');
  drop.onclick = () => fileInput.click();
  drop.ondragover = e => { e.preventDefault(); drop.classList.add('hot'); };
  drop.ondragleave = () => drop.classList.remove('hot');
  drop.ondrop = e => { e.preventDefault(); drop.classList.remove('hot'); upload([].slice.call(e.dataTransfer.files), 'material'); };
  fileInput.onchange = () => { upload([].slice.call(fileInput.files), 'material'); fileInput.value = ''; };
  $('btnPlanUp').onclick = () => planInput.click();
  planInput.onchange = () => { upload([].slice.call(planInput.files), 'plan'); planInput.value = ''; };

  let upXhr = null;        // 正在跑的 XHR，取消时 abort
  let upCancelled = false;

  function setProgress(pct) {
    const v = Math.max(0, Math.min(100, pct));
    $('progFill').style.width = v.toFixed(1) + '%';
  }

  $('btnUpCancel').onclick = function () {
    upCancelled = true;
    if (upXhr) { try { upXhr.abort(); } catch (e) {} }
    $('progTip').textContent = '正在取消…';
  };

  function uploadOne(file, onProgress, isPlan) {
    return new Promise(function (resolve, reject) {
      const xhr = new XMLHttpRequest();
      upXhr = xhr;
      xhr.open('POST', '/api/teacher/courses/' + encodeURIComponent(cur.id) +
        '/files' + (isPlan ? '?category=plan' : ''));
      const t = CS.token();
      if (t) xhr.setRequestHeader('Authorization', 'Bearer ' + t);
      xhr.upload.onprogress = e => {
        if (e.lengthComputable && onProgress) onProgress(e.loaded, e.total);
      };
      xhr.onload = () => {
        upXhr = null;
        if (xhr.status >= 200 && xhr.status < 300) resolve(xhr.responseText);
        else {
          let msg = 'HTTP ' + xhr.status;
          try { msg = (JSON.parse(xhr.responseText) || {}).error || msg; } catch (e) {}
          reject(new Error(msg));
        }
      };
      xhr.onerror = () => { upXhr = null; reject(new Error('网络中断')); };
      xhr.onabort = () => { upXhr = null; reject(new Error('已取消')); };
      const fd = new FormData();
      fd.append('file', file);
      xhr.send(fd);
    });
  }

  async function upload(files, category) {
    if (!files.length || !cur) return;
    const isPlan = category === 'plan';
    const label = isPlan ? '教案' : '资料';
    upCancelled = false;
    let ok = 0, bad = 0;
    const failed = [];
    const total = files.length;
    $('progWrap').classList.remove('hidden');
    $('btnUpCancel').classList.remove('hidden');
    setProgress(0);
    for (let i = 0; i < total; i++) {
      if (upCancelled) break;
      $('progress').textContent = label + '（' + (i + 1) + '/' + total + '）' + files[i].name;
      $('progTip').textContent = label + '（' + (i + 1) + '/' + total + '）' + files[i].name;
      setProgress(i / total * 100);
      try {
        const raw = await uploadOne(files[i], function (loaded, t2) {
          setProgress(((i + (t2 ? loaded / t2 : 0)) / total) * 100);
          $('progTip').textContent = label + '（' + (i + 1) + '/' + total + '）' + files[i].name +
            ' · ' + Math.round(loaded / t2 * 100) + '%';
        }, isPlan);
        const up = JSON.parse(raw);
        ok++;
        // 资料上传成功后自动挂到当前课时，成为可投屏的课件条目；教案不挂课时
        if (!isPlan && curLessonId) {
          try {
            await CS.post('/api/teacher/courses/' + cur.id + '/materials/by-file', {
              lesson_id: curLessonId, title: '', file_id: up.id
            });
          } catch (e2) { CS.toast('文件已上传，但挂到课时失败：' + e2.message); }
        }
      }
      catch (e) {
        if (upCancelled) break;
        bad++;
        failed.push(files[i].name + '（' + e.message + '）');
        CS.toast('失败：' + files[i].name + ' · ' + e.message);
      }
    }
    setProgress(upCancelled ? 0 : 100);
    $('btnUpCancel').classList.add('hidden');
    if (upCancelled) {
      $('progress').textContent = label + '已取消：成功 ' + ok + (bad ? '，失败 ' + bad : '');
      $('progTip').textContent = '上传已取消（已传完的文件保留在列表里）';
    } else {
      $('progress').textContent = label + '完成：成功 ' + ok + (bad ? '，失败 ' + bad : '');
      $('progTip').textContent = bad
        ? ('有 ' + bad + ' 个文件失败：' + failed.slice(0, 3).join('；') + (failed.length > 3 ? '…' : ''))
        : (isPlan ? '教案已存入，学生端看不到' : '全部上传完成，学生现在可以下载');
    }
    await refreshCur();
  }

  // ---------------- 课时 / 课件制作 / 上课 ----------------
  let lessons = [], materials = [], curLessonId = '', editingId = '', live = null;

  function matOf(id) { return materials.find(m => m.id === id); }
  function lessonOf(id) { return lessons.find(l => l.id === id); }
  function matsOfLesson(lid) { return materials.filter(m => (m.lesson_id || '') === (lid || '')); }

  /// 本地连接器创建的 AI 草稿：隐藏的 page 材料，editor_json.aiDraft 带来源标记。
  function parseDraftMarker(m) {
    if (!m || m.kind !== 'page' || !m.editor_json) return null;
    try {
      const doc = typeof m.editor_json === 'string' ? JSON.parse(m.editor_json) : m.editor_json;
      const mark = doc && doc.aiDraft;
      if (mark && typeof mark === 'object' && mark.source === 'doubao-local-connector') {
        return { doc: doc, meta: mark };
      }
    } catch (e) { /* 结构坏了当普通材料 */ }
    return null;
  }

  function aiDraftEntries() {
    return (materials || []).filter(function (m) {
      return m.visible === false && !!parseDraftMarker(m);
    }).map(function (m) {
      const info = parseDraftMarker(m);
      const pages = (info.doc && Array.isArray(info.doc.pages)) ? info.doc.pages : [];
      return { material: m, meta: info.meta, pageCount: pages.length };
    });
  }

  function openDraftForConfirm(m) {
    if (!m) return;
    const lid = m.lesson_id || '';
    if (lid && lid !== curLessonId) {
      curLessonId = lid;
      renderLessons();
      renderMaterials();
      renderCourseBar();
    }
    openDeck(m);
    CS.toast('AI 草稿已打开：先预览确认效果，无误后点「保存并发布」');
  }

  function renderAiDraftList() {
    const box = $('aiDraftList');
    if (!box) return;
    const list = aiDraftEntries();
    const st = $('aiDraftsState');
    if (st) st.textContent = '当前课程 ' + list.length + ' 份待确认草稿';
    if (!list.length) {
      box.innerHTML = '<div class="empty">当前课程还没有待确认的 AI 草稿。在豆包对话里让本地连接器生成后，点刷新即可看到。</div>';
      return;
    }
    box.innerHTML = list.map(function (item, i) {
      const m = item.material;
      const l = lessonOf(m.lesson_id || '');
      const when = item.meta.updated_at || item.meta.created_at || m.created_at || '';
      const histCount = Array.isArray(item.meta.history) ? item.meta.history.length : 0;
      const ver = Number(item.meta.version) || 1;
      return '<div class="filerow" data-draft-row="' + i + '">' +
        '<div class="icon text">AI 草稿</div>' +
        '<div class="meta"><div class="name">' + CS.esc(m.title || '未命名课件') + '</div>' +
        '<div class="sub">' + CS.esc(l ? l.title : '未挂课时') + ' · ' + item.pageCount + ' 页 · v' + ver +
        (histCount ? '（共 ' + (histCount + 1) + ' 版）' : '') + ' · 待教师确认' +
        (when ? ' · ' + CS.esc(CS.fmtTime(when)) : '') + '</div></div>' +
        '<div class="ops">' +
        '<button class="btn small" data-draft-open="' + i + '" type="button">预览并确认</button>' +
        '<button class="btn small danger" data-draft-del="' + i + '" type="button">删除草稿</button>' +
        '</div></div>';
    }).join('');
    box.querySelectorAll('[data-draft-open]').forEach(function (btn) {
      btn.onclick = function () {
        const item = aiDraftEntries()[+btn.dataset.draftOpen];
        if (item) openDraftForConfirm(item.material);
      };
    });
    box.querySelectorAll('[data-draft-del]').forEach(function (btn) {
      btn.onclick = async function () {
        const item = aiDraftEntries()[+btn.dataset.draftDel];
        if (!item) return;
        if (!(await CS.confirm({
          title: '删除 AI 草稿',
          body: '删除草稿「' + (item.material.title || '未命名课件') + '」？\n只删除这份未发布草稿，不影响已发布课件。',
          okText: '删除草稿', danger: true
        }))) return;
        try {
          await CS.del('/api/teacher/materials/' + item.material.id);
          CS.toast('草稿已删除');
          await loadTeaching();
        } catch (e) { CS.toast('删除失败：' + e.message); }
      };
    });
  }

  async function loadTeaching() {
    if (!cur) return;
    try {
      const [l, m, lv] = await Promise.all([
        CS.api('/api/teacher/courses/' + cur.id + '/lessons'),
        CS.api('/api/teacher/courses/' + cur.id + '/materials'),
        CS.api('/api/teacher/courses/' + cur.id + '/live')
      ]);
      lessons = l.lessons || [];
      materials = m.materials || [];
      live = lv.live || null;
    } catch (e) {
      CS.toast('加载课时失败：' + e.message);
      return;
    }
    if (!curLessonId || !lessons.some(x => x.id === curLessonId)) {
      curLessonId = lessons.length ? lessons[0].id : '';
    }
    renderLessons();
    renderMaterials();
    renderCourseBar();
    renderLive();
    fillBoardLessons();
    loadBoard();
    loadDiscussion();
    renderCourseHeader();
    renderOverview();
    updateTabBadges();
    renderAiDraftList();
  }

  /// 标签页上的计数：资料/教案/课时/未提交/未回复
  function updateTabBadges() {
    const plans = (cur && cur.files ? cur.files : []).filter(f => f.category === 'plan').length;
    const mats = (cur && cur.files ? cur.files : []).filter(f => f.category === 'material').length;
    setBadge('tbMat', mats);
    setBadge('tbPlan', plans);
    setBadge('tbLessons', (lessons || []).length);
  }

  function renderLessons() {
    if (!lessons.length) {
      $('lessonList').innerHTML = '<div class="empty">还没有章节，先在上面的输入框新增一个</div>';
      return;
    }
    $('lessonList').innerHTML = lessons.map(function (l, i) {
      const on = l.id === curLessonId ? 'on' : '';
      const cnt = matsOfLesson(l.id).length;
      return '<div class="lessonchip ' + on + '" data-l="' + CS.esc(l.id) + '">' +
        '<span class="lcnum">第' + (i + 1) + '章</span>' +
        '<span class="lc-t">' + CS.esc(l.title) + '</span>' +
        '<span class="cnt">' + cnt + '</span>' +
        '<span class="lc-ops">' +
          '<button class="lcbtn" data-up="' + i + '" title="上移章节" aria-label="上移章节">↑</button>' +
          '<button class="lcbtn" data-down="' + i + '" title="下移章节" aria-label="下移章节">↓</button>' +
          '<button class="lcbtn" data-ren="' + i + '" title="改名" aria-label="章节改名">改名</button>' +
          '<button class="lcbtn danger" data-rml="' + i + '" title="删除章节" aria-label="删除章节">删</button>' +
        '</span></div>';
    }).join('') + '<div class="lessonchip" data-l="">课程资料区（不属于某个章节）</div>';

    $('lessonList').querySelectorAll('[data-l]').forEach(function (b) {
      b.onclick = function () {
        curLessonId = b.dataset.l;
        renderLessons();
        renderMaterials();
        renderCourseBar();
      };
    });
    $('lessonList').querySelectorAll('[data-up]').forEach(function (b) {
      b.onclick = function (ev) { ev.stopPropagation(); moveLesson(lessons[+b.dataset.up].id, -1); };
    });
    $('lessonList').querySelectorAll('[data-down]').forEach(function (b) {
      b.onclick = function (ev) { ev.stopPropagation(); moveLesson(lessons[+b.dataset.down].id, 1); };
    });
    $('lessonList').querySelectorAll('[data-ren]').forEach(function (b) {
      b.onclick = async function (ev) {
        ev.stopPropagation();
        const l = lessons[+b.dataset.ren];
        const name = await CS.prompt({ title: '章节改名', label: '章节标题（1~80 字）', value: l.title });
        if (name == null) return;
        const t = String(name).trim();
        if (!t || t === l.title) return;
        try {
          await CS.patch('/api/teacher/lessons/' + l.id, { title: t, summary: l.summary || '' });
          CS.toast('章节已改名');
          await loadTeaching();
        } catch (e) { CS.toast('改名失败：' + e.message); }
      };
    });
    $('lessonList').querySelectorAll('[data-rml]').forEach(function (b) {
      b.onclick = async function (ev) {
        ev.stopPropagation();
        const l = lessons[+b.dataset.rml];
        const n = matsOfLesson(l.id).length;
        if (!(await CS.confirm({
          title: '删除章节',
          body: '删除章节「' + l.title + '」？\n里面挂的 ' + n + ' 个课件不会被删除，会回到“课程资料区”。',
          okText: '删除章节', danger: true
        }))) return;
        try {
          await CS.del('/api/teacher/lessons/' + l.id);
          CS.toast('章节已删除');
          if (curLessonId === l.id) curLessonId = '';
          await loadTeaching();
        } catch (e) { CS.toast('删除失败：' + e.message); }
      };
    });
  }

  async function moveLesson(id, dir) {
    try {
      const r = await CS.post('/api/teacher/lessons/' + id + '/move', { dir: dir });
      if (r && r.lessons) lessons = r.lessons;
      renderLessons();
      renderMaterials();
      renderCourseBar();
      fillBoardLessons();
    } catch (e) { CS.toast('调整顺序失败：' + e.message); }
  }

  function renderMaterials() {
    const list = matsOfLesson(curLessonId);
    if (!list.length) {
      $('materialList').innerHTML = '<div class="empty">这个章节还没有课件：可以“新建页面课件”，也可以上传文件（上传后自动挂到当前章节）</div>';
      return;
    }
    $('materialList').innerHTML = list.map(function (m, i) {
      const isDeck = m.kind === 'page' && !!m.editor_json;
      const draftInfo = parseDraftMarker(m);
      const isAiDraft = !!draftInfo && m.visible === false;
      const wrappedHtml = m.kind === 'page' && m.file && m.file.category === 'courseware' && m.file.kind === 'html';
      const kindLabel = wrappedHtml ? '章节课件' : m.kind === 'file' ? (m.file ? CS.kindLabel(m.file.kind) : 'FILE') : (isAiDraft ? 'AI 草稿' : (isDeck ? '课件' : '页面'));
      const sub = m.kind === 'file' && m.file
        ? CS.fmtSize(m.file.size) + (m.file.compressed ? ' · 已压缩存储' : '') +
          ' · 上传 ' + CS.fmtTime(m.file.created_at || m.created_at)
        : wrappedHtml ? '平台章节课件 · 隔离互动页面（支持平台内编辑 HTML 源码） · ' + CS.fmtSize(m.file.size)
        : (isAiDraft ? 'AI 制作课件草稿 · 未发布 · v' + (Number(draftInfo.meta.version) || 1) + ' · 待教师确认发布 · ' + ((draftInfo.doc.pages || []).length) + ' 页'
          : (isDeck ? '课堂课件 · 教师版+学生版' : '平台内制作 · ' + ((m.content || '').length) + ' 字符')) +
          ' · 创建 ' + CS.fmtTime(m.created_at);
      const visible = m.visible !== false;
      return '<div class="filerow">' +
        '<div class="icon ' + (m.kind === 'file' && m.file ? CS.esc(m.file.kind) : 'text') + '">' + CS.esc(kindLabel) + '</div>' +
        '<div class="meta"><div class="name">' + CS.esc(m.title) + '</div>' +
        '<div class="sub">' + sub + ' · ' + (visible ? '<span style="color:#2f6b4f">学生可见</span>' : '<span style="color:#b07b1e">已隐藏</span>') + '</div></div>' +
        '<div class="ops">' +
        '<button class="btn small gray" data-up="' + i + '" title="上移" aria-label="上移课件">↑</button>' +
        '<button class="btn small gray" data-down="' + i + '" title="下移" aria-label="下移课件">↓</button>' +
        (m.kind === 'page' && visible ? '<button class="btn small gray" data-show="' + i + '" aria-label="投屏到学生端">投屏</button>' : '') +
        (m.kind === 'page' ? '<button class="btn small gray" data-edit="' + i + '" aria-label="' + (wrappedHtml ? '编辑课件 HTML 源码' : '编辑课件') + '">' + (isAiDraft ? '预览确认' : (wrappedHtml ? '编辑HTML' : '编辑')) + '</button>' : '') +
        (isDeck ? '<button class="btn small gray" data-stats="' + i + '" aria-label="查看作答统计">统计</button>' : '') +
        (m.kind === 'file' || wrappedHtml ? '<button class="btn small gray" data-open="' + i + '" aria-label="打开课件">打开</button>' : '') +
        '<button class="btn small gray" data-vis="' + i + '" aria-label="' + (visible ? '对学生隐藏' : '对学生放出') + '">' + (visible ? '隐藏' : '放出') + '</button>' +
        '<button class="btn small danger" data-del="' + i + '" aria-label="删除课件">删除</button>' +
        '</div></div>';
    }).join('');

    $('materialList').querySelectorAll('[data-show]').forEach(b => b.onclick = () => pushToLive(list[+b.dataset.show]));
    $('materialList').querySelectorAll('[data-up]').forEach(b => b.onclick = () => moveMaterial(list[+b.dataset.up].id, -1));
    $('materialList').querySelectorAll('[data-down]').forEach(b => b.onclick = () => moveMaterial(list[+b.dataset.down].id, 1));
    $('materialList').querySelectorAll('[data-edit]').forEach(b => b.onclick = function () {
      const m = list[+b.dataset.edit];
      if (m && parseDraftMarker(m) && m.visible === false) return openDraftForConfirm(m);
      const wrapped = m && m.kind === 'page' && m.file && m.file.category === 'courseware' && m.file.kind === 'html';
      if (wrapped) return openHtmlSourceEditor(m);
      if (m && m.editor_json) openDeck(m); else openPageEditor(m);
    });
    $('materialList').querySelectorAll('[data-stats]').forEach(b => b.onclick = function () {
      const m = list[+b.dataset.stats];
      if (m) openStatsModal(m);
    });
    $('materialList').querySelectorAll('[data-open]').forEach(b => b.onclick = () => openPreview(list[+b.dataset.open].file));
    $('materialList').querySelectorAll('[data-vis]').forEach(b => b.onclick = async function () {
      const m = list[+b.dataset.vis];
      try {
        await CS.patch('/api/teacher/materials/' + m.id + '/visible', { visible: !(m.visible !== false) });
        await loadTeaching();
      } catch (e) { CS.toast('操作失败：' + e.message); }
    });
    $('materialList').querySelectorAll('[data-del]').forEach(b => b.onclick = async function () {
      const m = list[+b.dataset.del];
      if (!(await CS.confirm({
        title: '删除课件', body: '删除课件「' + m.title + '」？\n上传的文件实体不会被删除。',
        okText: '删除', danger: true
      }))) return;
      try { await CS.del('/api/teacher/materials/' + m.id); CS.toast('已删除'); await loadTeaching(); }
      catch (e) { CS.toast('删除失败：' + e.message); }
    });
  }

  async function moveMaterial(id, dir) {
    try {
      const r = await CS.post('/api/teacher/materials/' + id + '/move', { dir: dir });
      if (r && r.materials) materials = r.materials;
      renderMaterials();
    } catch (e) { CS.toast('调整顺序失败：' + e.message); }
  }

  $('btnReloadTeach').onclick = loadTeaching;

  $('btnAddLesson').onclick = async function () {
    const title = $('lessonTitleInput').value.trim();
    if (!title) { CS.toast('先填章节标题'); return; }
    try {
      const l = await CS.post('/api/teacher/courses/' + cur.id + '/lessons', {
        title: title, summary: $('lessonSummaryInput').value.trim()
      });
      $('lessonTitleInput').value = ''; $('lessonSummaryInput').value = '';
      curLessonId = l.id;
      CS.toast('章节已添加');
      await loadTeaching();
    } catch (e) { CS.toast('新增失败：' + e.message); }
  };

  let pageDirty = false;

  function openPageEditor(m) {
    editingId = m ? m.id : '';
    pageDirty = false;
    $('pageTitle').value = m ? m.title : '';
    $('pageContent').value = m ? (m.content || '') : '<h2>本页标题</h2>\n<p>把要点写在这里。</p>\n<ul>\n  <li>要点一</li>\n  <li>要点二</li>\n</ul>';
    $('pageEditor').classList.remove('hidden');
    $('pagePreview').classList.add('hidden');
    $('pageTip').textContent = m ? '正在编辑已有课件' : '新建课件，保存后出现在当前章节';
    $('pageTitle').focus();
    syncEditorSaveDock();
  }

  $('btnNewPage').onclick = function () { openPageEditor(null); };
  $('pageTitle').addEventListener('input', function () { pageDirty = true; syncEditorSaveDock(); });
  $('pageContent').addEventListener('input', function () { pageDirty = true; syncEditorSaveDock(); });
  $('btnCancelPage').onclick = async function () {
    if (pageDirty && !(await CS.confirm({ title: '放弃这次编辑？', body: '页面课件有改动还没保存，离开会丢掉。', okText: '离开', danger: true }))) return;
    $('pageEditor').classList.add('hidden');
    editingId = '';
    pageDirty = false;
    syncEditorSaveDock();
  };
  $('btnPreviewPage').onclick = function () {
    const box = $('pagePreview');
    box.innerHTML = $('pageContent').value;
    box.classList.remove('hidden');
  };
  $('btnSavePage').onclick = async function () {
    const title = $('pageTitle').value.trim();
    const content = $('pageContent').value;
    if (!title) { CS.toast('课件标题不能为空'); return; }
    try {
      if (editingId) {
        await CS.patch('/api/teacher/materials/' + editingId, { title: title, content: content });
      } else {
        await CS.post('/api/teacher/courses/' + cur.id + '/pages', {
          lesson_id: curLessonId || null, title: title, content: content
        });
      }
      CS.toast('已保存');
      $('pageEditor').classList.add('hidden');
      editingId = '';
      pageDirty = false;
      syncEditorSaveDock();
      await loadTeaching();
    } catch (e) { CS.toast('保存失败：' + e.message); }
  };

  /// 课件编辑器底部常驻保存条：按当前打开的是“课堂课件”还是“页面课件”切换动作
  function syncEditorSaveDock() {
    const dock = $('editorSaveDock');
    if (!dock) return;
    if (!$('liveStage').classList.contains('hidden')) { dock.classList.add('hidden'); return; }
    const deckOpen = !$('deckEditor').classList.contains('hidden');
    const pageOpen = !$('pageEditor').classList.contains('hidden');
    if (!deckOpen && !pageOpen) { dock.classList.add('hidden'); return; }
    dock.classList.remove('hidden');
    const st = $('editorSaveState');
    const btn = $('btnEditorSave');
    if (deckOpen) {
      btn.textContent = deckDraftPublish ? '保存并发布' : '保存课件';
      btn.title = deckDraftPublish ? '确认无误后发布给所有学生' : '保存课件（Ctrl+S）';
      if (deckDirty) { st.textContent = deckDraftPublish ? 'AI 草稿 · 待确认（有改动）' : '有未保存改动'; st.className = 'edsstate'; }
      else if (deckDraftPublish) { st.textContent = 'AI 草稿 · 待确认，学生暂时看不到'; st.className = 'edsstate new'; }
      else if (!deckEditingId) { st.textContent = '新课件未保存'; st.className = 'edsstate new'; }
      else { st.textContent = '已保存'; st.className = 'edsstate saved'; }
    } else {
      btn.textContent = '保存页面';
      btn.title = '保存页面（Ctrl+S）';
      if (pageDirty) { st.textContent = '有未保存改动'; st.className = 'edsstate'; }
      else if (!editingId) { st.textContent = '新页面未保存'; st.className = 'edsstate new'; }
      else { st.textContent = '已保存'; st.className = 'edsstate saved'; }
    }
  }
  $('btnEditorSave').onclick = function () {
    if (!$('deckEditor').classList.contains('hidden')) { $('btnDeckSave').click(); return; }
    if (!$('pageEditor').classList.contains('hidden')) $('btnSavePage').click();
  };
  document.addEventListener('keydown', function (e) {
    if (!(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== 's') return;
    if ($('deckEditor').classList.contains('hidden') && $('pageEditor').classList.contains('hidden')) return;
    e.preventDefault();
    $('btnEditorSave').click();
  });

  // ---------------- 给课件插外来图片 / 附件 ----------------
  let assetMode = 'page';   // page（页面课件）| deckImg（图片块）| deckFile（附件块）
  let assetBlock = null;

  /// 可选池：学生能看的资料（教案与隐藏文件不列，插进课件会 404）
  function assetPool(onlyImage) {
    return (cur && cur.files ? cur.files : []).filter(function (f) {
      if (f.category !== 'material') return false;
      if (f.visible === false) return false;
      return onlyImage ? f.kind === 'image' : true;
    });
  }

  function openAssetPicker(mode, block) {
    if (!cur) { CS.toast('先选一门课'); return; }
    assetMode = mode || 'page';
    assetBlock = block || null;
    $('assetTitle').textContent = assetMode === 'deckImg' ? '选一张图插进课件'
      : (assetMode === 'deckFile' ? '选一个文件做成附件'
      : (assetMode === 'deckCode' ? '选一个网页做成互动区块' : '插入图片 / 附件'));
    $('assetTip').textContent = assetMode === 'page'
      ? '只列学生能看的资料。点图片＝插进页面，点其它文件＝生成下载链接。'
      : '只列学生能看的资料，选完自动填进当前区块。';
    $('assetProg').textContent = '';
    renderAssetList();
    $('assetModal').classList.add('show');
  }

  function closeAssetPicker() { $('assetModal').classList.remove('show'); }

  function renderAssetList() {
    const onlyImg = assetMode === 'deckImg';
    const onlyHtml = assetMode === 'deckCode';
    const list = onlyHtml
      ? (cur && cur.files ? cur.files : []).filter(function (f) { return f.kind === 'html' && f.visible !== false && f.category === 'material'; })
      : assetPool(onlyImg);
    if (!list.length) {
      $('assetList').innerHTML = '<div class="empty">' +
        (onlyImg ? '还没有图片资料，点右上「上传新文件」传一张'
          : onlyHtml ? '还没有网页资料，点右上「上传新文件」传一个 .html' : '还没有资料，点右上「上传新文件」') + '</div>';
      return;
    }
    $('assetList').innerHTML = list.map(function (f) {
      const thumb = f.kind === 'image'
        ? '<img src="/api/files/' + CS.esc(f.id) + '/raw" alt="">'
        : '<span class="aicon">' + CS.esc(CS.kindLabel(f.kind)) + '</span>';
      return '<div class="assetitem" data-fid="' + CS.esc(f.id) + '">' +
        '<div class="athumb">' + thumb + '</div>' +
        '<div class="ameta"><div class="aname">' + CS.esc(f.name) + '</div>' +
        '<div class="asub">' + CS.esc(CS.kindLabel(f.kind)) + ' · ' + CS.fmtSize(f.size) + '</div></div>' +
        '</div>';
    }).join('');
    $('assetList').querySelectorAll('.assetitem').forEach(function (el) {
      el.onclick = function () { insertAsset(el.dataset.fid); };
    });
  }

  function insertAsset(fid) {
    const f = (cur && cur.files ? cur.files : []).find(function (x) { return x.id === fid; });
    if (!f) return;

    if (assetMode === 'deckImg') {
      if (f.kind !== 'image') { CS.toast('这个文件不是图片'); return; }
      assetBlock.src = '/api/files/' + f.id + '/raw';
      if (!assetBlock.width) assetBlock.width = 80;
      closeAssetPicker();
      renderDeckBlocks();
      CS.toast('已放进图片块');
      return;
    }
    if (assetMode === 'deckCode') {
      if (f.kind !== 'html') { CS.toast('这个文件不是网页'); return; }
      assetBlock.fileId = f.id;
      assetBlock.name = f.name;
      if (!assetBlock.height) assetBlock.height = 420;
      closeAssetPicker();
      renderDeckBlocks();
      CS.toast('已做成互动区块');
      return;
    }
    if (assetMode === 'deckFile') {
      assetBlock.href = '/api/files/' + f.id + '/download';
      assetBlock.name = f.name;
      assetBlock.sizeLabel = CS.fmtSize(f.size);
      closeAssetPicker();
      renderDeckBlocks();
      CS.toast('已挂成附件');
      return;
    }

    // 页面课件：图片插 <img>，其它插下载链接（插到光标处）
    let snippet;
    if (f.kind === 'image') {
      snippet = '<img src="/api/files/' + f.id + '/raw" alt="' + CS.esc(f.name) +
        '" style="max-width:100%;border-radius:8px;margin:12px 0;">';
    } else {
      snippet = '<p><a href="/api/files/' + f.id + '/download" target="_blank" rel="noopener">' +
        CS.esc(f.name) + '</a> <span style="color:#6b7280;font-size:13px">（' +
        CS.esc(CS.kindLabel(f.kind)) + '，' + CS.fmtSize(f.size) + '）</span></p>';
    }
    const ta = $('pageContent');
    const s = ta.selectionStart == null ? ta.value.length : ta.selectionStart;
    const e = ta.selectionEnd == null ? ta.value.length : ta.selectionEnd;
    ta.value = ta.value.slice(0, s) + snippet + ta.value.slice(e);
    ta.selectionStart = ta.selectionEnd = s + snippet.length;
    ta.focus();
    closeAssetPicker();
    CS.toast('已插入，点「预览」看效果，别忘保存');
  }

  $('btnInsAsset').onclick = function () { openAssetPicker('page'); };
  $('assetClose').onclick = closeAssetPicker;
  $('assetUpload').onclick = function () { $('assetFile').click(); };
  $('assetFile').onchange = async function () {
    const input = $('assetFile');
    const files = [].slice.call(input.files || []);
    input.value = '';
    if (!files.length || !cur) return;
    for (let i = 0; i < files.length; i++) {
      $('assetProg').textContent = '上传中（' + (i + 1) + '/' + files.length + '）：' + files[i].name;
      try {
        const fd = new FormData();
        fd.append('file', files[i]);
        const res = await fetch('/api/teacher/courses/' + cur.id + '/files', {
          method: 'POST', headers: CS.headers(), body: fd
        });
        const r = await res.json();
        if (!res.ok) throw new Error(r.error || ('HTTP ' + res.status));
      } catch (e) { CS.toast('上传失败：' + files[i].name + ' · ' + e.message); }
    }
    await refreshCur();
    renderAssetList();
    $('assetProg').textContent = '上传完成，点下面的文件即可插入';
  };

  // ---------------- 课堂课件（可视化编辑器，按页组织） ----------------
  const DECK_LABEL = { title: '标题', text: '正文', image: '图片', columns: '分栏', file: '附件', button: '按钮', nav: '导航栏', code: '代码/互动', single: '单选题', multi: '多选题', fill: '填空题', qa: '问答题', note: '教师讲解' };
  let deck = null;
  let deckRoot = null;
  let deckTeacher = null;
  let deckMode = 'student';
  let teacherAiOverview = null;
  let teacherAiResult = null;
  let aiChatHistory = [];
  let aiChatBusy = false;
  let aiChatContext = null;
  let aiChatRequestSeq = 0;
  let directAiSkills = null;
  let deckEditingId = '';
  let deckDraftPublish = false;   // 当前打开的是本地连接器创建的未发布 AI 草稿，保存=教师确认发布
  let deckDraftMeta = null;       // 当前 AI 草稿的 aiDraft 元数据（版本/历史快照）
  let deckDraftRolledBackTo = 0;  // 本次编辑中刚回滚到的历史版本（尚未发布）
  let deckPage = 0;
  let deckDirty = false;
  let undoStack = [];
  let draftKey = '';
  let dragFrom = -1;
  let deckLiveTimer = null;
  let deckLiveCollapsed = false;
  let deckLiveEdit = true;

  function uid() { return 'b' + Date.now().toString(36) + Math.random().toString(36).slice(2, 6); }
  function tesc(s) {
    return String(s == null ? '' : s).replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
  }

  function deckDefault() {
    return {
      v: 2,
      theme: { font: "system-ui, -apple-system, 'Segoe UI', 'Microsoft YaHei', sans-serif", size: 22, color: '#1f2937', bg: '#ffffff', accent: '#0f5132', pagerStyle: 'bar', pagerPrev: '上一页', pagerNext: '下一页' },
      pages: [{
        id: uid(), title: '第 1 页', layout: 'free', blocks: [
          { id: uid(), type: 'title', text: '课堂标题', style: { size: 44, align: 'center' }, box: { x: 10, y: 14, w: 80, h: 16 } },
          { id: uid(), type: 'text', text: '把这一页的要点写在这里。', style: { size: 24, align: 'center', frame: false }, box: { x: 15, y: 36, w: 70, h: 12 } }
        ]
      }]
    };
  }

  /// 兼容旧数据：v1 只有 blocks，整体当成一页
  function normalizeDeck(raw) {
    const doc = raw && typeof raw === 'object' ? raw : deckDefault();
    if (!Array.isArray(doc.pages) || !doc.pages.length) {
      doc.pages = [{ id: uid(), title: '第 1 页', blocks: Array.isArray(doc.blocks) ? doc.blocks : [] }];
      delete doc.blocks;
    }
    doc.pages.forEach(function (p, i) {
      if (!p.id) p.id = uid();
      if (!p.title) p.title = '第 ' + (i + 1) + ' 页';
      if (!Array.isArray(p.blocks)) p.blocks = [];
      fixDeckCols(p.blocks);
      fixFreeBoxes(p);
    });
    doc.theme = doc.theme || deckDefault().theme;
    if (!doc.theme.pagerStyle) doc.theme.pagerStyle = 'bar';
    if (doc.theme.pagerPrev == null) doc.theme.pagerPrev = '上一页';
    if (doc.theme.pagerNext == null) doc.theme.pagerNext = '下一页';
    doc.v = 2;
    return doc;
  }

  /// 自由画布页兜底：顶层块必须有合法 box（百分比 x/y/w/h）；缺失的按顺序往下排。
  /// 旧流式页（无 layout）不动；columns 子块在列内仍是流式，不需要 box。
  function fixFreeBoxes(p) {
    if (!p || p.layout !== 'free') return;
    let y = 8;
    (p.blocks || []).forEach(function (b) {
      if (!b) return;
      const bx = b.box || {};
      const num = function (v, d, lo, hi) {
        const n = Number(v);
        return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : d;
      };
      const w = num(bx.w, 60, 5, 150);
      const h = num(bx.h, b.type === 'title' ? 12 : 16, 4, 150);
      const x = num(bx.x, 8, -90, 99);
      const yy = num(bx.y, y, -90, 99);
      b.box = { x: Math.round(x * 10) / 10, y: Math.round(yy * 10) / 10, w: Math.round(w * 10) / 10, h: Math.round(h * 10) / 10 };
      if (b.pos) delete b.pos;
      y = yy + h + 3;
    });
  }

  /// 分栏容器兜底：cols 必须是「数组的数组」，子块补 id（旧数据/导入数据都过一遍）
  function fixDeckCols(blocks) {
    blocks.forEach(function (b) {
      if (!b || b.type !== 'columns') return;
      if (!Array.isArray(b.cols)) b.cols = [[], []];
      b.cols = b.cols.filter(function (c) { return Array.isArray(c); });
      if (!b.cols.length) b.cols = [[], []];
      b.cols.forEach(function (col) {
        col.forEach(function (cb) {
          if (!cb) return;
          if (!cb.id) cb.id = uid();
          // 子块在列内是流式：清掉残留的 free box / pos，避免宽度/偏移被误用
          delete cb.box;
          delete cb.pos;
        });
      });
      if (!Array.isArray(b.widths)) b.widths = b.cols.map(function () { return Math.round(100 / b.cols.length); });
    });
  }

  function curPage() { return deck && deck.pages ? deck.pages[deckPage] : null; }
  function curBlocks() { const p = curPage(); return p ? p.blocks : []; }
  function cloneDeckDoc(src) {
    const copy = JSON.parse(JSON.stringify(src || {}));
    delete copy.teacher;
    return normalizeDeck(copy);
  }

  // 教师版 = 学生版 + 答案/讲解，首次需要时从学生版复制一份，之后各自独立改。
  function makeTeacherDeck() {
    if (!deckRoot) return null;
    const doc = cloneDeckDoc(deckRoot);
    doc.theme = deckRoot.theme; // 版式主题共用，避免两版视觉跑偏
    return doc;
  }

  function ensureTeacherDeck() {
    if (!deckTeacher && deckRoot) deckTeacher = makeTeacherDeck();
    return deckTeacher;
  }

  function previewDocFor(mode) {
    const m = mode || previewMode;
    return m === 'teacher' ? (deckTeacher || deckRoot) : deckRoot;
  }

  function syncDeckVerUI() {
    const tabs = $('deckVerTabs');
    if (tabs) {
      tabs.querySelectorAll('[data-deck-ver]').forEach(function (btn) {
        const on = btn.dataset.deckVer === deckMode;
        btn.classList.toggle('on', on);
        btn.setAttribute('aria-selected', on ? 'true' : 'false');
      });
    }
    if ($('deckVerHint')) {
      $('deckVerHint').textContent = deckMode === 'teacher'
        ? '教师版：含答案和讲解，可单独修改'
        : '学生版：学生端使用，不含答案';
    }
  }

  function switchDeckMode(mode) {
    const nextMode = mode === 'teacher' ? 'teacher' : 'student';
    const generated = nextMode === 'teacher' && !deckTeacher;
    if (generated) ensureTeacherDeck();
    deckMode = nextMode;
    deck = nextMode === 'teacher' ? deckTeacher : deckRoot;
    if (deck && deckPage >= deck.pages.length) deckPage = Math.max(0, deck.pages.length - 1);
    undoStack = [];
    syncDeckVerUI();
    syncDeckThemeInputs();
    renderDeckPages();
    renderDeckBlocks();
    syncEditorSaveDock();
    syncDeckLayoutBtn();
  }

  function newBlock(type) {
    const b = { id: uid(), type: type, style: {} };
    if (type === 'title') { b.text = '小节标题'; b.style = { size: 26 }; }
    else if (type === 'text') { b.text = '正文内容'; b.style = { size: 22 }; }
    else if (type === 'image') { b.src = ''; b.width = 80; }
    else if (type === 'columns') { b.cols = [[newBlock('text')], [newBlock('text')]]; b.widths = [50, 50]; }
    else if (type === 'file') { b.name = '附件'; b.href = ''; b.sizeLabel = ''; b.text = ''; }
    else if (type === 'button') { b.label = '按钮文字'; b.href = '#'; }
    else if (type === 'nav') b.items = [{ label: '第一页', href: '#' }, { label: '第二页', href: '#' }];
    else if (type === 'code') { b.fileId = ''; b.name = ''; b.height = 420; }
    else if (type === 'single') { b.q = '题干'; b.options = ['选项 A', '选项 B', '选项 C']; b.answer = 0; }
    else if (type === 'multi') { b.q = '题干'; b.options = ['选项 A', '选项 B', '选项 C']; b.answer = [0]; }
    else if (type === 'fill') { b.q = '题干'; b.answer = '答案'; }
    else if (type === 'qa') { b.q = '题干'; b.answer = ''; b.keywords = []; }
    else if (type === 'note') { b.text = '教师讲解：……'; b.teacherOnly = true; b.style = { size: 14 }; }
    return b;
  }

  /// 自由画布设计坐标系：1280×720（16:9）。1 设计像素 = 100/1280 cqw，
  /// 页面容器 container-type:inline-size 后，字号/间距随容器宽度等比缩放，
  /// 学生端拿到的静态 HTML 无需任何 JS 就能整页缩放（PPT 式）。
  function deckFs(px, free) {
    const n = Number(px) || 0;
    return free ? 'calc(' + n + ' * .078125cqw)' : n + 'px';
  }

  function styleAttr(b, free) {
    const st = b.style || {};
    let out = '';
    if (st.size) out += 'font-size:' + deckFs(st.size, free) + ';';
    if (st.color) out += 'color:' + st.color + ';';
    if (st.bg) out += 'background:' + st.bg + ';';
    if (st.align) out += 'text-align:' + st.align + ';';
    return out ? ' style="' + out + '"' : '';
  }

  // 轻量行内富文本：**加粗**、*斜体*、__下划线__、==高亮==，先转义再做白名单替换
  function deckRich(s) {
    let t = CS.esc(String(s == null ? '' : s));
    t = t.replace(/\*\*([\s\S]+?)\*\*/g, '<strong>$1</strong>');
    t = t.replace(/__([\s\S]+?)__/g, '<u>$1</u>');
    t = t.replace(/==([\s\S]+?)==/g, '<mark>$1</mark>');
    t = t.replace(/\*([^*\n]+?)\*/g, '<em>$1</em>');
    return t;
  }
  function fillAnswerText(raw) {
    return String(raw == null ? '' : raw).split(/[|\r\n]+/)
      .map(function (s) { return s.trim(); })
      .filter(function (s) { return s; })
      .join(' / ');
  }

  /// 生成可下发的 HTML：所有页都渲染进 DOM，只有当前页可见（切页不丢已填答案）
  function deckHtml(doc, mode) {
    const th = doc.theme || {};
    const accent = th.accent || '#0f5132';
    const esc = CS.esc;
    // 背景：纯色兜底；设了背景图则叠「白色遮罩 + 图片」多层
    const bgColor = th.bg || '#ffffff';
    let bgCss = 'background:' + bgColor + ';';
    if (th.bgImage) {
      const fit = th.bgFit || 'cover';
      const size = fit === 'tile' ? 'auto' : fit;
      const repeat = fit === 'tile' ? 'repeat' : 'no-repeat';
      const dim = Math.max(0, Math.min(85, Number(th.bgDim) || 0)) / 100;
      const overlay = dim > 0
        ? 'linear-gradient(rgba(255,255,255,' + dim + '),rgba(255,255,255,' + dim + ')),'
        : '';
      const url = String(th.bgImage).replace(/["\\]/g, '');
      bgCss = 'background:' + overlay + 'url("' + url + '") center/' + size + ' ' + repeat + ' ' + bgColor + ';';
    }
    const css = '<style>' +
      '.dck-wrap{font-family:' + th.font + ';font-size:' + (th.size || 17) + 'px;color:' + (th.color || '#1f2937') +
      ';' + bgCss + 'padding:28px 22px;line-height:1.75;font-variant-numeric:tabular-nums;}' +
      '.dck-page[hidden]{display:none;}' +
      '.dck-title{margin:0 0 18px;line-height:1.3;white-space:pre-wrap;}' +
      '.dck-text{white-space:pre-wrap;margin:0 0 16px;text-wrap:pretty;}' +
      '.dck-wrap strong{font-weight:800;}' +
      '.dck-wrap em{font-style:italic;}' +
      '.dck-wrap u{text-decoration:underline;text-underline-offset:2px;}' +
      '.dck-wrap mark{background:#fff1a8;color:inherit;padding:0 2px;border-radius:3px;}' +
      '.dck-edit [data-edit]{border-radius:4px;cursor:text;}' +
      '.dck-edit [data-edit]:hover{outline:1px dashed rgba(15,81,50,.28);outline-offset:2px;}' +
      '.dck-edit [data-edit]:focus{outline:2px solid rgba(15,81,50,.52);outline-offset:2px;background:rgba(255,255,255,.55);}' +
      '.dck-edit [data-edit]:empty:before{content:"点击输入";color:#98a79f;}' +
      '.dck-card{margin:0 0 16px;}' +
      '.dck-card .dck-text{margin:0;}' +
      '.dck-img{display:block;max-width:100%;margin:0 0 16px;border-radius:8px;}' +
      '.dck-btn{display:inline-block;padding:10px 18px;border-radius:999px;background:' + accent + ';color:#fff;text-decoration:none;font-weight:600;}' +
      '.dck-nav{display:flex;gap:10px;flex-wrap:wrap;padding:8px 12px;border-radius:10px;background:#f2f5f2;margin:0 0 16px;}' +
      '.dck-nav a{color:' + accent + ';text-decoration:none;font-weight:600;}' +
      '.dck-q{border:1px solid #e3e8e4;border-radius:12px;padding:14px 16px;margin:0 0 16px;background:#fff;}' +
      '.dck-qtext{font-weight:600;margin:0 0 10px;white-space:pre-wrap;text-wrap:pretty;}' +
      '.dck-opt{display:block;padding:7px 10px;margin:6px 0;border:1px solid transparent;border-radius:8px;cursor:pointer;background:#f8faf9;transition:background-color .22s cubic-bezier(.18,.82,.22,1),border-color .22s cubic-bezier(.18,.82,.22,1),box-shadow .22s cubic-bezier(.18,.82,.22,1);}' +
      '.dck-opt input{margin-right:8px;accent-color:#3f6f9f;}' +
      '.dck-opt:not(.dck-ok):not(.dck-bad):has(input:checked){background:#dce9f8;border-color:transparent;box-shadow:inset 0 0 0 1px rgba(63,111,159,.34),0 3px 12px rgba(63,111,159,.12);}' +
      '.dck-fill{width:100%;padding:9px 11px;border:1px solid transparent;border-radius:8px;font-size:inherit;box-sizing:border-box;background:#f8faf9;transition:background-color .22s cubic-bezier(.18,.82,.22,1),border-color .22s cubic-bezier(.18,.82,.22,1),box-shadow .22s cubic-bezier(.18,.82,.22,1);}' +
      '.dck-qa{min-height:76px;resize:vertical;font-family:inherit;line-height:1.6;}' +
      '.dck-ans{margin:10px 0 0;padding:8px 10px;border-radius:8px;background:#fdf3e2;color:#8a5b13;font-size:13px;}' +
      '.dck-meta{color:#9a8556;font-size:12.5px;}' +
      '.dck-note{margin:0 0 16px;padding:12px 14px;border-left:4px solid #c9a227;background:#fdf9ec;border-radius:8px;}' +
      '.dck-submit{margin-top:22px;padding-top:16px;border-top:1px dashed #dfe5e0;}' +
      '.dck-submitbtn{padding:11px 22px;border:0;border-radius:999px;background:' + accent + ';color:#fff;font-size:15px;font-weight:600;cursor:pointer;}' +
      '.dck-result{margin-top:10px;font-weight:600;}' +
      '.dck-tag{display:inline-block;font-size:12px;padding:2px 8px;border-radius:999px;background:#eef4ef;color:' + accent + ';margin-bottom:8px;}' +
      '.dck-file{margin:0 0 16px;display:flex;align-items:center;gap:8px;flex-wrap:wrap;}' +
      '.dck-file a{display:inline-flex;align-items:center;gap:8px;padding:9px 15px;border:1px solid #d7e4db;border-radius:10px;background:#f7faf8;color:' + accent + ';text-decoration:none;font-weight:600;}' +
      '.dck-filetag{font-size:12px;padding:1px 7px;border-radius:999px;background:' + accent + ';color:#fff;font-weight:600;}' +
      '.dck-filesize{font-size:12px;color:#6b7280;}' +
      '.dck-code{margin:0 0 16px;}' +
      '.dck-codeframe{display:block;width:100%;border:1px solid #d7e4db;border-radius:10px;background:#fff;}' +
      '.dck-codebar{display:flex;align-items:center;gap:8px;margin-top:6px;font-size:12.5px;color:#5b6b63;}' +
      '.dck-codebar a{color:' + accent + ';font-weight:600;text-decoration:none;}' +
      '.dck-labstate{font-size:12px;padding:2px 8px;border-radius:999px;border:1px solid #d9e2e6;background:#f3f6f5;color:#6b7b74;}' +
      '.dck-labstate.lab-loading{border-color:#cfdcfb;background:#eef3ff;color:#1e3a8a;}' +
      '.dck-labstate.lab-ready{border-color:#bfe3c8;background:#eaf7ee;color:#1d7a3d;}' +
      '.dck-labstate.lab-error{border-color:#f0c4c4;background:#fdeeee;color:#b02a2a;}' +
      '.dck-labretry{font:inherit;font-size:12px;padding:2px 10px;border-radius:999px;border:1px solid #cbd5df;background:#fff;color:#334155;cursor:pointer;}' +
      '.dck-labretry:hover{background:#f1f4f7;}' +
      '.dck-pagenav{display:grid;grid-template-columns:minmax(96px,1fr) auto minmax(96px,1fr);align-items:center;gap:12px;margin:20px 0 0;padding:10px 16px;border:1px solid #e2e8f0;border-radius:8px;background:#f8fafc;font-size:13.5px;color:#64748b;}' +
      '.dck-pagenav button{justify-self:start;min-width:96px;padding:8px 18px;border:1px solid #cbd5df;border-radius:8px;background:#f1f4f7;color:#334155;font-family:inherit;font-size:13.5px;cursor:pointer;transition:background .16s,border-color .16s,filter .16s;}' +
      '.dck-pagenav button:hover:not(:disabled){background:#e6ecf2;border-color:#b8c6d4;}' +
      '.dck-pagenav button:disabled{opacity:.45;cursor:not-allowed;}' +
      '.dck-pagenav button[data-pg="next"]{justify-self:end;background:' + accent + ';border-color:' + accent + ';color:#fff;}' +
      '.dck-pagenav button[data-pg="next"]:hover:not(:disabled){filter:brightness(1.06);}' +
      '.dck-pagenav .pgind{justify-self:center;color:#64748b;font-variant-numeric:tabular-nums;white-space:nowrap;}' +
      '.dck-pagenav--pill{display:flex;justify-content:center;gap:10px;margin-top:18px;padding:12px 0 0;border:0;border-top:1px dashed #dfe5e0;border-radius:0;background:transparent;}' +
      '.dck-pagenav--pill button{justify-self:auto;min-width:0;padding:5px 14px;border-radius:999px;background:#fff;border-color:#d7e4db;color:' + accent + ';}' +
      '.dck-pagenav--pill button[data-pg="next"]{background:#fff;border-color:#d7e4db;color:' + accent + ';}' +
      '.dck-pagenav--pill button:hover:not(:disabled){background:#f0f6f2;}' +
      '@keyframes dckPop{0%{transform:scale(.94)}55%{transform:scale(1.04)}100%{transform:scale(1)}}' +
      '.dck-opt.dck-ok{background:#e7f2ec;border-color:#2f6b4f;font-weight:700;animation:dckPop .5s cubic-bezier(.22,.61,.36,1) both}' +
      '.dck-opt.dck-bad{background:#f6e0db;border-color:#c0392b;color:#8a3a28}' +
      '.dck-fill.dck-ok{border-color:#2f6b4f;background:#e7f2ec;animation:dckPop .5s cubic-bezier(.22,.61,.36,1) both}' +
      '.dck-fill.dck-bad{border-color:#c0392b;background:#f6e0db}' +
      '.dck-q.dck-pop{animation:dckPop .5s cubic-bezier(.22,.61,.36,1) both}' +
      '.dck-right{border-color:#b6d7bd;background:#f4fbf5}' +
      '.dck-wrong{border-color:#e6c0b6;background:#fdf6f4}' +
      '.dck-mark{margin:8px 0 0;font-size:13px;font-weight:600}' +
      '.dck-right .dck-mark{color:#2f6b4f}' +
      '.dck-wrong .dck-mark{color:#b04a2f}' +
      '@keyframes dckMarkIn{from{opacity:0;transform:translateY(5px)}to{opacity:1;transform:none}}' +
      '@keyframes dckBadgeIn{0%{opacity:0;transform:scale(.6) rotate(-8deg)}70%{opacity:1;transform:scale(1.08) rotate(2deg)}100%{transform:scale(1) rotate(0)}}' +
      '.dck-q{position:relative}' +
      '.dck-q.dck-right{border-color:#9ed1ad !important;background:linear-gradient(180deg,#fbfffc,#f0faf3) !important;box-shadow:0 7px 24px rgba(47,107,79,.10)}' +
      '.dck-q.dck-right::before{content:"✓";position:absolute;top:-12px;right:12px;width:27px;height:27px;box-sizing:border-box;border-radius:50%;border:2px solid #d5b467;background:#2f6b4f;color:#fff;display:flex;align-items:center;justify-content:center;font-size:16px;font-weight:800;line-height:1;box-shadow:0 5px 14px rgba(47,107,79,.24);z-index:2;animation:dckBadgeIn .45s cubic-bezier(.22,.61,.36,1) both}' +
      '.dck-q.dck-wrong{border-color:#e6c0b6;background:#fff8f5}' +
      '.dck-q .dck-mark{display:flex;align-items:center;gap:9px;margin:10px 0 0;padding:9px 11px;border:1px solid transparent;border-radius:10px;font-size:13px;animation:dckMarkIn .35s ease both}' +
      '.dck-q.dck-right .dck-mark{background:#eaf8ee;border-color:#c3e4cd;color:#1f5c3d}' +
      '.dck-q.dck-wrong .dck-mark{background:#fff1ec;border-color:#f0c9c0;color:#963b26}' +
      '.dck-markicon{flex:0 0 auto;width:26px;height:26px;border-radius:50%;display:flex;align-items:center;justify-content:center;font-size:16px;font-weight:800;line-height:1}' +
      '.dck-q.dck-right .dck-markicon{background:#2f6b4f;color:#fff;box-shadow:0 0 0 3px rgba(47,107,79,.10)}' +
      '.dck-q.dck-wrong .dck-markicon{background:#b04a2f;color:#fff;box-shadow:0 0 0 3px rgba(176,74,47,.09)}' +
      '.dck-marktext{display:flex;flex-direction:column;gap:1px;min-width:0;line-height:1.35}' +
      '.dck-marktext b{font-size:13.5px;font-weight:750}' +
      '.dck-marktext small{font-size:11.5px;font-weight:400;color:#6f7f76}' +
      '.dck-q.dck-wrong .dck-marktext small{color:#966552}' +
      '.dck-resetbtn{margin-left:10px;padding:11px 18px;border:1px solid #d7e4db;border-radius:999px;background:#fff;color:' + accent + ';font-size:14px;font-weight:600;cursor:pointer}' +
      '@keyframes dckInFade{from{opacity:0}to{opacity:1}}' +
      '@keyframes dckInLeft{from{opacity:0;transform:translateX(-48px)}to{opacity:1;transform:none}}' +
      '@keyframes dckInRight{from{opacity:0;transform:translateX(48px)}to{opacity:1;transform:none}}' +
      '@keyframes dckInUp{from{opacity:0;transform:translateY(32px)}to{opacity:1;transform:none}}' +
      '@keyframes dckInZoom{from{opacity:0;transform:scale(.82)}to{opacity:1;transform:none}}' +
      '@keyframes dckInBounce{0%{opacity:0;transform:scale(.7)}55%{opacity:1;transform:scale(1.06)}75%{transform:scale(.97)}100%{opacity:1;transform:scale(1)}}' +
      '.dck-blk{animation-fill-mode:both;animation-timing-function:cubic-bezier(.22,.61,.36,1)}' +
      '.dck-edit .dck-blk{position:relative}' +
      '.dck-moveh{position:absolute;top:4px;right:30px;z-index:4;width:24px;height:24px;display:flex;align-items:center;justify-content:center;border:1px solid #cfe0d5;border-radius:7px;background:#f7fbf8;color:#2f6b4f;font-size:15px;line-height:1;cursor:grab;user-select:none;opacity:.78}' +
      '.dck-moveh:hover{opacity:1;background:#fff}' +
      '.dck-moveh:active{cursor:grabbing}' +
      '.dck-edit .dck-blk.dck-moving{opacity:.94;box-shadow:0 10px 28px rgba(15,42,31,.22);z-index:5}' +
      '.dck-blk.dck-selected{outline:2px solid rgba(47,107,79,.55);outline-offset:5px}' +
      '.dck-h{position:absolute;width:10px;height:10px;border:1.5px solid #2f6b4f;border-radius:50%;background:#fff;z-index:6;display:none;touch-action:none}' +
      '.dck-blk.dck-selected .dck-h{display:block}' +
      '.dck-h[data-dir="nw"]{left:0;top:0;cursor:nwse-resize}' +
      '.dck-h[data-dir="n"]{left:50%;top:0;margin-left:-5px;cursor:ns-resize}' +
      '.dck-h[data-dir="ne"]{right:0;top:0;cursor:nesw-resize}' +
      '.dck-h[data-dir="w"]{left:0;top:50%;margin-top:-5px;cursor:ew-resize}' +
      '.dck-h[data-dir="e"]{right:0;top:50%;margin-top:-5px;cursor:ew-resize}' +
      '.dck-h[data-dir="sw"]{left:0;bottom:0;cursor:nesw-resize}' +
      '.dck-h[data-dir="s"]{left:50%;bottom:0;margin-left:-5px;cursor:ns-resize}' +
      '.dck-h[data-dir="se"]{right:0;bottom:0;cursor:nwse-resize}' +
      '.dck-a-fade{animation-name:dckInFade}' +
      '.dck-a-left{animation-name:dckInLeft}' +
      '.dck-a-right{animation-name:dckInRight}' +
      '.dck-a-up{animation-name:dckInUp}' +
      '.dck-a-zoom{animation-name:dckInZoom}' +
      '.dck-a-bounce{animation-name:dckInBounce}' +
      '.dck-cols{display:flex;gap:20px;align-items:flex-start;margin:0 0 4px;}' +
      '.dck-col{min-width:0;}' +
      '@media (max-width:720px){.dck-cols{flex-direction:column;gap:0;align-items:stretch;}.dck-col{width:100%;}' +
      '.dck-freepage .dck-cols{flex-direction:row;gap:calc(20 * .078125cqw);align-items:flex-start;}.dck-freepage .dck-col{width:auto;}}' +
      // ---- 自由画布页（PPT 式绝对定位 + 整页等比缩放）----
      '.dck-freepage{position:relative;width:100%;aspect-ratio:16/9;container-type:inline-size;overflow:hidden;}' +
      '.dck-freepage>.dck-blk{position:absolute;margin:0;font-size:calc(' + (th.size || 17) + ' * .078125cqw);}' +
      '.dck-freepage .dck-title{margin:0;font-size:calc(36 * .078125cqw);}' +
      '.dck-freepage .dck-text{margin:0;}' +
      '.dck-freepage .dck-card{margin:0;}' +
      '.dck-freepage .dck-img{margin:0;border-radius:calc(8 * .078125cqw);}' +
      '.dck-freepage .dck-q{margin:0;padding:calc(14 * .078125cqw) calc(16 * .078125cqw);border-radius:calc(12 * .078125cqw);}' +
      '.dck-freepage .dck-qtext{margin:0 0 calc(10 * .078125cqw);}' +
      '.dck-freepage .dck-opt{padding:calc(7 * .078125cqw) calc(10 * .078125cqw);margin:calc(6 * .078125cqw) 0;border-radius:calc(8 * .078125cqw);}' +
      '.dck-freepage .dck-opt input{margin-right:calc(8 * .078125cqw);width:calc(13 * .078125cqw);height:calc(13 * .078125cqw);}' +
      '.dck-freepage .dck-fill{padding:calc(9 * .078125cqw) calc(11 * .078125cqw);border-radius:calc(8 * .078125cqw);}' +
      '.dck-freepage .dck-qa{min-height:calc(76 * .078125cqw);}' +
      '.dck-freepage .dck-ans{margin:calc(10 * .078125cqw) 0 0;padding:calc(8 * .078125cqw) calc(10 * .078125cqw);font-size:calc(13 * .078125cqw);border-radius:calc(8 * .078125cqw);}' +
      '.dck-freepage .dck-tag{font-size:calc(12 * .078125cqw);padding:calc(2 * .078125cqw) calc(8 * .078125cqw);margin-bottom:calc(8 * .078125cqw);}' +
      '.dck-freepage .dck-note{margin:0;padding:calc(12 * .078125cqw) calc(14 * .078125cqw);border-radius:calc(8 * .078125cqw);}' +
      '.dck-freepage .dck-meta{font-size:calc(12.5 * .078125cqw);}' +
      '.dck-freepage .dck-cols{gap:calc(20 * .078125cqw);margin:0;}' +
      '.dck-freepage .dck-btn{padding:calc(10 * .078125cqw) calc(18 * .078125cqw);}' +
      '.dck-freepage .dck-nav{padding:calc(8 * .078125cqw) calc(12 * .078125cqw);gap:calc(10 * .078125cqw);margin:0;}' +
      '.dck-freepage .dck-file{margin:0;}' +
      '.dck-freepage .dck-code{margin:0;height:100%;display:flex;flex-direction:column;}' +
      '.dck-freepage .dck-codeframe{flex:1;height:auto !important;}' +
      '.dck-freepage .dck-q.dck-right::before{top:calc(-12 * .078125cqw);right:calc(12 * .078125cqw);width:calc(27 * .078125cqw);height:calc(27 * .078125cqw);font-size:calc(16 * .078125cqw);}' +
      '.dck-freepage .dck-mark{font-size:calc(13 * .078125cqw);}' +
      '.dck-freepage .dck-q .dck-mark{margin:calc(10 * .078125cqw) 0 0;padding:calc(9 * .078125cqw) calc(11 * .078125cqw);gap:calc(9 * .078125cqw);border-radius:calc(10 * .078125cqw);font-size:calc(13 * .078125cqw);}' +
      '.dck-freepage .dck-markicon{width:calc(26 * .078125cqw);height:calc(26 * .078125cqw);font-size:calc(16 * .078125cqw);}' +
      '.dck-freepage .dck-marktext{gap:calc(1 * .078125cqw);}' +
      '.dck-freepage .dck-marktext b{font-size:calc(13.5 * .078125cqw);}' +
      '.dck-freepage .dck-marktext small{font-size:calc(11.5 * .078125cqw);}' +
      '.dck-freepage .dck-resetbtn{margin-left:calc(10 * .078125cqw);padding:calc(11 * .078125cqw) calc(18 * .078125cqw);font-size:calc(14 * .078125cqw);}' +
      '.dck-freepage .dck-qfoot{gap:calc(10 * .078125cqw);margin-top:calc(12 * .078125cqw);}' +
      '.dck-freepage .dck-qsubmit{padding:calc(8 * .078125cqw) calc(18 * .078125cqw);font-size:calc(13.5 * .078125cqw);}' +
      '.dck-freepage .dck-qresult{font-size:calc(12.5 * .078125cqw);}' +
      '.dck-freepage .dck-askbtn{margin-top:calc(8 * .078125cqw);padding:calc(5 * .078125cqw) calc(12 * .078125cqw);font-size:calc(12.5 * .078125cqw);}' +
      '.dck-freepage .dck-qfoot .dck-askbtn{margin-top:0;}' +
      '.dck-freepage .dck-qa{font-size:inherit;}' +
      '.dck-freepage .dck-file a{padding:calc(9 * .078125cqw) calc(15 * .078125cqw);gap:calc(8 * .078125cqw);}' +
      '.dck-freepage .dck-filetag,.dck-freepage .dck-filesize{font-size:calc(12 * .078125cqw);}' +
      '.dck-freepage .dck-codebar{font-size:calc(12.5 * .078125cqw);gap:calc(8 * .078125cqw);margin-top:calc(6 * .078125cqw);}' +
      '</style>';

    let anyQuestion = false;
    let pagesHtml = '';
    (doc.pages || []).forEach(function (pg, pi) {
      let pageHasQ = false;
      const free = pg.layout === 'free';
      // 单块 → HTML 片段；columns 容器递归渲染子块（子块各自带入场动画）
      function seg(b) {
        if (mode === 'student' && (b.teacherOnly || b.type === 'note')) return '';
        if (mode === 'stage' && b.teacherOnly && b.type !== 'note') return '';
        let body = '';
        const st = styleAttr(b, free);
        if (b.type === 'title') body += '<h1 class="dck-title"' + st + ' data-edit="text">' + deckRich(b.text || '') + '</h1>';
        else if (b.type === 'text') {
          const ts = b.style || {};
          let inner = '';
          if (ts.size) inner += 'font-size:' + deckFs(ts.size, free) + ';';
          if (ts.color) inner += 'color:' + ts.color + ';';
          if (ts.align) inner += 'text-align:' + ts.align + ';';
          const innerAttr = inner ? ' style="' + inner + '"' : '';
          if (ts.frame === false) {
            body += '<p class="dck-text"' + st + ' data-edit="text">' + deckRich(b.text || '') + '</p>';
          } else {
            const bw = ts.borderWidth == null ? 1 : Number(ts.borderWidth);
            const card = 'background:' + esc(ts.bg || '#ffffff') + ';' +
              (bw > 0 ? 'border:' + bw + 'px solid ' + esc(ts.borderColor || '#e3e8e4') + ';' : 'border:0;') +
              'border-radius:' + deckFs(ts.radius == null ? 14 : Number(ts.radius), free) + ';' +
              'padding:' + deckFs(ts.pad == null ? 16 : Number(ts.pad), free) + ';' +
              (ts.shadow === false ? '' : 'box-shadow:0 1px 3px rgba(0,0,0,.06);');
            body += '<div class="dck-card" style="' + card + '"><p class="dck-text"' + innerAttr + ' data-edit="text">' + deckRich(b.text || '') + '</p></div>';
          }
        }
        else if (b.type === 'image') {
          if (b.src) body += '<img class="dck-img" src="' + esc(b.src) + '" alt="" style="' +
            (free ? 'width:100%;height:100%;object-fit:contain' : 'width:' + (b.width || 80) + '%') + '">';
        } else if (b.type === 'file') {
          if (b.href) {
            body += '<p class="dck-file"><a href="' + esc(b.href) + '" target="_blank" rel="noopener">' +
              '<span class="dck-filetag">附件</span>' + esc(b.name || '下载附件') + '</a>' +
              (b.sizeLabel ? '<span class="dck-filesize">' + esc(b.sizeLabel) + '</span>' : '') + '</p>';
          }
        } else if (b.type === 'button') {
          const fill = b.fill || accent;
          const tc = b.textColor || '#ffffff';
          body += '<div style="margin:0 0 ' + (free ? '0' : '16px') + '"><a class="dck-btn" href="' + esc(b.href || '#') + '"' +
            ' style="background:' + esc(fill) + ';color:' + esc(tc) + ';border-radius:' + (b.radius == null ? 999 : Number(b.radius)) + 'px"' +
            (b.blank ? ' target="_blank" rel="noopener"' : '') + '>' + esc(b.label || '按钮') + '</a></div>';
        } else if (b.type === 'nav') {
          body += '<nav class="dck-nav"' + st + '>' + (b.items || []).map(function (it) {
            return '<a href="' + esc(it.href || '#') + '">' + esc(it.label || '') + '</a>';
          }).join('') + '</nav>';
        } else if (b.type === 'code') {
          if (b.fileId) {
            const h = Math.max(120, Math.min(1400, Number(b.height) || 420));
            const src = '/api/files/' + esc(b.fileId) + '/raw?student_view=1';
            // loading="lazy"：只在区块进入可视区域（即翻到这一页）时才加载，
            // 隐藏页 / 还没讲到的页不会预下载重资源（如 Pyodide）。
            body += '<div class="dck-code"><iframe class="dck-codeframe" src="' + src + '" data-src="' + src + '" loading="lazy" style="height:' + h + 'px" ' +
              'sandbox="allow-scripts allow-forms allow-popups allow-modals allow-downloads" title="' + esc(b.name || '互动代码') + '"></iframe>' +
              '<div class="dck-codebar"><span class="dck-filetag">互动</span>' + esc(b.name || '代码') +
              '<span class="dck-labstate" data-state="idle">准备中…</span>' +
              '<button type="button" class="dck-labretry" hidden>重新加载</button>' +
              '<a href="' + src + '" target="_blank" rel="noopener">新窗口打开</a></div></div>';
          }
        } else if (b.type === 'single' || b.type === 'multi' || b.type === 'fill' || b.type === 'qa') {
          pageHasQ = true;
          const qid = esc(b.id);
          let cardStyle = '';
          if (b.style && b.style.bg) cardStyle += 'background:' + esc(b.style.bg) + ';';
          if (b.style && b.style.color) cardStyle += 'color:' + esc(b.style.color) + ';';
          if (b.style && b.style.borderColor) cardStyle += 'border-color:' + esc(b.style.borderColor) + ';';
          if (b.style && b.style.size) cardStyle += 'font-size:' + deckFs(b.style.size, free) + ';';
          if (b.style && b.style.align) cardStyle += 'text-align:' + esc(b.style.align) + ';';
          const cardAttr = cardStyle ? ' style="' + cardStyle + '"' : '';
          const qtext = '<p class="dck-qtext"><span data-edit="q">' + deckRich(b.q || '') + '</span> <span style="color:#c0392b">*</span></p>';
          if (mode === 'teacher') {
            let opts = '';
            if (b.type === 'single' || b.type === 'multi') {
              opts = '<ul style="margin:0;padding-left:' + (free ? 'calc(20 * .078125cqw)' : '20px') + '">' + (b.options || []).map(function (o, i) {
                const ok = b.type === 'single' ? i === b.answer : (b.answer || []).indexOf(i) >= 0;
                return '<li><span data-edit="opt" data-edit-index="' + i + '">' + deckRich(o) + '</span>' + (ok ? ' <span style="color:#2f6b4f;font-weight:700">✔</span>' : '') + '</li>';
              }).join('') + '</ul>';
            }
            const ans = b.type === 'fill'
              ? (b.answerRich ? deckRich(String(b.answerRich || '')) : deckRich(fillAnswerText(b.answer)))
              : b.type === 'qa'
                ? deckRich(String(b.answer || ''))
                : (b.type === 'single'
                  ? deckRich(String((b.options || [])[b.answer] || ''))
                  : (b.answer || []).map(function (i) { return deckRich((b.options || [])[i] || ''); }).join('、'));
            const ansHtml = b.type === 'qa'
              ? '<span data-edit="answer">' + ans + '</span>' +
                ((b.keywords || []).length ? '　<span class="dck-meta">关键词：' + esc((b.keywords || []).join('、')) + '</span>' : '　<span class="dck-meta">（开放题）</span>')
              : '<span' + (b.type === 'fill' ? ' data-edit="' + (b.answerRich ? 'answerRich' : 'answer') + '"' : '') + '>' + ans + '</span>';
            body += '<div class="dck-q"' + cardAttr + ' data-qid="' + qid + '"><span class="dck-tag">教师版</span>' + qtext + opts +
              '<p class="dck-ans">答案：' + ansHtml + '</p></div>';
          } else {
            let opts = '';
            if (b.type === 'single') {
              opts = (b.options || []).map(function (o, i) {
                return '<label class="dck-opt"><input type="radio" name="dck-' + qid + '" value="' + i + '"><span data-edit="opt" data-edit-index="' + i + '">' + deckRich(o) + '</span></label>';
              }).join('');
            } else if (b.type === 'multi') {
              opts = (b.options || []).map(function (o, i) {
                return '<label class="dck-opt"><input type="checkbox" name="dck-' + qid + '" value="' + i + '"><span data-edit="opt" data-edit-index="' + i + '">' + deckRich(o) + '</span></label>';
              }).join('');
            } else if (b.type === 'qa') {
              opts = '<textarea class="dck-fill dck-qa" name="dck-' + qid + '" rows="3" placeholder="写下你的回答…"></textarea>';
            } else {
              opts = '<input class="dck-fill" type="text" name="dck-' + qid + '" placeholder="在这里作答">';
            }
            body += '<div class="dck-q"' + cardAttr + ' data-qid="' + qid + '" data-type="' + b.type + '">' + qtext + opts + '</div>';
          }
        } else if (b.type === 'note') {
          const ns = Math.max(9, Math.min(30, Number((b.style || {}).size) || 14));
          body += '<div class="dck-note"><span class="dck-tag">教师专属</span><p class="dck-text" data-edit="text" style="margin:0;font-size:' + deckFs(ns, free) + '">' + deckRich(b.text || '') + '</p></div>';
        } else if (b.type === 'columns') {
          const cols = Array.isArray(b.cols) ? b.cols : [];
          const widths = Array.isArray(b.widths) ? b.widths : [];
          body += '<div class="dck-cols">' + cols.map(function (col, ci) {
            const w = Number(widths[ci]) > 0 ? Number(widths[ci]) : 50;
            return '<div class="dck-col" style="flex:' + w + ' ' + w + ' 0">' +
              (Array.isArray(col) ? col : []).map(function (cb) {
                const s = seg(cb);
                return s ? wrapAnim(cb, s) : '';
              }).join('') + '</div>';
          }).join('') + '</div>';
        }
        return body;
      }
      let body = '';
      (pg.blocks || []).forEach(function (b) {
        const s = seg(b);
        if (s) body += wrapAnim(b, s, free);
      });
      if (pageHasQ) anyQuestion = true;
      pagesHtml += '<div class="dck-page' + (free ? ' dck-freepage' : '') + '" data-dck-page="' + pi + '"' + (pi === 0 ? '' : ' hidden') + '>' + body + '</div>';
    });

    const many = (doc.pages || []).length > 1;
    const pagerStyle = th.pagerStyle === 'pill' ? 'pill' : 'bar';
    const pagerPrev = esc(th.pagerPrev || '上一页');
    const pagerNext = esc(th.pagerNext || '下一页');
    const nav = many
      ? '<div class="dck-pagenav dck-pagenav--' + pagerStyle + '" data-dck-nav><button type="button" data-pg="prev">' + pagerPrev + '</button>' +
        '<span class="pgind"><b data-pg-cur>1</b> / ' + doc.pages.length + '</span>' +
        '<button type="button" data-pg="next">' + pagerNext + '</button></div>'
      : '';
    const submit = (mode === 'student' && anyQuestion)
      ? '<div class="dck-submit"><button class="dck-submitbtn" type="button" data-dck-submit="1">提交答案</button>' +
        '<p class="dck-result"></p></div>'
      : '';
    return '<div class="dck-wrap">' + css + pagesHtml + nav + submit + '</div>';
  }

  /// 互动区块状态回传：内嵌页面启动 / 就绪 / 失败时通过 postMessage 告知，
  /// 在下方工具条显示"准备中 / Python 已就绪 / 加载失败 + 重新加载"。
  const DECK_LAB_TEXT = { idle: '准备中…', loading: '加载中…', loaded: '已加载', ready: 'Python 已就绪 ✔', error: '加载失败', stuck: '加载失败，可重试' };
  function paintLabState(f, state) {
    const wrap = f && f.closest ? f.closest('.dck-code') : null;
    if (!wrap) return;
    const chip = wrap.querySelector('.dck-labstate');
    const btn = wrap.querySelector('.dck-labretry');
    if (chip) {
      chip.textContent = DECK_LAB_TEXT[state] || DECK_LAB_TEXT.loading;
      chip.className = 'dck-labstate lab-' + (state === 'ready' ? 'ready' : (state === 'error' || state === 'stuck') ? 'error' : state === 'loaded' ? 'idle' : 'loading');
      chip.setAttribute('data-state', state);
    }
    if (btn) btn.hidden = state !== 'error' && state !== 'stuck';
  }
  function reloadLabFrame(f) {
    if (!f) return;
    const src = f.getAttribute('data-src') || f.getAttribute('src') || '';
    if (!src) return;
    f.__labState = 'idle';
    f.setAttribute('src', src + (src.indexOf('?') >= 0 ? '&' : '?') + '_r=' + Date.now());
    paintLabState(f, 'loading');
    armLabWatch(f);
  }
  /// 显示某一页后：等 3 秒还没有任何回传 → 说明 iframe 压根没被懒加载，强制装载；
  /// 再有 45 秒仍未就绪 → 标记"加载失败"并露出重试按钮，别让老师对着空白干等。
  function armLabWatch(f) {
    if (!f || f.__labArmed) return;
    f.__labArmed = true;
    f.__labState = f.__labState || 'idle';
    if (!f.getAttribute('data-src')) return;
    // 普通互动页（不回报状态）加载完成后显示"已加载"，只对回报状态的页面显示 Python 就绪
    f.addEventListener('load', function () {
      if (f.__labState === 'idle') { f.__labState = 'loaded'; paintLabState(f, 'loaded'); }
    });
    setTimeout(function () {
      if (f.__labState === 'idle' && f.isConnected) {
        const src = f.getAttribute('data-src');
        f.setAttribute('src', src + (src.indexOf('?') >= 0 ? '&' : '?') + '_r=' + Date.now());
        paintLabState(f, 'loading');
        f.__labState = 'loading';
      }
    }, 3000);
    setTimeout(function () {
      if (f.isConnected && (f.__labState === 'idle' || f.__labState === 'loading')) { paintLabState(f, 'stuck'); }
    }, 45000);
  }
  if (!window.__dckLabBound) {
    window.__dckLabBound = true;
    window.addEventListener('message', function (e) {
      const d = e.data;
      if (!d || d.type !== 'dckLab') return;
      const frames = document.querySelectorAll('iframe.dck-codeframe');
      for (let i = 0; i < frames.length; i++) {
        let win = null;
        try { win = frames[i].contentWindow; } catch (_) { win = null; }
        if (win && win === e.source) {
          const f = frames[i];
          f.__labState = d.status === 'ready' ? 'ready' : d.status === 'error' ? 'error' : 'loading';
          paintLabState(f, f.__labState);
          if (d.status === 'ready' && d.height && d.height > 260) {
            const want = Math.min(2400, Math.round(d.height + 8));
            const have = parseInt(f.style.height, 10) || 0;
            if (!have || want > have + 24) f.style.height = want + 'px';
          }
          return;
        }
      }
    }, false);
    document.addEventListener('click', function (ev) {
      const btn = ev.target && ev.target.closest ? ev.target.closest('.dck-labretry') : null;
      if (!btn) return;
      const wrap = btn.closest('.dck-code');
      if (wrap) reloadLabFrame(wrap.querySelector('iframe.dck-codeframe'));
    }, false);
  }

  /// 老内容（已存进库的静态 HTML）里没有状态条与 data-src，这里补齐，保证预览 / 投屏 / 学生端一致
  function normalizeDeckLabs(root) {
    if (!root) return;
    const frames = root.querySelectorAll('iframe.dck-codeframe');
    for (let i = 0; i < frames.length; i++) {
      const f = frames[i];
      const src = f.getAttribute('src') || '';
      if (!f.getAttribute('data-src') && src && src !== 'about:blank') f.setAttribute('data-src', src);
      const bar = f.parentElement && f.parentElement.querySelector('.dck-codebar');
      if (bar && !bar.querySelector('.dck-labstate')) {
        const chip = document.createElement('span');
        chip.className = 'dck-labstate lab-loading';
        chip.setAttribute('data-state', 'idle');
        chip.textContent = DECK_LAB_TEXT.idle;
        const retry = document.createElement('button');
        retry.type = 'button';
        retry.className = 'dck-labretry';
        retry.hidden = true;
        retry.textContent = '重新加载';
        const link = bar.querySelector('a');
        if (link) { bar.insertBefore(chip, link); bar.insertBefore(retry, link); }
        else { bar.appendChild(chip); bar.appendChild(retry); }
      }
    }
  }

  /// 延迟加载：只在某一页「真的显示出来」时，才把互动区块的 data-src 装到 iframe 上。
  /// 这样投屏 / 预览 / 学生端一次只会有当前页的那一个互动实例，隐藏页不会偷偷下载。
  function activateDeckFrames(pg) {
    if (!pg) return;
    const frames = pg.querySelectorAll('iframe[data-src]');
    for (let i = 0; i < frames.length; i++) {
      const f = frames[i];
      const src = f.getAttribute('data-src');
      if (src && (!f.getAttribute('src') || f.getAttribute('src') === 'about:blank')) {
        f.setAttribute('src', src);
      }
      armLabWatch(f);
    }
  }

  /// 把课件里的翻页条接上（学生端 / 预览 / 投屏都复用），并返回可供外部翻页的控制器
  function bindDeckPager(root) {
    const pages = root.querySelectorAll('[data-dck-page]');
    const nav = root.querySelector('[data-dck-nav]');
    if (!pages.length) return null;
    let idx = 0;
    let started = false;
    const api = {
      count: pages.length,
      index: function () { return idx; },
      prev: function () { show(idx - 1); },
      next: function () { show(idx + 1); },
      show: function (i) { show(i); },
      onChange: null
    };
    function syncSubmit() {
      const box = root.querySelector('.dck-submit');
      if (!box) return;
      // 没有题目的封面/过渡页不显示提交区；最后一页保留，方便统一提交
      const hasQuestion = !!pages[idx].querySelector('.dck-q[data-qid]');
      box.style.display = (hasQuestion || idx === pages.length - 1) ? '' : 'none';
    }
    function show(i) {
      const target = Math.max(0, Math.min(pages.length - 1, i));
      const dir = target > idx ? 'next' : 'prev';
      const changed = target !== idx;
      idx = target;
      pages.forEach(function (p, k) { p.hidden = k !== idx; });
      activateDeckFrames(pages[idx]);
      syncSubmit();
      if (started && changed) {
        const el = pages[idx];
        el.classList.remove('dck-anim-next', 'dck-anim-prev');
        void el.offsetWidth;
        el.classList.add(dir === 'next' ? 'dck-anim-next' : 'dck-anim-prev');
      }
      started = true;
      if (nav) {
        const curEl = nav.querySelector('[data-pg-cur]');
        if (curEl) curEl.textContent = String(idx + 1);
        const prevBtn = nav.querySelector('[data-pg="prev"]');
        const nextBtn = nav.querySelector('[data-pg="next"]');
        if (prevBtn) prevBtn.disabled = idx === 0;
        if (nextBtn) nextBtn.disabled = idx === pages.length - 1;
      }
      if (api.onChange) api.onChange(idx, pages.length);
    }
    if (nav) {
      const prevBtn = nav.querySelector('[data-pg="prev"]');
      const nextBtn = nav.querySelector('[data-pg="next"]');
      if (prevBtn) prevBtn.onclick = function () { show(idx - 1); };
      if (nextBtn) nextBtn.onclick = function () { show(idx + 1); };
    }
    root.__deckPager = api;
    show(0);
    return api;
  }

  /// 正文外框：苹果设置风格的分组面板（圆角滑杆 + 开关）
  function framePanel(b) {
    const st = b.style || {};
    const sw = function (k, on) {
      return '<label class="ios-switch"><input type="checkbox" data-k="style.' + k + '"' + (on ? ' checked' : '') + '><span class="knob"></span></label>';
    };
    const range = function (k, v, min, max, unit) {
      return '<div class="fprow"><span class="fplabel">' + unit.label + '</span>' +
        '<input type="range" data-k="style.' + k + '" min="' + min + '" max="' + max + '" value="' + v + '">' +
        '<span class="fpval">' + v + unit.suffix + '</span></div>';
    };
    return '<div class="framepanel">' +
      '<div class="fprow fphead"><span class="fplabel"><b>外框</b></span>' + sw('frame', st.frame !== false) + '</div>' +
      '<div class="fprow"><span class="fplabel">填充色</span><input type="color" data-k="style.bg" value="' + (st.bg || '#ffffff') + '"></div>' +
      '<div class="fprow"><span class="fplabel">边框色</span><input type="color" data-k="style.borderColor" value="' + (st.borderColor || '#e3e8e4') + '"></div>' +
      range('radius', st.radius == null ? 14 : Number(st.radius), 0, 28, { label: '圆角', suffix: 'px' }) +
      range('borderWidth', st.borderWidth == null ? 1 : Number(st.borderWidth), 0, 4, { label: '边框', suffix: 'px' }) +
      range('pad', st.pad == null ? 16 : Number(st.pad), 6, 32, { label: '内边距', suffix: 'px' }) +
      '<div class="fprow"><span class="fplabel">阴影</span>' + sw('shadow', st.shadow !== false) + '</div>' +
      '</div>';
  }

  /// 按块入场动画（PPT 式）：type 决定关键帧，delay/dur 控制出场顺序与快慢
  const ANIM_TYPES = [
    ['', '无'], ['fade', '淡入'], ['left', '左飞入'], ['right', '右飞入'],
    ['up', '上浮'], ['zoom', '缩放'], ['bounce', '弹跳']
  ];
  function wrapAnim(b, html, free) {
    const a = b.anim || {};
    const t = a.type || '';
    const dur = Math.max(100, Math.min(3000, Number(a.dur) || 600));
    const delay = Math.max(0, Math.min(5000, Number(a.delay) || 0));
    let posCss = '', boxCss = '';
    if (free) {
      // 自由画布：box 四元组都是相对 1280×720 设计画布的百分比，绝对定位
      const fb = b.box || {};
      const num = function (v, d, lo, hi) {
        const n = Number(v);
        return Number.isFinite(n) ? Math.max(lo, Math.min(hi, n)) : d;
      };
      const x = num(fb.x, 8, -100, 200), y = num(fb.y, 8, -100, 200);
      const w = num(fb.w, 60, 2, 200), h = num(fb.h, 0, 0, 200);
      posCss = 'position:absolute;left:' + (Math.round(x * 10) / 10) + '%;top:' + (Math.round(y * 10) / 10) + '%;';
      // 图片块必须有确定高度，img 的 height:100% + object-fit:contain 才能解析（min-height 不算确定高度）
      const hKind = b.type === 'image' ? 'height:' : 'min-height:';
      boxCss = 'width:' + (Math.round(w * 10) / 10) + '%;' + (h ? hKind + (Math.round(h * 10) / 10) + '%;' : '');
    } else {
      const rawX = Number((b.pos || {}).x);
      const rawY = Number((b.pos || {}).y);
      const px = Number.isFinite(rawX) ? Math.max(-1200, Math.min(1200, Math.round(rawX))) : 0;
      const py = Number.isFinite(rawY) ? Math.max(-2000, Math.min(2000, Math.round(rawY))) : 0;
      posCss = (px || py) ? 'position:relative;left:' + px + 'px;top:' + py + 'px;' : '';
      const box = b.box || {};
      const rawW = Number(box.w);
      const rawH = Number(box.h);
      const defW = b.type === 'title' ? ((b.style && b.style.align === 'center') ? 92 : 66) : 0;
      const bw = Number.isFinite(rawW) && rawW > 0 ? Math.max(12, Math.min(100, rawW)) : defW;
      const bh = Number.isFinite(rawH) && rawH > 0 ? Math.max(24, Math.min(2000, Math.round(rawH))) : 0;
      boxCss = (bw ? 'width:' + bw + '%;' : '') + (bh ? 'min-height:' + bh + 'px;' : '');
    }
    // 即使没有入场动画也包一层：预览调参需要稳定的 data-bid 定位
    return '<div class="dck-blk' + (t ? ' dck-a-' + t : '') + '" data-bid="' + CS.esc(b.id || '') +
      '" style="' + posCss + boxCss + 'animation-duration:' + dur + 'ms;animation-delay:' + delay + 'ms">' + html + '</div>';
  }
  function animRow(b) {
    const a = b.anim || {};
    const opts = ANIM_TYPES.map(function (p) {
      return '<option value="' + p[0] + '"' + ((a.type || '') === p[0] ? ' selected' : '') + '>' + p[1] + '</option>';
    }).join('');
    return '<div class="deckrow animrow">' +
      '<label>入场动画 <select data-k="anim.type">' + opts + '</select></label>' +
      '<label>延迟ms <input type="number" data-k="anim.delay" min="0" max="5000" step="100" value="' + (Number(a.delay) || 0) + '"></label>' +
      '<label>时长ms <input type="number" data-k="anim.dur" min="100" max="3000" step="100" value="' + (Number(a.dur) || 600) + '"></label>' +
      '<span class="muted">用延迟让块按顺序出场；预览实时刷新，可点「重播动画」</span>' +
      '</div>';
  }

  function deckStyleRow(b, withBorder) {
    const st = b.style || {};
    const opts = function (curV) {
      return ['', 'left', 'center', 'right'].map(function (v) {
        return '<option value="' + v + '"' + (curV === v ? ' selected' : '') + '>' +
          (v === '' ? '默认' : v === 'left' ? '左' : v === 'center' ? '居中' : '右') + '</option>';
      }).join('');
    };
    return '<div class="deckrow">' +
      '<label>字号 <input type="number" data-k="style.size" min="10" max="60" value="' + (st.size || '') + '"></label>' +
      '<label>文字色 <input type="color" data-k="style.color" value="' + (st.color || '#1f2937') + '"></label>' +
      '<label>填充色 <input type="color" data-k="style.bg" value="' + (st.bg || '#ffffff') + '"></label>' +
      (withBorder ? '<label>边框色 <input type="color" data-k="style.borderColor" value="' + (st.borderColor || '#e3e8e4') + '"></label>' : '') +
      '<label>对齐 <select data-k="style.align">' + opts(st.align || '') + '</select></label>' +
      '</div>';
  }

  function richToolsHtml(target) {
    return '<div class="richtools" aria-label="文字格式"' +
      (target ? ' data-rich-target="' + target + '"' : '') + '>' +
      '<button type="button" data-rich="bold" title="加粗（Ctrl+B）"><b>B</b> 加粗</button>' +
      '<button type="button" data-rich="italic" title="斜体（Ctrl+I）"><i>I</i> 斜体</button>' +
      '<button type="button" data-rich="underline" title="下划线（Ctrl+U）"><span style="text-decoration:underline">U</span> 下划线</button>' +
      '<button type="button" data-rich="mark" title="荧光高亮">高亮</button>' +
      '<button type="button" data-rich="clear" title="清除选中文字里的格式符号">清除格式</button>' +
      '<span class="muted">选中文字后点按钮，预览立即生效</span>' +
      '</div>';
  }
  function richWrapSelection(area, kind) {
    const pairs = {
      bold: ['**', '**', '重点'],
      italic: ['*', '*', '斜体'],
      underline: ['__', '__', '下划线'],
      mark: ['==', '==', '高亮']
    };
    const s = area.selectionStart || 0;
    const e = area.selectionEnd || 0;
    const val = area.value;
    const selected = val.slice(s, e);
    if (kind === 'clear') {
      const cleaned = selected.replace(/\*\*|__|==|\*/g, '');
      area.value = val.slice(0, s) + cleaned + val.slice(e);
      area.dispatchEvent(new Event('input', { bubbles: true }));
      area.focus();
      area.setSelectionRange(s, s + cleaned.length);
      return;
    }
    const p = pairs[kind];
    if (!p) return;
    const txt = selected || p[2];
    area.value = val.slice(0, s) + p[0] + txt + p[1] + val.slice(e);
    area.dispatchEvent(new Event('input', { bubbles: true }));
    area.focus();
    area.setSelectionRange(s + p[0].length, s + p[0].length + txt.length);
  }
  function bindRichTools(card) {
    card.querySelectorAll('.richtools').forEach(function (tools) {
      const target = String(tools.dataset.richTarget || '').trim();
      const area = target
        ? card.querySelector('[data-k="' + target + '"]')
        : (card.querySelector('[data-k="text"]') || card.querySelector('[data-k="q"]'));
      if (!area || tools.__richBound) return;
      tools.__richBound = true;
      tools.querySelectorAll('[data-rich]').forEach(function (btn) {
        btn.addEventListener('click', function (ev) {
          ev.preventDefault();
          ev.stopPropagation();
          richWrapSelection(area, btn.dataset.rich);
        });
      });
      area.addEventListener('keydown', function (ev) {
        if (!(ev.ctrlKey || ev.metaKey) || ev.altKey) return;
        const key = String(ev.key || '').toLowerCase();
        const map = { b: 'bold', i: 'italic', u: 'underline' };
        if (map[key]) {
          ev.preventDefault();
          richWrapSelection(area, map[key]);
        }
      });
    });
  }

  function deckCardHtml(b, i) {
    let fields = '';
    if (b.type === 'title' || b.type === 'text' || b.type === 'note') {
      const noteSizeRow = '<div class="deckrow"><label>字号 <input type="number" data-k="style.size" min="9" max="30" value="' +
        ((b.style && b.style.size) || 14) + '"></label><span class="muted">默认 14 号；全屏可用顶部「字号」统一调</span></div>';
      fields = richToolsHtml() + '<textarea class="textarea" data-k="text" style="min-height:64px">' + tesc(b.text) + '</textarea>' +
        (b.type === 'note' ? '<div class="muted" style="margin-top:6px">只出现在教师版/全屏，学生版自动隐藏</div>' + noteSizeRow
          : b.type === 'text' ? deckStyleRow(b) + framePanel(b) : deckStyleRow(b));
    } else if (b.type === 'image') {
      fields = '<div class="deckrow"><label style="flex:1">图片地址 <input class="input" data-k="src" value="' + CS.esc(b.src || '') + '" placeholder="/api/files/xxx/raw"></label>' +
        '<label>宽度% <input type="number" data-k="width" min="10" max="100" value="' + (b.width || 80) + '"></label></div>' +
        '<div class="deckrow"><input type="file" accept="image/*" data-img="1"><button class="btn small gray" data-pick="img">从资料选图</button>' +
        '<span class="muted">可以现传，也可以从课程资料里挑</span></div>';
    } else if (b.type === 'file') {
      fields = '<div class="deckrow"><label style="flex:1">附件名称 <input class="input" data-k="name" value="' + CS.esc(b.name || '') + '"></label>' +
        '<label style="flex:1">下载地址 <input class="input" data-k="href" value="' + CS.esc(b.href || '') + '" placeholder="/api/files/xxx/download"></label></div>' +
        '<div class="deckrow"><label style="flex:1">补充说明（可选） <input class="input" data-k="text" value="' + CS.esc(b.text || '') + '"></label></div>' +
        '<div class="deckrow"><button class="btn small gray" data-pick="file">从资料选文件</button>' +
        '<span class="muted">' + (b.sizeLabel ? '已选，' + CS.esc(b.sizeLabel) : '选完自动填名称、下载地址和大小') + '</span></div>';
    } else if (b.type === 'button') {
      fields = '<div class="deckrow"><label style="flex:1">按钮文字 <input class="input" data-k="label" value="' + CS.esc(b.label || '') + '"></label></div>' +
        '<div class="deckrow"><label style="flex:1">跳转链接 <input class="input" data-k="href" value="' + CS.esc(b.href || '#') + '"></label>' +
        '<label><input type="checkbox" data-k="blank"' + (b.blank ? ' checked' : '') + '> 新窗口打开</label></div>' +
        '<div class="deckrow">' +
        '<label>填充色 <input type="color" data-k="fill" value="' + CS.esc(b.fill || '#0f5132') + '"></label>' +
        '<label>文字色 <input type="color" data-k="textColor" value="' + CS.esc(b.textColor || '#ffffff') + '"></label>' +
        '<label>圆角 <input type="number" data-k="radius" min="0" max="999" value="' + (b.radius == null ? 999 : Number(b.radius)) + '"></label>' +
        '</div>';
    } else if (b.type === 'nav') {
      fields = '<textarea class="textarea" data-k="navText" style="min-height:64px" placeholder="每行一个：标签|链接">' +
        tesc((b.items || []).map(function (it) { return it.label + '|' + it.href; }).join('\n')) + '</textarea>' + deckStyleRow(b);
    } else if (b.type === 'code') {
      fields = '<div class="deckrow"><input type="file" accept=".html,.htm" data-code="1">' +
        '<button class="btn small gray" data-pick="code">从资料选网页</button>' +
        '<span class="muted">' + (b.fileId ? '已选：' + CS.esc(b.name || b.fileId) : '上传单文件 HTML/JS 互动程序（如汉诺塔游戏），内嵌运行') + '</span></div>' +
        '<div class="deckrow"><label>嵌入高度px <input type="number" data-k="height" min="120" max="1400" value="' + (Number(b.height) || 420) + '"></label>' +
        (b.fileId ? '<a class="btn small gray" href="/api/files/' + CS.esc(b.fileId) + '/raw" target="_blank" rel="noopener">新窗口试玩</a>' : '') +
        '<span class="muted">学生端/投屏同样内嵌可玩；沙箱隔离，不影响课件</span></div>';
    } else if (b.type === 'single' || b.type === 'multi') {
      const rows = (b.options || []).map(function (o, i) {
        const ok = b.type === 'single' ? i === b.answer : (b.answer || []).indexOf(i) >= 0;
        const key = i < 26 ? String.fromCharCode(65 + i) : String(i + 1);
        return '<div class="optrow"><span class="optkey">' + key + '</span>' +
          '<input class="input" data-otext="' + i + '" value="' + CS.esc(o) + '">' +
          '<label class="optok"><input type="checkbox" data-ocorrect="' + i + '"' + (ok ? ' checked' : '') + '> 正确</label>' +
          '<button class="btn small gray" data-odel="' + i + '" title="删除这个选项" aria-label="删除选项"' + ((b.options || []).length <= 2 ? ' disabled' : '') + '>×</button></div>';
      }).join('');
      fields = richToolsHtml() + '<textarea class="textarea" data-k="q" style="min-height:56px">' + tesc(b.q) + '</textarea>' +
        '<div class="optrows">' + rows +
        '<button class="btn small gray" data-oadd="1" style="align-self:flex-start">＋ 添加选项</button></div>' +
        deckStyleRow(b, true);
    } else if (b.type === 'fill') {
      fields = richToolsHtml() + '<textarea class="textarea" data-k="q" style="min-height:56px">' + tesc(b.q) + '</textarea>' +
        '<div class="deckrow" style="display:block"><div style="font-weight:600;font-size:13px;margin-bottom:6px">标准答案（用于判分）</div>' +
        '<textarea class="textarea" data-k="answer" style="min-height:56px" placeholder="每行一种说法；例如第一行填“光”，第二行填“月光”">' + tesc(b.answer || '') + '</textarea>' +
        '<div class="muted" style="margin-top:5px">一行一种说法，也兼容 | 分隔；学生填任意一种都算对。判分忽略大小写和多余空格。</div></div>' +
        '<div style="margin-top:10px">' +
        '<div class="muted">答案展示（选填；可选中文字加下划线，不影响上面的判分答案）</div>' +
        richToolsHtml('answerRich') +
        '<textarea class="textarea" data-k="answerRich" style="min-height:56px" placeholder="不填就显示上面的标准答案">' + tesc(b.answerRich || '') + '</textarea>' +
        '</div>' +
        deckStyleRow(b, true);
    } else if (b.type === 'qa') {
      fields = richToolsHtml() + '<textarea class="textarea" data-k="q" style="min-height:56px">' + tesc(b.q) + '</textarea>' +
        '<div class="deckrow" style="display:block">' +
        '<div class="muted">参考答案（供讲评与 AI 分析，学生不可见；可选中文字加下划线）</div>' +
        richToolsHtml('answer') +
        '<textarea class="textarea" data-k="answer" style="min-height:56px">' + tesc(b.answer || '') + '</textarea>' +
        '</div>' +
        '<div class="deckrow"><label style="flex:1">评分关键词（逗号分隔，命中全部算对；留空=开放题，提交即计分）<input class="input" data-k="keywords" value="' + CS.esc((b.keywords || []).join('，')) + '" placeholder="例如：段数，空格"></label></div>' +
        deckStyleRow(b, true);
    } else if (b.type === 'columns') {
      fields = '<div class="deckcols-edit"></div>' +
        '<div class="muted" style="margin-top:6px">左右分栏：子块在各自列内编辑，窄屏自动上下堆叠；导入 PPT 时并排文本框会自动合成这里</div>';
    }
    return '<div class="deckblockhead"><span class="drag-handle" draggable="true" title="拖动排序" aria-hidden="true">⠿</span>' +
      '<div class="t">' + (i + 1) + '. ' + DECK_LABEL[b.type] +
      (b.type === 'note' ? '（仅教师版）' : '') + '</div>' +
      '<div class="ops"><button class="btn small gray" data-mv="-1" aria-label="上移">↑</button>' +
      '<button class="btn small gray" data-mv="1" aria-label="下移">↓</button>' +
      '<button class="btn small danger" data-rm="1" aria-label="删除该块">删除</button></div></div>' + fields + animRow(b);
  }

  function bindDeckFields(card, b) {
    card.querySelectorAll('[data-k]').forEach(function (el) {
      const k = el.dataset.k;
      const handler = function () {
        if (k.indexOf('style.') === 0) {
          const sk = k.slice(6);
          deck_b_style(b, sk, el.type === 'checkbox' ? el.checked : el.value);
          if (el.type === 'range') {
            const v = el.parentNode.querySelector('.fpval');
            if (v) v.textContent = el.value + 'px';
          }
          markDeckDirty();
          return;
        }
        if (k.indexOf('anim.') === 0) {
          const ak = k.slice(5);
          b.anim = b.anim || {};
          if (ak === 'type') { if (el.value) b.anim.type = el.value; else delete b.anim.type; }
          else if (ak === 'delay') b.anim.delay = Math.max(0, Math.min(5000, Number(el.value) || 0));
          else if (ak === 'dur') b.anim.dur = Math.max(100, Math.min(3000, Number(el.value) || 600));
          markDeckDirty();
          return;
        }
        if (k === 'options') { b.options = el.value.split('\n').map(function (x) { return x.trim(); }).filter(Boolean); markDeckDirty(); return; }
        if (k === 'keywords') { b.keywords = el.value.split(/[,，、\n]+/).map(function (x) { return x.trim(); }).filter(Boolean); markDeckDirty(); return; }
        if (k === 'answerSingle') { b.answer = Math.max(0, (Number(el.value) || 1) - 1); markDeckDirty(); return; }
        if (k === 'answerMulti') {
          b.answer = el.value.split(/[,， ]+/).map(function (x) { return Number(x) - 1; }).filter(function (n) { return n >= 0; });
          markDeckDirty();
          return;
        }
        if (k === 'navText') {
          b.items = el.value.split('\n').map(function (line) {
            const p = line.split('|');
            return { label: (p[0] || '').trim(), href: (p[1] || '#').trim() };
          }).filter(function (it) { return it.label; });
          markDeckDirty();
          return;
        }
        if (k === 'width') { b.width = Number(el.value) || 80; markDeckDirty(); return; }
        if (k === 'height') { b.height = Math.max(120, Math.min(1400, Number(el.value) || 420)); markDeckDirty(); return; }
        if (k === 'radius') { b.radius = Math.max(0, Number(el.value) || 0); markDeckDirty(); return; }
        if (k === 'blank') { b.blank = el.checked; markDeckDirty(); return; }
        b[k] = el.value;
        markDeckDirty();
      };
      el.addEventListener('input', handler);
      el.addEventListener('change', handler);
    });
    bindRichTools(card);
  }

  function deck_b_style(b, key, value) {
    b.style = b.style || {};
    if (key === 'size') {
      if (value === '' || value == null) delete b.style.size;
      else b.style.size = Math.max(10, Math.min(120, Number(value) || 10));
    } else if (key === 'radius' || key === 'borderWidth' || key === 'pad') {
      b.style[key] = Math.max(0, Number(value) || 0);
    } else if (key === 'frame' || key === 'shadow') {
      b.style[key] = !!value;
    } else {
      b.style[key] = value;
    }
  }

  /// 选择题逐选项编辑：改文字 / 勾正确 / 删选项 / 加选项
  function bindOptionRows(card, b) {
    if (b.type !== 'single' && b.type !== 'multi') return;
    const n = (b.options || []).length;
    card.querySelectorAll('[data-otext]').forEach(function (el) {
      el.addEventListener('input', function () { b.options[+el.dataset.otext] = el.value; markDeckDirty(); });
    });
    card.querySelectorAll('[data-ocorrect]').forEach(function (el) {
      el.addEventListener('change', function () {
        const i = +el.dataset.ocorrect;
        pushUndo();
        if (b.type === 'single') b.answer = i;
        else {
          const set = {};
          (b.answer || []).forEach(function (x) { set[x] = 1; });
          if (el.checked) set[i] = 1; else delete set[i];
          b.answer = Object.keys(set).map(Number).sort(function (a, c) { return a - c; });
        }
        renderDeckBlocks(); markDeckDirty();
      });
    });
    card.querySelectorAll('[data-odel]').forEach(function (el) {
      el.onclick = function () {
        if (n <= 2) return;
        const i = +el.dataset.odel;
        pushUndo();
        b.options.splice(i, 1);
        if (b.type === 'single') {
          if (b.answer === i) b.answer = 0;
          else if (b.answer > i) b.answer--;
        } else {
          b.answer = (b.answer || []).filter(function (x) { return x !== i; }).map(function (x) { return x > i ? x - 1 : x; });
        }
        renderDeckBlocks(); markDeckDirty();
      };
    });
    const add = card.querySelector('[data-oadd]');
    if (add) add.onclick = function () {
      if (n >= 26) { CS.toast('最多 26 个选项'); return; }
      pushUndo();
      b.options.push('选项 ' + String.fromCharCode(65 + n));
      renderDeckBlocks(); markDeckDirty();
    };
  }

  // ---- 撤销 / 草稿 ----
  function pushUndo() {
    if (!deck) return;
    undoStack.push(JSON.stringify(deck));
    if (undoStack.length > 60) undoStack.shift();
  }

  let deckEditRevision = 0;
  function markDeckDirty(skipPreview) {
    deckEditRevision++;
    deckDirty = true;
    const el = $('deckEditState');
    if (el) { el.textContent = deckDraftPublish ? 'AI 草稿有改动（尚未发布）' : '有未保存的改动'; el.className = 'unsaved'; }
    syncEditorSaveDock();
    scheduleDraft();
    if (!skipPreview) {
      scheduleDeckLivePreview();
      // 预览开着就跟着刷新，改完立刻能看到效果
      if (!$('deckPreviewWrap').classList.contains('hidden')) {
        clearTimeout(previewTimer);
        previewTimer = setTimeout(function () {
          renderDeckPreview(previewPage, previewSelected ? previewSelected.bid : null);
        }, 400);
      }
    }
  }

  // 标题 / 挂载课时改了也算未保存，避免常驻保存条误报“已保存”
  $('deckTitle').addEventListener('input', function () { markDeckDirty(); });
  $('deckLesson').addEventListener('change', function () { markDeckDirty(); });

  let draftTimer = null;
  function scheduleDraft() {
    if (!deck || !draftKey) return;
    clearTimeout(draftTimer);
    draftTimer = setTimeout(function () {
      CS.draft.save(draftKey, { title: $('deckTitle').value, lesson: $('deckLesson').value, page: deckPage, doc: deckRoot, teacher: deckTeacher, mode: deckMode });
    }, 600);
  }

  function clearDraft() {
    if (draftKey) CS.draft.clear(draftKey);
    clearTimeout(draftTimer);
  }

  // ---- 页码条 ----
  function renderDeckPages() {
    const box = $('deckPages');
    box.innerHTML = (deck.pages || []).map(function (p, i) {
      return '<button type="button" class="pagechip' + (i === deckPage ? ' on' : '') + '" data-pg-go="' + i + '" title="' + CS.esc(p.title) + '">' +
        '<span class="pn">P' + (i + 1) + '</span><span class="pt">' + CS.esc(p.title) + '</span>' +
        '<span class="px" data-pg-ren="' + i + '" title="重命名这一页">✎</span>' +
        (deck.pages.length > 1 ? '<span class="px" data-pg-del="' + i + '" title="删除这一页">×</span>' : '') +
        '</button>';
    }).join('') + '<button type="button" class="pagechip add" data-pg-cover="1">＋ 封面页</button>' +
      '<button type="button" class="pagechip add" data-pg-add="1">＋ 新页</button>';

    box.querySelectorAll('[data-pg-go]').forEach(function (b) {
      b.onclick = function (e) {
        if (e.target.closest('[data-pg-ren]') || e.target.closest('[data-pg-del]')) return;
        deckPage = +b.dataset.pgGo;
        renderDeckPages(); renderDeckBlocks();
      };
    });
    box.querySelectorAll('[data-pg-ren]').forEach(function (b) {
      b.onclick = async function (e) {
        e.stopPropagation();
        const i = +b.dataset.pgRen;
        const t = await CS.prompt({ title: '重命名页面', label: '页面标题', value: deck.pages[i].title });
        if (t == null) return;
        const v = t.trim().slice(0, 40);
        if (!v) return;
        pushUndo();
        deck.pages[i].title = v;
        renderDeckPages(); markDeckDirty();
      };
    });
    box.querySelectorAll('[data-pg-del]').forEach(function (b) {
      b.onclick = async function (e) {
        e.stopPropagation();
        const i = +b.dataset.pgDel;
        if (!(await CS.confirm({ title: '删除这一页', body: '删除「' + deck.pages[i].title + '」及这一页的所有内容？', okText: '删除', danger: true }))) return;
        pushUndo();
        deck.pages.splice(i, 1);
        if (deckPage >= deck.pages.length) deckPage = deck.pages.length - 1;
        renderDeckPages(); renderDeckBlocks(); markDeckDirty();
      };
    });
    const add = box.querySelector('[data-pg-add]');
    if (add) add.onclick = function () { addDeckPage(); };
    const cover = box.querySelector('[data-pg-cover]');
    if (cover) cover.onclick = function () { addDeckCover(); };
  }

  /// 当前课件的版式（跟第一页走）：'free' = PPT 式自由画布，'' = 文档流
  function deckLayout() {
    // 画布模式下以当前画布页为准（混合版式课件里逐页可能不同）
    if (canvasMode) {
      const d = previewDocFor();
      const p = d && d.pages && d.pages[previewPage];
      if (p) return p.layout || '';
    }
    return (deck && deck.pages && deck.pages[0] && deck.pages[0].layout) || '';
  }

  function addDeckCover() {
    pushUndo();
    const title = ($('deckTitle').value || '').trim() || '课程标题';
    const free = deckLayout() === 'free';
    const blocks = free ? [
      { id: uid(), type: 'title', text: title, style: { size: 48, align: 'center' }, box: { x: 10, y: 26, w: 80, h: 18 } },
      { id: uid(), type: 'text', text: '副标题 · 授课教师 · 日期', style: { size: 24, align: 'center', frame: false }, box: { x: 15, y: 50, w: 70, h: 10 } }
    ] : [
      { id: uid(), type: 'title', text: title, style: { size: 48, align: 'center' } },
      { id: uid(), type: 'text', text: '副标题 · 授课教师 · 日期', style: { size: 24, align: 'center' } }
    ];
    deck.pages.unshift(Object.assign({ id: uid(), title: '封面', blocks: blocks }, free ? { layout: 'free' } : {}));
    deckPage = 0;
    renderDeckPages(); renderDeckBlocks(); markDeckDirty();
    $('deckBlocks').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
  }

  function addDeckPage() {
    pushUndo();
    const n = deck.pages.length + 1;
    const free = deckLayout() === 'free';
    const tb = newBlock('title');
    if (free) tb.box = { x: 8, y: 6, w: 84, h: 12 };
    deck.pages.push(Object.assign({ id: uid(), title: '第 ' + n + ' 页', blocks: [tb] }, free ? { layout: 'free' } : {}));
    deckPage = deck.pages.length - 1;
    renderDeckPages(); renderDeckBlocks(); markDeckDirty();
    $('deckBlocks').scrollIntoView({ behavior: 'smooth', block: 'nearest' });
  }

  function renderDeckBlocks() {
    const box = $('deckBlocks');
    box.innerHTML = '';
    const blocks = curBlocks();
    $('deckBlockCount').textContent = '本页 ' + blocks.length + ' 块 · 共 ' +
      (deck.pages || []).length + ' 页';
    if (!blocks.length) {
      box.innerHTML = '<div class="empty">这一页还是空的，用上面「＋ 标题 / ＋ 正文」加内容</div>';
      renderDeckLivePreview();
      return;
    }
    blocks.forEach(function (b, i) {
      box.appendChild(buildBlockCard(b, i, blocks, false));
    });
    renderDeckLivePreview();
  }

  /// 单块编辑卡片；columns 的子块递归复用（nested=true：不拖拽，增删只在本列内）
  function buildBlockCard(b, i, arr, nested) {
      const card = document.createElement('div');
      card.className = 'deckblock';
      card.dataset.idx = String(i);
      card.dataset.bid = b.id || '';
      card.innerHTML = deckCardHtml(b, i);
      if (b.style && b.style.bg) card.style.background = b.style.bg;
      if (b.type === 'columns') {
        bindDeckColumns(card, b, i, arr);
        // 容器自己的入场动画字段单独绑（不能整卡 bindDeckFields，会误绑子块字段）
        card.querySelectorAll(':scope > .animrow [data-k]').forEach(function (el) {
          const ak = el.dataset.k.slice(5);
          const h = function () {
            b.anim = b.anim || {};
            if (ak === 'type') { if (el.value) b.anim.type = el.value; else delete b.anim.type; }
            else if (ak === 'delay') b.anim.delay = Math.max(0, Math.min(5000, Number(el.value) || 0));
            else if (ak === 'dur') b.anim.dur = Math.max(100, Math.min(3000, Number(el.value) || 600));
            markDeckDirty();
          };
          el.addEventListener('input', h);
          el.addEventListener('change', h);
        });
      } else {
        bindDeckFields(card, b);
        bindOptionRows(card, b);
        const file = card.querySelector('[data-img]');
        if (file) file.onchange = function () { uploadDeckImage(file, b); };
        const codeFile = card.querySelector('[data-code]');
        if (codeFile) codeFile.onchange = function () { uploadDeckCode(codeFile, b); };
        const pick = card.querySelector('[data-pick]');
        if (pick) pick.onclick = function () {
          const m = pick.dataset.pick;
          openAssetPicker(m === 'img' ? 'deckImg' : (m === 'code' ? 'deckCode' : 'deckFile'), b);
        };
      }
      card.querySelectorAll(':scope > .deckblockhead [data-mv]').forEach(function (btn) {
        btn.onclick = function () {
          if (!nested) { moveDeckBlock(i, Number(btn.dataset.mv)); return; }
          const dir = Number(btn.dataset.mv);
          const j = i + dir;
          if (j < 0 || j >= arr.length) { CS.toast(dir < 0 ? '已经是本列最上面一块' : '已经是本列最下面一块'); return; }
          pushUndo();
          const tmp = arr[i]; arr[i] = arr[j]; arr[j] = tmp;
          renderDeckBlocks(); markDeckDirty();
        };
      });
      const rm = card.querySelector(':scope > .deckblockhead [data-rm]');
      if (rm) rm.onclick = function () {
        pushUndo();
        arr.splice(i, 1);
        renderDeckBlocks(); markDeckDirty();
      };

      // 拖动排序：只在 ⠿ 手柄上开始拖，避免影响输入框选中文字；列内子块不参与跨块拖拽
      const handle = card.querySelector(':scope > .deckblockhead .drag-handle');
      if (nested) {
        if (handle) handle.remove();
        return card;
      }
      if (handle) {
        handle.addEventListener('dragstart', function (e) {
          dragFrom = i;
          card.classList.add('dragging');
          try { e.dataTransfer.effectAllowed = 'move'; e.dataTransfer.setData('text/plain', String(i)); } catch (err) {}
        });
        handle.addEventListener('dragend', function () {
          dragFrom = -1;
          card.classList.remove('dragging');
          $('deckBlocks').querySelectorAll('.dropbefore,.dropafter').forEach(function (el) {
            el.classList.remove('dropbefore', 'dropafter');
          });
        });
      }
      card.addEventListener('dragover', function (e) {
        if (dragFrom < 0) return;
        e.preventDefault();
        const rect = card.getBoundingClientRect();
        const after = (e.clientY - rect.top) > rect.height / 2;
        card.classList.toggle('dropafter', after);
        card.classList.toggle('dropbefore', !after);
      });
      card.addEventListener('dragleave', function () {
        card.classList.remove('dropbefore', 'dropafter');
      });
      card.addEventListener('drop', function (e) {
        if (dragFrom < 0) return;
        e.preventDefault();
        const rect = card.getBoundingClientRect();
        const after = (e.clientY - rect.top) > rect.height / 2;
        let to = i + (after ? 1 : 0);
        if (dragFrom < to) to -= 1;
        if (to === dragFrom) { renderDeckBlocks(); return; }
        pushUndo();
        const a = curBlocks();
        const moved = a.splice(dragFrom, 1)[0];
        a.splice(Math.max(0, Math.min(a.length, to)), 0, moved);
        dragFrom = -1;
        renderDeckBlocks(); markDeckDirty();
      });
      return card;
  }

  /// 分栏容器的编辑区：每列一个子卡片列表 + 列宽/加块/删列操作
  function bindDeckColumns(card, b, i, arr) {
    const host = card.querySelector(':scope > .deckcols-edit');
    if (!host) return;
    host.style.display = 'flex';
    host.style.gap = '12px';
    host.style.alignItems = 'flex-start';
    host.style.flexWrap = 'wrap';
    const widths = Array.isArray(b.widths) ? b.widths : [];
    b.cols.forEach(function (col, ci) {
      const wrap = document.createElement('div');
      wrap.style.flex = (Number(widths[ci]) > 0 ? Number(widths[ci]) : 50) + ' 1 260px';
      wrap.style.minWidth = '240px';
      const head = document.createElement('div');
      head.className = 'deckrow';
      head.style.alignItems = 'center';
      head.innerHTML = '<b style="font-size:12.5px">第 ' + (ci + 1) + ' 列</b>' +
        '<label style="font-size:12px">宽比 <input type="number" min="10" max="90" style="width:64px" value="' +
        (Number(widths[ci]) || Math.round(100 / b.cols.length)) + '"></label>' +
        '<button class="btn small gray" data-coladd-text="1">＋正文</button>' +
        '<button class="btn small gray" data-coladd-img="1">＋图片</button>' +
        '<button class="btn small danger" data-coldel="1">删列</button>';
      const wInput = head.querySelector('input');
      wInput.onchange = function () {
        b.widths = Array.isArray(b.widths) ? b.widths : [];
        b.widths[ci] = Math.max(10, Math.min(90, Number(wInput.value) || 50));
        markDeckDirty(); renderDeckBlocks();
      };
      head.querySelector('[data-coladd-text]').onclick = function () {
        pushUndo(); col.push(newBlock('text')); renderDeckBlocks(); markDeckDirty();
      };
      head.querySelector('[data-coladd-img]').onclick = function () {
        pushUndo(); col.push(newBlock('image')); renderDeckBlocks(); markDeckDirty();
      };
      head.querySelector('[data-coldel]').onclick = function () {
        pushUndo();
        if (b.cols.length <= 2) {
          // 只剩一列就不再是分栏：解散容器，剩余子块平铺回页面
          const rest = [];
          b.cols.forEach(function (c, k) { if (k !== ci) rest.push.apply(rest, c); });
          arr.splice.apply(arr, [i, 1].concat(rest));
        } else {
          b.cols.splice(ci, 1);
          if (Array.isArray(b.widths)) b.widths.splice(ci, 1);
        }
        renderDeckBlocks(); markDeckDirty();
      };
      wrap.appendChild(head);
      col.forEach(function (cb, cj) { wrap.appendChild(buildBlockCard(cb, cj, col, true)); });
      if (!col.length) {
        const empty = document.createElement('div');
        empty.className = 'muted';
        empty.style.fontSize = '12px';
        empty.textContent = '空列，用上面按钮加内容';
        wrap.appendChild(empty);
      }
      host.appendChild(wrap);
    });
    if (b.cols.length < 3) {
      const addCol = document.createElement('button');
      addCol.className = 'btn small gray';
      addCol.style.alignSelf = 'flex-start';
      addCol.textContent = '＋ 加一列';
      addCol.onclick = function () {
        pushUndo();
        b.cols.push([newBlock('text')]);
        if (Array.isArray(b.widths)) b.widths.push(Math.round(100 / b.cols.length));
        renderDeckBlocks(); markDeckDirty();
      };
      host.appendChild(addCol);
    }
  }

  // 底部「当前页效果」：实时把当前页按学生版/教师版渲染出来
  function scheduleDeckLivePreview(delay) {
    clearTimeout(deckLiveTimer);
    deckLiveTimer = setTimeout(renderDeckLivePreview, delay == null ? 350 : delay);
  }

  function renderDeckLivePreview() {
    const box = $('deckLivePage');
    if (!box || !deck || !deck.pages || !deck.pages.length || deckLiveCollapsed) return;
    if (deckLiveEdit) flushDeckInlineEdits();
    const page = curPage();
    if (!page) return;
    const mode = deckMode === 'teacher' ? 'teacher' : 'student';
    const key = mode + ':' + deckPage + ':' + (page.id || '') + ':' + (page.layout || 'flow');
    const body = $('deckLiveBody');
    const keepTop = body && body.dataset.liveKey === key ? body.scrollTop : 0;
    const one = {
      v: 2,
      theme: deck.theme || {},
      pages: [{ id: page.id, title: page.title, layout: page.layout, bg: page.bg, transition: page.transition, blocks: page.blocks || [] }]
    };
    box.innerHTML = deckHtml(one, mode);
    // 编辑器画布一次只渲染当前页：直接激活这一页里的互动区块，否则会停在 about:blank
    activateDeckFrames(box.querySelector('[data-dck-page]'));
    box.classList.toggle('editing', !!deckLiveEdit);
    box.querySelectorAll('.dck-submit').forEach(function (el) { el.remove(); });
    box.querySelectorAll('input,textarea,select,button,a').forEach(function (el) {
      el.tabIndex = -1;
    });
    if (deckLiveEdit) bindDeckInlineEdit(box, deck);
    if (body) { body.dataset.liveKey = key; body.scrollTop = keepTop; }
    const meta = $('deckLiveMeta');
    if (meta) {
      meta.textContent = (mode === 'teacher' ? '教师版 · 含答案' : '学生版') +
        ' · P' + (deckPage + 1) + ' / ' + deck.pages.length + ' · ' + (page.title || '未命名页');
    }
  }

  // 预览内直接改文字：contenteditable 里的 HTML 反向转回课件富文本语法
  function richFromHtmlNode(node) {
    let out = '';
    Array.prototype.forEach.call(node.childNodes || [], function (n) {
      if (n.nodeType === 3) { out += n.nodeValue || ''; return; }
      if (n.nodeType !== 1) return;
      const tag = (n.tagName || '').toUpperCase();
      if (tag === 'BR') { out += '\n'; return; }
      const inner = richFromHtmlNode(n);
      if (tag === 'STRONG' || tag === 'B') out += '**' + inner + '**';
      else if (tag === 'EM' || tag === 'I') out += '*' + inner + '*';
      else if (tag === 'U') out += '__' + inner + '__';
      else if (tag === 'MARK') out += '==' + inner + '==';
      else if (tag === 'DIV' || tag === 'P') out += inner + (inner.slice(-1) === '\n' ? '' : '\n');
      else out += inner;
    });
    return out.replace(/\u00a0/g, ' ').replace(/\r\n/g, '\n')
      .replace(/\n{3,}/g, '\n\n').replace(/^\n+|\n+$/g, '');
  }

  function findDeckBlockIn(doc, bid) {
    let hit = null;
    function scan(arr, pi) {
      (arr || []).forEach(function (b, bi) {
        if (hit) return;
        if (b.id === bid) { hit = { page: pi, index: bi, b: b, arr: arr }; return; }
        if (b.type === 'columns' && Array.isArray(b.cols)) {
          b.cols.forEach(function (col) { scan(col, pi); });
        }
      });
    }
    (doc && doc.pages || []).forEach(function (pg, pi) { scan(pg.blocks, pi); });
    return hit;
  }

  function syncDeckEditorField(hit, key, value, index, syncPage) {
    if (!hit) return;
    if (syncPage && hit.page !== deckPage) {
      deckPage = hit.page;
      renderDeckPages();
      renderDeckBlocks();
    }
    if (hit.page !== deckPage) return;
    const cards = $('deckBlocks');
    if (!cards) return;
    const card = cards.querySelector('.deckblock[data-bid="' + hit.b.id + '"]') ||
      cards.querySelector('.deckblock[data-idx="' + hit.index + '"]');
    if (!card) return;
    const el = key === 'opt'
      ? card.querySelector('[data-otext="' + Number(index) + '"]')
      : card.querySelector('[data-k="' + key + '"]');
    if (el && 'value' in el) el.value = value;
  }

  // 只绑当前 preview 根节点，修改直接落到 doc 模型，并同步上方块编辑框
  function bindDeckInlineEdit(root, doc, opts) {
    const opt = opts || {};
    const wrap = root.querySelector('.dck-wrap');
    if (!wrap) return;
    wrap.classList.add('dck-edit');
    const flushers = [];
    root.querySelectorAll('[data-edit]').forEach(function (el) {
      el.setAttribute('contenteditable', opt.canvas ? 'false' : 'true');
      el.setAttribute('spellcheck', 'false');
      let session = null;
      let composing = false;
      let commitTimer = null;
      let pendingCommit = false;
      const begin = function () {
        if (session && session.el === el) return session;
        const blk = el.closest ? el.closest('.dck-blk[data-bid]') : null;
        if (!blk) return null;
        session = { el: el, bid: blk.dataset.bid, key: el.dataset.edit, index: el.dataset.editIndex, pushed: false, changed: false };
        return session;
      };
      const applyEdit = function () {
        const s = begin();
        if (!s) return;
        const hit = findDeckBlockIn(doc, s.bid);
        if (!hit) return;
        if (!s.pushed) { pushUndo(); s.pushed = true; }
        const val = richFromHtmlNode(el);
        if (s.key === 'opt') {
          hit.b.options = hit.b.options || [];
          hit.b.options[Number(s.index)] = val;
        } else {
          hit.b[s.key] = val;
        }
        s.changed = true;
        syncDeckEditorField(hit, s.key, val, s.index, !!opt.syncPage);
        markDeckDirty(true);
      };
      const stillFocused = function () {
        const active = document.activeElement;
        return active === el || !!(el.contains && el.contains(active));
      };
      const commitNow = function () {
        if (composing) return;
        if (commitTimer) { clearTimeout(commitTimer); commitTimer = null; }
        if (!pendingCommit && !(session && session.changed)) return;
        pendingCommit = false;
        applyEdit();
        if (!stillFocused()) session = null;
      };
      const scheduleCommit = function () {
        pendingCommit = true;
        if (commitTimer) clearTimeout(commitTimer);
        commitTimer = setTimeout(function () {
          commitTimer = null;
          if (!pendingCommit) return;
          pendingCommit = false;
          applyEdit();
          if (!stillFocused()) session = null;
        }, 0);
      };
      el.addEventListener('focus', begin);
      el.addEventListener('compositionstart', function () {
        composing = true;
        pendingCommit = false;
        if (commitTimer) { clearTimeout(commitTimer); commitTimer = null; }
      });
      el.addEventListener('compositionend', function () {
        composing = false;
        scheduleCommit();
      });
      el.addEventListener('beforeinput', function (e) {
        if (e.isComposing || e.inputType === 'insertCompositionText' || e.inputType === 'deleteCompositionText') composing = true;
      });
      el.addEventListener('input', function (e) {
        // 拼音/五笔组合过程中不要读半成品，也不要覆盖候选框
        if (composing || e.isComposing || e.inputType === 'insertCompositionText' || e.inputType === 'deleteCompositionText') return;
        pendingCommit = false;
        applyEdit();
      });
      el.addEventListener('blur', function () {
        // 组合结束提交的微任务还没跑完时，不要用旧模型重建 DOM
        if (composing || pendingCommit) return;
        if (!session || session.el !== el) return;
        session = null;
      });
      el.addEventListener('keydown', function (e) {
        if (e.isComposing || e.keyCode === 229) return;
        if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); el.blur(); }
      });
      flushers.push(commitNow);
    });
    root.__flushDeckEdits = function () { flushers.forEach(function (fn) { fn(); }); };
    if (!opt.canvas) bindDeckPreviewMove(root, doc, opt);
  }

  function flushDeckInlineEdits() {
    ['deckLivePage', 'deckPreview'].forEach(function (id) {
      const box = $(id);
      if (box && typeof box.__flushDeckEdits === 'function') box.__flushDeckEdits();
    });
  }

  function bindDeckBlockSelection(root) {
    if (root.__deckSelectBound) return;
    root.__deckSelectBound = true;
    root.addEventListener('pointerdown', function (e) {
      const blk = e.target && e.target.closest ? e.target.closest('.dck-blk[data-bid]') : null;
      const selected = blk && root.contains(blk) && blk.closest('.dck-edit') ? blk : null;
      root.querySelectorAll('.dck-blk.dck-selected').forEach(function (el) {
        if (el !== selected) el.classList.remove('dck-selected');
      });
      if (selected) selected.classList.add('dck-selected');
    }, true);
  }

  // PPT 式缩放手柄：选中块后出现 8 个点，拖角/边改宽度和高度
  function bindDeckResize(blk, hit, dir, clamp) {
    const handle = document.createElement('span');
    handle.className = 'dck-h';
    handle.dataset.dir = dir;
    let resizing = false;
    let moved = false;
    let startX = 0, startY = 0;
    let baseW = 0, baseH = 0, baseX = 0, baseY = 0;
    let pageW = 1, pageRect = null, flowLeft = 0, flowTop = 0;
    let prevUserSelect = '';
    const applyBox = function (w, h, x, y) {
      const nh = Math.round(h);
      hit.b.box = { w: Math.round(w * 10) / 10, h: nh };
      const nx = Math.round(x), ny = Math.round(y);
      if (nx || ny) hit.b.pos = { x: nx, y: ny };
      else delete hit.b.pos;
      blk.style.width = (Math.round(w * 10) / 10) + '%';
      blk.style.minHeight = nh + 'px';
      blk.style.left = nx ? nx + 'px' : '';
      blk.style.top = ny ? ny + 'px' : '';
    };
    handle.addEventListener('mousedown', function (e) { e.stopPropagation(); });
    handle.addEventListener('click', function (e) { e.stopPropagation(); });
    handle.addEventListener('pointerdown', function (e) {
      if (e.button != null && e.button !== 0) return;
      const page = blk.closest ? blk.closest('.dck-page') : null;
      if (!page) return;
      e.preventDefault();
      e.stopPropagation();
      pageRect = page.getBoundingClientRect();
      pageW = pageRect.width || 1;
      const br = blk.getBoundingClientRect();
      const box = hit.b.box || {};
      const p = hit.b.pos || {};
      const rawW = Number(box.w), rawH = Number(box.h);
      const rawX = Number(p.x), rawY = Number(p.y);
      baseW = Number.isFinite(rawW) && rawW > 0 ? rawW : (br.width / pageW) * 100;
      baseH = Number.isFinite(rawH) && rawH > 0 ? rawH : br.height;
      baseX = Number.isFinite(rawX) ? Math.round(rawX) : 0;
      baseY = Number.isFinite(rawY) ? Math.round(rawY) : 0;
      flowLeft = br.left - baseX;
      flowTop = br.top - baseY;
      startX = e.clientX;
      startY = e.clientY;
      resizing = true;
      moved = false;
      prevUserSelect = document.body.style.userSelect;
      document.body.style.userSelect = 'none';
      if (handle.setPointerCapture) {
        try { handle.setPointerCapture(e.pointerId); } catch (err) {}
      }
    });
    handle.addEventListener('pointermove', function (e) {
      if (!resizing) return;
      e.preventDefault();
      const dx = e.clientX - startX;
      const dy = e.clientY - startY;
      if (!moved && Math.abs(dx) < 2 && Math.abs(dy) < 2) return;
      if (!moved) { pushUndo(); moved = true; }
      let w = baseW, h = baseH, x = baseX, y = baseY;
      if (dir.indexOf('e') >= 0) w += (dx / pageW) * 100;
      if (dir.indexOf('w') >= 0) { w -= (dx / pageW) * 100; x += dx; }
      if (dir.indexOf('s') >= 0) h += dy;
      if (dir.indexOf('n') >= 0) { h -= dy; y += dy; }
      w = clamp(w, 12, 100);
      h = clamp(h, 24, 2000);
      const newWpx = (pageW * w) / 100;
      if (dir.indexOf('w') >= 0) x = clamp(x, pageRect.left - flowLeft, pageRect.right - newWpx - flowLeft);
      if (dir.indexOf('n') >= 0) y = clamp(y, pageRect.top - flowTop, pageRect.bottom - h - flowTop);
      applyBox(w, h, x, y);
    });
    const finish = function (e) {
      if (!resizing) return;
      resizing = false;
      if (e && e.pointerId != null && handle.releasePointerCapture) {
        try { handle.releasePointerCapture(e.pointerId); } catch (err) {}
      }
      document.body.style.userSelect = prevUserSelect;
      if (moved) markDeckDirty(true);
    };
    handle.addEventListener('pointerup', finish);
    handle.addEventListener('pointercancel', finish);
    blk.appendChild(handle);
  }

  // 预览里拖动块调整位置（x/y 偏移，不是排序）
  function bindDeckPreviewMove(root, doc, opts) {
    const wrap = root.querySelector('.dck-wrap');
    if (!wrap) return;
    bindDeckBlockSelection(root);
    const clamp = function (v, min, max) { return Math.max(min, Math.min(max, v)); };
    const blocks = root.querySelectorAll('.dck-blk[data-bid]');
    blocks.forEach(function (blk) {
      if (Array.prototype.some.call(blk.children || [], function (c) { return c.classList && c.classList.contains('dck-moveh'); })) return;
      const hit = findDeckBlockIn(doc, blk.dataset.bid);
      if (!hit) return;
      const handle = document.createElement('span');
      handle.className = 'dck-moveh';
      handle.textContent = '✥';
      handle.title = '拖动调整位置；双击复位';
      handle.setAttribute('aria-label', '拖动调整位置');
      handle.addEventListener('mousedown', function (e) { e.stopPropagation(); });
      handle.addEventListener('click', function (e) { e.stopPropagation(); });
      let dragging = false;
      let moved = false;
      let startX = 0, startY = 0;
      let baseX = 0, baseY = 0;
      let minDx = 0, maxDx = 0, minDy = 0, maxDy = 0;
      let prevUserSelect = '';
      const applyPos = function (x, y) {
        const nx = Math.round(x), ny = Math.round(y);
        if (nx || ny) hit.b.pos = { x: nx, y: ny };
        else delete hit.b.pos;
        blk.style.left = nx ? nx + 'px' : '';
        blk.style.top = ny ? ny + 'px' : '';
      };
      handle.addEventListener('pointerdown', function (e) {
        if (e.button != null && e.button !== 0) return;
        const page = blk.closest ? blk.closest('.dck-page') : null;
        if (!page) return;
        e.preventDefault();
        e.stopPropagation();
        const pr = page.getBoundingClientRect();
        const br = blk.getBoundingClientRect();
        const p = hit.b.pos || {};
        const rawX = Number(p.x);
        const rawY = Number(p.y);
        baseX = Number.isFinite(rawX) ? Math.round(rawX) : 0;
        baseY = Number.isFinite(rawY) ? Math.round(rawY) : 0;
        startX = e.clientX;
        startY = e.clientY;
        minDx = pr.left - br.left;
        maxDx = pr.right - br.right;
        minDy = pr.top - br.top;
        maxDy = pr.bottom - br.bottom;
        if (minDx > maxDx) { minDx = 0; maxDx = 0; }
        if (minDy > maxDy) { minDy = 0; maxDy = 0; }
        dragging = true;
        moved = false;
        prevUserSelect = document.body.style.userSelect;
        document.body.style.userSelect = 'none';
        blk.classList.add('dck-moving');
        if (handle.setPointerCapture) {
          try { handle.setPointerCapture(e.pointerId); } catch (err) {}
        }
      });
      handle.addEventListener('pointermove', function (e) {
        if (!dragging) return;
        e.preventDefault();
        const dx = clamp(e.clientX - startX, minDx, maxDx);
        const dy = clamp(e.clientY - startY, minDy, maxDy);
        if (!moved && Math.abs(dx) < 2 && Math.abs(dy) < 2) return;
        if (!moved) { pushUndo(); moved = true; }
        applyPos(baseX + dx, baseY + dy);
      });
      const finish = function (e) {
        if (!dragging) return;
        dragging = false;
        if (e && e.pointerId != null && handle.releasePointerCapture) {
          try { handle.releasePointerCapture(e.pointerId); } catch (err) {}
        }
        blk.classList.remove('dck-moving');
        document.body.style.userSelect = prevUserSelect;
        if (moved) markDeckDirty(true);
      };
      handle.addEventListener('pointerup', finish);
      handle.addEventListener('pointercancel', finish);
      handle.addEventListener('dblclick', function (e) {
        e.preventDefault();
        e.stopPropagation();
        if (!hit.b.pos) return;
        pushUndo();
        delete hit.b.pos;
        blk.style.left = '';
        blk.style.top = '';
        markDeckDirty(true);
      });
      blk.appendChild(handle);
      ['nw', 'n', 'ne', 'w', 'e', 'sw', 's', 'se'].forEach(function (dir) {
        bindDeckResize(blk, hit, dir, clamp);
      });
    });
  }

  function syncDeckLiveEditUI() {
    const btn = $('btnDeckLiveEdit');
    if (btn) {
      btn.classList.toggle('on', deckLiveEdit);
      btn.textContent = deckLiveEdit ? '可编辑：开' : '可编辑：关';
      btn.setAttribute('aria-pressed', deckLiveEdit ? 'true' : 'false');
    }
    const hint = $('deckLiveHint');
    if (hint) hint.textContent = deckLiveEdit ? '点文字改写；点块出缩放手柄；✥ 拖位置/双击复位' : '当前只读；点右侧按钮开启编辑';
  }

  function moveDeckBlock(i, delta) {
    const arr = curBlocks();
    const to = i + delta;
    if (to < 0 || to >= arr.length) return;
    pushUndo();
    const t = arr[to];
    arr[to] = arr[i];
    arr[i] = t;
    renderDeckBlocks(); markDeckDirty();
  }

  async function uploadDeckImage(input, b) {
    const f = input.files && input.files[0];
    if (!f) return;
    if (!cur) { CS.toast('请先选择课程'); return; }
    const fd = new FormData();
    fd.append('file', f);
    try {
      const res = await fetch('/api/teacher/courses/' + cur.id + '/files', { method: 'POST', headers: CS.headers(), body: fd });
      const r = await res.json();
      if (!res.ok) throw new Error(r.error || ('HTTP ' + res.status));
      pushUndo();
      b.src = '/api/files/' + r.id + '/raw';
      renderDeckBlocks(); markDeckDirty();
      CS.toast('图片已上传');
    } catch (e) { CS.toast('上传失败：' + e.message); }
  }

  async function uploadDeckCode(input, b) {
    const f = input.files && input.files[0];
    if (!f) return;
    if (!cur) { CS.toast('请先选择课程'); return; }
    const fd = new FormData();
    fd.append('file', f);
    try {
      const res = await fetch('/api/teacher/courses/' + cur.id + '/files', { method: 'POST', headers: CS.headers(), body: fd });
      const r = await res.json();
      if (!res.ok) throw new Error(r.error || ('HTTP ' + res.status));
      pushUndo();
      b.fileId = r.id; b.name = f.name;
      renderDeckBlocks(); markDeckDirty();
      CS.toast('互动代码已上传，保存课件后内嵌运行');
    } catch (e) { CS.toast('上传失败：' + e.message); }
  }

  function buildDeckTools() {
    const box = $('deckTools');
    box.innerHTML = '';
    Object.keys(DECK_LABEL).forEach(function (type) {
      const btn = document.createElement('button');
      btn.className = 'btn small gray';
      btn.textContent = '＋ ' + DECK_LABEL[type];
      btn.onclick = function () {
        pushUndo();
        curBlocks().push(newBlock(type));
        renderDeckBlocks(); markDeckDirty();
      };
      box.appendChild(btn);
    });
  }

  // ---------------- 教师 AI / 本地 Agent 助手 ----------------
  const AI_PROVIDER_LABEL = { external: '外部 AI', agent: '本地 Agent', hybrid: '混合模式' };
  const AI_MODE_LABEL = { agent: '本地 Agent', 'agent-direct': '本地直连', external: '外部 AI', 'external-fallback': '外部 AI（本地失败回退）', mcp: 'MCP 补丁' };
  const AI_FALLBACK_SKILLS = [
    { id: 'deck.outline', name: '生成整课大纲', requires_agent: false },
    { id: 'deck.page', name: '生成当前页内容', requires_agent: false },
    { id: 'deck.questions', name: '生成课堂练习', requires_agent: false },
    { id: 'deck.review', name: '课件体检', requires_agent: false },
    { id: 'deck.polish', name: '润色当前页', requires_agent: false },
    { id: 'file.read_text', name: '读取本地资料', requires_agent: true }
  ];

  function aiLessonTitle() {
    const id = $('deckLesson').value;
    if (!id) return '';
    const l = (lessons || []).find(function (x) { return x.id === id; });
    return l ? l.title : '';
  }

  function aiDeckPayload() {
    if (!deck) return null;
    return {
      pages: (deck.pages || []).slice(0, 20).map(function (p) {
        return {
          title: p.title || '',
          blocks: (p.blocks || []).slice(0, 12).map(function (b) {
            const o = { type: b.type || 'text' };
            if (b.text != null) o.text = b.text;
            if (b.q != null) o.q = b.q;
            if (b.options != null) o.options = b.options;
            if (b.answer != null) o.answer = b.answer;
            if (b.keywords != null) o.keywords = b.keywords;
            return o;
          })
        };
      })
    };
  }

  const TAI_DIRECT_ENABLED_KEY = 'cs.tai.direct.enabled';
  const TAI_DIRECT_URL_KEY = 'cs.tai.direct.url';
  const TAI_DIRECT_MODEL_KEY = 'cs.tai.direct.model';
  const TAI_DIRECT_TOKEN_KEY = 'cs.tai.direct.token';
  let directBridgeModel = ''; // Bridge 当前实际使用的模型（检测/切换后同步）

  function directAiEnabled() {
    return !!($('taiDirect') && $('taiDirect').checked);
  }

  // 配置面板按所选连接方式只显示需要填的字段：
  // 浏览器直连 → 只留 直连地址/直连 Token（加下载/检测）；服务端模式 → 按 外部AI/本地Agent/混合 显示对应字段。
  function aiConfigDisplayMode() {
    if (directAiEnabled()) return 'direct';
    const p = $('taiProvider') ? $('taiProvider').value : 'external';
    return (p === 'agent' || p === 'hybrid') ? p : 'external';
  }

  function syncAiConfigVisibility() {
    const mode = aiConfigDisplayMode();
    const isDirect = mode === 'direct';
    const showExternal = !isDirect && (mode === 'external' || mode === 'hybrid');
    const showAgent = !isDirect && (mode === 'agent' || mode === 'hybrid');
    const setHidden = function (el, hide) { if (el) el.classList.toggle('hidden', !!hide); };
    setHidden($('taiDirectNote'), !isDirect);
    setHidden($('taiServerNote'), isDirect);
    setHidden($('taiProviderWrap'), isDirect);
    setHidden($('taiSystemPromptWrap'), isDirect);
    setHidden($('taiServerActions'), isDirect);
    document.querySelectorAll('#aiConfigPane .taif-external').forEach(function (el) { setHidden(el, !showExternal); });
    document.querySelectorAll('#aiConfigPane .taif-agent').forEach(function (el) { setHidden(el, !showAgent); });
    document.querySelectorAll('#aiConfigPane .taif-direct').forEach(function (el) { setHidden(el, !isDirect); });
  }

  function loadDirectAiSettings() {
    if (!$('taiDirect')) return;
    $('taiDirect').checked = localStorage.getItem(TAI_DIRECT_ENABLED_KEY) === '1';
    $('taiDirectUrl').value = localStorage.getItem(TAI_DIRECT_URL_KEY) || 'http://127.0.0.1:8765';
    if ($('taiDirectModel')) $('taiDirectModel').value = localStorage.getItem(TAI_DIRECT_MODEL_KEY) || '';
    $('taiDirectToken').value = sessionStorage.getItem(TAI_DIRECT_TOKEN_KEY) || '';
    syncAiConfigVisibility();
  }

  function saveDirectAiSettings() {
    if (!$('taiDirect')) return;
    localStorage.setItem(TAI_DIRECT_ENABLED_KEY, $('taiDirect').checked ? '1' : '0');
    localStorage.setItem(TAI_DIRECT_URL_KEY, $('taiDirectUrl').value.trim());
    if ($('taiDirectModel')) {
      const m = $('taiDirectModel').value.trim();
      if (m) localStorage.setItem(TAI_DIRECT_MODEL_KEY, m);
      else localStorage.removeItem(TAI_DIRECT_MODEL_KEY);
    }
    const token = $('taiDirectToken').value.trim();
    if (token) sessionStorage.setItem(TAI_DIRECT_TOKEN_KEY, token);
    else sessionStorage.removeItem(TAI_DIRECT_TOKEN_KEY);
  }

  function fillDirectModelList(models) {
    const dl = $('taiDirectModelList');
    if (!dl) return;
    const seen = {};
    dl.innerHTML = (models || []).filter(function (m) {
      m = String(m || '').trim();
      if (!m || seen[m]) return false;
      seen[m] = true;
      return true;
    }).map(function (m) { return '<option value="' + CS.esc(m) + '"></option>'; }).join('');
  }

  // 把教师选的模型写到本机 Bridge（立即生效，并保存到 exe 旁的 TeacherBridge.config.json）
  async function applyDirectModel(base, token, model, opts) {
    const m = String(model || '').trim();
    if (!m) return null;
    const res = await directRequest(base, 'POST', '/v1/ai/model', token, { model: m }, opts || { allowOpen: true });
    if (!res.ok) {
      const msg = (res.json && res.json.error) || ('HTTP ' + res.status);
      throw new Error(msg);
    }
    directBridgeModel = (res.json && res.json.model) || m;
    return directBridgeModel;
  }

  // —— 本地 AI 通道（弹窗桥）——
  // Chrome/Edge 142+ 对「公网 HTTP 页面 → 127.0.0.1」的 fetch 一律按本地网络访问权限拒绝（该权限只给 HTTPS 页面），
  // 浏览器预检响应头已不起作用。这里改为打开 http://127.0.0.1:8765/helper 顶层窗口（顶层导航不受限），
  // 用 postMessage 把请求转给它，由它同源 fetch Bridge，再把结果回传。
  let directChannel = null; // { win, origin, ready, onReady, pending, seq }

  window.addEventListener('message', function (ev) {
    const ch = directChannel;
    if (!ch || !ev || ev.origin !== ch.origin) return;
    const d = ev.data || {};
    if (d.type === 'tla-ready') {
      ch.ready = true;
      if (typeof ch.onReady === 'function') { const cb = ch.onReady; ch.onReady = null; cb(); }
      return;
    }
    if (d.type === 'tla-res' && d.id != null) {
      const p = ch.pending && ch.pending[d.id];
      if (p) { delete ch.pending[d.id]; p.resolve(d); }
    }
  });

  function directNeedsChannel() {
    const h = (location && location.hostname) || '';
    const loop = h === '127.0.0.1' || h === 'localhost';
    return location.protocol === 'http:' && !loop;
  }

  function openDirectChannel(base) {
    const origin = new URL(base).origin;
    if (directChannel && directChannel.origin === origin && directChannel.win && !directChannel.win.closed) return directChannel;
    let w = null;
    try {
      w = window.open(base + '/helper?origin=' + encodeURIComponent(location.origin), 'tla_local_helper', 'popup=yes,width=440,height=340');
    } catch (e) { w = null; }
    if (!w) throw new Error('浏览器拦截了「本地 AI 通道」弹窗，请允许本页弹出窗口后重试');
    directChannel = { win: w, origin: origin, ready: false, onReady: null, pending: {}, seq: 0 };
    return directChannel;
  }

  function directChannelRequest(base, method, path, token, body, allowOpen) {
    let ch;
    try {
      if (!allowOpen) {
        ch = directChannel;
        if (!ch || ch.origin !== new URL(base).origin || !ch.win || ch.win.closed || !ch.ready) {
          return Promise.reject(new Error('本地 AI 通道尚未连接：请先点「检测本机 Bridge」打开本地 AI 通道窗口'));
        }
      } else {
        ch = openDirectChannel(base);
      }
    } catch (e) {
      return Promise.reject(e);
    }
    const ready = ch.ready ? Promise.resolve() : new Promise(function (resolve, reject) {
      const t = setTimeout(function () {
        reject(new Error('本地 AI 通道窗口没有就绪，请确认弹出的 127.0.0.1 本地窗口能正常打开（未被拦截或关闭）'));
      }, 5000);
      const prev = ch.onReady;
      ch.onReady = function () { clearTimeout(t); if (typeof prev === 'function') prev(); resolve(); };
    });
    return ready.then(function () {
      if (!ch.win || ch.win.closed) throw new Error('本地 AI 通道窗口已关闭，请重新点「检测本机 Bridge」打开');
      return new Promise(function (resolve, reject) {
        const id = ++ch.seq;
        const timer = setTimeout(function () { delete ch.pending[id]; reject(new Error('本地 AI 通道响应超时')); }, 180000);
        ch.pending[id] = { resolve: function (d) { clearTimeout(timer); resolve(d); } };
        ch.win.postMessage({ type: 'tla-req', id: id, method: method, path: path, token: token || '', body: body == null ? null : body }, ch.origin);
      });
    }).then(function (d) {
      if (!d || d.status === 0) throw new Error((d && d.error) || '本地 AI 通道请求失败');
      return { status: d.status, ok: d.status >= 200 && d.status < 300, json: d.json == null ? null : d.json };
    });
  }

  async function directRequest(base, method, path, token, body, opts) {
    const allowOpen = !(opts && opts.allowOpen === false);
    if (directNeedsChannel()) return directChannelRequest(base, method, path, token, body, allowOpen);
    try {
      const headers = {};
      if (token) headers['Authorization'] = 'Bearer ' + token;
      if (body != null) headers['Content-Type'] = 'application/json';
      const res = await fetch(base + path, { method: method, headers: headers, body: body == null ? undefined : JSON.stringify(body) });
      const text = await res.text();
      let json = null;
      try { json = text ? JSON.parse(text) : null; } catch (e) { json = null; }
      return { status: res.status, ok: res.ok, json: json };
    } catch (e) {
      if (e && e.name === 'AbortError') throw e;
      // 直连被拦（如 HTTPS 页面未允许本地网络访问）时回退弹窗通道
      try { return await directChannelRequest(base, method, path, token, body, allowOpen); }
      catch (e2) { if (e2 && /弹窗|拦截/.test(String(e2.message))) throw e; throw e2; }
    }
  }

  async function loadDirectAiManifest() {
    directAiSkills = null;
    if (!directAiEnabled()) { fillAiSkills(); return; }
    try {
      const cfg = directBridgeConfig();
      const res = await directRequest(cfg.url, 'GET', '/v1/manifest', cfg.token, null, { allowOpen: false });
      if (!res.ok) return;
      const data = res.json;
      if (data && Array.isArray(data.skills) && data.skills.length) {
        directAiSkills = data.skills;
        fillAiSkills();
      }
    } catch (e) {
      // 连不上时保留服务端清单/内置清单，具体错误在生成时提示。
    }
  }

  // “检测本机 Bridge”：只访问 127.0.0.1/localhost，不通则提示双击运行 TeacherBridge.exe。
  async function probeLocalBridge() {
    const st = $('taiProbeState');
    const btn = $('btnTaiProbe');
    if (!st) return;
    const raw = (($('taiDirectUrl') && $('taiDirectUrl').value) || 'http://127.0.0.1:8765').trim();
    let url;
    try { url = new URL(raw); } catch (e) { st.textContent = '直连地址格式不正确'; return; }
    if (url.protocol !== 'http:' && url.protocol !== 'https:') { st.textContent = '直连地址只支持 http/https'; return; }
    if (url.hostname !== '127.0.0.1' && url.hostname !== 'localhost') {
      st.textContent = '直连地址只能是 127.0.0.1 或 localhost';
      return;
    }
    const base = url.href.replace(/\/+$/, '');
    if ($('linkTaiHealth')) $('linkTaiHealth').href = base + '/health';
    const token = (($('taiDirectToken') && $('taiDirectToken').value) || '').trim();
    if (btn) btn.disabled = true;
    st.textContent = '检测中…';
    try {
      const withTimeout = function (p, ms) {
        return new Promise(function (resolve, reject) {
          const t = setTimeout(function () { const er = new Error('timeout'); er.name = 'AbortError'; reject(er); }, ms);
          p.then(function (v) { clearTimeout(t); resolve(v); }, function (er) { clearTimeout(t); reject(er); });
        });
      };
      const hr = await withTimeout(directRequest(base, 'GET', '/health', '', null, { allowOpen: true }), 12000);
      if (!hr.ok) throw new Error('HTTP ' + hr.status);
      const info = hr.json;
      if (!info || !info.ok) throw new Error('返回异常');
      const name = info.name || '本地 Bridge';
      if (!token) {
        st.textContent = '在线 · ' + name + ' · ' + (info.skills || 0) + ' 个技能（请填 Token）';
        return;
      }
      const mr = await withTimeout(directRequest(base, 'GET', '/v1/manifest', token, null, { allowOpen: true }), 12000);
      if (mr.status === 401) { st.textContent = 'Bridge 在线，但 Token 不正确'; return; }
      if (!mr.ok) { st.textContent = 'Bridge 在线，技能清单读取失败（HTTP ' + mr.status + '）'; return; }
      const m = mr.json || {};
      const count = (m.skills && m.skills.length) || info.skills || 0;
      let modelNote = '';
      try {
        const ar = await withTimeout(directRequest(base, 'GET', '/v1/ai/models', token, null, { allowOpen: true }), 12000);
        if (ar.ok && ar.json) {
          directBridgeModel = ar.json.model || directBridgeModel || '';
          fillDirectModelList(ar.json.models || []);
          const desired = (($('taiDirectModel') && $('taiDirectModel').value) || '').trim();
          if (desired && desired !== directBridgeModel) {
            await applyDirectModel(base, token, desired, { allowOpen: true });
            modelNote = ' · 已切换到模型 ' + desired;
          } else if (!desired && directBridgeModel) {
            if ($('taiDirectModel')) $('taiDirectModel').value = directBridgeModel;
            localStorage.setItem(TAI_DIRECT_MODEL_KEY, directBridgeModel);
          }
        }
      } catch (me) {
        modelNote = ' · 模型列表读取失败（' + ((me && me.message) || me) + '）';
      }
      st.textContent = '在线 · ' + name + ' · ' + count + ' 个技能 · Token 正确 · 模型=' + (directBridgeModel || '自动') + modelNote + (directNeedsChannel() ? '（本地 AI 通道窗口请保持打开，可最小化）' : '');
      loadDirectAiManifest();
    } catch (e) {
      const aborted = !!(e && e.name === 'AbortError');
      const reason = aborted ? '12 秒内没有响应（超时）' : ((e && e.message) || e);
      const here = (location && location.origin) || '';
      const localOk = here === 'http://203.0.113.10:9005' || /^http:\/\/(127\.0\.0\.1|localhost)(:\d+)?$/.test(here);
      const originHint = (!localOk && here) ? '；当前页面地址 ' + here + ' 不在默认允许来源里，请改用 http://203.0.113.10:9005 打开教师端' : '';
      st.textContent = '未检测到本机 Bridge（' + reason + originHint + '）。请确认 TeacherBridge.exe 已更新为最新版且黑窗口还开着；点检测时会弹出「本地 AI 通道」小窗口，请允许弹窗并保持它打开；也可点「/health 自检」确认 Bridge 本身能打开。';
    } finally {
      if (btn) btn.disabled = false;
    }
  }

  function directBridgeConfig() {
    const raw = ($('taiDirectUrl').value || '').trim() || 'http://127.0.0.1:8765';
    let url;
    try { url = new URL(raw); } catch (e) { throw new Error('直连地址格式不正确'); }
    if (url.protocol !== 'http:' && url.protocol !== 'https:') throw new Error('直连地址只支持 http/https');
    if (url.hostname !== '127.0.0.1' && url.hostname !== 'localhost') {
      throw new Error('直连地址只能是 127.0.0.1 或 localhost，不能把令牌发到其他机器');
    }
    const token = $('taiDirectToken').value.trim();
    if (!token) throw new Error('请填写本地 Bridge 的 Token');
    if ((url.port || (url.protocol === 'http:' ? '80' : '443')) === '23456') {
      throw new Error('23456 是 CC-Router 的 API，不是本地 Bridge。请关闭“浏览器直连”，在外部接口中填写 http://127.0.0.1:23456/v1 和模型名。');
    }
    return { url: url.href.replace(/\/+$/, ''), token: token };
  }

  async function runDirectTeacherAi(skill, history) {
    const cfg = directBridgeConfig();
    const pickModel = (($('taiDirectModel') && $('taiDirectModel').value) || '').trim();
    if (pickModel && pickModel !== directBridgeModel) {
      try {
        await applyDirectModel(cfg.url, cfg.token, pickModel, { allowOpen: true });
      } catch (e) {
        throw new Error('切换模型失败：' + ((e && e.message) || e));
      }
    }
    let res;
    try {
      res = await directRequest(cfg.url, 'POST', '/v1/skills/' + encodeURIComponent(skill) + '/run', cfg.token, {
        course_id: cur ? cur.id : '',
        lesson_id: $('deckLesson').value || '',
        brief: $('taiPrompt').value.trim(),
        history: (history || []).slice(-8),
        course_title: cur ? (cur.title || '') : '',
        lesson_title: aiLessonTitle(),
        page_title: curPage() ? (curPage().title || '') : '',
        path: $('aiPath').value.trim(),
        deck: aiDeckPayload()
      }, { allowOpen: true });
    } catch (e) {
      throw new Error('连不上本地 Bridge：' + ((e && e.message) || e) + '（请确认 TeacherBridge.exe 已启动，并保持弹出的「本地 AI 通道」窗口打开）');
    }
    const data = res.json;
    if (!data || typeof data !== 'object') throw new Error('本地 Bridge 返回了非 JSON 内容');
    if (!res.ok || data.ok === false) {
      throw new Error(data.error || ('本地 Bridge HTTP ' + res.status));
    }
    return {
      mode: 'agent-direct',
      skill: skill,
      text: data.text || '',
      patch: data.patch || null,
      model: directBridgeModel || pickModel || '本地 Bridge'
    };
  }

  function aiConfigPayload() {
    return {
      enabled: !!$('taiEnabled').checked,
      provider: $('taiProvider').value,
      base_url: $('taiBaseUrl').value.trim(),
      api_key: $('taiKey').value,
      model: $('taiModel').value.trim(),
      system_prompt: $('taiSystemPrompt').value,
      agent_url: $('taiAgentUrl').value.trim(),
      agent_token: $('taiAgentToken').value,
      agent_name: $('taiAgentName').value.trim()
    };
  }

  function paintTeacherAiBadge() {
    const badge = $('deckAiBadge');
    if (!badge) return;
    if (directAiEnabled()) {
      const hasToken = !!($('taiDirectToken') && $('taiDirectToken').value.trim());
      badge.textContent = hasToken ? '本地直连' : '直连待配置';
      badge.className = hasToken ? 'ai-badge on' : 'ai-badge off';
      const who = $('deckAiWho');
      if (who) {
        const dm = (($('taiDirectModel') && $('taiDirectModel').value) || '').trim();
        who.textContent = hasToken ? ('浏览器 → 127.0.0.1 Bridge' + (dm ? ' · ' + dm : '')) : '填写直连 Token';
      }
      return;
    }
    const st = teacherAiOverview && teacherAiOverview.status;
    if (!st) {
      badge.textContent = '未加载';
      badge.className = 'ai-badge';
      $('deckAiWho').textContent = '';
      return;
    }
    if (!st.configured) {
      badge.textContent = '未配置';
      badge.className = 'ai-badge';
    } else if (!st.enabled) {
      badge.textContent = '已停用';
      badge.className = 'ai-badge warn';
    } else if (teacherAiOverview.agent_error && (st.provider === 'agent' || st.provider === 'hybrid')) {
      badge.textContent = 'Agent 离线';
      badge.className = 'ai-badge warn';
    } else if (st.ready) {
      badge.textContent = '已就绪';
      badge.className = 'ai-badge on';
    } else {
      badge.textContent = '待补全';
      badge.className = 'ai-badge warn';
    }
    const who = AI_PROVIDER_LABEL[st.provider] || st.provider;
    const detail = st.provider === 'agent' || st.provider === 'hybrid'
      ? (st.agent_name || '本地 Agent')
      : (st.model || '未填模型');
    $('deckAiWho').textContent = who + ' · ' + detail;
  }

  function fillAiSkills() {
    const sel = $('aiSkill');
    if (!sel) return;
    const skills = (directAiEnabled() && directAiSkills) ||
      (teacherAiOverview && teacherAiOverview.skills) || AI_FALLBACK_SKILLS;
    const prev = sel.value;
    sel.innerHTML = skills.map(function (s) {
      return '<option value="' + CS.esc(s.id) + '">' + CS.esc(s.name || s.id) +
        (s.requires_agent ? '（本地）' : '') + '</option>';
    }).join('');
    if (prev && skills.some(function (s) { return s.id === prev; })) sel.value = prev;
    else if (skills.some(function (s) { return s.id === 'deck.page'; })) sel.value = 'deck.page';
    syncAiPathField();
  }

  function syncAiPathField() {
    const isFile = $('aiSkill').value === 'file.read_text';
    $('aiPathWrap').classList.toggle('hidden', !isFile);
    if (!isFile) $('aiPath').value = '';
  }

  function renderTeacherAiConfig(cfg) {
    cfg = cfg || {};
    $('taiEnabled').checked = !!cfg.enabled;
    $('taiProvider').value = cfg.provider || 'external';
    $('taiBaseUrl').value = cfg.base_url || '';
    $('taiModel').value = cfg.model || '';
    $('taiSystemPrompt').value = cfg.system_prompt || '';
    $('taiAgentUrl').value = cfg.agent_url || '';
    $('taiAgentName').value = cfg.agent_name || '';
    $('taiKey').value = '';
    $('taiAgentToken').value = '';
    $('taiKey').placeholder = cfg.has_key ? '已保存：' + (cfg.api_key_masked || '••••') + '（留空不改）' : '未设置（仅外部 AI 需要）';
    $('taiAgentToken').placeholder = cfg.has_agent_token ? '已保存：' + (cfg.agent_token_masked || '••••') + '（留空不改）' : 'Bridge 窗口里的 Token';
    const err = teacherAiOverview && teacherAiOverview.agent_error;
    $('taiConfigState').textContent = err ? '本地 Agent：' + err : '';
    loadDirectAiSettings();
    paintTeacherAiBadge();
  }

  async function loadTeacherAiOverview(showToast) {
    try {
      const d = await CS.api('/api/teacher/ai/overview');
      teacherAiOverview = d;
      renderTeacherAiConfig(d.config);
      fillAiSkills();
      paintTeacherAiBadge();
      return d;
    } catch (e) {
      teacherAiOverview = null;
      fillAiSkills();
      paintTeacherAiBadge();
      if (showToast) CS.toast('AI 配置加载失败：' + e.message);
      return null;
    }
  }

  function showAiTab(name) {
    const tab = (name === 'mcp' || name === 'drafts' || name === 'config') ? name : 'run';
    $('aiTabRun').classList.toggle('on', tab === 'run');
    $('aiTabMcp').classList.toggle('on', tab === 'mcp');
    if ($('aiTabDrafts')) $('aiTabDrafts').classList.toggle('on', tab === 'drafts');
    $('aiTabConfig').classList.toggle('on', tab === 'config');
    $('aiRunPane').classList.toggle('hidden', tab !== 'run');
    $('aiMcpPane').classList.toggle('hidden', tab !== 'mcp');
    if ($('aiDraftsPane')) $('aiDraftsPane').classList.toggle('hidden', tab !== 'drafts');
    $('aiConfigPane').classList.toggle('hidden', tab !== 'config');
    if (tab === 'drafts') renderAiDraftList();
  }

  async function openDeckAi(force) {
    const panel = $('deckAiPanel');
    const willOpen = typeof force === 'boolean' ? force : panel.classList.contains('hidden');
    panel.classList.toggle('hidden', !willOpen);
    if (!willOpen) return;
    const direct = directAiEnabled();
    if (!teacherAiOverview) await loadTeacherAiOverview(!direct);
    if (direct && !teacherAiOverview) fillAiSkills();
    if (direct) loadDirectAiManifest();
    const directReady = direct && !!$('taiDirectToken').value.trim();
    const serverReady = !!(teacherAiOverview && teacherAiOverview.status && teacherAiOverview.status.ready);
    const ready = direct ? directReady : serverReady;
    showAiTab(ready ? 'run' : 'config');
    if (ready) setTimeout(function () { $('taiPrompt').focus(); }, 30);
    panel.scrollIntoView({ behavior: 'smooth', block: 'nearest' });
  }

  function aiBlockToDeck(raw) {
    if (!raw || typeof raw !== 'object') return null;
    const txt = function (v) { return String(v == null ? '' : v).trim(); };
    let type = txt(raw.type) || 'text';
    if (!DECK_LABEL[type]) type = 'text';
    const q = txt(raw.q);
    if ((type === 'single' || type === 'multi') && (!Array.isArray(raw.options) || raw.options.length < 2)) {
      if (!q) return null;
      const fb = newBlock('text');
      fb.text = q;
      return fb;
    }
    const b = newBlock(type);
    if (type === 'title' || type === 'text' || type === 'note') {
      b.text = txt(raw.text);
      if (!b.text) return null;
    } else if (type === 'fill') {
      if (!q) return null;
      b.q = q;
      b.answer = txt(raw.answer);
    } else if (type === 'qa') {
      if (!q) return null;
      b.q = q;
      b.answer = txt(raw.answer);
      b.keywords = Array.isArray(raw.keywords)
        ? raw.keywords.map(txt).filter(Boolean).slice(0, 10) : [];
    } else if (type === 'single' || type === 'multi') {
      if (!q) return null;
      b.q = q;
      b.options = raw.options.map(txt).filter(Boolean).slice(0, 8);
      if (type === 'single') {
        const n = Number(raw.answer);
        b.answer = Number.isInteger(n) && n >= 0 && n < b.options.length ? n : null;
      } else {
        b.answer = Array.isArray(raw.answer)
          ? [...new Set(raw.answer.map(Number).filter(function (n) { return Number.isInteger(n) && n >= 0 && n < b.options.length; }))]
          : [];
      }
    }
    return b;
  }

  function aiBlocksFromPatch(patch) {
    return ((patch && patch.blocks) || []).map(aiBlockToDeck).filter(Boolean);
  }

  function aiChatAdd(role, text) {
    const box = $('aiChatMessages');
    if (!box) return;
    const item = document.createElement('div');
    item.className = 'ai-chat-item ' + (role === 'user' ? 'user' : 'assistant');
    const who = document.createElement('b');
    who.textContent = role === 'user' ? '你' : 'AI 课件助手';
    const body = document.createElement('div');
    body.className = 'ai-chat-text';
    body.textContent = text || '';
    item.appendChild(who);
    item.appendChild(body);
    box.appendChild(item);
    box.scrollTop = box.scrollHeight;
  }

  function renderAiChat() {
    const box = $('aiChatMessages');
    if (!box) return;
    box.innerHTML = '';
    if (!aiChatHistory.length) {
      const empty = document.createElement('div');
      empty.className = 'ai-chat-empty';
      empty.textContent = '告诉我课程主题、年级和页数，AI 会先给出课件；之后可以继续说“第二页加练习”“把语言改简单”等。';
      box.appendChild(empty);
      return;
    }
    aiChatHistory.forEach(function (m) { aiChatAdd(m.role, m.content); });
  }

  function renderTeacherAiResult(d) {
    teacherAiResult = d;
    aiChatAdd('assistant', (d.patch && d.patch.summary) || d.text || '已生成课件补丁。');
    const patch = d.patch || {};
    const summary = patch.summary || (d.mode === 'agent' ? '本地 Agent 已返回内容。' : 'AI 已返回内容。');
    let summaryText = (AI_MODE_LABEL[d.mode] || d.mode || 'AI') +
      (d.model ? ' · ' + d.model : '') + '：' + summary;
    const issues = (patch.issues || []).map(function (x) { return '<li>' + CS.esc(x) + '</li>'; }).join('');
    $('aiIssues').innerHTML = issues ? '<ul>' + issues + '</ul>' : '';
    $('aiText').textContent = d.text || '';
    $('aiResult').classList.remove('hidden');
    const pages = (patch.pages || []).length;
    const blocks = aiBlocksFromPatch(patch).length;
    $('btnAiAppendPage').disabled = pages === 0;
    $('btnAiInsertBlocks').disabled = blocks === 0;
    $('btnAiReplacePage').disabled = blocks === 0;
    $('btnAiCopy').disabled = !d.text;
    if (!pages && !blocks && !issues) {
      summaryText += '（没有结构化补丁，可先复制文本，或换一个技能再试）';
    }
    CS.streamText($('aiSummary'), summaryText, { max: 700 });
  }

  function parseMcpPatch() {
    let raw = ($('mcpPatchText').value || '').trim();
    if (!raw) {
      $('mcpState').textContent = '请先粘贴 MCP 返回的 JSON';
      CS.toast('请先粘贴 MCP 返回的 JSON');
      return;
    }
    raw = raw.replace(/^```(?:json)?\s*/i, '').replace(/\s*```$/, '').trim();
    let data;
    try {
      data = JSON.parse(raw);
    } catch (e) {
      $('mcpState').textContent = 'JSON 解析失败';
      CS.toast('补丁不是合法 JSON：' + e.message);
      return;
    }
    let patch = data && data.patch ? data.patch : data;
    if (typeof patch === 'string') {
      try { patch = JSON.parse(patch); } catch (e) { patch = null; }
    }
    if (!patch || typeof patch !== 'object' || Array.isArray(patch)) {
      $('mcpState').textContent = '没有找到 patch 对象';
      CS.toast('补丁里没有 patch 对象');
      return;
    }
    const version = data && (data.version === 'teacher' || data.version === 'student') ? data.version : '';
    const target = data && data.target ? String(data.target) : '';
    const baseRev = data && data.base_rev ? String(data.base_rev) : '';
    teacherAiResult = {
      mode: 'mcp',
      skill: 'mcp.patch',
      text: '',
      patch: patch,
      model: 'MCP',
      mcp_version: version,
      mcp_target: target,
      mcp_base_rev: baseRev
    };
    renderTeacherAiResult(teacherAiResult);
    const title = (patch.summary || 'MCP 补丁').slice(0, 700);
    const meta = (version === 'teacher' ? '教师版' : version === 'student' ? '学生版' : '未标版本') +
      (target ? ' · ' + target : '') + (baseRev ? ' · rev ' + baseRev : '');
    $('mcpState').textContent = '已解析：' + meta + ' · ' + title;
    showAiTab('run');
    CS.toast('补丁已解析，可用「追加为页 / 插入当前页 / 替换当前页」应用');
  }

  function mcpVersionMismatch() {
    if (!teacherAiResult || !teacherAiResult.mcp_version) return false;
    if (teacherAiResult.mcp_version === deckMode) return false;
    const wanted = teacherAiResult.mcp_version === 'teacher' ? '教师版' : '学生版';
    const current = deckMode === 'teacher' ? '教师版' : '学生版';
    CS.toast('这个 MCP 补丁是针对' + wanted + '的，请先切换到' + wanted + '（当前是' + current + '）');
    return true;
  }

  // 课件切换后旧请求即使返回，也不能写进新课件或新对话。
  function teacherAiContextMatches(context) {
    return !!context && (aiChatContext === context || aiChatContext === null) && deck === context.deck &&
      deckEditingId === context.editingId && !!deck && cur && cur.id === context.courseId;
  }

  function resetTeacherAiChat() {
    aiChatRequestSeq++;
    aiChatHistory = [];
    aiChatContext = null;
    teacherAiResult = null;
    aiChatBusy = false;
    $('btnAiRun').disabled = false;
    $('btnAiAppendPage').disabled = true;
    $('btnAiInsertBlocks').disabled = true;
    $('btnAiReplacePage').disabled = true;
    renderAiChat();
  }

  async function runTeacherAi() {
    if (aiChatBusy) return;
    if (!deck) { CS.toast('请先打开课件'); return; }
    const direct = directAiEnabled();
    let st = null;
    if (!direct) {
      if (!teacherAiOverview) await loadTeacherAiOverview(false);
      if (!deck) { CS.toast('请先打开课件'); return; }
      st = teacherAiOverview && teacherAiOverview.status;
      if (!st || !st.ready) {
        showAiTab('config');
        CS.toast('请先在「配置」里启用并填好外部 AI 或本地 Agent');
        return;
      }
    }
    let skill = $('aiSkill').value || 'deck.outline';
    // 已有对话后自动转为局部修改，避免第二轮仍要求 AI 重做整份课件。
    if (aiChatHistory.length && skill === 'deck.outline') skill = 'deck.page';
    if (skill === 'file.read_text') {
      if (!direct && st.provider !== 'agent') {
        showAiTab('config');
        CS.toast('「读取本地资料」只适用于本地 Agent 模式，请把工作模式改为「本地 Agent」');
        return;
      }
      if (!$('aiPath').value.trim()) {
        CS.toast('请填写本地资料路径（相对于 workspace）');
        return;
      }
    }
    const prompt = $('taiPrompt').value.trim();
    if (!prompt) { CS.toast('先输入想制作的课件或修改要求'); $('taiPrompt').focus(); return; }
    const context = {
      seq: ++aiChatRequestSeq,
      deck: deck,
      editingId: deckEditingId,
      courseId: cur ? cur.id : '',
      lessonId: $('deckLesson').value || '',
      pageIndex: deckPage
    };
    const payload = {
      course_id: context.courseId,
      lesson_id: context.lessonId,
      skill: skill,
      prompt: prompt,
      history: aiChatHistory.slice(-20),
      course_title: cur ? (cur.title || '') : '',
      lesson_title: aiLessonTitle(),
      page_title: curPage() ? (curPage().title || '') : '',
      path: $('aiPath').value.trim(),
      deck: aiDeckPayload()
    };
    // 配置加载期间可能已切换课件或并发发送，提交前再次确认。
    if (aiChatBusy || !teacherAiContextMatches(context)) {
      CS.toast('课件已切换，请重新发送');
      return;
    }
    const btn = $('btnAiRun');
    aiChatBusy = true;
    aiChatContext = context;
    btn.disabled = true;
    aiChatHistory.push({ role: 'user', content: prompt });
    renderAiChat();
    $('aiState').textContent = '生成中…' + (skill === 'deck.outline' ? '整课大纲可能需要更久' : '');
    $('btnAiAppendPage').disabled = true;
    $('btnAiInsertBlocks').disabled = true;
    $('btnAiReplacePage').disabled = true;
    $('aiResult').classList.add('hidden');
    teacherAiResult = null;
    try {
      const d = direct ? await runDirectTeacherAi(skill, payload.history) : await CS.post('/api/teacher/ai/assist', payload);
      if (!teacherAiContextMatches(context)) {
        CS.toast('课件已切换，本次 AI 结果未应用；请在新课件中重新发送');
        return;
      }
      renderTeacherAiResult(d);
      aiChatHistory.push({ role: 'assistant', content: (d.patch && d.patch.summary) || d.text || '已生成课件补丁。' });
      $('taiPrompt').value = '';
      $('aiState').textContent = '完成 · 可追加为页或插入当前页，也可以继续提修改要求';
    } catch (e) {
      if (teacherAiContextMatches(context)) {
        aiChatHistory.pop();
        renderAiChat();
        $('aiState').textContent = '失败：' + e.message;
        CS.toast('AI 生成失败：' + e.message);
      } else {
        CS.toast('课件已切换，本次 AI 失败结果未写入新课件');
      }
    } finally {
      // 旧请求不能解除新请求的忙碌状态或按钮保护。
      if (aiChatContext === context) {
        aiChatContext = null;
        aiChatBusy = false;
        btn.disabled = false;
      }
    }
  }

  function appendAiPages() {
    if (aiChatBusy || !deck) return;
    if (mcpVersionMismatch()) return;
    const patch = teacherAiResult && teacherAiResult.patch;
    if (!patch || !Array.isArray(patch.pages) || !patch.pages.length) {
      CS.toast('这次结果没有整页内容');
      return;
    }
    const pages = [];
    patch.pages.forEach(function (p) {
      const blocks = (p.blocks || []).map(aiBlockToDeck).filter(Boolean);
      if (!blocks.length) return;
      pages.push({ id: uid(), title: String(p.title || ('AI 生成页 ' + (pages.length + 1))).slice(0, 40), blocks: blocks });
    });
    if (!pages.length) { CS.toast('结果里的页没有可用区块'); return; }
    pushUndo();
    deck.pages = (deck.pages || []).concat(pages);
    deckPage = deck.pages.length - 1;
    renderDeckPages(); renderDeckBlocks(); markDeckDirty();
    CS.toast('已追加 ' + pages.length + ' 页，记得保存课件');
  }

  function insertAiBlocks(replace) {
    if (aiChatBusy || !deck) return;
    if (mcpVersionMismatch()) return;
    const patch = teacherAiResult && teacherAiResult.patch;
    const blocks = aiBlocksFromPatch(patch);
    if (!blocks.length) { CS.toast('这次结果没有可插入的区块'); return; }
    const page = curPage();
    if (!page) { CS.toast('请先选择一页'); return; }
    const targetDeck = deck;
    const targetPage = page;
    const act = function () {
      // 确认框打开时可能切页、换课件或再次应用补丁，必须重新核对目标。
      if (deck !== targetDeck || curPage() !== targetPage || teacherAiResult !== result) {
        CS.toast('当前页面已变化，请重新选择要应用的 AI 结果');
        return;
      }
      pushUndo();
      if (replace) targetPage.blocks = blocks;
      else targetPage.blocks = (targetPage.blocks || []).concat(blocks);
      renderDeckBlocks(); markDeckDirty();
      CS.toast(replace ? '已替换当前页，记得保存课件' : '已插入当前页，记得保存课件');
    };
    const result = teacherAiResult;
    if (replace) {
      CS.confirm({
        title: '替换当前页？',
        body: '会用 AI 返回的 ' + blocks.length + ' 个区块替换「' + (page.title || '当前页') + '」的全部内容，原内容可撤销。',
        okText: '替换', danger: true
      }).then(function (ok) { if (ok) act(); });
    } else {
      act();
    }
  }

  async function copyAiText() {
    const text = (teacherAiResult && teacherAiResult.text) || $('aiText').textContent;
    if (!text) return;
    try {
      await navigator.clipboard.writeText(text);
      CS.toast('已复制');
    } catch (e) {
      const ta = document.createElement('textarea');
      ta.value = text;
      ta.style.position = 'fixed';
      ta.style.opacity = '0';
      document.body.appendChild(ta);
      ta.select();
      let ok = false;
      try { ok = document.execCommand('copy'); } catch (err) { ok = false; }
      ta.remove();
      CS.toast(ok ? '已复制' : '复制失败，请手动选中文本');
    }
  }

  async function saveTeacherAiConfig(testOnly) {
    const state = $('taiConfigState');
    const btn = testOnly ? $('btnTaiTest') : $('btnTaiSave');
    btn.disabled = true;
    state.textContent = testOnly ? '测试中…' : '保存中…';
    try {
      const payload = aiConfigPayload();
      if (testOnly) {
        const r = await CS.post('/api/teacher/ai/config/test', payload);
        state.textContent = '测试通过' +
          (r.external_ok ? ' · 外部 AI 正常' : '') +
          (r.agent_ok ? ' · ' + (r.agent_name || '本地 Agent') + ' 正常' : '');
        CS.toast('连接测试通过');
      } else {
        await CS.api('/api/teacher/ai/config', {
          method: 'PUT',
          headers: { 'Content-Type': 'application/json' },
          body: JSON.stringify(payload)
        });
        await loadTeacherAiOverview(false);
        showAiTab('run');
        state.textContent = '已保存';
        CS.toast('AI 配置已保存');
      }
    } catch (e) {
      state.textContent = '失败：' + e.message;
      CS.toast((testOnly ? '测试失败：' : '保存失败：') + e.message);
    } finally {
      btn.disabled = false;
    }
  }

  if ($('btnDeckAi')) $('btnDeckAi').onclick = function () { openDeckAi(); };
  if ($('btnDeckAiClose')) $('btnDeckAiClose').onclick = function () { openDeckAi(false); };
  if ($('aiTabRun')) $('aiTabRun').onclick = function () { showAiTab('run'); };
  if ($('aiTabMcp')) $('aiTabMcp').onclick = function () { showAiTab('mcp'); };
  if ($('aiTabDrafts')) $('aiTabDrafts').onclick = function () { renderAiDraftList(); showAiTab('drafts'); };
  if ($('aiTabConfig')) $('aiTabConfig').onclick = function () { showAiTab('config'); };
  if ($('btnAiDraftsRefresh')) $('btnAiDraftsRefresh').onclick = async function () {
    if (!cur) { CS.toast('请先选课程'); return; }
    await loadTeaching();
    CS.toast('AI 草稿列表已刷新');
  };

  /// 把当前教师登录态（短期 JWT，不是密码）同步给本机 TeacherBridge，供本地豆包连接器调用平台接口。
  async function syncConnectorSession() {
    const st = $('taiConnectorState');
    if (!CS.token()) { CS.toast('当前未登录教师账号'); return; }
    let cfg;
    try { cfg = directBridgeConfig(); } catch (e) {
      if (st) st.textContent = '请先完成上面的本地 Bridge 配置：' + ((e && e.message) || e);
      CS.toast('请先完成本地 Bridge 配置');
      return;
    }
    const btn = $('btnTaiConnectorSync');
    if (btn) btn.disabled = true;
    if (st) st.textContent = '正在同步到本机连接器…';
    try {
      const res = await directRequest(cfg.url, 'POST', '/v1/connector/session', cfg.token, {
        base_url: location.origin,
        token: CS.token()
      }, { allowOpen: true });
      if (!res.ok || !res.json || res.json.ok === false) {
        throw new Error((res.json && res.json.error) || ('HTTP ' + res.status));
      }
      const info = res.json || {};
      if (st) st.textContent = '已同步到本机连接器（' + (info.base_url || location.origin) + '）';
      CS.toast('登录态已同步给本机连接器，现在可以在豆包里让连接器制作课件草稿');
    } catch (e) {
      const msg = (e && e.message) || String(e);
      if (st) st.textContent = '同步失败：' + msg;
      CS.toast('同步失败：' + msg);
    } finally {
      if (btn) btn.disabled = false;
    }
  }
  if ($('btnTaiConnectorSync')) $('btnTaiConnectorSync').onclick = syncConnectorSession;
  if ($('btnMcpParse')) $('btnMcpParse').onclick = parseMcpPatch;
  if ($('btnMcpClear')) $('btnMcpClear').onclick = function () {
    $('mcpPatchText').value = '';
    $('mcpState').textContent = '';
    $('mcpPatchText').focus();
  };
  if ($('aiSkill')) $('aiSkill').onchange = syncAiPathField;
  if ($('btnAiRun')) $('btnAiRun').onclick = runTeacherAi;
  if ($('btnAiAppendPage')) $('btnAiAppendPage').onclick = appendAiPages;
  if ($('btnAiInsertBlocks')) $('btnAiInsertBlocks').onclick = function () { insertAiBlocks(false); };
  if ($('btnAiReplacePage')) $('btnAiReplacePage').onclick = function () { insertAiBlocks(true); };
  if ($('btnAiCopy')) $('btnAiCopy').onclick = copyAiText;
  if ($('btnTaiSave')) $('btnTaiSave').onclick = function () { saveTeacherAiConfig(false); };
  if ($('btnTaiTest')) $('btnTaiTest').onclick = function () { saveTeacherAiConfig(true); };
  if ($('btnTaiProbe')) $('btnTaiProbe').onclick = probeLocalBridge;
  if ($('taiPrompt')) $('taiPrompt').addEventListener('keydown', function (e) {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey) && !$('btnAiRun').disabled) {
      e.preventDefault();
      runTeacherAi();
    }
  });
  ['taiDirect', 'taiDirectUrl', 'taiDirectToken'].forEach(function (id) {
    if ($(id)) $(id).addEventListener('change', function () {
      saveDirectAiSettings();
      paintTeacherAiBadge();
      syncAiConfigVisibility();
      if (directAiEnabled()) loadDirectAiManifest();
      else { directAiSkills = null; fillAiSkills(); }
    });
  });
  if ($('taiDirectModel')) $('taiDirectModel').addEventListener('change', async function () {
    saveDirectAiSettings();
    paintTeacherAiBadge();
    if (!directAiEnabled()) return;
    const st = $('taiProbeState');
    const model = this.value.trim();
    let cfg;
    try { cfg = directBridgeConfig(); } catch (e) {
      if (st) st.textContent = '切换模型失败：' + ((e && e.message) || e);
      return;
    }
    try {
      await applyDirectModel(cfg.url, cfg.token, model, { allowOpen: true });
      if (st) st.textContent = '模型已切换：' + model + '（立即生效，已保存到本机 Bridge 配置）';
      CS.toast(model ? ('模型已切换为 ' + model) : '已保存');
    } catch (e) {
      if (st) st.textContent = '切换模型失败：' + ((e && e.message) || e);
      CS.toast('切换模型失败：' + ((e && e.message) || e));
    }
  });
  if ($('btnTaiDirectTokenEye')) $('btnTaiDirectTokenEye').onclick = function () {
    const inp = $('taiDirectToken');
    if (!inp) return;
    const show = inp.type === 'password';
    inp.type = show ? 'text' : 'password';
    this.classList.toggle('on', show);
    this.setAttribute('aria-pressed', show ? 'true' : 'false');
    this.setAttribute('aria-label', show ? '隐藏 Token' : '显示 Token');
    this.title = show ? '隐藏 Token' : '显示 Token';
  };
  if ($('taiProvider')) $('taiProvider').addEventListener('change', syncAiConfigVisibility);
  loadDirectAiSettings();
  paintTeacherAiBadge();


  function syncDeckThemeInputs() {
    const th = deck.theme || {};
    $('deckFont').value = th.font || $('deckFont').options[0].value;
    $('deckSize').value = th.size || 17;
    $('deckColor').value = th.color || '#1f2937';
    $('deckBg').value = th.bg || '#ffffff';
    $('deckAccent').value = th.accent || '#0f5132';
    $('deckPagerStyle').value = th.pagerStyle === 'pill' ? 'pill' : 'bar';
    $('deckPagerPrev').value = th.pagerPrev == null ? '上一页' : th.pagerPrev;
    $('deckPagerNext').value = th.pagerNext == null ? '下一页' : th.pagerNext;
    $('deckBgFit').value = th.bgFit || 'cover';
    $('deckBgDim').value = th.bgDim == null ? 0 : Number(th.bgDim);
    $('deckBgDimVal').textContent = ($('deckBgDim').value || 0) + '%';
    $('deckBgName').textContent = th.bgImage ? '已设背景图' : '未设背景图（用纯色）';
  }

  ['deckFont', 'deckSize', 'deckColor', 'deckBg', 'deckAccent'].forEach(function (id) {
    const key = { deckFont: 'font', deckSize: 'size', deckColor: 'color', deckBg: 'bg', deckAccent: 'accent' }[id];
    const handler = function () {
      deck.theme = deck.theme || {};
      deck.theme[key] = id === 'deckSize' ? (Number($(id).value) || 17) : $(id).value;
      markDeckDirty();
    };
    $(id).addEventListener('input', handler);
    $(id).addEventListener('change', handler);
  });

  // 翻页条样式 / 按钮文字：学生端、预览和上课全屏共用同一份课件主题
  $('deckPagerStyle').addEventListener('change', function () {
    deck.theme = deck.theme || {};
    deck.theme.pagerStyle = $('deckPagerStyle').value === 'pill' ? 'pill' : 'bar';
    markDeckDirty();
    if (!$('deckPreviewWrap').classList.contains('hidden')) renderDeckPreview();
  });
  ['deckPagerPrev', 'deckPagerNext'].forEach(function (id) {
    const key = id === 'deckPagerPrev' ? 'pagerPrev' : 'pagerNext';
    $(id).addEventListener('input', function () {
      deck.theme = deck.theme || {};
      deck.theme[key] = $(id).value.slice(0, 8);
      markDeckDirty();
      if (!$('deckPreviewWrap').classList.contains('hidden')) renderDeckPreview();
    });
  });

  // ---- 背景图：上传 / 铺法 / 遮罩 / 清除 ----
  $('btnDeckBgUp').onclick = function () { $('deckBgFile').click(); };
  $('deckBgFile').onchange = async function () {
    const input = $('deckBgFile');
    const f = (input.files || [])[0];
    input.value = '';
    if (!f || !cur) return;
    $('deckBgName').textContent = '上传中…';
    try {
      const fd = new FormData();
      fd.append('file', f);
      const res = await fetch('/api/teacher/courses/' + cur.id + '/files', {
        method: 'POST', headers: CS.headers(), body: fd
      });
      const r = await res.json();
      if (!res.ok) throw new Error(r.error || ('HTTP ' + res.status));
      deck.theme = deck.theme || {};
      deck.theme.bgImage = '/api/files/' + r.id + '/raw';
      if (!deck.theme.bgFit) deck.theme.bgFit = 'cover';
      markDeckDirty();
      syncDeckThemeInputs();
      CS.toast('背景图已上传，预览可见');
    } catch (e) {
      $('deckBgName').textContent = '上传失败：' + e.message;
    }
  };
  $('deckBgFit').addEventListener('change', function () {
    deck.theme = deck.theme || {};
    deck.theme.bgFit = $('deckBgFit').value;
    markDeckDirty();
  });
  $('deckBgDim').addEventListener('input', function () {
    deck.theme = deck.theme || {};
    deck.theme.bgDim = Number($('deckBgDim').value) || 0;
    $('deckBgDimVal').textContent = $('deckBgDim').value + '%';
    markDeckDirty();
  });
  $('btnDeckBgClear').onclick = function () {
    if (deck.theme) delete deck.theme.bgImage;
    markDeckDirty();
    syncDeckThemeInputs();
  };

  function fillDeckLessons(selected) {
    const sel = $('deckLesson');
    sel.innerHTML = '<option value="">（不挂课时）</option>' + (lessons || []).map(function (l) {
      return '<option value="' + CS.esc(l.id) + '">' + CS.esc(l.title) + '</option>';
    }).join('');
    sel.value = selected || '';
  }

  function deckDraftHistoryList() {
    const raw = deckDraftMeta && Array.isArray(deckDraftMeta.history) ? deckDraftMeta.history : [];
    return raw.filter(function (h) {
      return h && Array.isArray(h.pages) && Number(h.version) > 0;
    }).slice().sort(function (a, b) { return Number(a.version) - Number(b.version); });
  }

  function deckDraftMetaVersion() {
    const v = deckDraftMeta ? Number(deckDraftMeta.version) : 0;
    if (v > 0) return v;
    const hist = deckDraftHistoryList();
    return (hist.length ? Number(hist[hist.length - 1].version) : 0) + 1;
  }

  function deckDraftBlockLabel(b) {
    if (!b || typeof b !== 'object') return '';
    const typ = String(b.type || '');
    if (typ === 'title' || typ === 'text' || typ === 'note') return typ + ': ' + String(b.text || '').slice(0, 180);
    if (typ === 'image') return 'image: ' + String(b.src || '').slice(0, 120);
    if (typ === 'code') return 'code: ' + String(b.name || b.fileId || '').slice(0, 120);
    if (typ === 'single' || typ === 'multi' || typ === 'fill' || typ === 'qa') return typ + ': ' + String(b.q || '').slice(0, 180);
    try { return JSON.stringify(b).slice(0, 180); } catch (e) { return typ; }
  }

  function deckDraftDiffPages(fromPages, toPages) {
    const counts = { pages_added: 0, pages_removed: 0, titles_changed: 0, blocks_added: 0, blocks_removed: 0, blocks_changed: 0 };
    const lines = [];
    let total = 0;
    const fa = Array.isArray(fromPages) ? fromPages : [];
    const ta = Array.isArray(toPages) ? toPages : [];
    for (let i = 0; i < Math.max(fa.length, ta.length); i++) {
      const a = fa[i], b = ta[i], no = i + 1;
      if (!a && b) {
        counts.pages_added++; total++;
        lines.push('新增第 ' + no + ' 页「' + String(b.title || '未命名').slice(0, 60) + '」');
        continue;
      }
      if (!b && a) {
        counts.pages_removed++; total++;
        lines.push('删除第 ' + no + ' 页「' + String(a.title || '未命名').slice(0, 60) + '」');
        continue;
      }
      if (!a || !b) continue;
      const at = String(a.title || ''), bt = String(b.title || '');
      if (at !== bt) {
        counts.titles_changed++; total++;
        lines.push('第 ' + no + ' 页标题：「' + at.slice(0, 60) + '」→「' + bt.slice(0, 60) + '」');
      }
      const ba = Array.isArray(a.blocks) ? a.blocks : [];
      const bb = Array.isArray(b.blocks) ? b.blocks : [];
      for (let j = 0; j < Math.max(ba.length, bb.length); j++) {
        const x = ba[j], y = bb[j];
        if (!x && y) {
          counts.blocks_added++; total++;
          lines.push('第 ' + no + ' 页新增块：' + deckDraftBlockLabel(y));
        } else if (x && !y) {
          counts.blocks_removed++; total++;
          lines.push('第 ' + no + ' 页删除块：' + deckDraftBlockLabel(x));
        } else if (x && y && JSON.stringify(x) !== JSON.stringify(y)) {
          counts.blocks_changed++; total++;
          lines.push('第 ' + no + ' 页修改块：' + deckDraftBlockLabel(x) + ' → ' + deckDraftBlockLabel(y));
        }
      }
    }
    return { counts: counts, lines: lines, total: total };
  }

  function currentDeckDraftSnapshot() {
    return {
      version: deckDraftMetaVersion(),
      title: $('deckTitle') ? $('deckTitle').value.trim() : '',
      pages: (deckRoot && Array.isArray(deckRoot.pages)) ? deckRoot.pages : []
    };
  }

  function renderDeckDraftUI() {
    const bar = $('deckDraftBar');
    const badge = $('deckPreviewDraftBadge');
    const on = !!(deckDraftPublish && deckDraftMeta);
    if (bar) bar.classList.toggle('hidden', !on);
    if (badge) badge.classList.toggle('hidden', !on);
    if (!on) return;
    const ver = deckDraftMetaVersion();
    const hist = deckDraftHistoryList();
    if ($('deckDraftVersion')) {
      $('deckDraftVersion').textContent = 'v' + ver + (hist.length ? ' · 历史 ' + hist.length + ' 版' : '');
    }
    if ($('deckDraftHint')) {
      $('deckDraftHint').textContent = deckDraftRolledBackTo
        ? ('已载入 v' + deckDraftRolledBackTo + ' 的内容（尚未发布），预览确认后点「保存并发布」')
        : '学生暂时看不到；预览确认后点「保存并发布」';
    }
    const hb = $('btnDeckDraftHistory');
    if (hb) {
      hb.disabled = !hist.length;
      hb.title = hist.length ? '查看历史版本、比较差异或回滚' : '还没有历史版本：连接器每次修改会自动留档';
    }
    if ($('deckDraftHistoryInfo')) {
      $('deckDraftHistoryInfo').textContent = hist.length
        ? '可对比/回滚；每次连接器修改自动留档'
        : '暂无历史版本';
    }
  }

  function renderDeckDraftHistory() {
    const box = $('deckDraftHistoryBody');
    if (!box) return;
    const hist = deckDraftHistoryList();
    const curVer = deckDraftMetaVersion();
    const curPages = (deckRoot && Array.isArray(deckRoot.pages)) ? deckRoot.pages.length : 0;
    let html = '<div class="deckhistitem cur">' +
      '<div class="deckhisthead"><b>当前 v' + curVer + '</b>' +
      '<span>' + CS.esc(($('deckTitle') && $('deckTitle').value.trim()) || '当前草稿') + '</span>' +
      '<span class="muted">' + curPages + ' 页</span></div>' +
      '<div class="deckhistdesc">编辑器正在查看的版本；点「保存并发布」后学生才能看到。</div></div>';
    if (!hist.length) {
      html += '<div class="empty">这份草稿还没有历史版本。连接器每次修改并保存草稿时会自动保留上一版（最多 5 个旧版本）。</div>';
    } else {
      hist.slice().reverse().forEach(function (h) {
        const ver = Number(h.version) || 0;
        const pages = Array.isArray(h.pages) ? h.pages.length : 0;
        const when = h.updated_at || h.created_at || '';
        html += '<div class="deckhistitem">' +
          '<div class="deckhisthead"><b>v' + ver + '</b>' +
          '<span>' + CS.esc(h.title || '未命名课件') + '</span>' +
          '<span class="muted">' + pages + ' 页' + (when ? ' · ' + CS.esc(CS.fmtTime(when)) : '') + '</span>' +
          '<span class="deckhistops">' +
          '<button class="btn small gray" type="button" data-hist-diff="' + ver + '">对比当前</button>' +
          '<button class="btn small gray" type="button" data-hist-rollback="' + ver + '">回滚到此版本</button>' +
          '</span></div>' +
          '<div class="deckhistdesc">回滚只替换编辑器里的内容，仍是未发布草稿；需要预览后手动「保存并发布」。</div>' +
          '<div class="deckhistdiff hidden" data-hist-diffbox="' + ver + '"></div>' +
          '</div>';
      });
    }
    box.innerHTML = html;
    box.querySelectorAll('[data-hist-diff]').forEach(function (btn) {
      btn.onclick = function () {
        const ver = Number(btn.dataset.histDiff) || 0;
        const panel = box.querySelector('[data-hist-diffbox="' + ver + '"]');
        const snap = hist.find(function (h) { return Number(h.version) === ver; });
        if (!panel || !snap) return;
        const wasHidden = panel.classList.contains('hidden');
        box.querySelectorAll('.deckhistdiff').forEach(function (p) { p.classList.add('hidden'); });
        if (!wasHidden) return;
        const cur = currentDeckDraftSnapshot();
        const d = deckDraftDiffPages(snap.pages || [], cur.pages || []);
        const c = d.counts;
        let text = 'v' + ver + ' → 当前（含未保存改动）：新增 ' + c.pages_added + ' 页、删除 ' + c.pages_removed +
          ' 页、标题改动 ' + c.titles_changed + ' 处；块新增 ' + c.blocks_added + '、删除 ' + c.blocks_removed +
          '、修改 ' + c.blocks_changed;
        const st = String(snap.title || ''), ct = String(cur.title || '');
        if (st && ct && st !== ct) text += '\n课件标题：「' + st + '」→「' + ct + '」';
        if (d.lines.length) {
          text += '\n\n' + d.lines.slice(0, 30).join('\n');
          if (d.total > 30) text += '\n…（共 ' + d.total + ' 处变化，仅显示前 30 条）';
        } else if (!d.total && (!st || !ct || st === ct)) {
          text += '\n\n页面内容与当前编辑器一致，没有发现差异。';
        }
        panel.textContent = text;
        panel.classList.remove('hidden');
      };
    });
    box.querySelectorAll('[data-hist-rollback]').forEach(function (btn) {
      btn.onclick = function () { rollbackDeckDraftTo(Number(btn.dataset.histRollback) || 0); };
    });
  }

  function openDeckDraftHistory() {
    const modal = $('deckDraftHistoryModal');
    if (!modal || !deckDraftMeta) return;
    renderDeckDraftHistory();
    modal.classList.add('show');
  }

  function closeDeckDraftHistory() {
    const modal = $('deckDraftHistoryModal');
    if (modal) modal.classList.remove('show');
  }

  async function rollbackDeckDraftTo(ver) {
    const snap = deckDraftHistoryList().find(function (h) { return Number(h.version) === ver; });
    if (!snap) { CS.toast('找不到历史版本 v' + ver); return; }
    if (!(await CS.confirm({
      title: '回滚 AI 草稿到 v' + ver + '？',
      body: '会用 v' + ver + ' 的页面和标题替换编辑器里的当前内容。草稿仍未发布、学生看不到；回滚后请先预览，确认无误再点「保存并发布」。',
      okText: '回滚到此版本'
    }))) return;
    const theme = JSON.parse(JSON.stringify(snap.theme || (deckRoot && deckRoot.theme) || {}));
    const pages = JSON.parse(JSON.stringify(snap.pages || []));
    deckRoot = normalizeDeck({ v: 2, theme: theme, pages: pages });
    deckTeacher = null;
    if (Array.isArray(snap.teacher_pages) && snap.teacher_pages.length) {
      deckTeacher = normalizeDeck({ v: 2, theme: JSON.parse(JSON.stringify(deckRoot.theme)), pages: JSON.parse(JSON.stringify(snap.teacher_pages)) });
      deckTeacher.theme = deckRoot.theme;
    }
    deckMode = 'student';
    deck = deckRoot;
    deckPage = 0;
    undoStack = [];
    if ($('deckTitle') && snap.title) $('deckTitle').value = snap.title;
    deckDraftRolledBackTo = ver;
    renderDeckPages();
    renderDeckBlocks();
    syncDeckVerUI();
    syncDeckThemeInputs();
    renderDeckLivePreview();
    deckDirty = false;
    markDeckDirty();
    closeDeckDraftHistory();
    renderDeckDraftUI();
    CS.toast('已回滚到 v' + ver + ' 的内容（仍是未发布草稿）；预览确认后点「保存并发布」');
  }

  /// AI 草稿打开时把保存按钮文案切换成“保存并发布”；关闭/普通课件时还原。
  function syncDeckPublishLabels() {
    const btn = $('btnDeckSave');
    if (btn) btn.textContent = deckDraftPublish ? '保存并发布' : '保存课件';
    const dcb = $('dcbSave');
    if (dcb) dcb.textContent = deckDraftPublish ? '保存并发布' : '保存';
    syncEditorSaveDock();
    renderDeckDraftUI();
  }

  $('btnDeckDraftHistory').onclick = openDeckDraftHistory;
  $('btnDeckDraftHistoryClose').onclick = closeDeckDraftHistory;
  $('deckDraftHistoryModal').addEventListener('click', function (e) {
    if (e.target === $('deckDraftHistoryModal')) closeDeckDraftHistory();
  });

  async function openDeck(m) {
    deckEditingId = m ? m.id : '';
    deckDraftPublish = !!(m && m.visible === false && parseDraftMarker(m));
    const draftInfo = deckDraftPublish ? parseDraftMarker(m) : null;
    deckDraftMeta = draftInfo ? draftInfo.meta : null;
    deckDraftRolledBackTo = 0;
    closeDeckDraftHistory();
    draftKey = 'deck_draft_' + (cur ? cur.id : 'x') + '_' + (deckEditingId || 'new');
    let doc = null;
    if (m && m.editor_json) {
      try { const parsed = JSON.parse(m.editor_json); if (parsed) doc = parsed; } catch (e) { /* 结构坏了就用默认模板 */ }
    }
    const savedRoot = normalizeDeck(doc || deckDefault());
    const savedTeacher = doc && doc.teacher ? normalizeDeck(doc.teacher) : null;
    if (savedTeacher) savedTeacher.theme = savedRoot.theme;
    if (savedRoot.teacher) delete savedRoot.teacher;
    const draft = CS.draft.load(draftKey);
    let restored = false;
    if (draft && draft.data && draft.data.doc) {
      const draftRoot = normalizeDeck(JSON.parse(JSON.stringify(draft.data.doc)));
      const draftTeacher = draft.data.teacher ? normalizeDeck(JSON.parse(JSON.stringify(draft.data.teacher))) : null;
      if (draftTeacher) draftTeacher.theme = draftRoot.theme;
      if (draftRoot.teacher) delete draftRoot.teacher;
      const same = JSON.stringify({ doc: draftRoot, teacher: draftTeacher }) ===
        JSON.stringify({ doc: savedRoot, teacher: savedTeacher });
      if (!same) {
        restored = await CS.confirm({
          title: '恢复未保存的草稿？',
          body: '上次编辑「' + (m ? m.title : '新课件') + '」时有内容没保存（' +
            CS.fmtTime(new Date(draft.at).toISOString()) + '）。要接着上次改吗？',
          okText: '恢复草稿', cancelText: '用已保存版本'
        });
      }
    }
    if (restored) {
      deckRoot = normalizeDeck(JSON.parse(JSON.stringify(draft.data.doc)));
      deckTeacher = draft.data.teacher ? normalizeDeck(JSON.parse(JSON.stringify(draft.data.teacher))) : null;
      if (deckTeacher) deckTeacher.theme = deckRoot.theme;
      if (deckRoot.teacher) delete deckRoot.teacher;
      deckMode = draft.data.mode === 'teacher' && deckTeacher ? 'teacher' : 'student';
      deck = deckMode === 'teacher' ? deckTeacher : deckRoot;
      $('deckTitle').value = draft.data.title || (m ? m.title : '');
      if (draft.data.lesson != null) fillDeckLessons(draft.data.lesson);
      else fillDeckLessons(m ? (m.lesson_id || '') : curLessonId);
      deckPage = Math.min(draft.data.page || 0, deck.pages.length - 1);
    } else {
      if (draft && draft.data && draft.data.doc) clearDraft();
      deckRoot = savedRoot;
      deckTeacher = savedTeacher;
      deckMode = 'student';
      deck = deckRoot;
      $('deckTitle').value = m ? m.title : '';
      fillDeckLessons(m ? (m.lesson_id || '') : curLessonId);
      deckPage = 0;
    }
    deckDirty = !!restored;
    undoStack = [];
    $('deckEditor').classList.remove('hidden');
    updateDeckExamAiEntry(deckEditingId);
    deckLiveCollapsed = false;
    if ($('deckLiveBody')) $('deckLiveBody').classList.remove('collapsed');
    syncDeckLiveEditUI();
    if ($('btnDeckLiveToggle')) {
      $('btnDeckLiveToggle').textContent = '收起';
      $('btnDeckLiveToggle').setAttribute('aria-expanded', 'true');
    }
    $('deckPreviewWrap').classList.add('hidden');
    $('deckStats').classList.add('hidden');
    const st = $('deckEditState');
    if (deckDraftPublish) {
      st.textContent = restored ? 'AI 草稿 · 已恢复未保存改动（待确认）' : 'AI 草稿 · 待确认（学生暂时看不到）';
      st.className = 'unsaved';
    } else {
      st.textContent = restored ? '已恢复草稿（还没保存）' : (m ? '已保存' : '新课件未保存');
      st.className = (restored || !m) ? 'unsaved' : 'saved';
    }
    syncDeckVerUI();
    syncDeckThemeInputs();
    buildDeckTools();
    renderDeckPages();
    renderDeckBlocks();
    syncDeckPublishLabels();
    syncDeckLayoutBtn();
    $('deckAiPanel').classList.add('hidden');
    $('aiResult').classList.add('hidden');
    resetTeacherAiChat();
    loadTeacherAiOverview(false);
    $('deckTitle').focus();
  }

  function closeDeckEditor() {
    $('deckEditor').classList.add('hidden');
    deckExamAiStatusSeq++;
    $('deckExamAiTools').classList.add('hidden');
    $('deckAiPanel').classList.add('hidden');
    $('aiResult').classList.add('hidden');
    resetTeacherAiChat();
    $('deckPreviewWrap').classList.add('hidden');
    $('deckPreviewWrap').classList.remove('overlay', 'adjusting');
    $('deckPreview').innerHTML = '';
    $('deckPreviewAdjust').classList.add('hidden');
    previewAdjust = false;
    previewSelected = null;
    canvasMode = false;
    closeCanvasProps();
    $('deckCanvasBar').classList.add('hidden');
    $('deckCanvasIns').classList.add('hidden');
    $('deckCanvasRail').classList.add('hidden');
    clearTimeout(deckLiveTimer);
    if ($('deckLivePage')) $('deckLivePage').innerHTML = '';
    if ($('deckLiveBody')) {
      $('deckLiveBody').scrollTop = 0;
      delete $('deckLiveBody').dataset.liveKey;
    }
    $('deckStats').classList.add('hidden');
    deckEditingId = '';
    deckDraftPublish = false;
    deckDraftMeta = null;
    deckDraftRolledBackTo = 0;
    deck = null;
    deckRoot = null;
    deckTeacher = null;
    deckMode = 'student';
    deckDirty = false;
    undoStack = [];
    syncDeckPublishLabels();
    renderDeckDraftUI();
  }

  $('btnNewDeck').onclick = async function () {
    await openDeck(null);
    // 新课件默认自由画布：直接进 PPT 式画布编辑
    if (deckLayout() === 'free') showDeckPreview(deckMode, true);
  };

  // ---------------- PPTX 导入：后端解析成块，前端直接进编辑器确认后保存 ----------------
  async function importDeckFromPptx(file) {
    if (!cur) { CS.toast('请先在左侧列表选一门课'); return; }
    if (!/\.pptx$/i.test(file.name)) { CS.toast('只支持 .pptx（.ppt 请先另存为 .pptx）'); return; }
    if (file.size > 32 * 1024 * 1024) { CS.toast('文件超过 32MB，请压缩图片或拆分后再导入'); return; }
    const btn = $('btnImportPptx');
    const label = btn.textContent;
    btn.disabled = true;
    btn.textContent = '解析中…';
    CS.toast('正在解析 PPT，页数多时需要几十秒…');
    try {
      const split = $('pptxSplit') && $('pptxSplit').checked;
      const fd = new FormData();
      fd.append('file', file);
      const res = await fetch('/api/teacher/courses/' + encodeURIComponent(cur.id) + '/pptx-import' + (split ? '?split=1' : ''), {
        method: 'POST', headers: CS.headers(), body: fd
      });
      const d = await res.json().catch(function () { return {}; });
      if (!res.ok) throw new Error(d.error || ('HTTP ' + res.status));
      // 按节拆分：多份直接批量保存到当前课时，不逐份开编辑器
      if (split && Array.isArray(d.decks) && d.decks.length > 1) {
        await saveSplitDecks(d.decks);
        return;
      }
      // 导入结果优先：先清掉「新建课件」的旧草稿，免得弹“恢复草稿”把结果盖掉
      CS.draft.clear('deck_draft_' + cur.id + '_new');
      await openDeck(null);
      deckRoot = normalizeDeck(d.doc);
      delete deckRoot.title;
      deckTeacher = null;
      deckMode = 'student';
      deck = deckRoot;
      deckPage = 0;
      undoStack = [];
      deckDirty = true;
      $('deckTitle').value = d.title || file.name.replace(/\.pptx$/i, '');
      syncDeckThemeInputs();
      renderDeckPages();
      renderDeckBlocks();
      syncEditorSaveDock();
      const st = $('deckEditState');
      if (st) { st.textContent = '已导入，未保存'; st.className = 'unsaved'; }
      const sm = d.summary || {};
      CS.toast('导入完成：' + (sm.pages || 0) + ' 页 · ' + (sm.texts || 0) + ' 段文字 · ' +
        (sm.images || 0) + ' 张图' +
        ((sm.columns || 0) ? (' · ' + sm.columns + ' 处分栏') : '') +
        ((sm.questions || 0) ? (' · ' + sm.questions + ' 道题（答案待核对）') : '') +
        ((sm.skipped || 0) ? (' · ' + sm.skipped + ' 处未导入') : ''));
      $('deckEditor').scrollIntoView({ behavior: 'smooth', block: 'start' });
    } catch (e) {
      CS.toast('导入失败：' + e.message);
    } finally {
      btn.disabled = false;
      btn.textContent = label;
      $('pptxFileInput').value = '';
    }
  }
  /// 按节拆分的结果：确认后逐份生成双版 HTML，直接走原有保存接口挂到当前课时
  async function saveSplitDecks(decks) {
    const list = decks.map(function (d, i) {
      return (i + 1) + '. ' + d.title + '（' + ((d.summary || {}).pages || 0) + ' 页）';
    }).join('；');
    const ok = await CS.confirm({
      title: '按节拆成 ' + decks.length + ' 份课件？',
      body: '将直接保存到当前课时：' + list + '。保存后可在列表里逐份打开微调。',
      okText: '保存全部'
    });
    if (!ok) { CS.toast('已取消，未保存任何课件'); return; }
    let done = 0;
    try {
      for (const d of decks) {
        const s = normalizeDeck(JSON.parse(JSON.stringify(d.doc)));
        delete s.title;
        const t = JSON.parse(JSON.stringify(s));
        const editorJson = JSON.stringify(Object.assign({}, s, { teacher: { pages: t.pages } }));
        await CS.post('/api/teacher/courses/' + cur.id + '/pages', {
          lesson_id: curLessonId || null, title: d.title,
          content: deckHtml(t, 'teacher'), student_content: deckHtml(s, 'student'), editor_json: editorJson
        });
        done++;
      }
      CS.toast('已保存 ' + done + ' 份课件到当前课时');
      await loadTeaching();
    } catch (e) {
      CS.toast('批量保存中断（已存 ' + done + ' 份）：' + e.message);
      await loadTeaching();
    }
  }
  $('btnImportPptx').onclick = function () {
    if (!cur) { CS.toast('请先在左侧列表选一门课'); return; }
    $('pptxFileInput').click();
  };
  $('pptxFileInput').onchange = function () {
    const f = this.files && this.files[0];
    if (f) importDeckFromPptx(f);
  };
  $('btnDeckCancel').onclick = async function () {
    if (deckDirty) {
      const ok = await CS.confirm({
        title: '放弃这次编辑？', body: '课件有改动还没保存，离开会丢掉（草稿会保留，下次可以恢复）。',
        okText: '离开', danger: true
      });
      if (!ok) return;
    }
    clearDraft();
    closeDeckEditor();
  };

  $('btnDeckUndo').onclick = function () {
    if (!undoStack.length) { CS.toast('没有可撤销的操作'); return; }
    const restored = JSON.parse(undoStack.pop());
    if (deckMode === 'teacher') {
      deckTeacher = restored;
      restored.theme = deckRoot.theme;
    } else {
      deckRoot = restored;
      // 主题对象是两版共享引用：学生版撤销换了根对象，教师版要重新链接，否则主题跑偏
      if (deckTeacher) deckTeacher.theme = deckRoot.theme;
    }
    deck = restored;
    if (deckPage >= deck.pages.length) deckPage = deck.pages.length - 1;
    renderDeckPages(); renderDeckBlocks(); markDeckDirty();
    // 画布/预览开着时同步重绘，否则撤销后画面停在旧状态
    if (!$('deckPreviewWrap').classList.contains('hidden')) {
      previewSelected = null;
      renderDeckPreview(previewPage);
      if (canvasMode) renderCanvasRail();
    }
    CS.toast('已撤销');
  };

  if ($('deckVerTabs')) {
    $('deckVerTabs').addEventListener('click', function (e) {
      const btn = e.target.closest('[data-deck-ver]');
      if (!btn) return;
      switchDeckMode(btn.dataset.deckVer);
    });
  }

  // Ctrl+Z：光标在输入框里时让浏览器自己撤销文字
  document.addEventListener('keydown', function (e) {
    if (!(e.ctrlKey || e.metaKey) || e.key.toLowerCase() !== 'z') return;
    if ($('deckEditor').classList.contains('hidden')) return;
    if (e.target.closest('input, textarea, [contenteditable="true"]')) return;
    e.preventDefault();
    $('btnDeckUndo').click();
  });

  let previewMode = 'student';
  let previewTimer = null;
  let previewPage = 0;
  let previewAdjust = false;
  let previewEdit = false;
  let previewSelected = null;
  let canvasMode = false;
  let canvasPropsRef = null;

  function previewPageCount() {
    const doc = previewDocFor();
    return doc && doc.pages ? doc.pages.length : 0;
  }
  function findPreviewBlock(bid) {
    const doc = previewDocFor();
    let hit = null;
    function scan(arr, pi) {
      (arr || []).forEach(function (b, bi) {
        if (hit) return;
        if (b.id === bid) { hit = { page: pi, index: bi, b: b, arr: arr }; return; }
        if (b.type === 'columns' && Array.isArray(b.cols)) {
          b.cols.forEach(function (col) { scan(col, pi); });
        }
      });
    }
    (doc && doc.pages || []).forEach(function (pg, pi) { scan(pg.blocks, pi); });
    return hit;
  }
  function currentPreviewBlock() {
    if (!previewSelected) return null;
    const hit = findPreviewBlock(previewSelected.bid);
    return hit && hit.page === previewSelected.page ? hit : null;
  }
  function previewBlockEl(bid) {
    const page = $('deckPreview').querySelector('[data-dck-page="' + previewSelected.page + '"]');
    if (!page) return null;
    const list = page.querySelectorAll('.dck-blk[data-bid]');
    for (let i = 0; i < list.length; i++) if (list[i].dataset.bid === bid) return list[i];
    return null;
  }
  function previewHintText() {
    if (canvasMode) return '单击选中 · 拖动摆位 · 拉手柄缩放 · 双击改字 · 方向键微调（Shift 大步）· Delete 删除 · Ctrl+Z 撤销';
    if (previewEdit) return '编辑模式：点文字改写，点块出现 8 个缩放手柄；右上角 ✥ 拖位置、双击复位；保存后生效';
    if (previewAdjust) return '调参模式：点预览中的任意块，在下方调整动画和顺序';
    return previewMode === 'student'
      ? '题目可点选；这里只是预览，真实提交在学生端'
      : '含答案与教师讲解；这里只是预览，真实提交在学生端';
  }
  function syncPreviewEditUI() {
    const btn = $('btnDeckPreviewEdit');
    if (btn) {
      btn.classList.toggle('on', previewEdit);
      btn.textContent = previewEdit ? '退出编辑' : '预览中编辑';
      btn.setAttribute('aria-pressed', previewEdit ? 'true' : 'false');
    }
    const hint = $('deckPreviewHint');
    if (hint) hint.textContent = previewHintText();
  }
  function fillDpaAnimOptions() {
    const sel = $('dpaAnim');
    if (sel.dataset.filled) return;
    sel.innerHTML = ANIM_TYPES.map(function (p) {
      return '<option value="' + p[0] + '">' + p[1] + '</option>';
    }).join('');
    sel.dataset.filled = '1';
  }
  function renderPreviewAdjust(hit) {
    fillDpaAnimOptions();
    const a = hit.b.anim || {};
    $('dpaName').textContent = 'P' + (hit.page + 1) + ' · ' + (DECK_LABEL[hit.b.type] || hit.b.type);
    $('dpaHint').textContent = '点预览中的其它块可切换';
    $('dpaAnim').value = a.type || '';
    $('dpaDelay').value = Number(a.delay) || 0;
    $('dpaDur').value = Number(a.dur) || 600;
    $('dpaState').textContent = '';
    $('deckPreviewAdjust').classList.remove('hidden');
  }
  function clearPreviewSelection() {
    const box = $('deckPreview');
    box.querySelectorAll('.dck-sel').forEach(function (el) { el.classList.remove('dck-sel'); });
    previewSelected = null;
    $('deckPreviewAdjust').classList.add('hidden');
    if (canvasMode) { syncCanvasStyleUI(); closeCanvasProps(); }
  }
  function selectPreviewBlock(bid) {
    const hit = findPreviewBlock(bid);
    if (!hit) return;
    const box = $('deckPreview');
    const pager = box.__deckPager;
    if (pager && pager.index() !== hit.page) pager.show(hit.page);
    previewPage = hit.page;
    previewSelected = { page: hit.page, bid: bid };
    box.querySelectorAll('.dck-sel').forEach(function (el) { el.classList.remove('dck-sel'); });
    const el = previewBlockEl(bid);
    renderPreviewAdjust(hit);
    if (el) {
      el.classList.add('dck-sel');
      if (!canvasMode) setTimeout(function () { el.scrollIntoView({ behavior: 'smooth', block: 'center' }); }, 0);
    }
    if (canvasMode) {
      syncCanvasStyleUI();
      if (canvasPropsRef) openCanvasProps(hit);
    }
  }
  function showDeckPreview(mode, canvas) {
    if (!deckRoot) return;
    flushDeckInlineEdits();
    if (mode === 'teacher') ensureTeacherDeck();
    previewMode = mode;
    canvasMode = !!canvas;
    previewAdjust = canvasMode;
    previewEdit = canvasMode;
    previewSelected = null;
    previewPage = Math.max(0, Math.min(Number(deckPage) || 0, Math.max(0, previewPageCount() - 1)));
    const wrap = $('deckPreviewWrap');
    wrap.classList.remove('hidden');
    wrap.classList.add('overlay');
    wrap.classList.toggle('canvas', canvasMode);
    wrap.classList.toggle('adjusting', canvasMode);
    $('deckCanvasBar').classList.toggle('hidden', !canvasMode);
    $('deckCanvasIns').classList.toggle('hidden', !canvasMode);
    $('deckCanvasRail').classList.toggle('hidden', !canvasMode);
    renderDeckDraftUI();
    if (!canvasMode) closeCanvasProps();
    $('deckPreviewAdjust').classList.add('hidden');
    $('btnDeckPreviewAdjust').classList.remove('on');
    $('btnDeckPreviewAdjust').textContent = '预览调参';
    syncPreviewEditUI();
    const box = $('deckPreview');
    if (!box.__adjustClickBound) {
      box.addEventListener('click', function (e) {
        if (!previewAdjust) return;
        const blk = e.target.closest ? e.target.closest('.dck-blk[data-bid]') : null;
        if (!blk || !box.contains(blk)) return;
        e.preventDefault();
        e.stopPropagation();
        selectPreviewBlock(blk.dataset.bid);
      });
      box.__adjustClickBound = true;
    }
    renderDeckPreview(previewPage);
  }
  function closeDeckPreview() {
    flushDeckInlineEdits();
    const wrap = $('deckPreviewWrap');
    wrap.classList.add('hidden');
    wrap.classList.remove('overlay', 'adjusting', 'canvas');
    previewAdjust = false;
    previewEdit = false;
    previewSelected = null;
    canvasMode = false;
    $('deckCanvasBar').classList.add('hidden');
    $('deckCanvasIns').classList.add('hidden');
    $('deckCanvasRail').classList.add('hidden');
    closeCanvasProps();
    $('deckPreview').innerHTML = '';
    $('deckPreviewAdjust').classList.add('hidden');
    syncPreviewEditUI();
    renderDeckLivePreview();
    $('deckEditor').scrollIntoView({ behavior: 'smooth', block: 'start' });
  }
  function renderDeckPreview(keepPage, keepBid) {
    const mode = previewMode;
    const pages = previewPageCount();
    const page = Math.max(0, Math.min(Number(keepPage == null ? previewPage : keepPage) || 0, Math.max(0, pages - 1)));
    $('deckPreviewLabel').textContent = (canvasMode ? '画布编辑 · ' : '') + (mode === 'student'
      ? '学生版预览（可作答判分，不写入统计）'
      : '教师版预览（含答案与教师讲解）');
    $('deckPreviewHint').textContent = previewHintText();
    const box = $('deckPreview');
    box.innerHTML = deckHtml(previewDocFor(mode), mode);
    normalizeDeckLabs(box);
    box.querySelectorAll('input').forEach(function (el) {
      if (el.type === 'radio' || el.type === 'checkbox') el.checked = false;
      else if (el.type !== 'hidden') el.value = '';
    });
    box.querySelectorAll('textarea').forEach(function (el) { el.value = ''; });
    box.querySelectorAll('select').forEach(function (el) { el.selectedIndex = 0; });
    const pager = bindDeckPager(box);
    if (pager) {
      pager.onChange = function (i) {
        previewPage = i;
        if (previewSelected && previewSelected.page !== i) clearPreviewSelection();
      };
      if (page > 0) pager.show(page);
    }
    previewPage = page;
    if (previewEdit) {
      if (mode === deckMode) bindDeckInlineEdit(box, deck, { syncPage: true, canvas: canvasMode });
      else { previewEdit = false; syncPreviewEditUI(); }
    }
    if (mode === 'student') bindPreviewGrading(box);
    if (canvasMode) {
      bindFreeCanvas(box, previewDocFor(mode));
      renderCanvasRail();
      syncCanvasStyleUI();
      // 撤销/恢复草稿会整体替换模型对象：属性面板若绑着旧对象要重建，
      // 但同一对象上的连续输入不重建（避免打断正在输入的表单）
      const hit = currentPreviewBlock();
      if (hit && canvasPropsRef && hit.b !== canvasPropsRef) openCanvasProps(hit);
    }
    if (keepBid) selectPreviewBlock(keepBid);
  }
  function applyPreviewAnim() {
    const hit = currentPreviewBlock();
    if (!hit) return;
    const type = $('dpaAnim').value;
    const delay = Math.max(0, Math.min(5000, Number($('dpaDelay').value) || 0));
    const dur = Math.max(100, Math.min(3000, Number($('dpaDur').value) || 600));
    if (type) hit.b.anim = { type: type, delay: delay, dur: dur };
    else delete hit.b.anim;
    const el = previewBlockEl(hit.b.id);
    if (el) {
      el.className = 'dck-blk' + (type ? ' dck-a-' + type : '') + ' dck-sel';
      el.style.animation = 'none';
      void el.offsetWidth;
      el.style.animation = '';
      el.style.animationDuration = dur + 'ms';
      el.style.animationDelay = delay + 'ms';
    }
    markDeckDirty(true);
    $('dpaState').textContent = '已更新，保存课件后生效';
  }
  function movePreviewBlock(dir) {
    const hit = currentPreviewBlock();
    if (!hit) return;
    const blocks = hit.arr || deck.pages[hit.page].blocks;
    const j = hit.index + dir;
    if (j < 0 || j >= blocks.length) { CS.toast(dir < 0 ? '已经是最上面一块' : '已经是最下面一块'); return; }
    const tmp = blocks[hit.index];
    blocks[hit.index] = blocks[j];
    blocks[j] = tmp;
    markDeckDirty(true);
    renderDeckPreview(hit.page, hit.b.id);
    CS.toast(dir < 0 ? '已上移一块' : '已下移一块');
  }
  // ================= PPT 式自由画布编辑 =================
  function canvasClamp(v, lo, hi) { return Math.max(lo, Math.min(hi, v)); }
  function canvasRound(v) { return Math.round(v * 10) / 10; }

  /// 画布交互：整块拖动摆位、八向缩放、双击改字；模型写 box 百分比
  function bindFreeCanvas(root, doc) {
    bindDeckBlockSelection(root);
    root.querySelectorAll('.dck-freepage > .dck-blk[data-bid]').forEach(function (blk) {
      const hit = findDeckBlockIn(doc, blk.dataset.bid);
      if (!hit) return;
      let dragging = false, moved = false, startX = 0, startY = 0, baseX = 0, baseY = 0, pageW = 1, pageH = 1;
      let prevSelect = '';
      blk.addEventListener('pointerdown', function (e) {
        if (e.button != null && e.button !== 0) return;
        if (e.target.closest && e.target.closest('.dck-h, [contenteditable="true"], input, textarea, select')) return;
        const page = blk.closest('.dck-freepage');
        if (!page) return;
        const pr = page.getBoundingClientRect();
        pageW = pr.width || 1; pageH = pr.height || 1;
        const bx = hit.b.box || {};
        baseX = Number(bx.x) || 0; baseY = Number(bx.y) || 0;
        startX = e.clientX; startY = e.clientY;
        dragging = true; moved = false;
        prevSelect = document.body.style.userSelect;
        document.body.style.userSelect = 'none';
        if (blk.setPointerCapture) { try { blk.setPointerCapture(e.pointerId); } catch (err) {} }
      });
      blk.addEventListener('pointermove', function (e) {
        if (!dragging) return;
        const dx = e.clientX - startX, dy = e.clientY - startY;
        if (!moved && Math.abs(dx) < 3 && Math.abs(dy) < 3) return;
        if (!moved) { pushUndo(); moved = true; blk.classList.add('dck-moving'); }
        e.preventDefault();
        const bx = hit.b.box || {};
        const w = Number(bx.w) || 60, h = Number(bx.h) || 16;
        const nx = canvasClamp(baseX + dx / pageW * 100, -w + 8, 92);
        const ny = canvasClamp(baseY + dy / pageH * 100, -h + 6, 94);
        hit.b.box = Object.assign({}, bx, { x: canvasRound(nx), y: canvasRound(ny) });
        blk.style.left = canvasRound(nx) + '%';
        blk.style.top = canvasRound(ny) + '%';
      });
      const finish = function (e) {
        if (!dragging) return;
        dragging = false;
        blk.classList.remove('dck-moving');
        document.body.style.userSelect = prevSelect;
        if (e && e.pointerId != null && blk.releasePointerCapture) { try { blk.releasePointerCapture(e.pointerId); } catch (err) {} }
        if (moved) { markDeckDirty(true); renderCanvasRail(); }
      };
      blk.addEventListener('pointerup', finish);
      blk.addEventListener('pointercancel', finish);
      ['nw', 'n', 'ne', 'w', 'e', 'sw', 's', 'se'].forEach(function (dir) { bindFreeResize(blk, hit, dir); });
      // 双击进入文字编辑（单击是选中/拖动）
      blk.addEventListener('dblclick', function (e) {
        const spans = blk.querySelectorAll('[data-edit]');
        if (!spans.length) return;
        e.preventDefault(); e.stopPropagation();
        spans.forEach(function (s) { s.setAttribute('contenteditable', 'true'); });
        const t = (e.target.closest && e.target.closest('[data-edit]')) || spans[0];
        t.focus();
        try {
          const r = document.createRange(); r.selectNodeContents(t); r.collapse(false);
          const sel = window.getSelection(); sel.removeAllRanges(); sel.addRange(r);
        } catch (err) {}
        if (!blk.__canvasEditOff) {
          blk.__canvasEditOff = function (ev) {
            if (ev.relatedTarget && blk.contains(ev.relatedTarget)) return;
            spans.forEach(function (s) { s.setAttribute('contenteditable', 'false'); });
          };
          blk.addEventListener('focusout', blk.__canvasEditOff);
        }
      });
    });
    if (!root.__canvasKeysBound) {
      root.__canvasKeysBound = true;
      document.addEventListener('keydown', canvasKeydown);
    }
  }

  /// 自由画布缩放手柄：全部按画布百分比运算（与文档流的 px 偏移版不同）
  function bindFreeResize(blk, hit, dir) {
    const handle = document.createElement('span');
    handle.className = 'dck-h';
    handle.dataset.dir = dir;
    let on = false, moved = false, sx = 0, sy = 0, bw = 0, bh = 0, bx = 0, by = 0, pw = 1, ph = 1, prevSelect = '';
    handle.addEventListener('mousedown', function (e) { e.stopPropagation(); });
    handle.addEventListener('click', function (e) { e.stopPropagation(); });
    handle.addEventListener('pointerdown', function (e) {
      if (e.button != null && e.button !== 0) return;
      const page = blk.closest('.dck-freepage');
      if (!page) return;
      e.preventDefault(); e.stopPropagation();
      const pr = page.getBoundingClientRect();
      pw = pr.width || 1; ph = pr.height || 1;
      const br = blk.getBoundingClientRect();
      const box = hit.b.box || {};
      bw = Number(box.w) > 0 ? Number(box.w) : br.width / pw * 100;
      bh = Number(box.h) > 0 ? Number(box.h) : br.height / ph * 100;
      bx = Number(box.x) || 0; by = Number(box.y) || 0;
      sx = e.clientX; sy = e.clientY;
      on = true; moved = false;
      prevSelect = document.body.style.userSelect;
      document.body.style.userSelect = 'none';
      if (handle.setPointerCapture) { try { handle.setPointerCapture(e.pointerId); } catch (err) {} }
    });
    handle.addEventListener('pointermove', function (e) {
      if (!on) return;
      const dx = e.clientX - sx, dy = e.clientY - sy;
      if (!moved && Math.abs(dx) < 2 && Math.abs(dy) < 2) return;
      if (!moved) { pushUndo(); moved = true; }
      e.preventDefault();
      const dxp = dx / pw * 100, dyp = dy / ph * 100;
      let w = bw, h = bh, x = bx, y = by;
      if (dir.indexOf('e') >= 0) w += dxp;
      if (dir.indexOf('w') >= 0) { w -= dxp; x += dxp; }
      if (dir.indexOf('s') >= 0) h += dyp;
      if (dir.indexOf('n') >= 0) { h -= dyp; y += dyp; }
      w = canvasClamp(w, 5, 150); h = canvasClamp(h, 4, 150);
      x = canvasClamp(x, -90, 99); y = canvasClamp(y, -90, 99);
      hit.b.box = { x: canvasRound(x), y: canvasRound(y), w: canvasRound(w), h: canvasRound(h) };
      blk.style.left = canvasRound(x) + '%';
      blk.style.top = canvasRound(y) + '%';
      blk.style.width = canvasRound(w) + '%';
      if (hit.b.type === 'image') { blk.style.height = canvasRound(h) + '%'; blk.style.minHeight = ''; }
      else blk.style.minHeight = canvasRound(h) + '%';
    });
    const finish = function (e) {
      if (!on) return;
      on = false;
      document.body.style.userSelect = prevSelect;
      if (e && e.pointerId != null && handle.releasePointerCapture) { try { handle.releasePointerCapture(e.pointerId); } catch (err) {} }
      if (moved) { markDeckDirty(true); renderCanvasRail(); }
    };
    handle.addEventListener('pointerup', finish);
    handle.addEventListener('pointercancel', finish);
    blk.appendChild(handle);
  }

  function canvasKeydown(e) {
    if (!canvasMode || $('deckPreviewWrap').classList.contains('hidden')) return;
    if (e.target.closest && e.target.closest('input, textarea, select, [contenteditable="true"]')) return;
    if (e.key === 'Escape') { clearPreviewSelection(); return; }
    const hit = currentPreviewBlock();
    if (!hit) return;
    if (e.key === 'Delete' || e.key === 'Backspace') { e.preventDefault(); deleteCanvasBlock(hit); return; }
    const step = e.shiftKey ? 1 : 0.2;
    const mv = { ArrowLeft: [-step, 0], ArrowRight: [step, 0], ArrowUp: [0, -step], ArrowDown: [0, step] }[e.key];
    if (!mv) return;
    e.preventDefault();
    pushUndo();
    const bx = hit.b.box || {};
    hit.b.box = Object.assign({}, bx, {
      x: canvasRound(canvasClamp((Number(bx.x) || 0) + mv[0], -90, 99)),
      y: canvasRound(canvasClamp((Number(bx.y) || 0) + mv[1], -90, 99))
    });
    markDeckDirty(true);
    renderDeckPreview(hit.page, hit.b.id);
  }

  function deleteCanvasBlock(hit) {
    pushUndo();
    hit.arr.splice(hit.index, 1);
    clearPreviewSelection();
    markDeckDirty(true);
    renderDeckPreview(previewPage);
    CS.toast('已删除块（Ctrl+Z 可撤销）');
  }

  const CANVAS_DEFAULT_BOX = {
    title: { x: 8, y: 6, w: 84, h: 12 },
    text: { x: 10, y: 22, w: 60, h: 16 },
    image: { x: 30, y: 22, w: 40, h: 42 },
    single: { x: 20, y: 18, w: 60, h: 42 },
    multi: { x: 20, y: 18, w: 60, h: 46 },
    fill: { x: 20, y: 25, w: 60, h: 22 },
    qa: { x: 15, y: 18, w: 70, h: 44 },
    note: { x: 8, y: 72, w: 84, h: 16 }
  };
  function canvasInsert(type) {
    const doc = previewDocFor();
    const pg = doc && doc.pages ? doc.pages[previewPage] : null;
    if (!pg) return;
    pushUndo();
    const b = newBlock(type);
    b.box = Object.assign({}, CANVAS_DEFAULT_BOX[type] || CANVAS_DEFAULT_BOX.text);
    if (pg.layout !== 'free') {
      // 流式页就地转 free：先给已有块按顺序兜底摆位，避免全部叠在默认坐标
      pg.layout = 'free';
      fixFreeBoxes(pg);
    }
    pg.blocks.push(b);
    markDeckDirty(true);
    renderDeckPreview(previewPage, b.id);
    syncDeckLayoutBtn();
    if (type !== 'title' && type !== 'text' && type !== 'note') {
      const hit = findPreviewBlock(b.id);
      if (hit) openCanvasProps(hit);
    }
  }

  /// 左侧页缩略图栏：真实渲染的迷你页（cqw 自动缩放），点击切页，支持增删复制排序
  function renderCanvasRail() {
    const rail = $('deckCanvasRail');
    const doc = previewDocFor();
    if (!rail || !doc) return;
    rail.innerHTML = '';
    (doc.pages || []).forEach(function (pg, i) {
      const item = document.createElement('div');
      item.className = 'dcr-item' + (i === previewPage ? ' on' : '');
      const wrap = document.createElement('div');
      wrap.className = 'dcr-thumbwrap';
      const thumb = document.createElement('div');
      thumb.className = 'dcr-thumb';
      thumb.innerHTML = deckHtml({ v: 2, theme: doc.theme, pages: [pg] }, 'stage');
      thumb.querySelectorAll('[data-dck-page]').forEach(function (p) { p.hidden = false; });
      wrap.appendChild(thumb);
      // 页操作按钮悬浮在缩略图右上角（hover/选中时显现），页码角标左下角
      const bar = document.createElement('div');
      bar.className = 'dcr-bar';
      bar.innerHTML =
        '<button type="button" data-a="up" title="上移这一页">↑</button>' +
        '<button type="button" data-a="down" title="下移这一页">↓</button>' +
        '<button type="button" data-a="dup" title="复制这一页">⧉</button>' +
        '<button type="button" data-a="del" title="删除这一页">×</button>';
      wrap.appendChild(bar);
      const num = document.createElement('span');
      num.className = 'dcr-n';
      num.textContent = 'P' + (i + 1);
      wrap.appendChild(num);
      item.appendChild(wrap);
      item.addEventListener('click', function (e) {
        const a = e.target.closest ? e.target.closest('[data-a]') : null;
        if (a) { railAction(a.dataset.a, i); return; }
        gotoCanvasPage(i);
      });
      rail.appendChild(item);
    });
    const add = document.createElement('button');
    add.type = 'button';
    add.className = 'dcr-add';
    add.textContent = '＋ 加页';
    add.onclick = function () {
      const d = previewDocFor();
      pushUndo();
      const free = deckLayout() === 'free';
      const tb = newBlock('title');
      if (free) tb.box = { x: 8, y: 6, w: 84, h: 12 };
      d.pages.push(Object.assign({ id: uid(), title: '第 ' + (d.pages.length + 1) + ' 页', blocks: [tb] }, free ? { layout: 'free' } : {}));
      markDeckDirty(true);
      gotoCanvasPage(d.pages.length - 1);
      renderDeckPreview(previewPage);
    };
    rail.appendChild(add);
  }
  function gotoCanvasPage(i) {
    const box = $('deckPreview');
    const pager = box.__deckPager;
    if (pager) pager.show(i);
    previewPage = i;
    clearPreviewSelection();
    renderCanvasRail();
    syncDeckLayoutBtn();
  }
  async function railAction(a, i) {
    const doc = previewDocFor();
    const pages = doc.pages;
    if (a === 'up' && i > 0) {
      pushUndo();
      const t = pages[i]; pages[i] = pages[i - 1]; pages[i - 1] = t;
      markDeckDirty(true); renderDeckPreview(i - 1);
    } else if (a === 'down' && i < pages.length - 1) {
      pushUndo();
      const t = pages[i]; pages[i] = pages[i + 1]; pages[i + 1] = t;
      markDeckDirty(true); renderDeckPreview(i + 1);
    } else if (a === 'dup') {
      pushUndo();
      const copy = JSON.parse(JSON.stringify(pages[i]));
      copy.id = uid();
      copy.title = (copy.title || '') + ' 副本';
      (function reid(arr) {
        (arr || []).forEach(function (b) {
          b.id = uid();
          if (Array.isArray(b.cols)) b.cols.forEach(reid);
        });
      })(copy.blocks);
      pages.splice(i + 1, 0, copy);
      markDeckDirty(true); renderDeckPreview(i + 1);
    } else if (a === 'del') {
      if (pages.length <= 1) { CS.toast('至少保留一页'); return; }
      if (!(await CS.confirm({ title: '删除这一页', body: '删除「' + (pages[i].title || 'P' + (i + 1)) + '」及这一页的所有内容？', okText: '删除', danger: true }))) return;
      pushUndo();
      pages.splice(i, 1);
      markDeckDirty(true);
      renderDeckPreview(Math.min(i, pages.length - 1));
    }
  }

  /// 顶部工具栏的块样式控件：跟随当前选中块
  function syncCanvasStyleUI() {
    const hit = currentPreviewBlock();
    const st = hit ? (hit.b.style || {}) : {};
    ['dcbSize', 'dcbColor', 'dcbAlign', 'dcbLayerUp', 'dcbLayerDown', 'dcbDel', 'dcbProps'].forEach(function (id) {
      const el = $(id); if (el) el.disabled = !hit;
    });
    if (!hit) return;
    $('dcbSize').value = st.size || '';
    $('dcbColor').value = st.color || '#1f2937';
    $('dcbAlign').value = st.align || '';
  }
  function applyCanvasStyle(key, val) {
    const hit = currentPreviewBlock();
    if (!hit) return;
    pushUndo();
    hit.b.style = hit.b.style || {};
    if (val === '' || val == null) delete hit.b.style[key];
    else hit.b.style[key] = val;
    markDeckDirty(true);
    renderDeckPreview(hit.page, hit.b.id);
  }

  /// 右侧「内容设置」：复用编辑器的单块卡片（题目选项/答案/图片地址等都在这里改）
  function openCanvasProps(hit) {
    canvasPropsRef = hit.b;
    const body = $('dcpBody');
    body.innerHTML = '';
    body.appendChild(buildBlockCard(hit.b, hit.index, hit.arr, false));
    $('deckCanvasProps').classList.remove('hidden');
  }
  function closeCanvasProps() {
    canvasPropsRef = null;
    const p = $('deckCanvasProps');
    if (p) p.classList.add('hidden');
    const body = $('dcpBody');
    if (body) body.innerHTML = '';
  }

  /// 文档流 → 自由画布：按 1280px 宽渲染一遍，量出每个顶层块的实际位置写成百分比 box。
  /// 学生版按学生样貌量、教师版按教师样貌量，两版各自保真。
  async function convertDeckToFree() {
    const meas = document.createElement('div');
    meas.style.cssText = 'position:fixed;left:-99999px;top:0;width:1280px;visibility:hidden;';
    document.body.appendChild(meas);
    try {
      const pairs = [[deckRoot, 'student'], [deckTeacher, 'teacher']];
      for (let pi = 0; pi < pairs.length; pi++) {
        const doc = pairs[pi][0];
        if (!doc) continue;
        meas.innerHTML = '<style>.dck-blk{animation:none !important}</style>' + deckHtml(doc, pairs[pi][1]);
        // 图片在 free 里按块宽 100% 渲染，flow 里按 b.width%（默认 80）：
        // 测量前统一成 free 口径并让流式布局先重排，后续块的 y 才跟着图片实际高度走
        Array.prototype.forEach.call(meas.querySelectorAll('img.dck-img'), function (img) {
          img.style.width = '100%';
          img.style.height = 'auto';
        });
        // 等图片加载完再量，否则图片块高度量成 0；坏图/慢图 1.5s 封顶不卡死
        await Promise.all(Array.prototype.map.call(meas.querySelectorAll('img'), function (img) {
          if (img.complete) return Promise.resolve();
          return new Promise(function (res) { img.onload = img.onerror = res; setTimeout(res, 1500); });
        }));
        const pages = meas.querySelectorAll('[data-dck-page]');
        doc.pages.forEach(function (pg, i) {
          if (pg.layout === 'free') return; // 已经是自由页的保留原摆位
          const pel = pages[i];
          if (!pel) { pg.layout = 'free'; return; }
          pel.hidden = false;
          const pr = pel.getBoundingClientRect();
          const pw = pr.width || 1280;
          // 自由页是 16:9：y/h 必须以设计高度（宽×9/16）为分母，否则垂直比例失真。
          // 流式内容比设计高度更长时整体压缩 fit，避免块全挤在底边。
          const designH = pw * 9 / 16;
          const flowH = pr.height || designH;
          const vScale = flowH > designH ? designH / flowH : 1;
          pel.querySelectorAll(':scope > .dck-blk[data-bid]').forEach(function (el) {
            const hit = findDeckBlockIn(doc, el.dataset.bid);
            if (!hit) return;
            const r = el.getBoundingClientRect();
            hit.b.box = {
              x: canvasRound((r.left - pr.left) / pw * 100),
              y: canvasRound((r.top - pr.top) / designH * 100 * vScale),
              w: canvasRound(r.width / pw * 100),
              h: canvasRound(r.height / designH * 100 * vScale)
            };
            delete hit.b.pos;
          });
          pg.layout = 'free';
        });
        doc.pages.forEach(fixFreeBoxes);
      }
    } finally {
      meas.remove();
    }
  }
  function syncDeckLayoutBtn() {
    const btn = $('btnDeckLayout');
    if (btn) btn.textContent = '版式：' + (deckLayout() === 'free' ? '自由画布' : '文档流');
  }

  $('btnDeckCanvas').onclick = async function () {
    if (!deckRoot) return;
    if (deckLayout() !== 'free') {
      const ok = await CS.confirm({
        title: '转为自由画布',
        body: '这份课件还是文档流版式。转为自由画布后会按当前排版自动摆位，之后可以像 PPT 一样自由拖动每个块。学生端将按 16:9 整页等比缩放显示。',
        okText: '转换并进入画布'
      });
      if (!ok) return;
      pushUndo();
      await convertDeckToFree();
      syncDeckLayoutBtn();
      markDeckDirty(true);
    }
    showDeckPreview(deckMode, true);
  };
  $('btnDeckLayout').onclick = async function () {
    if (!deckRoot) return;
    if (deckLayout() === 'free') {
      const ok = await CS.confirm({
        title: '转回文档流',
        body: '块的摆位将被忽略（数据保留，可随时转回自由画布），内容按从上到下自动重排，学生手机端阅读更友好。',
        okText: '转回文档流'
      });
      if (!ok) return;
      pushUndo();
      [deckRoot, deckTeacher].forEach(function (doc) {
        if (doc) doc.pages.forEach(function (p) { delete p.layout; });
      });
    } else {
      const ok = await CS.confirm({
        title: '转为自由画布',
        body: '按当前排版自动摆位，之后可像 PPT 一样自由拖动。学生端将按 16:9 整页等比缩放显示。',
        okText: '转换'
      });
      if (!ok) return;
      pushUndo();
      await convertDeckToFree();
    }
    syncDeckLayoutBtn();
    renderDeckPages(); renderDeckBlocks(); markDeckDirty();
    if (canvasMode) renderDeckPreview(previewPage);
  };
  $('deckCanvasIns').querySelectorAll('[data-cb-ins]').forEach(function (btn) {
    btn.onclick = function () { canvasInsert(btn.dataset.cbIns); };
  });
  $('dcbSize').addEventListener('change', function () { applyCanvasStyle('size', Math.max(10, Math.min(120, Number(this.value) || 0)) || ''); });
  $('dcbColor').addEventListener('change', function () { applyCanvasStyle('color', this.value); });
  $('dcbAlign').addEventListener('change', function () { applyCanvasStyle('align', this.value); });
  $('dcbLayerUp').onclick = function () { movePreviewBlock(1); };
  $('dcbLayerDown').onclick = function () { movePreviewBlock(-1); };
  $('dcbDel').onclick = function () { const hit = currentPreviewBlock(); if (hit) deleteCanvasBlock(hit); };
  $('dcbProps').onclick = function () { const hit = currentPreviewBlock(); if (hit) openCanvasProps(hit); };
  $('dcpClose').onclick = function () { closeCanvasProps(); };
  $('dcbSave').onclick = function () { flushDeckInlineEdits(); $('btnDeckSave').click(); };

  /// 学生版预览本地判分：用编辑器里的标准答案，不发请求、不写统计
  function bindPreviewGrading(box) {
    const btn = box.querySelector('[data-dck-submit]');
    if (!btn) return;
    btn.onclick = function () { gradeDeckPreview(box); };
    const reset = document.createElement('button');
    reset.type = 'button';
    reset.className = 'dck-resetbtn';
    reset.textContent = '重做';
    reset.onclick = function () { renderDeckPreview(previewPage, previewSelected ? previewSelected.bid : null); };
    btn.parentNode.insertBefore(reset, btn.nextSibling);
  }
  /// 答对/答错反馈的统一卡片结构（教师预览与学生端共用样式）
  function deckMarkHtml(correct, fresh, preview) {
    const icon = correct ? '✓' : '×';
    let title, sub;
    if (correct) {
      title = fresh ? '回答正确！' : '上次答对了';
      sub = preview ? '预览判分 · 不计入统计' : (fresh ? '已记录本题作答 · 继续保持' : '可以重做再提交');
    } else {
      title = fresh ? '再想想' : '上次没答对';
      sub = preview ? '预览判分 · 可修改后重试' : '修改答案后可以重新提交';
    }
    return '<span class="dck-markicon">' + icon + '</span><span class="dck-marktext"><b>' +
      title + '</b><small>' + sub + '</small></span>';
  }
  function gradeDeckPreview(box) {
    const key = {};
    // 与后端 all_blocks 同口径：columns 子块里的题也参与判分
    (function walk(blocks) {
      (blocks || []).forEach(function (b) {
        if (b.type === 'single' || b.type === 'multi' || b.type === 'fill' || b.type === 'qa') key[b.id] = b;
        if (Array.isArray(b.cols)) b.cols.forEach(walk);
      });
    })((previewDocFor() && previewDocFor().pages || []).reduce(function (acc, pg) { return acc.concat(pg.blocks || []); }, []));
    let ok = 0, answered = 0, total = 0;
    // 只判当前可见页，统计口径与「本页」一致
    const vis = box.querySelector('.dck-page:not([hidden])') || box;
    vis.querySelectorAll('.dck-q[data-qid]').forEach(function (q) {
      total++;
      const b = key[q.dataset.qid];
      if (!b) return;
      const type = q.dataset.type || b.type;
      let correct = false, has = false;
      q.querySelectorAll('.dck-opt,.dck-fill').forEach(function (el) { el.classList.remove('dck-ok', 'dck-bad'); });
      q.classList.remove('dck-right', 'dck-wrong', 'dck-pop');
      const old = q.querySelector('.dck-mark');
      if (old) old.remove();
      if (type === 'single') {
        const r = q.querySelector('input[type=radio]:checked');
        has = !!r;
        correct = has && Number(r.value) === Number(b.answer);
        if (r) r.closest('label').classList.add(correct ? 'dck-ok' : 'dck-bad');
      } else if (type === 'multi') {
        const cs = q.querySelectorAll('input[type=checkbox]');
        const picked = [];
        cs.forEach(function (c) { if (c.checked) picked.push(Number(c.value)); });
        has = picked.length > 0;
        const want = (b.answer || []).slice().sort(function (a, c) { return a - c; });
        correct = has && picked.length === want.length && picked.every(function (v, i) { return v === want[i]; });
        cs.forEach(function (c) {
          if (!c.checked) return;
          c.closest('label').classList.add(want.indexOf(Number(c.value)) >= 0 ? 'dck-ok' : 'dck-bad');
        });
      } else if (type === 'qa') {
        const ta = q.querySelector('textarea.dck-qa');
        const v = ta ? ta.value.trim().toLowerCase().replace(/\s+/g, ' ') : '';
        has = !!v;
        const kws = (b.keywords || []).map(function (s) { return String(s).trim().toLowerCase(); }).filter(Boolean);
        correct = has && (kws.length === 0 || kws.every(function (k) { return v.indexOf(k) >= 0; }));
        if (ta && has) ta.classList.add(correct ? 'dck-ok' : 'dck-bad');
      } else {
        const inp = q.querySelector('input[type=text]');
        const v = inp ? inp.value.trim().toLowerCase().replace(/\s+/g, ' ') : '';
        has = !!v;
        const accepts = String(b.answer || '').split(/[|\r\n]+/).map(function (s) { return s.trim().toLowerCase().replace(/\s+/g, ' '); }).filter(Boolean);
        correct = has && accepts.indexOf(v) >= 0;
        if (inp && has) inp.classList.add(correct ? 'dck-ok' : 'dck-bad');
      }
      if (!has) return;
      answered++;
      if (correct) ok++;
      q.classList.add(correct ? 'dck-right' : 'dck-wrong');
      if (correct) { void q.offsetWidth; q.classList.add('dck-pop'); }
      const tag = document.createElement('p');
      tag.className = 'dck-mark';
      tag.innerHTML = deckMarkHtml(correct, true, true);
      q.appendChild(tag);
    });
    const out = box.querySelector('.dck-result');
    if (out) out.textContent = '预览判分 · 答对 ' + ok + ' / ' + answered + ' 题（共 ' + total + ' 题）· 只是预览，不写入统计';
  }
  $('btnDeckPreviewT').onclick = function () { showDeckPreview('teacher'); };
  $('btnDeckPreviewS').onclick = function () { showDeckPreview('student'); };
  if ($('btnDeckLiveEdit')) {
    $('btnDeckLiveEdit').onclick = function () {
      flushDeckInlineEdits();
      deckLiveEdit = !deckLiveEdit;
      syncDeckLiveEditUI();
      renderDeckLivePreview();
    };
  }
  if ($('btnDeckLiveToggle')) {
    $('btnDeckLiveToggle').onclick = function () {
      deckLiveCollapsed = !deckLiveCollapsed;
      $('deckLiveBody').classList.toggle('collapsed', deckLiveCollapsed);
      this.textContent = deckLiveCollapsed ? '展开' : '收起';
      this.setAttribute('aria-expanded', deckLiveCollapsed ? 'false' : 'true');
      if (!deckLiveCollapsed) { flushDeckInlineEdits(); renderDeckLivePreview(); }
    };
  }
  $('btnDeckPreviewClose').onclick = closeDeckPreview;
  $('btnDeckPreviewEdit').onclick = function () {
    if (!previewEdit && previewMode !== deckMode) {
      CS.toast('请先在编辑器顶部切到' + (previewMode === 'teacher' ? '教师版' : '学生版') + '后再编辑预览');
      return;
    }
    flushDeckInlineEdits();
    previewEdit = !previewEdit;
    if (previewEdit) {
      previewAdjust = false;
      const wrap = $('deckPreviewWrap');
      wrap.classList.remove('adjusting');
      $('deckPreviewAdjust').classList.add('hidden');
      $('btnDeckPreviewAdjust').classList.remove('on');
      $('btnDeckPreviewAdjust').textContent = '预览调参';
      clearPreviewSelection();
    }
    syncPreviewEditUI();
    renderDeckPreview(previewPage, previewSelected ? previewSelected.bid : null);
  };
  $('btnDeckPreviewAdjust').onclick = function () {
    const wasEdit = previewEdit;
    if (wasEdit) flushDeckInlineEdits();
    if (!previewAdjust) {
      previewEdit = false;
      syncPreviewEditUI();
    }
    previewAdjust = !previewAdjust;
    const wrap = $('deckPreviewWrap');
    wrap.classList.toggle('adjusting', previewAdjust);
    this.classList.toggle('on', previewAdjust);
    this.textContent = previewAdjust ? (previewMode === 'student' ? '切回作答' : '关闭调参') : '预览调参';
    $('deckPreviewHint').textContent = previewHintText();
    if (wasEdit) renderDeckPreview(previewPage);
    if (!previewAdjust) {
      clearPreviewSelection();
      CS.toast(previewMode === 'student' ? '已切回作答模式' : '已退出预览调参');
    } else {
      CS.toast('调参模式：点预览里的块，在下方调动画和顺序');
    }
  };
  $('btnDeckReplay').onclick = function () {
    renderDeckPreview(previewPage, previewSelected ? previewSelected.bid : null);
  };
  $('dpaClose').onclick = clearPreviewSelection;
  $('dpaEdit').onclick = function () {
    const hit = currentPreviewBlock();
    if (!hit) return;
    const page = hit.page, index = hit.index;
    closeDeckPreview();
    deckPage = page;
    renderDeckPages();
    renderDeckBlocks();
    const card = document.querySelector('#deckBlocks .deckblock[data-idx="' + index + '"]');
    if (card) {
      card.scrollIntoView({ behavior: 'smooth', block: 'center' });
      card.classList.add('dck-edit-focus');
      setTimeout(function () { card.classList.remove('dck-edit-focus'); }, 1600);
    }
  };
  $('dpaAnim').onchange = applyPreviewAnim;
  $('dpaDelay').onchange = applyPreviewAnim;
  $('dpaDur').onchange = applyPreviewAnim;
  $('dpaUp').onclick = function () { movePreviewBlock(-1); };
  $('dpaDown').onclick = function () { movePreviewBlock(1); };
  document.addEventListener('keydown', function (e) {
    if (e.isComposing) return;
    if (e.target.closest && e.target.closest('[contenteditable]')) return;
    if (e.key === 'Escape' && !$('deckPreviewWrap').classList.contains('hidden')) {
      e.preventDefault();
      // 画布里有选中块时 Esc 只取消选中，再按一次才关预览
      if (canvasMode && currentPreviewBlock()) clearPreviewSelection();
      else closeDeckPreview();
    }
  });

  let deckSaveBusy = false;
  $('btnDeckSave').onclick = async function () {
    if (deckSaveBusy) return;
    if (!cur) { CS.toast('请先在左侧列表选一门课'); return; }
    const title = $('deckTitle').value.trim();
    if (!title) { CS.toast('课件标题不能为空'); return; }
    // 输入法组合刚结束就点保存时，先把预览里未提交的编辑刷进模型
    flushDeckInlineEdits();
    await new Promise(function (resolve) { setTimeout(resolve, 0); });
    // 两次快速点击可能都跨过上方等待，恢复后再次检查请求锁。
    if (deckSaveBusy) return;
    flushDeckInlineEdits();
    const studentDoc = deckRoot;
    if (!studentDoc) { CS.toast('学生版内容为空，无法保存'); return; }
    // 第一次保存时自动从学生版生成教师版；之后教师版就是独立副本，不再覆盖。
    const teacherDoc = ensureTeacherDeck() || studentDoc;
    const teacherHtml = deckHtml(teacherDoc, 'teacher');
    const studentHtml = deckHtml(studentDoc, 'student');
    const publishingDraft = !!(deckDraftPublish && deckEditingId);
    // 教师确认发布后去掉连接器的 aiDraft 标记，让它变成普通已发布课件。
    const editorBase = publishingDraft ? Object.assign({}, studentDoc) : studentDoc;
    if (publishingDraft) delete editorBase.aiDraft;
    const editorJson = JSON.stringify(Object.assign({}, editorBase, {
      teacher: { pages: teacherDoc.pages }
    }));
    const lessonId = $('deckLesson').value || null;
    deckSaveBusy = true;
    const saveButton = $('btnDeckSave');
    const dockButton = $('btnEditorSave');
    const originalSaveText = saveButton.textContent;
    saveButton.disabled = true;
    if (dockButton) dockButton.disabled = true;
    saveButton.textContent = '保存中…';
    const savedKey = draftKey;
    const savedRevision = deckEditRevision;
    try {
      if (deckEditingId) {
        const patchBody = {
          title: title, lesson_id: lessonId, content: teacherHtml, student_content: studentHtml, editor_json: editorJson
        };
        if (publishingDraft) patchBody.visible = true;
        await CS.patch('/api/teacher/materials/' + deckEditingId, patchBody);
      } else {
        const created = await CS.post('/api/teacher/courses/' + cur.id + '/pages', {
          lesson_id: lessonId, title: title,
          content: teacherHtml, student_content: studentHtml, editor_json: editorJson
        });
        if (savedKey === draftKey && created && created.id) deckEditingId = created.id;
      }
      if (savedKey !== draftKey) return;
      if (savedRevision !== deckEditRevision) {
        scheduleDraft();
        CS.toast('已保存本次提交的版本；保存期间的新改动仍保留，请再次保存');
        return;
      }
      if (publishingDraft) {
        CS.toast('已发布：学生对这份课件可见了');
      } else {
        CS.toast('已保存：学生版已生成对应教师版，两版可分别修改');
      }
      clearDraft();
      deckDirty = false;
      const savedState = $('deckEditState');
      if (savedState) { savedState.textContent = publishingDraft ? '已发布' : '已保存'; savedState.className = 'saved'; }
      closeDeckEditor();
      await loadTeaching();
    } catch (e) {
      // 保留本地草稿，用户可修复后重试，不因保存失败丢失内容。
      if (savedKey === draftKey) scheduleDraft();
      const state = $('deckEditState');
      if (state) { state.textContent = '保存失败 · 草稿已保留'; state.className = 'unsaved'; }
      CS.toast('保存失败，草稿已保留：' + e.message);
    } finally {
      deckSaveBusy = false;
      saveButton.disabled = false;
      saveButton.textContent = originalSaveText;
      if (dockButton) dockButton.disabled = false;
    }
  };

  /// 统计表 HTML（编辑器内嵌与弹窗共用）
  async function buildDeckStatsHtml(materialId) {
    const d = await CS.api('/api/teacher/materials/' + materialId + '/answers');
    if (!d.questions || !d.questions.length) return '<div class="empty">这份课件还没有题目</div>';
    const typeLabel = { single: '单选', multi: '多选', fill: '填空' };
    const rows = d.questions.map(function (q, i) {
      const rate = q.total ? Math.round(q.correct * 100 / q.total) : 0;
      return '<tr><td>' + (i + 1) + '</td><td>' + CS.esc(q.question || '（未填题干）') + '</td><td>' +
        CS.esc(typeLabel[q.type] || q.type) + '</td><td class="num">' + q.total + '</td>' +
        '<td class="num">' + q.correct + '</td><td class="num">' + rate + '%</td></tr>';
    }).join('');
    const students = (d.students || []).map(function (s) {
      const right = (s.items || []).filter(function (x) { return x.correct; }).length;
      return '<tr><td>' + CS.esc(s.student_name) + '</td><td>' + CS.esc(s.student_key) + '</td>' +
        '<td class="num">' + right + ' / ' + d.questions.length + '</td></tr>';
    }).join('');
    return '<h3 style="margin-top:0">题目统计</h3>' +
      '<table class="mattable"><tr><th>#</th><th>题目</th><th>类型</th><th>作答</th><th>正确</th><th>正确率</th></tr>' + rows + '</table>' +
      '<h3>学生（' + (d.students || []).length + '）</h3>' +
      (students ? '<table class="mattable"><tr><th>姓名</th><th>学号</th><th>答对</th></tr>' + students + '</table>'
        : '<div class="empty">还没有学生提交</div>');
  }

  async function loadDeckStats(materialId, target) {
    const box = target || $('deckStats');
    box.classList.remove('hidden');
    box.innerHTML = '<div class="muted">读取中……</div>';
    try {
      box.innerHTML = await buildDeckStatsHtml(materialId);
    } catch (e) {
      box.innerHTML = '<div class="empty">加载失败：' + CS.esc(e.message) + '</div>';
    }
  }

  /// 从列表点「统计」只弹数据，不打开编辑器
  async function openStatsModal(m) {
    releasePreview();
    $('modalTitle').textContent = '作答统计 · ' + m.title;
    $('modalDownload').classList.add('hidden');
    $('modalDownload').onclick = null;
    $('modalBody').innerHTML = '<div class="pad" style="width:100%;background:#fff;overflow:auto"><div class="muted">读取中……</div></div>';
    $('modal').classList.add('show');
    try {
      const html = await buildDeckStatsHtml(m.id);
      $('modalBody').innerHTML = '<div class="pad" style="width:100%;background:#fff;overflow:auto">' + html + '</div>';
    } catch (e) {
      $('modalBody').innerHTML = '<div class="pad" style="width:100%;background:#fff"><div class="empty">加载失败：' + CS.esc(e.message) + '</div></div>';
    }
  }

  $('btnDeckStats').onclick = function () {
    if (!deckDirty && !deckEditingId) { CS.toast('请先保存课件，再查看作答统计'); return; }
    if (deckDirty) { CS.toast('先保存这次改动，统计才是最新的'); return; }
    loadDeckStats(deckEditingId);
  };

  // ---------------- 课堂看板 ----------------
  let boardTimer = null;
  let discOpen = false;

  function fillBoardLessons() {
    const sel = $('boardLesson');
    const keep = sel.value;
    sel.innerHTML = (lessons || []).map(function (l) {
      return '<option value="' + CS.esc(l.id) + '">' + CS.esc(l.title) + '</option>';
    }).join('') || '<option value="">（无课时）</option>';
    if (live && live.lesson_id && (lessons || []).some(function (l) { return l.id === live.lesson_id; })) {
      sel.value = live.lesson_id;
    } else if (keep && (lessons || []).some(function (l) { return l.id === keep; })) {
      sel.value = keep;
    }
  }

  function boardBar(pct, color) {
    const w = Math.max(0, Math.min(100, pct || 0));
    return '<div class="barbg"><div class="barfill" style="width:' + w + '%;background:' + color + '"></div></div>';
  }

  function renderBoard(b) {
    boardData = b;
    const stu = b.students || [];
    const missing = b.missing || [];
    const rosterTotal = b.roster_total || 0;
    let html = '<div class="boardstats">' +
      '<div class="stat"><b>' + stu.length + '</b><span>参与学生</span></div>' +
      '<div class="stat"><b>' + (rosterTotal || '—') + '</b><span>名单人数</span></div>' +
      '<div class="stat"><b>' + (b.completion || 0) + '%</b><span>整体完成度</span></div>' +
      '<div class="stat"><b>' + (b.accuracy || 0) + '%</b><span>整体正确率</span></div>' +
      '</div>';

    if (rosterTotal) {
      html += '<div class="boardmiss"><div class="bmh">未提交 ' + missing.length + ' 人' +
        (missing.length ? '' : '，全员已提交') + '</div>' +
        (missing.length
          ? '<div class="bmlist">' + missing.map(function (m) {
              return '<span class="bmchip">' + (m.student_name ? CS.esc(m.student_name) + ' · ' : '') +
                CS.esc(m.student_key) + '</span>';
            }).join('') + '</div>'
          : '<div class="bmempty">名单里的人都已经提交过了</div>') +
        '</div>';
    } else {
      html += '<div class="boardmiss"><div class="bmh">还没导入班级名单</div>' +
        '<div class="bmempty">导入名单后，这里会列出“谁还没提交、谁没来”。' +
        '<button class="btn small gray" data-roster-open style="margin-left:8px">导入名单</button></div></div>';
    }

    if (!stu.length) {
      html += '<div class="empty">这节课还没有学生提交作答</div>';
      $('boardPanel').innerHTML = html;
      bindBoardExtras();
      setBadge('tbBoard', missing.length, true);
      return;
    }
    html += stu.map(function (s) {
      return '<div class="boardcard">' +
        '<div class="bw"><b>' + CS.esc(s.student_name) + '</b><span class="muted">' + CS.esc(s.student_key) + '</span>' +
        '<span class="pct">答对 ' + s.correct + '/' + (s.total || 0) + '</span></div>' +
        '<div class="bline"><em>完成</em>' + boardBar(s.completion, '#0f5132') + '<span>' + (s.completion || 0) + '%</span></div>' +
        '<div class="bline"><em>正确</em>' + boardBar(s.accuracy, '#c9a227') + '<span>' + (s.accuracy || 0) + '%</span></div>' +
        '</div>';
    }).join('');

    const mats = b.materials || [];
    if (mats.length) {
      html += '<details class="boarddetail"><summary>逐题正确率（' + mats.length + ' 份课件）</summary>';
      mats.forEach(function (m) {
        html += '<h4 style="margin:14px 0 4px;font-size:13.5px">' + CS.esc(m.title) +
          ' <span class="muted" style="font-weight:400">' + (m.question_count || 0) + ' 题 · ' +
          (m.students || 0) + ' 人作答</span></h4>' +
          '<table class="mattable"><tr><th>#</th><th>题目</th><th>作答</th><th>正确</th><th>正确率</th></tr>' +
          (m.questions || []).map(function (q, i) {
            const rate = q.total ? Math.round(q.correct * 100 / q.total) : 0;
            return '<tr><td>' + (i + 1) + '</td><td>' + CS.esc(q.question || '（未填题干）') + '</td>' +
              '<td class="num">' + q.total + '</td><td class="num">' + q.correct + '</td>' +
              '<td class="num">' + rate + '%</td></tr>';
          }).join('') + '</table>';
      });
      html += '</details>';
    }
    $('boardPanel').innerHTML = html;
    bindBoardExtras();
    setBadge('tbBoard', missing.length, true);
  }

  function bindBoardExtras() {
    const b = $('boardPanel').querySelector('[data-roster-open]');
    if (b) b.onclick = openRoster;
  }

  // ---- 课程学生名单：班级自动成员只读，例外学生可编辑 ----
  let rosterCourseId = '';
  let rosterRequestSeq = 0;
  function rosterLines(students) {
    return (students || []).map(function (s) {
      return s.student_name ? s.student_key + ',' + s.student_name : s.student_key;
    }).join('\n');
  }
  async function openRoster() {
    if (!cur) return;
    const courseId = cur.id;
    const seq = ++rosterRequestSeq;
    rosterCourseId = courseId;
    $('rosterText').value = '';
    $('rosterText').disabled = true;
    $('rosterClassSummary').textContent = '正在读取关联班级成员……';
    $('rosterCount').textContent = '';
    $('rosterModal').classList.add('show');
    try {
      const d = await CS.api('/api/teacher/courses/' + courseId + '/roster');
      if (seq !== rosterRequestSeq || courseId !== cur.id) return;
      const classStudents = d.class_students || [];
      const exceptions = d.exception_students || [];
      $('rosterClassSummary').textContent = classStudents.length
        ? '关联班级自动成员：' + classStudents.length + ' 人（只读，随班级成员变化自动更新）'
        : '当前课程没有关联班级自动成员，可仅添加例外学生。';
      $('rosterText').value = rosterLines(exceptions);
      $('rosterText').disabled = false;
      updateRosterCount();
    } catch (e) {
      if (seq !== rosterRequestSeq || courseId !== cur.id) return;
      $('rosterClassSummary').textContent = '读取名单失败，未加载可编辑内容。';
      CS.toast('读取名单失败：' + e.message);
    }
    if (seq === rosterRequestSeq && courseId === cur.id) setTimeout(function () { $('rosterText').focus(); }, 50);
  }

  function closeRoster() {
    rosterRequestSeq++;
    rosterCourseId = '';
    $('rosterText').disabled = false;
    $('rosterModal').classList.remove('show');
  }

  function updateRosterCount() {
    const lines = $('rosterText').value.split(/\r?\n/).filter(function (x) { return x.trim(); });
    $('rosterCount').textContent = '共 ' + lines.length + ' 行';
  }

  $('btnRoster').onclick = openRoster;
  $('rosterClose').onclick = closeRoster;
  $('rosterCancel').onclick = closeRoster;
  $('rosterModal').onclick = function (e) { if (e.target === $('rosterModal')) closeRoster(); };
  $('rosterText').addEventListener('input', updateRosterCount);

  $('rosterSave').onclick = async function () {
    if (!cur || !rosterCourseId) return;
    const courseId = rosterCourseId;
    if (courseId !== cur.id) return CS.toast('课程已切换，请重新打开名单');
    $('rosterSave').disabled = true;
    try {
      const r = await CS.api('/api/teacher/courses/' + courseId + '/roster', {
        method: 'PUT',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ text: $('rosterText').value })
      });
      if (courseId !== cur.id) return CS.toast('课程已切换，保存结果请重新打开名单确认');
      CS.toast('例外名单已保存（' + (r.count || 0) + ' 人），班级自动成员不计入此数');
      closeRoster();
      await loadBoard();
      if (curTab === 'overview') renderOverview();
    } catch (e) {
      CS.toast('保存失败：' + e.message);
    } finally {
      $('rosterSave').disabled = false;
    }
  };

  async function loadBoard() {
    if (!cur) return;
    const lid = $('boardLesson').value;
    const url = '/api/teacher/courses/' + cur.id + '/board' + (lid ? '?lesson_id=' + encodeURIComponent(lid) : '');
    try {
      renderBoard(await CS.api(url));
    } catch (e) {
      $('boardPanel').innerHTML = '<div class="empty">看板加载失败：' + CS.esc(e.message) + '</div>';
    }
  }

  $('btnBoardReload').onclick = function () { loadBoard(); };
  $('boardLesson').onchange = function () { loadBoard(); };

  // ---- 看板导出 CSV ----
  let boardData = null;

  function csvCell(v) {
    let s = String(v == null ? '' : v);
    // 防 Excel 公式注入：以 = + - @ 或制表/回车开头的单元格前置单引号转义
    if (/^[=+\-@\t\r]/.test(s)) s = "'" + s;
    return '"' + s.replace(/"/g, '""') + '"';
  }

  function buildBoardCsv() {
    if (!boardData) return '';
    const lid = $('boardLesson').value;
    const lesson = (lessons || []).find(function (l) { return l.id === lid; });
    const rows = [];
    rows.push(['课程', cur ? cur.title : '', '课时', lesson ? lesson.title : '（全部课时）',
      '导出时间', new Date().toLocaleString()]);
    rows.push(['参与学生', (boardData.students || []).length, '题目总数', boardData.total_questions || 0,
      '整体完成度(%)', boardData.completion || 0, '整体正确率(%)', boardData.accuracy || 0]);
    rows.push([]);
    rows.push(['学号', '姓名', '题目数', '已答', '答对', '完成度(%)', '正确率(%)']);
    (boardData.students || []).forEach(function (s) {
      rows.push([s.student_key, s.student_name, s.total || 0, s.answered || 0, s.correct || 0,
        s.completion || 0, s.accuracy || 0]);
    });
    const missing = boardData.missing || [];
    if ((boardData.roster_total || 0) > 0) {
      rows.push([]);
      rows.push(['未提交名单（名单 ' + boardData.roster_total + ' 人，未提交 ' + missing.length + ' 人）']);
      rows.push(['学号', '姓名']);
      missing.forEach(function (m) { rows.push([m.student_key, m.student_name || '']); });
    }
    return rows.map(function (r) { return r.map(csvCell).join(','); }).join('\r\n');
  }

  $('btnBoardCsv').onclick = function () {
    if (!boardData) { CS.toast('看板还没加载完，稍等一下再导出'); return; }
    const csv = '\ufeff' + buildBoardCsv();
    const lid = $('boardLesson').value;
    const lesson = (lessons || []).find(function (l) { return l.id === lid; });
    const name = ((cur ? cur.title : '课程') + '-' + (lesson ? lesson.title : '全部课时') + '-' +
      new Date().toISOString().slice(0, 10) + '.csv').replace(/[\\/:*?"<>|]/g, '_');
    const blob = new Blob([csv], { type: 'text/csv;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const a = document.createElement('a');
    a.href = url;
    a.download = name;
    document.body.appendChild(a);
    a.click();
    a.remove();
    setTimeout(function () { URL.revokeObjectURL(url); }, 3000);
    CS.toast('已导出 ' + name);
  };

  // ---------------- AI 试卷出题（教师端，使用学校配置） ----------------
  let deckExamAiBusy = false;
  let deckExamAiStatusSeq = 0;
  function updateDeckExamAiEntry(materialId) {
    const tools = $('deckExamAiTools');
    if (!tools) return;
    tools.classList.toggle('hidden', !(cur && materialId));
    if (!materialId) return;
    const badge = $('deckExamAiStatus');
    badge.textContent = '检查学校 AI…'; badge.classList.remove('on');
    const seq = ++deckExamAiStatusSeq;
    CS.api('/api/ai/status').then(function (d) {
      if (seq !== deckExamAiStatusSeq || deckEditingId !== materialId) return;
      badge.textContent = d.enabled ? ('本校 AI 已开启 · ' + (d.model || '')) : '本校 AI 未开启';
      badge.classList.toggle('on', !!d.enabled);
    }).catch(function (e) {
      if (seq !== deckExamAiStatusSeq || deckEditingId !== materialId) return;
      badge.textContent = e.message || '学校 AI 不可用'; badge.classList.remove('on');
    });
  }
  $('btnDeckExamAiGenerate').onclick = async function () {
    if (deckExamAiBusy || !cur || !deckEditingId) return;
    const topic = $('deckExamAiTopic').value.trim();
    const kinds = Array.from(document.querySelectorAll('.deck-ai-kind:checked')).map(function (el) { return el.value; });
    const count = parseInt($('deckExamAiCount').value, 10) || 5;
    if (!topic) { CS.toast('请先填写命题要求'); return; }
    if (!kinds.length) { CS.toast('请至少选择一种题型'); return; }
    if (!Number.isInteger(count) || count < 1 || count > 20) { CS.toast('题量需为 1–20 的整数'); return; }
    const requestCourseId = cur.id, requestMaterialId = deckEditingId, requestTitle = $('deckTitle').value.trim();
    deckExamAiBusy = true;
    const btn = $('btnDeckExamAiGenerate'), msg = $('deckExamAiMsg');
    btn.disabled = true; btn.textContent = '正在生成…'; msg.textContent = 'AI 正在阅读课件题目并命题，请稍候…';
    try {
      const d = await CS.post('/api/teacher/courses/' + requestCourseId + '/exams/generate-questions', {
        material_id: requestMaterialId, topic: topic, count: count, kinds: kinds
      });
      // 请求期间可能关闭/切换课件，旧结果不得写入另一门课或另一个草稿。
      if (cur.id !== requestCourseId || deckEditingId !== requestMaterialId || $('deckEditor').classList.contains('hidden')) {
        throw new Error('当前课件已切换，请重新生成');
      }
      const questions = d.questions || [];
      if (!questions.length) throw new Error('AI 没有返回题目');
      examPendingDoc = JSON.stringify({ v: 2, pages: [{ id: 'ai-page-1', title: 'AI 试卷草稿', blocks: questions }] });
      $('examTitle').value = requestTitle ? (requestTitle + ' · 随堂测验') : 'AI 随堂测验';
      $('examDuration').value = 30;
      $('examPaperState').textContent = 'AI 已生成 ' + questions.length + ' 道题，请逐题核对答案后保存';
      renderExamPreview(examPendingDoc);
      $('btnExamSave').disabled = false;
      $('examCreate').classList.remove('hidden');
      switchTab('exams');
      msg.textContent = '已生成 ' + questions.length + ' 题，已带到考试预览区';
      CS.toast('试卷草稿已生成，请核对后保存');
      $('examCreate').scrollIntoView({ behavior: 'smooth', block: 'start' });
    } catch (e) {
      msg.textContent = '生成失败：' + e.message;
      CS.toast('AI 出题失败：' + e.message);
    } finally {
      deckExamAiBusy = false; btn.disabled = false; btn.textContent = '生成试卷草稿';
    }
  };

  // ---------------- 考试（教师端） ----------------
  let examPendingDoc = null;
  const EXAM_KIND = { single: '单选', multi: '多选', fill: '填空', qa: '问答' };
  function examAnswerText(b) {
    if (b.type === 'single') return b.options && b.options[b.answer] != null ? b.options[b.answer] : '(未设)';
    if (b.type === 'multi') return (b.answer || []).map(i => b.options[i]).join('、') || '(未设)';
    if (b.type === 'fill') return b.answer || '(未设)';
    return (b.keywords && b.keywords.length) ? ('关键词: ' + b.keywords.join(' / ')) : '开放题';
  }
  function renderExamPreview(docJson) {
    let doc; try { doc = JSON.parse(docJson); } catch (e) { $('examPreview').innerHTML = ''; return; }
    const blocks = (doc.pages || []).flatMap(p => p.blocks || []).concat(doc.blocks || []);
    $('examPreview').innerHTML = blocks.map(function (b, i) {
      const opts = (b.options || []).map(function (o, j) { return String.fromCharCode(65 + j) + '. ' + o; }).join('　');
      return '<div class="exampq" data-exam-index="' + i + '"><span class="exampkind">' + (EXAM_KIND[b.type] || CS.esc(b.type)) + '</span>'
      + '<b>' + (i + 1) + '. ' + CS.esc(b.q || '') + '</b>'
      + (opts ? '<div class="muted">' + CS.esc(opts) + '</div>' : '')
      + '<div class="muted">答案: ' + CS.esc(examAnswerText(b)) + '</div>'
      + '<button class="btn small gray exam-edit-btn" type="button" data-edit-index="' + i + '">编辑本题</button></div>';
    }).join('') || '<div class="empty">未识别到题目</div>';
    $('examPreview').querySelectorAll('.exam-edit-btn').forEach(function (btn) {
      btn.onclick = function () { editExamQuestion(parseInt(btn.dataset.editIndex, 10)); };
    });
  }
  function editExamQuestion(index) {
    if (!examPendingDoc) return;
    let doc;
    try { doc = JSON.parse(examPendingDoc); } catch (e) { return; }
    const blocks = (doc.pages || []).flatMap(p => p.blocks || []).concat(doc.blocks || []);
    const b = blocks[index];
    if (!b) return;
    const card = $('examPreview').querySelector('[data-exam-index="' + index + '"]');
    if (!card || card.querySelector('.exam-edit-grid')) return;
    card.classList.add('editing');
    const form = document.createElement('div');
    form.className = 'exam-edit-grid';
    const q = document.createElement('textarea'); q.className = 'input'; q.value = b.q || ''; q.rows = 2;
    const opts = document.createElement('textarea'); opts.className = 'input'; opts.value = (b.options || []).join('\n'); opts.rows = Math.max(2, (b.options || []).length);
    opts.placeholder = '选项每行一项（单选/多选必填）';
    const ans = document.createElement('input'); ans.className = 'input';
    ans.value = b.type === 'multi' ? JSON.stringify(b.answer || []) : (b.answer == null ? '' : String(b.answer));
    ans.placeholder = b.type === 'single' ? '正确选项下标，从 0 开始' : (b.type === 'multi' ? '例如 [0,2]' : (b.type === 'fill' ? '可接受答案，多个用 | 分隔' : '参考答案'));
    const kw = document.createElement('input'); kw.className = 'input'; kw.value = (b.keywords || []).join(' | ');
    kw.placeholder = '问答题评分关键词，多个用 | 分隔；留空为开放题';
    const actions = document.createElement('div');
    actions.style.cssText = 'display:flex;gap:8px;margin-top:4px';
    const save = document.createElement('button'); save.type = 'button'; save.className = 'btn small'; save.textContent = '保存本题';
    const cancel = document.createElement('button'); cancel.type = 'button'; cancel.className = 'btn small gray'; cancel.textContent = '取消';
    actions.append(save, cancel);
    form.append(q);
    if (b.type === 'single' || b.type === 'multi') form.append(opts);
    form.append(ans);
    if (b.type === 'qa') form.append(kw);
    form.append(actions); card.appendChild(form);
    save.onclick = function () {
      const nextQ = q.value.trim();
      if (!nextQ) { CS.toast('题干不能为空'); return; }
      const next = Object.assign({}, b, { q: nextQ });
      if (b.type === 'single' || b.type === 'multi') {
        next.options = opts.value.split('\n').map(function (s) { return s.trim(); }).filter(Boolean);
        if (next.options.length < 2) { CS.toast('至少需要两个选项'); return; }
        if (b.type === 'single') {
          const n = Number(ans.value.trim());
          if (!Number.isInteger(n) || n < 0 || n >= next.options.length) { CS.toast('单选答案下标无效'); return; }
          next.answer = n;
        } else {
          let a;
          try { a = JSON.parse(ans.value.trim()); } catch (e) { CS.toast('多选答案格式应为数组，例如 [0,2]'); return; }
          if (!Array.isArray(a) || a.length < 2 || a.some(function (n) { return !Number.isInteger(n) || n < 0 || n >= next.options.length; }) || new Set(a).size !== a.length) { CS.toast('多选答案需为至少两个不重复的有效下标'); return; }
          next.answer = a;
        }
      } else if (b.type === 'fill') {
        if (!ans.value.trim()) { CS.toast('填空答案不能为空'); return; }
        next.answer = ans.value.trim();
      } else {
        if (!ans.value.trim()) { CS.toast('问答参考答案不能为空'); return; }
        next.answer = ans.value.trim();
        next.keywords = kw.value.split('|').map(function (s) { return s.trim(); }).filter(Boolean);
      }
      blocks[index] = next;
      examPendingDoc = JSON.stringify(doc);
      renderExamPreview(examPendingDoc);
      CS.toast('已更新第 ' + (index + 1) + ' 题');
    };
    cancel.onclick = function () { card.classList.remove('editing'); form.remove(); };
    q.focus();
  }

  async function loadExams() {
    const wrap = $('examList');
    wrap.innerHTML = '<div class="empty">加载中…</div>';
    try {
      const d = await CS.api('/api/teacher/courses/' + cur.id + '/exams');
      const list = d.exams || [];
      $('examMeta').textContent = list.length ? ('共 ' + list.length + ' 场') : '';
      setBadge('tbExams', list.filter(e => e.status === 'open').length);
      if (!list.length) { wrap.innerHTML = '<div class="empty">还没有考试。点「新建考试」上传试卷自动出题。</div>'; return; }
      wrap.innerHTML = list.map(e => {
        const st = e.status === 'open' ? '<span class="exambadge open">开放中</span>'
          : e.status === 'closed' ? '<span class="exambadge closed">已关闭</span>'
          : '<span class="exambadge draft">草稿</span>';
        return '<div class="examcard" data-eid="' + e.id + '">'
          + '<div class="examhead"><b>' + CS.esc(e.title) + '</b>' + st + '</div>'
          + '<div class="muted">' + e.question_count + ' 题 · ' + e.duration_min + ' 分钟 · 已交 ' + e.submitted_count + ' 人</div>'
          + '<div class="examops">'
          + (e.status === 'open' ? '<button class="btn small gray" data-act="close">关闭</button>' : '<button class="btn small" data-act="open">开放</button>')
          + '<button class="btn small gray" data-act="subs">成绩</button>'
          + '<button class="btn small gray" data-act="del">删除</button>'
          + '</div></div>';
      }).join('');
      wrap.querySelectorAll('.examcard').forEach(card => {
        const eid = card.dataset.eid;
        card.querySelectorAll('[data-act]').forEach(b => {
          b.onclick = async () => {
            const act = b.dataset.act;
            try {
              if (act === 'open' || act === 'close') {
                await CS.patch('/api/teacher/exams/' + eid, { status: act === 'open' ? 'open' : 'closed' });
                loadExams();
              } else if (act === 'del') {
                if (await CS.confirm({ title: '删除考试', body: '删除后该场考试的学生成绩一并清除，确定？', danger: true })) {
                  await CS.del('/api/teacher/exams/' + eid);
                  curExamSubsId = '';
                  $('examSubs').classList.add('hidden');
                  $('btnExamAi').classList.add('hidden');
                  loadExams();
                }
              } else if (act === 'subs') { showExamSubs(eid); }
            } catch (err) { CS.toast('操作失败：' + err.message); }
          };
        });
      });
    } catch (e) { wrap.innerHTML = '<div class="empty">加载失败：' + CS.esc(e.message) + '</div>'; }
  }
  let curExamSubsId = '';
  async function openTeacherExamAiDialog(url, title) {
    const html = '<div class="head"><span class="t">' + CS.esc(title || 'AI 分析') + '</span></div>' +
      '<div class="pad">' +
        '<button class="dck-ai-btn teacher-ai-btn" type="button" id="teacherAiBtn">重新生成分析</button>' +
        '<div class="dck-ai-box teacher-ai-box" id="teacherAiBox" hidden></div>' +
      '</div>' +
      '<div class="dlg-actions"><button class="btn gray" type="button" id="teacherAiClose">关闭</button></div>';
    await CS._dlg(html, function (mask, close) {
      const btn = mask.querySelector('#teacherAiBtn');
      const box = mask.querySelector('#teacherAiBox');
      mask.querySelector('#teacherAiClose').onclick = function () { close(); };
      const run = async function () {
        box.hidden = false; box.classList.remove('err');
        box.innerHTML = '<div class="aihd"><span class="dck-ai-loading"></span> AI 正在分析，请稍候…</div>';
        btn.disabled = true;
        try {
          const d = await CS.post(url, {});
          if (!d.analysis) throw new Error('AI 没有返回分析内容');
          box.innerHTML = '<div class="aihd">AI 分析结果</div><div class="dck-ai-content"></div>';
          box.querySelector('.dck-ai-content').textContent = d.analysis;
        } catch (e) {
          box.classList.add('err');
          box.innerHTML = '<div class="aihd">分析失败</div>' + CS.esc((e && e.message) || '请稍后再试');
        } finally { btn.disabled = false; }
      };
      btn.onclick = run;
      run();
    });
  }
  async function showExamSubs(eid) {
    curExamSubsId = eid;
    const box = $('examSubs'); box.classList.remove('hidden');
    $('btnExamAi').classList.add('hidden');
    loadExams(); // 同步卡片上的“已交 N 人”
    $('examSubsBody').innerHTML = '<div class="empty">加载中…</div>';
    try {
      const d = await CS.api('/api/teacher/exams/' + eid + '/submissions');
      const subs = (d.submissions || []).filter(s => s.submitted_at);
      $('examSubsTitle').textContent = '成绩（' + subs.length + ' 人已交）';
      $('examSubsBody').innerHTML = subs.length
        ? '<table class="examtable"><tr><th>学号</th><th>姓名</th><th>得分</th><th>用时截止</th><th>交卷时间</th><th>AI 评分建议</th></tr>'
          + subs.map(s => '<tr><td>' + CS.esc(s.student_key) + '</td><td>' + CS.esc(s.student_name) + '</td>'
            + '<td><b>' + s.score + '</b> / ' + s.total + (s.late ? ' <span class="exambadge closed">超时</span>' : '') + (s.auto_submitted ? ' <span class="exambadge draft">自动</span>' : '') + '</td>'
            + '<td>' + (s.late ? '是' : '否') + '</td>'
            + '<td>' + CS.esc((s.submitted_at || '').replace('T', ' ').slice(0, 19)) + '</td>'
            + '<td><button class="btn small gray" type="button" data-sub-ai="' + CS.esc(String(s.submission_id || '')) + '">主观题 AI 建议</button></td></tr>').join('')
          + '</table>'
        : '<div class="empty">还没有学生交卷</div>';
      if (subs.length) {
        $('examSubsBody').querySelectorAll('[data-sub-ai]').forEach(function (b) {
          b.onclick = function () {
            openTeacherExamAiDialog('/api/teacher/exams/' + encodeURIComponent(eid) + '/submissions/' + encodeURIComponent(b.dataset.subAi) + '/ai-analysis', '主观题 AI 评分建议');
          };
        });
        CS.api('/api/ai/status').then(function (st) {
          if (curExamSubsId !== eid) return;
          $('btnExamAi').classList.toggle('hidden', !st.enabled);
          if (st.enabled) $('btnExamAi').title = st.model ? '本校 AI 模型：' + st.model : '分析班级成绩';
        }).catch(function () { $('btnExamAi').classList.add('hidden'); });
      }
    } catch (e) { $('examSubsBody').innerHTML = '<div class="empty">加载失败：' + CS.esc(e.message) + '</div>'; }
  }
  $('btnExamReload').onclick = loadExams;
  $('btnExamAi').onclick = function () {
    if (!curExamSubsId) return;
    openTeacherExamAiDialog('/api/teacher/exams/' + encodeURIComponent(curExamSubsId) + '/ai-analysis', '班级考试 AI 分析');
  };
  $('btnExamSubsClose').onclick = () => { curExamSubsId = ''; $('examSubs').classList.add('hidden'); $('btnExamAi').classList.add('hidden'); };
  $('btnExamNew').onclick = () => {
    examPendingDoc = null;
    $('examTitle').value = ''; $('examDuration').value = 30;
    $('examPreview').innerHTML = ''; $('examPaperState').textContent = '支持 Word(.docx)/文本/图片；图片识别需管理员启用 AI';
    $('btnExamSave').disabled = true;
    $('examPreview').innerHTML = '';
    $('examCreate').classList.toggle('hidden');
  };
  $('btnExamCancel').onclick = () => $('examCreate').classList.add('hidden');
  $('btnExamPaper').onclick = () => $('examPaper').click();
  $('examPaper').onchange = async () => {
    const f = $('examPaper').files[0];
    if (!f) return;
    $('examPaperState').textContent = '上传中…';
    try {
      const fd = new FormData(); fd.append('file', f);
      const up = await CS.api('/api/teacher/courses/' + cur.id + '/files', { method: 'POST', body: fd });
      $('examPaperState').textContent = '识别中…';
      const pp = await CS.post('/api/teacher/courses/' + cur.id + '/exams/parse-paper', { file_id: up.id });
      examPendingDoc = pp.doc_json;
      renderExamPreview(pp.doc_json);
      $('examPaperState').textContent = '已识别 ' + pp.question_count + ' 题（' + f.name + '）';
      $('btnExamSave').disabled = pp.question_count === 0;
      if (!$('examTitle').value) $('examTitle').value = f.name.replace(/\.[^.]+$/, '');
    } catch (e) {
      $('examPaperState').textContent = '识别失败：' + e.message;
      examPendingDoc = null; $('btnExamSave').disabled = true;
    }
    $('examPaper').value = '';
  };
  $('btnExamSave').onclick = async () => {
    if (!examPendingDoc) return;
    try {
      await CS.post('/api/teacher/courses/' + cur.id + '/exams', {
        title: $('examTitle').value || '未命名考试',
        duration_min: parseInt($('examDuration').value, 10) || 30,
        doc_json: examPendingDoc,
      });
      $('examCreate').classList.add('hidden');
      examPendingDoc = null;
      CS.toast('考试已保存（草稿），点「开放」后学生可考');
      loadExams();
    } catch (e) { CS.toast('保存失败：' + e.message); }
  };

  // ---------------- 讨论区（教师端） ----------------
  let discMsgs = [];
  let discFilter = '';
  let discQuery = '';
  let discLimit = 30;
  let replyTarget = null;

  function discQuoteHtml(m) {
    if (!m.question_id && !m.question_text) return '';
    return '<div class="discq"><span class="tag">错题提问</span>' +
      '<span class="qt">' + CS.esc(m.question_text || ('题号 ' + (m.question_id || ''))) + '</span>' +
      (m.student_answer ? '<span class="qa">学生答案：' + CS.esc(m.student_answer) + '</span>' : '') +
      '</div>';
  }

  /// 被回复的那条消息的引用块（列表里找不到就说“已删除/更早的发言”）
  function discReplyQuoteHtml(m, byId) {
    if (!m.reply_to) return '';
    const src = byId[m.reply_to];
    const who = src ? src.student_name : '更早的发言';
    const text = src ? src.body : '（原发言已不在当前列表里）';
    return '<div class="discreplyto"><b>回复 ' + CS.esc(who) + '：</b><span class="rt">' +
      CS.esc(text) + '</span></div>';
  }

  function discStats() {
    const byId = {};
    discMsgs.forEach(function (m) { byId[m.id] = m; });
    const answered = {};
    discMsgs.forEach(function (m) {
      if (m.is_teacher && m.reply_to) answered[m.reply_to] = true;
    });
    const students = discMsgs.filter(function (m) { return !m.is_teacher; });
    const unreplied = students.filter(function (m) { return !answered[m.id]; });
    const asks = discMsgs.filter(function (m) { return !!(m.question_id || m.question_text); });
    return { byId: byId, answered: answered, students: students, unreplied: unreplied, asks: asks };
  }

  function renderDiscussion(d) {
    discOpen = !!d.open;
    discMsgs = d.messages || [];
    $('discState').innerHTML = (discOpen
      ? '<span style="color:#2f6b4f">已开放，学生可以发言</span>'
      : '<span style="color:#b07b1e">已关闭，学生看不到讨论区</span>');
    $('btnDiscToggle').textContent = discOpen ? '关闭讨论区' : '开放讨论区';
    const st = discStats();
    $('dfAll').textContent = String(st.students.length);
    $('dfUnreplied').textContent = String(st.unreplied.length);
    $('dfAsk').textContent = String(st.asks.length);
    setBadge('tbDisc', st.unreplied.length, true);
    renderDiscList();
  }

  function renderDiscList() {
    const box = $('discList');
    if (!box) return;
    const st = discStats();
    const q = discQuery.trim().toLowerCase();
    let list = discMsgs.filter(function (m) {
      if (discFilter === 'unreplied') return !m.is_teacher && !st.answered[m.id];
      if (discFilter === 'ask') return !!(m.question_id || m.question_text);
      return true;
    });
    if (q) {
      list = list.filter(function (m) {
        return (String(m.student_name) + ' ' + String(m.student_key) + ' ' + String(m.body) + ' ' +
          String(m.question_text || '')).toLowerCase().indexOf(q) >= 0;
      });
    }
    const total = list.length;
    const shown = list.slice(Math.max(0, total - discLimit));
    const hidden = total - shown.length;

    let html = '';
    if (hidden > 0) {
      html += '<div class="discmore"><button type="button" data-more="1">显示更早的 ' + hidden + ' 条</button></div>';
    }
    html += shown.length ? shown.map(function (m) {
      const badge = m.is_teacher ? '<em class="teachbadge">老师</em>' : '';
      const answered = st.answered[m.id];
      const stateTag = m.is_teacher ? ''
        : (answered ? '<span class="replied">已回复</span>' : '<span class="unreplied">未回复</span>');
      return '<div class="discmsg' + (m.is_teacher ? ' mine' : '') + '" data-id="' + m.id + '">' +
        '<div class="dh"><b>' + CS.esc(m.student_name) + '</b>' + badge + stateTag +
        '<span class="muted">' + (m.is_teacher ? '教师回复' : CS.esc(m.student_key)) + ' · ' +
        CS.fmtTime(m.created_at) + '</span></div>' +
        discReplyQuoteHtml(m, st.byId) +
        discQuoteHtml(m) +
        '<div class="db">' + CS.esc(m.body) + '</div>' +
        '<div class="dmfoot">' +
          (m.likes ? '<span class="likecount">👍 ' + m.likes + '</span>' : '<span></span>') +
          (m.is_teacher ? '' : '<button class="btn small gray" data-reply="' + m.id + '">回复</button>') +
          '<button class="btn small gray" data-dm="' + m.id + '">删除</button>' +
        '</div></div>';
    }).join('') : '<div class="empty">' +
      (q || discFilter ? '没有符合条件发言' : '还没有发言') + '</div>';

    const keepScroll = box.scrollTop;
    box.innerHTML = html;
    box.scrollTop = keepScroll;
    if (!keepScroll) box.scrollTop = box.scrollHeight;

    const more = box.querySelector('[data-more]');
    if (more) more.onclick = function () {
      discLimit += 50;
      renderDiscList();
      box.scrollTop = 0;
    };
    box.querySelectorAll('[data-reply]').forEach(function (b) {
      b.onclick = function () { setReplyTarget(+b.dataset.reply); };
    });
    box.querySelectorAll('[data-dm]').forEach(function (b) {
      b.onclick = async function () {
        const id = +b.dataset.dm;
        if (!(await CS.confirm({
          title: '删除发言', body: '删除这条发言？点赞也会一起清掉，且不可恢复。',
          okText: '删除', danger: true
        }))) return;
        try {
          await CS.del('/api/teacher/courses/' + cur.id + '/discussion/' + id);
          if (replyTarget && replyTarget.id === id) clearReplyTarget();
          CS.toast('已删除');
          await loadDiscussion();
        } catch (e) { CS.toast('删除失败：' + e.message); }
      };
    });
  }

  function setReplyTarget(id) {
    const m = discMsgs.find(function (x) { return x.id === id; });
    if (!m) return;
    replyTarget = m;
    const hint = $('discReplyHint');
    hint.classList.remove('hidden');
    hint.innerHTML = '<div class="discreplyto" style="margin:0 0 8px"><b>回复 ' +
      CS.esc(m.student_name) + '：</b><span class="rt">' + CS.esc(m.body) + '</span>' +
      '<button type="button" class="aqx" data-cancel-reply title="取消引用">×</button></div>';
    hint.querySelector('[data-cancel-reply]').onclick = clearReplyTarget;
    $('discReply').focus();
  }

  function clearReplyTarget() {
    replyTarget = null;
    const hint = $('discReplyHint');
    hint.classList.add('hidden');
    hint.innerHTML = '';
  }

  $('discReplyHint').addEventListener('click', function (e) {
    if (e.target.closest('[data-cancel-reply]')) clearReplyTarget();
  });

  document.querySelectorAll('.discfilter').forEach(function (b) {
    b.onclick = function () {
      discFilter = b.dataset.df || '';
      document.querySelectorAll('.discfilter').forEach(function (x) {
        x.classList.toggle('on', x === b);
      });
      discLimit = 30;
      renderDiscList();
    };
  });

  $('discSearch').addEventListener('input', CS.debounce(function () {
    discQuery = this.value || '';
    discLimit = 30;
    renderDiscList();
  }, 180));

  $('btnDiscReply').onclick = async function () {
    if (!cur) { CS.toast('请先选择课程'); return; }
    const body = $('discReply').value.trim();
    if (!body) { CS.toast('先写点什么再回复'); return; }
    $('btnDiscReply').disabled = true;
    try {
      const payload = { body: body };
      if (replyTarget) payload.reply_to = replyTarget.id;
      await CS.post('/api/teacher/courses/' + cur.id + '/discussion/reply', payload);
      $('discReply').value = '';
      clearReplyTarget();
      CS.toast('回复已发出');
      await loadDiscussion();
    } catch (e) { CS.toast('回复失败：' + e.message); }
    finally { $('btnDiscReply').disabled = false; }
  };

  async function loadDiscussion() {
    if (!cur) return;
    try {
      renderDiscussion(await CS.api('/api/teacher/courses/' + cur.id + '/discussion'));
    } catch (e) {
      $('discList').innerHTML = '<div class="empty">讨论区加载失败：' + CS.esc(e.message) + '</div>';
    }
  }

  $('btnDiscReload').onclick = function () { loadDiscussion(); };
  $('btnDiscToggle').onclick = async function () {
    if (!cur) { CS.toast('请先选择课程'); return; }
    try {
      const r = await CS.post('/api/teacher/courses/' + cur.id + '/discussion', { open: !discOpen });
      CS.toast(r.open ? '讨论区已开放，学生现在可以发言' : '讨论区已关闭');
      await loadDiscussion();
    } catch (e) { CS.toast('操作失败：' + e.message); }
  };

  // 看板与讨论区跟着课堂走：8 秒刷新一次，页面隐藏时跳过
  boardTimer = setInterval(function () {
    if (document.hidden || !cur) return;
    loadBoard();
    loadDiscussion();
  }, 8000);

  // ---- 上课控制 ----
  function liveClassChoices() {
    const out = [];
    const seen = {};
    courseClasses.filter(function (c) { return c.status === 'active'; }).forEach(function (c) {
      if (!c.id || seen[c.id]) return;
      seen[c.id] = 1;
      out.push({ id: c.id, name: c.class_name, count: c.student_count || 0, linked: true });
    });
    teacherClasses.filter(function (c) { return c.status === 'active'; }).forEach(function (c) {
      if (!c.id || seen[c.id]) return;
      seen[c.id] = 1;
      out.push({ id: c.id, name: c.class_name, count: c.student_count || 0, linked: false });
    });
    return out;
  }

  function renderLiveClassSelect() {
    const sel = $('liveClassSelect');
    if (!sel) return;
    const wanted = live && live.class_id ? live.class_id : liveClassId;
    const choices = liveClassChoices();
    sel.innerHTML = '<option value="">全班 / 整门课</option>' + choices.map(function (c) {
      return '<option value="' + CS.esc(c.id) + '">' + CS.esc(c.name) +
        ' · ' + c.count + ' 人' + (c.linked ? '' : ' · 未关联') + '</option>';
    }).join('');
    sel.value = choices.some(function (c) { return c.id === wanted; }) ? wanted : '';
    sel.disabled = !!live || !cur;
    sel.title = live ? '本次上课班级已锁定，下课后可重新选择'
      : (choices.length ? '选择本次上课的教学班级；未关联本课程的班级点开始上课时会自动关联到本课程' : '请先在「班级」页创建或关联教学班');
  }

  async function attachLiveClassIfNeeded() {
    liveClassId = $('liveClassSelect') ? $('liveClassSelect').value : '';
    if (!cur || !liveClassId) return false;
    if (courseClasses.some(function (c) { return c.id === liveClassId && c.status === 'active'; })) return false;
    const d = await CS.post('/api/teacher/courses/' + encodeURIComponent(cur.id) + '/classes', { class_id: liveClassId });
    courseClasses = d.classes || courseClasses;
    renderLiveClassSelect();
    renderCourseClasses();
    return true;
  }

  function renderLive() {
    const pill = $('livePill');
    const fb = $('floatBar');
    const bar = $('liveBar');
    if (bar) bar.classList.toggle('idle', !live);
    if ($('btnFollowLive')) $('btnFollowLive').disabled = true;
    renderLiveClassSelect();
    if (!live) {
      pill.classList.add('idle');
      $('livePillText').textContent = '当前没有进行中的课';
      $('liveState').textContent = '选择教学班级后点「开始上课」；上课期间可随时开关学生课件跟随';
      $('liveStep').textContent = '';
      $('btnFollowLive').checked = true;
      $('btnFollowLive').disabled = true;
      $('followToggle').title = '上课后可设置是否让学生自动跟随课件';
      if (fb) fb.classList.remove('show');
      $('btnRollCall').classList.add('hidden');
      $('btnStartLive').textContent = '开始上课';
      closeLiveStage();
      syncLiveAnswers();
      return;
    }
    pill.classList.remove('idle');
    const m = live.material;
    const followEnabled = live.follow_enabled !== false;
    const className = live.class_id ? ((courseClasses.find(function (c) { return c.id === live.class_id; }) || {}).class_name) : '全班 / 整门课';
    $('livePillText').textContent = '正在上课 · ' + className + ' · ' + (live.lesson_title || '未指定课时');
    $('liveState').innerHTML = '当前投屏：<b>' + CS.esc(m ? m.title : '（还没选课件，点下面课件的「投屏」）') + '</b>' +
      (followEnabled ? '<span class="muted"> · 学生自动跟随</span>' : '<span class="muted"> · 教师已暂停自动跟随</span>') +
      (live.stage_fullscreen ? '<span class="muted"> · 学生端全屏课件</span>' : '');
    $('btnFollowLive').checked = followEnabled;
    $('btnFollowLive').disabled = false;
    $('followToggle').title = followEnabled
      ? '关闭后学生保留当前课件，学生不能自行恢复跟随'
      : '开启后学生端会自动跟随你切换的课件';
    const list = liveList();
    const idx = list.findIndex(x => x.id === live.material_id);
    $('liveStep').textContent = list.length ? (Math.max(0, idx) + 1) + ' / ' + list.length : '';
    if (fb) {
      $('fbName').textContent = m ? m.title : '未选课件';
      fb.classList.add('show');
    }
    $('btnRollCall').classList.remove('hidden');
    $('btnStartLive').textContent = '全屏课件';
    if (!$('liveStage').classList.contains('hidden') && live.material && stageRenderedId !== live.material.id) renderStageContent();
    // 刷新/异常退出后残留的全屏标记：教师端当前并不在全屏大屏，自动收回，避免学生被锁在全屏课件。
    if (live.stage_fullscreen && $('liveStage').classList.contains('hidden')) setLiveStageFlag(false);
    syncLiveAnswers();
  }

  // ---------------- 上课全屏课件：导航栏自动填充标题 --------------
  const STAGE_FONT_DEFAULTS = { cover: 40, title: 30, body: 22, note: 14 };
  const STAGE_FONT_FIELDS = [['cover', 'sfCover'], ['title', 'sfTitle'], ['body', 'sfBody'], ['note', 'sfNote']];
  const STAGE_FONT_LIMITS = { cover: [20, 80], title: [16, 60], body: [12, 48], note: [9, 30] };
  function stageFontClamp(key, v) {
    const lim = STAGE_FONT_LIMITS[key] || [10, 80];
    const n = Math.round(Number(v));
    if (!isFinite(n)) return STAGE_FONT_DEFAULTS[key];
    return Math.max(lim[0], Math.min(lim[1], n));
  }
  function readStageFonts() {
    const out = Object.assign({}, STAGE_FONT_DEFAULTS);
    try {
      const raw = JSON.parse(localStorage.getItem('stageFontSizesV2') || '{}');
      STAGE_FONT_FIELDS.forEach(function (f) {
        if (raw && raw[f[0]] != null) out[f[0]] = stageFontClamp(f[0], raw[f[0]]);
      });
    } catch (e) {}
    return out;
  }
  let stageFonts = readStageFonts();
  function applyStageFonts() {
    const body = $('stageBody');
    STAGE_FONT_FIELDS.forEach(function (f) {
      const key = f[0];
      body.style.setProperty('--stage-' + key, stageFonts[key] + 'px');
      const input = $(f[1]);
      if (input) input.value = stageFonts[key];
    });
  }
  function saveStageFonts(patch) {
    Object.keys(patch).forEach(function (key) {
      if (STAGE_FONT_DEFAULTS[key] != null) stageFonts[key] = stageFontClamp(key, patch[key]);
    });
    try { localStorage.setItem('stageFontSizesV2', JSON.stringify(stageFonts)); } catch (e) {}
    applyStageFonts();
  }
  STAGE_FONT_FIELDS.forEach(function (f) {
    const input = $(f[1]);
    if (input) input.addEventListener('input', function () {
      if (String(this.value).trim() === '') return;
      const patch = {}; patch[f[0]] = this.value; saveStageFonts(patch);
    });
  });
  const stageFontBtn = $('stageFontBtn');
  const stageFontPanel = $('stageFontPanel');
  if (stageFontBtn && stageFontPanel) {
    stageFontBtn.onclick = function () {
      const open = stageFontPanel.classList.contains('hidden');
      stageFontPanel.classList.toggle('hidden', !open);
      this.setAttribute('aria-expanded', open ? 'true' : 'false');
      if (open) applyStageFonts();
    };
    const sfClose = $('sfClose');
    if (sfClose) sfClose.onclick = function () {
      stageFontPanel.classList.add('hidden');
      stageFontBtn.setAttribute('aria-expanded', 'false');
    };
    const sfReset = $('sfReset');
    if (sfReset) sfReset.onclick = function () {
      stageFonts = Object.assign({}, STAGE_FONT_DEFAULTS);
      try { localStorage.removeItem('stageFontSizesV2'); } catch (e) {}
      applyStageFonts();
    };
  }
  let stageRenderedId = '';
  let stageDoc = null;
  let stagePagerApi = null;
  let stageFramePagerCleanup = null;
  window.__AI_COURSE_TEACHER_STAGE__ = true;

  // 单文件互动课件没有结构化 deck 页面，由系统翻页栏通过 iframe 消息驱动内部 show()。
  function bindStageFramePager(frame, materialId) {
    let index = 0;
    let count = 1;
    let waiting = false;
    const send = function (action, extra) {
      waiting = true;
      frame.contentWindow.postMessage(Object.assign({type: 'ai-course-pager', action: action,
        materialId: materialId, teacher: true}, extra || {}), '*');
    };
    const api = {
      count: 1,
      index: function () { return index; },
      prev: function () { if (index > 0 && !waiting) send('prev'); },
      next: function () { if (index + 1 < count && !waiting) send('next'); },
      show: function (i) { if (i >= 0 && i < count && i !== index && !waiting) send('show', {index: i}); }
    };
    const onMessage = function (event) {
      const data = event.data;
      if (event.source !== frame.contentWindow || !data || data.type !== 'ai-course-pager-state') return;
      if (data.materialId && data.materialId !== materialId) return;
      if (event.origin !== location.origin && event.origin !== 'null') return;
      index = Math.max(0, Number(data.index) || 0);
      count = Math.max(1, Number(data.count) || 1);
      api.count = count;
      waiting = false;
      syncStagePager(index, count);
    };
    const onLoad = function () {
      waiting = false;
      send('state');
    };
    window.addEventListener('message', onMessage);
    frame.addEventListener('load', onLoad);
    frame.dataset.aiSystemPager = '1';
    send('state');
    stageFramePagerCleanup = function () {
      window.removeEventListener('message', onMessage);
      frame.removeEventListener('load', onLoad);
      delete frame.dataset.aiSystemPager;
    };
    return api;
  }
  function applyStagePagerTheme(deckDoc) {
    const th = (deckDoc && deckDoc.theme) || {};
    const pager = $('stagePager');
    if (!pager) return;
    const prev = th.pagerPrev || '上一页';
    const next = th.pagerNext || '下一页';
    $('stagePagePrev').textContent = prev;
    $('stagePageNext').textContent = next;
    $('stagePagePrev').setAttribute('aria-label', prev);
    $('stagePageNext').setAttribute('aria-label', next);
    pager.classList.toggle('stagepager--pill', th.pagerStyle === 'pill');
    pager.style.setProperty('--stagepager-accent', th.accent || '#0f5132');
  }
  function syncStagePager(idx, count) {
    const total = count || (stagePagerApi ? stagePagerApi.count : 1);
    const cur = (typeof idx === 'number' ? idx : (stagePagerApi ? stagePagerApi.index() : 0)) + 1;
    $('stagePageInd').textContent = cur + ' / ' + total;
    $('stagePagePrev').disabled = !stagePagerApi || cur <= 1;
    $('stagePageNext').disabled = !stagePagerApi || cur >= total;
    $('stageBody').scrollTop = 0;
    syncStageChoiceStats();
  }
  function stagePickFill(m) {
    const list = liveList().slice();
    if (m && !list.some(function (x) { return x.id === m.id; })) list.unshift(m);
    $('stagePick').innerHTML = list.map(function (x) {
      return '<option value="' + CS.esc(x.id) + '">' + CS.esc(x.title) + '</option>';
    }).join('');
    $('stagePick').value = m ? m.id : '';
  }
  function stageDeck(m) {
    if (!m || !m.editor_json) return null;
    try {
      const d = typeof m.editor_json === 'string' ? JSON.parse(m.editor_json) : m.editor_json;
      if (!d) return null;
      const root = normalizeDeck(d);
      const versionPicker = $('stageVersion');
      const wantsTeacher = versionPicker ? versionPicker.value === 'teacher' : deckMode === 'teacher';
      if (wantsTeacher && d.teacher) {
        const teacherDoc = normalizeDeck(d.teacher);
        teacherDoc.theme = root.theme;
        return teacherDoc;
      }
      return root;
    } catch (e) { return null; }
  }
  function stagePageIndex() {
    return stagePagerApi ? Math.max(0, stagePagerApi.index()) : 0;
  }
  function stageCurrentPage() {
    return stageDoc && stageDoc.pages ? stageDoc.pages[stagePageIndex()] : null;
  }
  function stageChoiceBlocks() {
    const page = stageCurrentPage();
    const out = [];
    // 与后端 all_blocks 同口径：columns 子块里的选择题也统计
    (function walk(blocks) {
      (blocks || []).forEach(function (b) {
        if (b.type === 'single' || b.type === 'multi') out.push(b);
        if (Array.isArray(b.cols)) b.cols.forEach(walk);
      });
    })((page && page.blocks) || []);
    return out;
  }
  function syncStageChoiceStats() {
    const btn = $('stageChoiceStats');
    if (!btn) return;
    const has = !!liveDeckMaterial() && stageChoiceBlocks().length > 0;
    btn.classList.toggle('hidden', !has);
    btn.title = has ? '统计当前页 ' + stageChoiceBlocks().length + ' 道选择题的作答' : '统计当前页选择题作答';
  }
  function closeStageStatsModal() {
    const modal = $('stageStatsModal');
    if (modal) modal.classList.remove('show');
  }
  async function refreshStageStatsModal() {
    const modal = $('stageStatsModal');
    if (!modal || !modal.classList.contains('show')) return;
    const m = liveDeckMaterial();
    const page = stageCurrentPage();
    const blocks = stageChoiceBlocks();
    if (!m || !page || !blocks.length) {
      $('stageStatsBody').innerHTML = '<div class="empty">当前页没有选择题</div>';
      return;
    }
    $('stageStatsTitle').textContent = '本页选择题统计 · P' + (stagePageIndex() + 1) + ' · ' + (page.title || '未命名页');
    $('stageStatsBody').innerHTML = '<div class="muted">读取中……</div>';
    try {
      const d = await CS.api('/api/teacher/materials/' + m.id + '/answers');
      const qMap = {};
      (d.questions || []).forEach(function (q) { qMap[String(q.qid || q.id)] = q; });
      const typeLabel = { single: '单选', multi: '多选' };
      const rows = blocks.map(function (b, i) {
        const q = qMap[String(b.id)] || {};
        const total = Number(q.total) || 0;
        const correct = Number(q.correct) || 0;
        const rate = total ? Math.round(correct * 100 / total) : 0;
        return '<tr><td>' + (i + 1) + '</td><td>' + CS.esc(q.question || b.q || '（未填题干）') + '</td>' +
          '<td>' + (typeLabel[b.type] || b.type) + '</td><td class="num">' + total + '</td>' +
          '<td class="num">' + correct + '</td><td class="num">' + rate + '%</td>' +
          '<td style="min-width:84px"><div style="height:6px;background:#e8efe9;border-radius:99px"><div style="height:6px;width:' + rate + '%;background:#2f6b4f;border-radius:99px"></div></div></td></tr>';
      }).join('');
      $('stageStatsBody').innerHTML =
        '<div class="muted" style="margin-bottom:10px">只统计当前页的选择题，数据与「作答统计」同一接口；不显示正确答案。更新 ' +
        new Date().toLocaleTimeString('zh-CN', { hour12: false }) + '</div>' +
        '<table class="mattable"><tr><th>#</th><th>题目</th><th>类型</th><th>已答</th><th>正确</th><th>正确率</th><th>正确率条</th></tr>' +
        rows + '</table>';
    } catch (e) {
      $('stageStatsBody').innerHTML = '<div class="empty">加载失败：' + CS.esc(e.message) + '</div>';
    }
  }
  async function openStageStatsModal() {
    if (!stageChoiceBlocks().length) { CS.toast('当前页没有选择题'); return; }
    $('stageStatsModal').classList.add('show');
    await refreshStageStatsModal();
  }
  function renderStageContent() {
    if (!live || !live.material) return;
    const m = live.material;
    const deckDoc = m.file && m.file.category === 'courseware' ? null : stageDeck(m);
    stageDoc = deckDoc;
    stagePickFill(m);
    // 标题优先显示"正在投的这份课件"，避免课时下拉切错时看着像投错了
    const _lt = live.lesson_title || '';
    const _mt = m.title || '';
    $('stageMeta').textContent = (_mt && _mt !== _lt ? (_lt ? _lt + ' · ' : '') + _mt : (_lt || _mt)) + (m.subject ? ' · ' + m.subject : '');
    let inner = '';
    if (deckDoc) {
      const versionPicker = $('stageVersion');
      const stageMode = versionPicker ? versionPicker.value : (deckMode === 'teacher' ? 'teacher' : 'student');
      inner = deckHtml(deckDoc, stageMode);
    } else {
      inner = m.student_content || m.content || '<div class="empty" style="margin:18px">这份课件没有可展示的页面内容</div>';
    }
    $('stageBody').innerHTML = '<div class="stagecanvas">' + inner + '</div>';
    normalizeDeckLabs($('stageBody'));
    applyStagePagerTheme(deckDoc);
    stagePagerApi = null;
    if (stageFramePagerCleanup) {
      stageFramePagerCleanup();
      stageFramePagerCleanup = null;
    }
    if (deckDoc) {
      stagePagerApi = bindDeckPager($('stageBody'));
      if (stagePagerApi) stagePagerApi.onChange = syncStagePager;
      const coverTitle = $('stageBody').querySelector('[data-dck-page="0"] .dck-title');
      if (coverTitle) coverTitle.classList.add('dck-cover');
    } else {
      const frame = $('stageBody').querySelector('iframe.liveframe[sandbox]');
      if (frame && m.file && m.file.kind === 'html') {
        frame.style.height = 'calc(100vh - 170px)';
        frame.style.minHeight = '520px';
        stagePagerApi = bindStageFramePager(frame, m.id);
      }
    }
    syncStagePager();
    applyStageFonts();
    $('stageBody').scrollTop = 0;
    stageRenderedId = m.id;
    const versionPicker = $('stageVersion');
    if (versionPicker) versionPicker.onchange = renderStageContent;
  }
  // 教师端进入/退出全屏大屏时同步给课堂会话，学生端轮询到后自动进入/退出全屏课件。
  function setLiveStageFlag(on) {
    if (!live || !live.session_id) return;
    const next = !!on;
    if (!!live.stage_fullscreen === next) return;
    const sid = live.session_id;
    live.stage_fullscreen = next;
    CS.patch('/api/teacher/sessions/' + encodeURIComponent(sid), { stage_fullscreen: next })
      .then(function (s) {
        if (live && live.session_id === s.session_id) live.stage_fullscreen = s.stage_fullscreen !== false;
      })
      .catch(function () {
        if (live && live.session_id === sid) live.stage_fullscreen = !next;
      });
  }
  function tryFullscreen() {
    try {
      if (!document.fullscreenElement && document.documentElement.requestFullscreen) {
        const p = document.documentElement.requestFullscreen();
        if (p && p.catch) p.catch(function () {});
      }
    } catch (e) {}
  }
  function openLiveStage() {
    if (!live) { CS.toast('先点「开始上课」'); return; }
    if (!live.material) { CS.toast('先投屏一份课件，再进全屏课件'); return; }
    renderStageContent();
    $('liveStage').classList.remove('hidden');
    $('editorSaveDock').classList.add('hidden');
    document.body.style.overflow = 'hidden';
    tryFullscreen();
    setLiveStageFlag(true);
  }
  function closeLiveStage() {
    setLiveStageFlag(false);
    $('liveStage').classList.add('hidden');
    document.body.style.overflow = '';
    stageRenderedId = '';
    stageDoc = null;
    stagePagerApi = null;
    if (stageFramePagerCleanup) {
      stageFramePagerCleanup();
      stageFramePagerCleanup = null;
    }
    closeStageStatsModal();
    syncEditorSaveDock();
    if ($('stageFontPanel')) $('stageFontPanel').classList.add('hidden');
    if ($('stageFontBtn')) $('stageFontBtn').setAttribute('aria-expanded', 'false');
    try {
      if (document.fullscreenElement && document.exitFullscreen) {
        const p = document.exitFullscreen();
        if (p && p.catch) p.catch(function () {});
      }
    } catch (e) {}
  }
  $('stageExit').onclick = closeLiveStage;
  $('stageChoiceStats').onclick = openStageStatsModal;
  $('stageStatsClose').onclick = closeStageStatsModal;
  $('stageStatsRefresh').onclick = refreshStageStatsModal;
  $('stageStatsModal').addEventListener('click', function (e) {
    if (e.target === $('stageStatsModal')) closeStageStatsModal();
  });
  $('stagePagePrev').onclick = function () { if (stagePagerApi) stagePagerApi.prev(); };
  $('stagePageNext').onclick = function () { if (stagePagerApi) stagePagerApi.next(); };
  $('stagePick').onchange = function () {
    const id = $('stagePick').value;
    const m = liveList().find(function (x) { return x.id === id; });
    if (m) pushToLive(m);
  };
  document.addEventListener('fullscreenchange', function () {
    if (!document.fullscreenElement && !$('liveStage').classList.contains('hidden')) closeLiveStage();
  });
  window.addEventListener('pagehide', function () {
    if (!live || !live.session_id || !live.stage_fullscreen) return;
    const token = CS.token ? CS.token() : '';
    if (!token) return;
    try {
      fetch('/api/teacher/sessions/' + encodeURIComponent(live.session_id), {
        method: 'PATCH',
        keepalive: true,
        headers: { 'Content-Type': 'application/json', 'Authorization': 'Bearer ' + token },
        body: JSON.stringify({ stage_fullscreen: false })
      });
    } catch (e) {}
  });

  // ---------------- 上课实时做题面板 ----------------
  let liveAnsTimer = null;
  let liveAnsHidden = false;
  function liveDeckMaterial() {
    if (!live || !live.material) return null;
    const m = live.material;
    return (m.kind === 'page' && m.editor_json) ? m : null;
  }
  function syncLiveAnswers() {
    const m = liveDeckMaterial();
    const show = !!m && !liveAnsHidden;
    $('liveAnswersPanel').classList.toggle('hidden', !show);
    $('btnLiveAnswers').classList.toggle('hidden', !m);
    if (show) {
      refreshLiveAnswers();
      if (!liveAnsTimer) liveAnsTimer = setInterval(refreshLiveAnswers, 3000);
    } else if (liveAnsTimer) {
      clearInterval(liveAnsTimer);
      liveAnsTimer = null;
    }
  }
  function laChip(it) {
    if (!it) return '<span title="未答" style="display:inline-block;width:18px;text-align:center;border-radius:5px;margin-right:2px;font-size:12px;background:#f1f3f2;color:#9aa39d">·</span>';
    if (it.correct) return '<span title="答对" style="display:inline-block;width:18px;text-align:center;border-radius:5px;margin-right:2px;font-size:12px;background:#e7f2ec;color:#2f6b4f">✓</span>';
    return '<span title="答错：' + CS.esc(String(it.answer == null ? '' : it.answer)) + '" style="display:inline-block;width:18px;text-align:center;border-radius:5px;margin-right:2px;font-size:12px;background:#f6e0db;color:#b04a2f">✗</span>';
  }
  async function refreshLiveAnswers() {
    const m = liveDeckMaterial();
    if (!m) return;
    try {
      const d = await CS.api('/api/teacher/materials/' + m.id + '/answers');
      const qs = d.questions || [];
      const stus = d.students || [];
      $('laTitle').textContent = '课堂实时做题 · ' + m.title;
      const avg = qs.length ? Math.round(qs.reduce(function (a, q) { return a + (q.total ? q.correct * 100 / q.total : 0); }, 0) / qs.length) : 0;
      $('laMeta').textContent = '提交 ' + stus.length + ' 人 · 平均正确率 ' + avg + '% · 每3秒自动刷新 · 更新 ' + new Date().toLocaleTimeString('zh-CN', { hour12: false });
      if (!qs.length) { $('laBody').innerHTML = '<div class="empty">当前课件没有题目</div>'; return; }
      const qrows = qs.map(function (q, i) {
        const rate = q.total ? Math.round(q.correct * 100 / q.total) : 0;
        return '<tr><td>' + (i + 1) + '</td><td>' + CS.esc(q.question || '（未填题干）') + '</td>' +
          '<td class="num">' + q.total + '</td><td class="num">' + q.correct + '</td><td class="num">' + rate + '%</td>' +
          '<td style="min-width:90px"><div style="height:6px;background:#e8efe9;border-radius:99px"><div style="height:6px;width:' + rate + '%;background:#2f6b4f;border-radius:99px"></div></div></td></tr>';
      }).join('');
      const srows = stus.map(function (s) {
        const map = {};
        (s.items || []).forEach(function (it) { map[it.qid] = it; });
        const chips = qs.map(function (q) { return laChip(map[q.qid]); }).join('');
        const right = (s.items || []).filter(function (x) { return x.correct; }).length;
        return '<tr><td>' + CS.esc(s.student_name) + '</td><td>' + CS.esc(s.student_key) + '</td>' +
          '<td style="white-space:nowrap">' + chips + '</td><td class="num">' + right + ' / ' + qs.length + '</td>' +
          '<td class="muted" style="font-size:12px">' + CS.fmtTime(s.updated_at) + '</td></tr>';
      }).join('');
      $('laBody').innerHTML =
        '<table class="mattable"><tr><th>#</th><th>题目</th><th>已答</th><th>正确</th><th>正确率</th><th>正确率条</th></tr>' + qrows + '</table>' +
        '<div style="margin:10px 0 6px"><b>学生明细（' + stus.length + '）</b><span class="muted" style="font-size:12px;margin-left:8px">✓答对 ✗答错 ·未答；悬停✗可看学生所填</span></div>' +
        (srows ? '<table class="mattable"><tr><th>姓名</th><th>学号</th><th>逐题</th><th>答对</th><th>最后提交</th></tr>' + srows + '</table>'
          : '<div class="empty">还没有学生提交</div>');
    } catch (e) {
      $('laBody').innerHTML = '<div class="empty">读取失败：' + CS.esc(e.message) + '</div>';
    }
  }
  $('btnLiveAnswers').onclick = function () { liveAnsHidden = !liveAnsHidden; syncLiveAnswers(); };
  $('btnLaClose').onclick = function () { liveAnsHidden = true; syncLiveAnswers(); };
  $('btnLaRefresh').onclick = function () { refreshLiveAnswers(); };

  // ---------------- 上课随机点名 ----------------
  let rcCandidates = [];   // {key,name}
  let rcPool = [];         // 本轮未点过的 key
  let rcHistory = [];      // 本轮已点顺序
  let rcStats = {};        // key -> {right,total}
  let rcTimer = null;
  function rcStop() { if (rcTimer) { clearInterval(rcTimer); rcTimer = null; } }
  function rcRenderHist() {
    const el = $('rcHist');
    if (!el) return;
    el.innerHTML = rcHistory.length
      ? rcHistory.map(function (k, i) {
        const c = rcCandidates.find(function (x) { return x.key === k; });
        return '<span style="display:inline-block;margin:0 6px 6px 0;padding:3px 10px;border-radius:999px;background:#eef4ef;color:#0f5132;font-size:12.5px">' + (i + 1) + '. ' + CS.esc(c ? c.name : k) + '</span>';
      }).join('')
      : '<span class="muted">本轮还没点过</span>';
    const left = $('rcLeft');
    if (left) left.textContent = '候选 ' + rcCandidates.length + ' 人 · 本轮剩余 ' + rcPool.length + ' 人';
  }
  function rcShowPick(key) {
    const c = rcCandidates.find(function (x) { return x.key === key; });
    $('rcName').textContent = c ? c.name : key;
    $('rcKey').textContent = c ? c.key : '';
    const s = rcStats[key];
    $('rcStat').textContent = s ? ('当前课件答对 ' + s.right + ' / ' + s.total) : '当前课件还没提交作答';
  }
  function rcRoll() {
    if (!rcPool.length) { CS.toast('本轮已全部点过，点「重置本轮」再来'); return; }
    rcStop();
    let ticks = 0;
    rcTimer = setInterval(function () {
      ticks++;
      const r = rcCandidates[Math.floor(Math.random() * rcCandidates.length)];
      $('rcName').textContent = r.name;
      $('rcKey').textContent = r.key;
      $('rcStat').textContent = '……';
      if (ticks >= 18) {
        rcStop();
        const key = rcPool[Math.floor(Math.random() * rcPool.length)];
        rcPool = rcPool.filter(function (k) { return k !== key; });
        rcHistory.push(key);
        rcShowPick(key);
        rcRenderHist();
      }
    }, 60);
  }
  async function openRollCall() {
    if (!live) { CS.toast('先开始上课再点名'); return; }
    if (!cur) return;
    let roster = [];
    try { roster = (await CS.api('/api/teacher/courses/' + cur.id + '/roster')).students || []; } catch (e) { roster = []; }
    let parts = [];
    const m = liveDeckMaterial();
    if (m) {
      try { parts = (await CS.api('/api/teacher/materials/' + m.id + '/answers')).students || []; } catch (e) { parts = []; }
    }
    rcStats = {};
    parts.forEach(function (s) {
      rcStats[s.student_key] = { right: (s.items || []).filter(function (x) { return x.correct; }).length, total: (s.items || []).length };
    });
    const seen = {};
    rcCandidates = [];
    roster.concat(parts).forEach(function (s) {
      const k = s.student_key;
      if (!k || seen[k]) return;
      seen[k] = 1;
      rcCandidates.push({ key: k, name: s.student_name || k });
    });
    if (!rcCandidates.length) { CS.toast('还没有名单：先在课堂看板「导入名单」，或等学生提交作答'); return; }
    rcPool = rcCandidates.map(function (c) { return c.key; });
    rcHistory = [];
    $('modalTitle').textContent = '随机点名 · ' + (live.lesson_title || '上课中');
    $('modalDownload').classList.add('hidden');
    $('modalDownload').onclick = null;
    $('modalBody').innerHTML =
      '<div class="pad" style="width:100%;background:#fff;text-align:center">' +
      '<div class="muted" id="rcLeft" style="font-size:12.5px"></div>' +
      '<div id="rcName" style="font-size:44px;font-weight:800;color:#0f5132;margin:14px 0 2px;min-height:56px">？</div>' +
      '<div id="rcKey" class="muted" style="min-height:18px"></div>' +
      '<div id="rcStat" class="muted" style="font-size:13px;margin-top:6px;min-height:18px"></div>' +
      '<div style="display:flex;gap:8px;justify-content:center;margin:16px 0">' +
      '<button class="btn" id="rcAgain">再点一次</button>' +
      '<button class="btn gray" id="rcReset">重置本轮</button>' +
      '<button class="btn gray" id="rcClose">关闭</button></div>' +
      '<div style="text-align:left;border-top:1px dashed #dfe5e0;padding-top:10px"><b style="font-size:13px">本轮已点</b><div id="rcHist" style="margin-top:6px"></div></div>' +
      '</div>';
    $('modal').classList.add('show');
    $('rcAgain').onclick = rcRoll;
    $('rcReset').onclick = function () { rcPool = rcCandidates.map(function (c) { return c.key; }); rcHistory = []; rcRenderHist(); $('rcName').textContent = '？'; $('rcKey').textContent = ''; $('rcStat').textContent = ''; };
    $('rcClose').onclick = function () { rcStop(); $('modal').classList.remove('show'); };
    rcRenderHist();
    rcRoll();
  }
  $('btnRollCall').onclick = openRollCall;

  // 上课时的浮动控制条：不用滚回页面中部也能翻页/下课
  $('fbPrev').onclick = function () { stepLive(-1); };
  $('fbNext').onclick = function () { stepLive(1); };
  $('fbEnd').onclick = function () { $('btnEndLive').click(); };

  // 键盘 ← → 翻课件（正在输入框里打字时不抢键）
  document.addEventListener('keydown', function (e) {
    if (!live) return;
    if (e.target.closest('input, textarea, select, [contenteditable]')) return;
    if (e.key === 'ArrowRight') { e.preventDefault(); stepLive(1); }
    else if (e.key === 'ArrowLeft') { e.preventDefault(); stepLive(-1); }
  });

  $('btnFollowLive').onchange = async function () {
    if (!live || !live.session_id) return;
    const enabled = this.checked;
    this.disabled = true;
    try {
      const updated = await CS.patch('/api/teacher/sessions/' + live.session_id, { follow_enabled: enabled });
      live.follow_enabled = updated.follow_enabled !== false;
      renderLive();
      CS.toast(enabled ? '已开启学生课件跟随' : '已关闭学生课件跟随，学生端不能自行调整');
    } catch (e) {
      this.checked = !enabled;
      CS.toast('设置学生课件跟随失败：' + e.message);
    } finally {
      this.disabled = !live;
    }
  };

  $('btnStartLive').onclick = async function () {
    if (!cur) { CS.toast('请先在左侧选一门课'); return; }
    tryFullscreen();
    if (live) { openLiveStage(); return; }
    try {
      const linkedNow = await attachLiveClassIfNeeded();
      const snap = await CS.post('/api/teacher/courses/' + cur.id + '/sessions', {
        lesson_id: curLessonId || null,
        class_id: liveClassId || null,
        follow_enabled: true
      });
      live = snap;
      let m = live.material;
      const list = liveList();
      const deck = list.find(function (x) { return x.kind === 'page' && x.editor_json; }) || null;
      if (deck && (!m || m.kind !== 'page' || !m.editor_json)) m = deck;
      if (!m || !list.some(function (x) { return x.id === m.id; })) m = deck || list[0] || null;
      if (m && (!live.material || live.material.id !== m.id)) {
        await CS.patch('/api/teacher/sessions/' + live.session_id, { material_id: m.id });
        live.material = m;
        live.material_id = m.id;
      }
      renderLive();
      if (m) {
        openLiveStage();
        CS.toast((linkedNow ? '已关联教学班级并开始上课，' : '已开始上课，') + (liveClassId
          ? '仅本班学生可见；可在上课控制条随时关闭跟随'
          : '整门课学生可见；可在上课控制条随时关闭跟随'));
      } else {
        CS.toast('已开始上课，但当前课时没有可见课件，请先投屏');
      }
    } catch (e) { CS.toast('开始上课失败：' + e.message); }
  };

  async function pushToLive(m) {
    if (!m || m.kind !== 'page' || m.visible === false) {
      CS.toast('这份资料不能投屏；请先放出课件，或把 HTML/Office 资料作为课件上传');
      return;
    }
    try {
      if (!live) {
        await attachLiveClassIfNeeded();
        live = await CS.post('/api/teacher/courses/' + cur.id + '/sessions', {
          lesson_id: curLessonId || null,
          class_id: liveClassId || null,
          follow_enabled: true,
          material_id: m.id
        });
      } else {
        await CS.patch('/api/teacher/sessions/' + live.session_id, { material_id: m.id });
      }
      live.material = m;
      live.material_id = m.id;
      renderLive();
      // 点了「投屏」就直接把大屏课件打开：老师要的是"投上去"，不该再找第二个按钮
      openLiveStage();
      CS.toast(live.follow_enabled === false
        ? '已投屏「' + m.title + '」：大屏已打开，学生保留当前课件'
        : '已投屏「' + m.title + '」：大屏已打开，学生端同步');
    } catch (e) { CS.toast('投屏失败：' + e.message); }
  }

  function liveList() {
    return matsOfLesson(curLessonId).filter(m => m.visible !== false);
  }

  function stepLive(delta) {
    if (!live) { CS.toast('还没开始上课'); return; }
    const list = liveList();
    if (!list.length) { CS.toast('当前课时没有可见课件'); return; }
    let idx = list.findIndex(m => m.id === live.material_id);
    if (idx < 0) idx = delta > 0 ? -1 : list.length;
    const next = list[(idx + delta + list.length) % list.length];
    pushToLive(next);
  }

  $('btnNextLive').onclick = () => stepLive(1);
  $('btnPrevLive').onclick = () => stepLive(-1);
  $('btnEndLive').onclick = async function () {
    if (!live) return;
    try {
      await CS.del('/api/teacher/sessions/' + live.session_id);
      live = null;
      renderLive();
      CS.toast('已下课');
    } catch (e) { CS.toast('结束失败：' + e.message); }
  };

  // 教师端也定时刷新，避免多设备同时操作时状态错乱
  setInterval(function () {
    if (!cur) return;
    CS.api('/api/teacher/courses/' + cur.id + '/live')
      .then(function (d) { live = d.live || null; renderLive(); })
      .catch(function () {});
  }, 12000);

  $('btnCreate').onclick = async function () {
    try {
      const c = await CS.post('/api/teacher/courses', {
        title: $('newTitle').value.trim(),
        subject: $('newSubject').value.trim(),
        subtitle: $('newSubtitle').value.trim(),
        description: $('newDesc').value.trim(),
        interactive_url: $('newUrl').value.trim() || null
      });
      CS.toast('课程已创建');
      $('newTitle').value = ''; $('newSubtitle').value = ''; $('newDesc').value = ''; $('newUrl').value = '';
      cur = { id: c.id };
      await loadAll();
    } catch (e) { CS.toast('创建失败：' + e.message); }
  };

  $('btnSaveCourse').onclick = async function () {
    try {
      await CS.patch('/api/teacher/courses/' + cur.id, {
        title: $('cTitle').value.trim(),
        subject: $('cSubject').value.trim(),
        subtitle: $('cSubtitle').value.trim(),
        description: $('cDesc').value.trim(),
        interactive_url: $('cUrl').value.trim() || null
      });
      CS.toast('已保存');
      await refreshCur();
    } catch (e) { CS.toast('保存失败：' + e.message); }
  };

  $('btnToggleCourse').onclick = async function () {
    try {
      await CS.patch('/api/teacher/courses/' + cur.id, {
        title: cur.title, subtitle: cur.subtitle, description: cur.description,
        interactive_url: cur.interactive_url || null, visible: !cur.visible
      });
      await refreshCur();
      CS.toast(cur.visible ? '已公开' : '已隐藏（学生看不到）');
    } catch (e) { CS.toast('操作失败：' + e.message); }
  };

  $('btnDeleteCourse').onclick = async function () {
    if (!cur) return;
    const name = cur.title;
    if (!(await CS.confirm({
      title: '删除课程',
      body: '删除课程「' + name + '」？\n\n会同时删除：磁盘上的上传文件、全部课件与课时、讨论区发言与点赞、学生作答记录。不可恢复。',
      okText: '继续', danger: true
    }))) return;
    const typed = await CS.prompt({
      title: '最后确认',
      label: '请输入课程标题「' + name + '」以确认删除',
      placeholder: name
    });
    if (typed == null) return;
    if (typed.trim() !== name) { CS.toast('标题不一致，已取消删除'); return; }
    try {
      await CS.del('/api/teacher/courses/' + cur.id);
      localStorage.removeItem('teacher_last_course');
      closeEditors();
      cur = null; live = null; lessons = []; materials = []; curLessonId = '';
      $('editPanel').classList.add('hidden');
      CS.toast('课程已删除');
      await loadAll();
    } catch (e) { CS.toast('删除失败：' + e.message); }
  };

  // 关标签页 / 刷新时拦一下：编辑器里还有没保存的内容
  window.addEventListener('beforeunload', function (e) {
    if (deckDirty || pageDirty) {
      e.preventDefault();
      e.returnValue = '';
      return '';
    }
  });

  let sessionWatchTimer = 0;
  function watchSession() {
    if (sessionWatchTimer) return;
    sessionWatchTimer = setInterval(function () {
      if (!CS.token()) return;
      // 被新设备顶掉时，site.js 会统一清 token 并跳登录页
      CS.api('/api/auth/me').catch(function () {});
    }, 30000);
  }

  async function boot() {
    if (!CS.token()) { showAuth(); return; }
    try {
      me = await CS.api('/api/auth/me');
      const wantAdmin = location.pathname === '/admin';
      if (me.role === 'STUDENT' || (me.role !== 'ADMIN' && me.role !== 'TEACHER' && me.role !== 'INTERN')) {
        CS.setToken('');
        showAuth();
        return;
      }
      if (wantAdmin && me.role !== 'ADMIN') { location.replace('/teacher'); return; }
      if (!wantAdmin && me.role === 'ADMIN') { location.replace('/admin'); return; }
      showDash();
      watchSession();
    } catch (e) {
      // token 失效 / 审批被撤回
      CS.setToken('');
      showAuth();
    }
  }
  boot();
})();
