/* 学生端个人界面背景：与教师端共用同一份按账号隔离的主题存储。 */
(function () {
  'use strict';
  var modal = document.getElementById('studentThemeModal');
  if (!modal) return;
  var fileInput = document.getElementById('studentThemeFile');
  var name = document.getElementById('studentThemeFileName');
  var fit = document.getElementById('studentThemeFit');
  var dim = document.getElementById('studentThemeDim');
  var dimVal = document.getElementById('studentThemeDimVal');
  var preview = document.getElementById('studentThemePreview');
  var currentUrl = '';
  var draftUrl = '';
  var draftFile = null;
  var saving = false;
  var loadedToken = '';

  function revoke(url) { if (url && url.indexOf('blob:') === 0) URL.revokeObjectURL(url); }
  function token() { return localStorage.getItem('cs_student_token') || ''; }
  function headers(extra) { return Object.assign({ Authorization: 'Bearer ' + token() }, extra || {}); }
  function toast(text) { if (window.CS && CS.toast) CS.toast(text); else window.alert(text); }
  function imageUrl(url) { return url ? 'url("' + url + '")' : 'none'; }
  function paint(url) {
    preview.style.setProperty('--theme-preview-image', imageUrl(url));
    preview.style.setProperty('--theme-preview-size', fit.value === 'contain' ? 'contain' : 'cover');
    preview.style.setProperty('--theme-preview-dim', String(Number(dim.value) / 100));
    var has = !!url;
    document.body.classList.toggle('theme-custom', has);
    if (has) {
      document.body.style.setProperty('--theme-bg-image', imageUrl(url));
      document.body.style.setProperty('--theme-bg-size', fit.value === 'contain' ? 'contain' : 'cover');
      document.body.style.setProperty('--theme-dim', String(Number(dim.value) / 100));
    } else {
      ['--theme-bg-image', '--theme-bg-size', '--theme-dim'].forEach(function (key) {
        document.body.style.removeProperty(key);
      });
    }
  }
  async function request(url, options) {
    var response = await fetch(url, Object.assign({ headers: headers() }, options || {}));
    var data = await response.json().catch(function () { return {}; });
    if (!response.ok) throw new Error(data.error || ('请求失败 ' + response.status));
    return data;
  }
  async function load(force) {
    var currentToken = token();
    if (!currentToken) return;
    if (!force && loadedToken === currentToken && currentUrl) return;
    loadedToken = currentToken;
    try {
      var data = await request('/api/teacher/theme');
      var theme = data.theme;
      fit.value = theme && theme.fit === 'contain' ? 'contain' : 'cover';
      dim.value = theme ? theme.dim : 18;
      dimVal.textContent = dim.value + '%';
      name.textContent = theme && theme.has_background ? ('当前：' + (theme.original_name || '已设置背景')) : '未选择图片';
      if (currentUrl) revoke(currentUrl);
      currentUrl = '';
      if (theme && theme.has_background) {
        var response = await fetch('/api/teacher/theme/raw', { headers: headers(), cache: 'no-store' });
        if (!response.ok) throw new Error('背景读取失败 ' + response.status);
        currentUrl = URL.createObjectURL(await response.blob());
      }
      paint(currentUrl);
    } catch (error) {
      console.warn('读取学生个人背景失败：', error.message);
    }
  }
  function close() {
    modal.classList.remove('show');
    loadedToken = token();
    revoke(draftUrl); draftUrl = ''; draftFile = null;
    if (fileInput) fileInput.value = '';
    paint(currentUrl);
  }
  function open() {
    if (!token()) { toast('请先登录'); return; }
    load();
    modal.classList.add('show');
    fit.value = fit.value || 'cover'; dim.value = dim.value || '18';
    dimVal.textContent = dim.value + '%';
    paint(draftUrl || currentUrl);
  }
  var button = document.getElementById('studentThemeButton');
  if (button) button.onclick = open;
  var closeButton = document.getElementById('studentThemeClose');
  if (closeButton) closeButton.onclick = close;
  modal.onclick = function (event) { if (event.target === modal) close(); };
  document.addEventListener('keydown', function (event) {
    if (event.key === 'Escape' && modal.classList.contains('show')) close();
  });
  var pick = document.getElementById('studentThemePick');
  if (pick) pick.onclick = function () { fileInput.click(); };
  if (fileInput) fileInput.onchange = function () {
    var file = fileInput.files && fileInput.files[0];
    if (!file) return;
    if (!/\.(png|jpe?g|webp|gif|bmp)$/i.test(file.name)) { toast('图片只支持 png/jpg/jpeg/webp/gif/bmp'); fileInput.value = ''; return; }
    if (file.size > 12 * 1024 * 1024) { toast('背景图不能超过 12MB'); fileInput.value = ''; return; }
    revoke(draftUrl); draftFile = file; draftUrl = URL.createObjectURL(file);
    name.textContent = file.name + '（待保存）'; paint(draftUrl);
  };
  dim.oninput = function () { dimVal.textContent = dim.value + '%'; paint(draftUrl || currentUrl); };
  fit.onchange = function () { paint(draftUrl || currentUrl); };
  var remove = document.getElementById('studentThemeRemove');
  if (remove) remove.onclick = async function () {
    try {
      await request('/api/teacher/theme/background', { method: 'DELETE' });
      if (currentUrl) revoke(currentUrl); currentUrl = '';
      loadedToken = token();
      if (draftUrl) revoke(draftUrl); draftUrl = ''; draftFile = null;
      if (fileInput) fileInput.value = '';
      name.textContent = '未选择图片'; paint(''); toast('已清除背景，恢复默认界面');
    } catch (error) { toast('清除失败：' + error.message); }
  };
  var save = document.getElementById('studentThemeSave');
  if (save) save.onclick = async function () {
    if (saving) return;
    saving = true; save.disabled = true;
    try {
      if (draftFile) {
        var form = new FormData();
        form.append('file', draftFile, draftFile.name);
        form.append('fit', fit.value); form.append('dim', dim.value);
        await request('/api/teacher/theme/upload', { method: 'POST', body: form });
      }
      await request('/api/teacher/theme/settings', {
        method: 'PUT', headers: headers({ 'Content-Type': 'application/json' }),
        body: JSON.stringify({ fit: fit.value, dim: Number(dim.value) })
      });
      await load(true); close(); toast('个人背景已保存并应用');
    } catch (error) { toast('保存失败：' + error.message); }
    finally { saving = false; save.disabled = false; }
  };
  window.StudentPersonalBackground = {
    load: load,
    reset: function () {
      loadedToken = '';
      if (currentUrl) revoke(currentUrl);
      currentUrl = '';
      revoke(draftUrl); draftUrl = ''; draftFile = null;
      if (fileInput) fileInput.value = '';
      modal.classList.remove('show');
      paint('');
    }
  };
})();
