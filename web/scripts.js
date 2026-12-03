// =====================================================================
//  EMWebShare – scripts.js
// =====================================================================

// ---------- Helpers ----------

function truncateFilename(name) {
    if (name.length <= 15) return name;
    var dot = name.lastIndexOf('.');
    if (dot < 0)
        return name.substring(0, 8) + '\u2026' + name.substring(name.length - 4);
    var ext = name.substring(dot), base = name.substring(0, dot);
    if (base.length <= 8) return name;
    return base.substring(0, 6) + '\u2026' + base.substring(base.length - 4) + ext;
}

function formatSize(bytes) {
    if (bytes < 1024) return bytes + ' B';
    var units = ['KB','MB','GB','TB'], u = -1;
    do { bytes /= 1024; u++; } while (bytes >= 1024 && u < units.length - 1);
    return bytes.toFixed(1) + ' ' + units[u];
}

function formatSpeed(bps) {
    if (bps < 1024)    return Math.round(bps) + ' B/s';
    if (bps < 1048576) return (bps / 1024).toFixed(1) + ' KB/s';
    return (bps / 1048576).toFixed(1) + ' MB/s';
}

function escapeHtml(s) {
    return String(s)
        .replace(/&/g,'&amp;').replace(/</g,'&lt;')
        .replace(/>/g,'&gt;').replace(/"/g,'&quot;');
}

// ---------- Notifications (top-right, never overlaps chat) ----------

function showNotification(msg, isError) {
    var c = document.getElementById('notification-container');
    var d = document.createElement('div');
    d.className = 'notification' + (isError ? ' error' : '');
    d.textContent = msg;
    c.appendChild(d);
    setTimeout(function () {
        d.style.animation = 'fadeOut 0.35s forwards';
        setTimeout(function () { if (d.parentNode) d.parentNode.removeChild(d); }, 350);
    }, 3000);
}

// ---------- Password ----------

var pwModalActive = false, pwCallback = null;
var eyeSvg = '<svg width="22" height="22" viewBox="0 0 24 24" fill="none">' +
    '<circle cx="12" cy="12" r="5" stroke="#00ff41" stroke-width="2"/>' +
    '<circle cx="12" cy="12" r="2" fill="#00ff41"/>' +
    '<path d="M1 12s4-8 11-8 11 8 11 8-4 8-11 8-11-8-11-8z" stroke="#00ff41" stroke-width="2"/></svg>';

function showPasswordModal(cb) {
    if (pwModalActive) return;
    pwModalActive = true; pwCallback = cb;
    var modal = document.getElementById('password-modal');
    var input = document.getElementById('password-input');
    var tog   = document.getElementById('password-toggle');
    var sub   = document.getElementById('password-submit');
    var err   = document.getElementById('password-error');
    input.value = ''; input.setAttribute('type','password');
    err.style.display = 'none';
    tog.innerHTML = eyeSvg; modal.style.display = 'flex';
    input.focus();
    tog.onclick = function () {
        input.setAttribute('type', input.getAttribute('type') === 'password' ? 'text' : 'password');
    };
    input.onkeydown = function (e) { if (e.key === 'Enter') sub.click(); };
    sub.onclick = function () {
        if (sub.disabled) return; // mid-check or mid-cooldown already — ignore extra Enter/clicks
        var pw = input.value;
        if (!pw) return;
        err.style.display = 'none';
        sub.disabled = true;
        sub.textContent = 'Checking\u2026';
        // Verify against the server BEFORE closing the modal or revealing
        // anything — previously any entered password closed the modal
        // immediately, and a wrong one just silently left the page behind
        // it broken (empty file list, no error) since every API call kept
        // 401ing with no feedback shown at all.
        fetch('/api/login', { method: 'POST', headers: {'Content-Type':'application/json'}, body: JSON.stringify(pw) })
            .then(function (r) {
                if (r.status === 401) {
                    err.style.display = 'block';
                    input.select();
                    startPasswordCooldown(sub, 3);
                    return;
                }
                if (!r.ok) throw new Error('Login failed');
                sub.disabled = false;
                sub.textContent = 'OK';
                modal.style.display = 'none'; pwModalActive = false;
                connectSSE();
                if (pwCallback) pwCallback(pw);
            })
            .catch(function () {
                sub.disabled = false;
                sub.textContent = 'OK';
                err.textContent = 'Connection error \u2014 try again';
                err.style.display = 'block';
            });
    };
}

function startPasswordCooldown(btn, seconds) {
    var remaining = seconds;
    btn.disabled = true;
    btn.textContent = 'Wait ' + remaining + 's\u2026';
    var timer = setInterval(function () {
        remaining--;
        if (remaining <= 0) {
            clearInterval(timer);
            btn.disabled = false;
            btn.textContent = 'OK';
        } else {
            btn.textContent = 'Wait ' + remaining + 's\u2026';
        }
    }, 1000);
}

function askPassword() { showPasswordModal(function () { loadFileList(false); }); }

// ---------- File list ----------

function renderFileList(files) {
    var list = document.getElementById('download-list');
    list.innerHTML = '';
    if (!files || !files.length) {
        list.innerHTML = '<p class="empty-msg">No files shared yet.</p>'; return;
    }
    files.forEach(function (f) {
        var div = document.createElement('div');
        div.className = 'download-item';
        div.innerHTML =
            '<div class="file-info">' +
                '<span class="file-name">' + escapeHtml(truncateFilename(f.name)) + '</span>' +
                // Still arriving: the size is only what's landed so far, so it's
                // shown as a label instead of a number that would look final.
                // Downloading it still works — the server sends it as it grows.
                (f.uploading
                    ? '<span class="file-size uploading">uploading\u2026 (download follows it live)</span>'
                    : '<span class="file-size">' + formatSize(f.size) + '</span>') +
            '</div>' +
            '<button class="download-btn" data-filename="' + escapeHtml(f.name) + '">&#11015;</button>';
        list.appendChild(div);
    });
    list.querySelectorAll('.download-btn').forEach(function (btn) {
        btn.addEventListener('click', function () { downloadFile(this.getAttribute('data-filename')); });
    });
}

var loadingFiles = false, refreshFilesAgain = false, fileRefreshTimer;

function scheduleFileRefresh() {
    if (fileRefreshTimer) return;
    fileRefreshTimer = setTimeout(function () {
        fileRefreshTimer = null;
        loadFileList(true);
    }, 150);
}

function loadFileList(silent) {
    if (loadingFiles) { refreshFilesAgain = true; return; }
    loadingFiles = true;
    fetch('/api/files')
        .then(function (r) {
            if (r.status === 401) { askPassword(); return Promise.reject('unauth'); }
            return r.json();
        })
        .then(renderFileList)
        .catch(function (e) { if (e !== 'unauth' && !silent) showNotification('Failed to load files', true); })
        .finally(function () {
            loadingFiles = false;
            if (refreshFilesAgain) { refreshFilesAgain = false; scheduleFileRefresh(); }
        });
}

function streamConnected() { return eventSource && eventSource.readyState === EventSource.OPEN; }

// ---------- Download — plain native browser download ----------
// No fetch, no Blob, no in-memory buffering: the browser streams the file
// straight to disk itself, the same as clicking any ordinary download link.
// Trade-off (deliberate, discussed and agreed on): there's no way to get a
// custom progress bar or a "one at a time" queue out of this, because a
// native download gives JS no events at all — not even a reliable
// "finished" signal. That's the price of fixing the memory-usage problem.
function downloadFile(filename) {
    var url = '/api/download?file=' + encodeURIComponent(filename);
    var a = document.createElement('a');
    a.href = url;
    a.download = filename;
    document.body.appendChild(a);
    a.click();
    a.remove();
}

// Tracks the DOM node for each in-progress server-side (incoming) upload,
// keyed by filename. This was previously used below without ever being
// declared, so every call threw "serverUploadItems is not defined" —
// silently swallowed by the SSE handler's try/catch — which meant the
// "INCOMING" progress bar for uploads landing on the server never
// actually rendered.
var serverUploadItems = Object.create(null);

function handleServerUploadProgress(data) {
    var fname = data.filename || '';
    if (!fname) return;
    var container = document.getElementById('download-progress-container');

    if (data.done) {
        var ex = serverUploadItems[fname];
        if (ex) {
            ex.style.transition = 'opacity 0.3s'; ex.style.opacity = '0';
            setTimeout(function () { if (ex.parentNode) ex.parentNode.removeChild(ex); }, 300);
            delete serverUploadItems[fname];
        }
        return;
    }

    var item = serverUploadItems[fname];
    if (!item) {
        var d = document.createElement('div');
        d.className = 'progress-item server-upload';
        // Read-only: deliberately no cancel button here. This bar is broadcast
        // to every connected browser tab for an upload that isn't necessarily
        // this tab's own — letting any visitor cancel it would let anyone on
        // the network kill someone else's in-progress transfer.
        d.innerHTML =
            '<div class="progress-info">' +
                '<span>' + escapeHtml(truncateFilename(fname)) + '</span>' +
                '<span class="progress-percent">0%</span>' +
            '</div>' +
            '<div class="progress-bar-container">' +
                '<div class="progress-bar-fill server-fill glow" style="width:0%"></div>' +
            '</div>' +
            '<div class="progress-stats"><span>-- / --</span><span>--</span></div>';
        container.appendChild(d);
        d._t0 = Date.now(); d._b0 = data.loaded || 0;
        serverUploadItems[fname] = d;
    }

    item = serverUploadItems[fname];
    var loaded = data.loaded || 0, total = data.total || 0;
    var p     = total > 0 ? Math.min(99, Math.round(loaded * 100 / total)) : 0;
    var speed = (Date.now() - item._t0) > 400
            ? (loaded - item._b0) / ((Date.now() - item._t0) / 1000) : 0;

    item.querySelector('.progress-bar-fill').style.width = p + '%';
    item.querySelector('.progress-percent').textContent  = p + '%';
    var sp = item.querySelectorAll('.progress-stats span');
    sp[0].textContent = total > 0 ? formatSize(loaded) + ' / ' + formatSize(total) : formatSize(loaded);
    sp[1].textContent = speed > 0 ? formatSpeed(speed) : '--';
}

// ---------- Upload queue ----------

var uploadQueue = [];
var activeUploadCount = 0;
var MAX_CONCURRENT_UPLOADS = 1; // only one upload runs at a time; the rest wait their turn

function enqueueUpload(file, container) {
    var div = document.createElement('div');
    div.className = 'progress-item';
    div.innerHTML =
        '<div class="progress-info">' +
            '<span>&#11014;&nbsp;' + escapeHtml(truncateFilename(file.name)) + '</span>' +
            '<span class="progress-percent">Queued</span>' +
            '<button class="cancel-btn" title="Cancel upload">&#10005;</button>' +
        '</div>' +
        '<div class="progress-bar-container">' +
            '<div class="progress-bar-fill glow" style="width:0%"></div>' +
        '</div>' +
        '<div class="progress-stats"><span>--</span><span>--</span></div>';
    container.appendChild(div);
    uploadQueue.push({ file: file, div: div });
    setTimeout(processQueue, 0);

    div.querySelector('.cancel-btn').addEventListener('click', function () {
        if (div._cancel) { div._cancel(); return; } // already in-flight
        for (var i = 0; i < uploadQueue.length; i++) {
            if (uploadQueue[i].div === div) { uploadQueue.splice(i, 1); break; }
        }
        div.style.transition = 'opacity 0.3s'; div.style.opacity = '0';
        setTimeout(function () { if (div.parentNode) div.parentNode.removeChild(div); }, 300);
    });
}

function processQueue() {
    while (activeUploadCount < MAX_CONCURRENT_UPLOADS && uploadQueue.length) {
        var task = uploadQueue.shift();
        activeUploadCount++;
        task.div.querySelector('.progress-percent').textContent = '0%';
        uploadSingleFile(task.file, task.div, function () {
            activeUploadCount--;
            setTimeout(processQueue, 0);
        });
    }
}

function uploadSingleFile(file, div, done) {
    var fill = div.querySelector('.progress-bar-fill');
    var pct  = div.querySelector('.progress-percent');
    var ss   = div.querySelectorAll('.progress-stats span');
    var t0   = Date.now(), cleaned = false;

    function cleanup() {
        if (cleaned) return; cleaned = true;
        div.style.transition = 'opacity 0.3s'; div.style.opacity = '0';
        setTimeout(function () { if (div.parentNode) div.parentNode.removeChild(div); }, 300);
        try { xhr.abort(); } catch (e) {}
        done();
    }

    var xhr = new XMLHttpRequest();
    xhr.open('POST', '/api/upload', true);
    xhr.setRequestHeader('X-File-Size', String(file.size));
    div._cancel = function () {
        showNotification('Cancelled: ' + truncateFilename(file.name));
        cleanup();
    };

    xhr.upload.onprogress = function (e) {
        if (cleaned) return;
        if (!e.lengthComputable || e.loaded === 0) return; // skip 0% flash for tiny files
        // Capped at 99% deliberately: this only reflects bytes handed to the
        // network layer, not bytes the server has actually finished
        // processing. Completion is driven solely by xhr.onload below.
        var p = Math.min(99, Math.round(e.loaded * 100 / e.total));
        var speed = (Date.now() - t0) > 0 ? e.loaded / ((Date.now() - t0) / 1000) : 0;
        fill.style.width = p + '%'; pct.textContent = p + '%';
        ss[0].textContent = formatSize(e.loaded) + ' / ' + formatSize(e.total);
        ss[1].textContent = formatSpeed(speed);
    };
    xhr.onload  = function () {
        if (cleaned) return;
        if (xhr.status >= 200 && xhr.status < 300) {
            showNotification('Uploaded: ' + truncateFilename(file.name));
        } else {
            // Previously this branch didn't exist — onload fires for ANY
            // completed response, including 4xx/5xx, so a rejected upload
            // used to still show "Uploaded" with no file ever having been
            // written. Surfacing the real status here so failures are
            // actually visible instead of silently reported as success.
            showNotification('Upload failed (server said: ' + xhr.status + ')', true);
        }
        cleanup();
    };
    xhr.onerror = function () { if (!cleaned) { showNotification('Upload error', true); cleanup(); } };
    xhr.ontimeout = function () { if (!cleaned) { showNotification('Upload timed out', true); cleanup(); } };
    var _fd = new FormData(); _fd.append('file', file); xhr.send(_fd);
}

// ---------- SSE (file events, upload_progress, chat_message) ----------

var eventSource = null, wasConnected = false;

function connectSSE() {
    if (eventSource) { try { eventSource.close(); } catch (e) {} }
    eventSource = new EventSource('/api/events');

    eventSource.onopen = function () {
        if (wasConnected) showNotification('Reconnected');
        wasConnected = true;
        scheduleFileRefresh();
        if (typeof pollChat === 'function') pollChat(); // catch up on anything missed while disconnected
    };

    eventSource.addEventListener('file_added', scheduleFileRefresh);
    eventSource.addEventListener('file_deleted', scheduleFileRefresh);

    eventSource.addEventListener('upload_progress', function (e) {
        try { handleServerUploadProgress(JSON.parse(e.data)); } catch (ex) {}
    });

    eventSource.addEventListener('chat_message', function (e) {
        try {
            var msg = JSON.parse(e.data);
            renderIncomingChatMessage(msg);
        } catch (ex) {}
    });

    eventSource.onerror = function () {
        if (wasConnected) showNotification('Connection lost, reconnecting\u2026', true);
        eventSource.close();
        setTimeout(connectSSE, 3000);
    };
}

function startPolling() {
    setInterval(function () { if (!streamConnected()) loadFileList(true); }, 3000);
}

// ---------- Layout ----------

function adjustLayout() {
    var panel     = document.getElementById('chat-panel');
    var container = document.querySelector('.container');
    if (panel && container)
        container.style.paddingBottom = (panel.offsetHeight + 20) + 'px';
}

// =====================================================================
//  CHAT  —  real-time via the chat_message SSE event (see connectSSE above);
//           the poll below is only a slow fallback in case an SSE message
//           is missed during a reconnect.
//           server is the authoritative store (ChatMsgs.txt)
// =====================================================================

var chatUsername    = '';
var chatOffset      = 0;   // number of messages the web has already seen
var chatPollTimer   = null;

try { chatUsername = localStorage.getItem('emwebshare_username') || ''; } catch (e) {}

function autoResizeChatInput(el) {
    el.style.height = 'auto';
    var maxH = 140;
    var next = Math.min(el.scrollHeight, maxH);
    el.style.height = next + 'px';
    el.style.overflowY = el.scrollHeight > maxH ? 'auto' : 'hidden';
    adjustLayout();
}

function initChat() {
    var usernameInput = document.getElementById('chat-username-input');
    var setBtn        = document.getElementById('chat-set-btn');
    var chatInput     = document.getElementById('chat-input');
    var sendBtn       = document.getElementById('chat-send-btn');
    var toggle        = document.getElementById('chat-toggle');
    var body          = document.getElementById('chat-body');
    var chevron       = document.getElementById('chat-chevron');

    usernameInput.value = chatUsername;

    setBtn.onclick = function () {
        var val = usernameInput.value.trim().substring(0, 50);
        chatUsername = val;
        try { localStorage.setItem('emwebshare_username', val); } catch (e) {}
        showNotification(val ? 'Username: ' + val : 'Username cleared');
        usernameInput.blur();
    };
    usernameInput.onkeydown = function (e) {
        if (e.key === 'Enter') { e.preventDefault(); setBtn.click(); }
    };

    var isTouch = window.matchMedia && window.matchMedia('(pointer: coarse)').matches;
    if (isTouch) {
        chatInput.placeholder = 'Type a message\u2026';
    }

    chatInput.addEventListener('input', function () {
        autoResizeChatInput(chatInput);
    });

    sendBtn.onclick = sendChatMessage;
    chatInput.onkeydown = function (e) {
        // Desktop: Enter sends, Shift+Enter inserts a newline.
        // Touch devices: Enter inserts a newline naturally, Send button sends.
        if (e.key === 'Enter' && !e.shiftKey && !isTouch) {
            e.preventDefault();
            sendChatMessage();
        }
    };

    // Toggle expand / collapse
    var chatOpen = true;
    toggle.onclick = function () {
        chatOpen = !chatOpen;
        body.style.display = chatOpen ? 'flex' : 'none';
        chevron.className  = chatOpen ? 'open' : '';
        setTimeout(adjustLayout, 50);
    };

    // Start polling — fallback alongside real-time SSE
    startChatPolling();
}

function startChatPolling() {
    pollChat(); // immediate first load — also covers messages sent before this tab connected
    chatPollTimer = setInterval(function () { if (!streamConnected()) pollChat(); }, 15000);
}

var seenMessages = new Set();

function renderIncomingChatMessage(m) {
    if (seenMessages.has(m.id)) return;
    seenMessages.add(m.id);
    if (seenMessages.size > 1000) seenMessages.delete(seenMessages.values().next().value);
    appendChatMessage(m);
}

function pollChat() {
    fetch('/api/chat/history?offset=' + chatOffset)
        .then(function (r) {
            if (r.status === 401) return Promise.reject('unauth');
            return r.json();
        })
        .then(function (data) {
            if (data && Array.isArray(data.messages) && data.messages.length > 0) {
                data.messages.forEach(renderIncomingChatMessage);
            }
            if (data && typeof data.total === 'number') {
                chatOffset = data.total;
            }
        })
        .catch(function () {});
}

function sendChatMessage() {
    var input = document.getElementById('chat-input');
    var msg   = input.value.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
    if (!msg.trim()) return;
    input.value = '';
    autoResizeChatInput(input);
    input.blur();
    // blur() alone can leave the blinking caret visually stuck in some mobile
    // browsers even though focus has actually moved on and the keyboard has
    // closed. Briefly forcing the field read-only makes the browser fully
    // drop its text-entry/caret state instead of just logically blurring it.
    input.setAttribute('readonly', 'readonly');
    setTimeout(function () { input.removeAttribute('readonly'); }, 50);

    var user = chatUsername.trim().substring(0, 50);

    var payload = JSON.stringify({ username: user, message: msg });
    fetch('/api/chat', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: payload
    }).then(function (r) { if (!r.ok) throw new Error('Send failed'); }).catch(function () {
        showNotification('Failed to send message', true);
    });
}

function appendChatMessage(m) {
    var box = document.getElementById('chat-messages');
    var div = document.createElement('div');
    div.className = 'chat-msg';

    var hasUser = m.username && m.username.trim();
    div.innerHTML =
        '<div class="chat-msg-header">' +
            (hasUser
                ? '<span class="chat-username">' + escapeHtml(m.username) + '</span>'
                : '<span class="chat-anon">Anon</span>') +
            (m.time ? '<span class="chat-time">' + escapeHtml(m.time) + '</span>' : '') +
        '</div>' +
        '<div class="chat-text">' + escapeHtml(m.message) + '</div>';

    var msgText = m.message;
    function doCopy() {
        if (navigator.clipboard && navigator.clipboard.writeText) {
            navigator.clipboard.writeText(msgText)
                .then(function () { showNotification('Copied!'); })
                .catch(function () { fallbackCopy(msgText); }); // fallbackCopy shows its own notification
        } else {
            fallbackCopy(msgText);
        }
    }

    // Click card to copy, unless the user highlighted specific text inside it
    div.addEventListener('click', function () {
        var sel = window.getSelection ? window.getSelection().toString() : '';
        if (sel && sel.length > 0) return;
        doCopy();
    });

    box.appendChild(div);
    while (box.children.length > 300) box.removeChild(box.firstChild);
    box.scrollTop = box.scrollHeight;
}

function fallbackCopy(text) {
    var ta = document.createElement('textarea');
    ta.value = text;
    ta.style.cssText = 'position:fixed;opacity:0;pointer-events:none';
    document.body.appendChild(ta);
    ta.select();
    try { document.execCommand('copy'); showNotification('Copied!'); }
    catch (e) { showNotification('Copy failed', true); }
    document.body.removeChild(ta);
}

// =====================================================================
//  INIT
// =====================================================================
document.addEventListener('DOMContentLoaded', function () {
    loadFileList(false);
    connectSSE();
    startPolling();
    initChat();
    adjustLayout();
    window.addEventListener('resize', adjustLayout);


    document.getElementById('refresh-btn').onclick = function () { loadFileList(false); };
    document.getElementById('browse-btn').onclick  = function () {
        document.getElementById('file-input').click();
    };

    var folderInput = document.getElementById('folder-input');
    var folderButton = document.getElementById('folder-btn');
    folderButton.hidden = !('webkitdirectory' in folderInput);
    folderButton.onclick = function () { folderInput.click(); };
    folderInput.onchange = document.getElementById('file-input').onchange = function () {
        if (!this.files.length) return;
        var c = document.getElementById('upload-progress-container');
        Array.from(this.files).forEach(function (f) { enqueueUpload(f, c); });
        this.value = '';
    };

    var drop = document.getElementById('drop-area');
    drop.ondragover  = function (e) { e.preventDefault(); drop.classList.add('highlight'); };
    drop.ondragleave = function ()  { drop.classList.remove('highlight'); };
    drop.ondrop      = function (e) {
        e.preventDefault(); drop.classList.remove('highlight');
        var c = document.getElementById('upload-progress-container');
        Array.from(e.dataTransfer.files).forEach(function (f) { enqueueUpload(f, c); });
    };
});
