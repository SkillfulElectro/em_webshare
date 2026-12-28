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

async function copyText(text) {
    try {
        if (navigator.clipboard && navigator.clipboard.writeText) {
            await navigator.clipboard.writeText(text);
            return true;
        }
    } catch (_) {}

    var active = document.activeElement;
    var fieldSelection = active && typeof active.selectionStart === 'number'
        ? [active.selectionStart, active.selectionEnd, active.selectionDirection] : null;
    var selection = window.getSelection();
    var ranges = [];
    for (var i = 0; selection && i < selection.rangeCount; i++) {
        ranges.push(selection.getRangeAt(i).cloneRange());
    }
    var field = document.createElement('textarea');
    field.value = text;
    field.readOnly = true;
    field.inputMode = 'none';
    field.tabIndex = -1;
    field.style.cssText = 'position:fixed;opacity:0;pointer-events:none;inset:0 auto auto 0';
    document.body.appendChild(field);
    try {
        field.focus({ preventScroll: true });
        field.select();
        field.setSelectionRange(0, field.value.length);
        return document.execCommand('copy');
    } catch (_) {
        return false;
    } finally {
        field.remove();
        if (active && active.isConnected) {
            active.focus({ preventScroll: true });
            if (fieldSelection) active.setSelectionRange(...fieldSelection);
        }
        if (selection && !fieldSelection) {
            selection.removeAllRanges();
            ranges.forEach(function (range) { selection.addRange(range); });
        }
    }
}

var noticeTimer;

function showNotification(msg, isError, filename, suffix = '') {
    var fullMessage = filename === undefined ? msg : msg + filename + suffix;
    var c = document.getElementById('notification-container');
    clearTimeout(noticeTimer);
    var d = document.createElement('div');
    d.className = 'notification' + (isError ? ' error' : '');
    var text = document.createElement('button');
    text.type = 'button'; text.className = 'notification-copy';
    text.dir = 'auto';
    function renderMessage() {
        text.textContent = '';
        if (filename === undefined) {
            text.textContent = msg;
        } else {
            // Let CSS clamp the notice without slicing through a grapheme.
            var name = document.createElement('bdi');
            name.textContent = filename;
            text.append(msg, name, suffix);
        }
    }
    renderMessage();
    text.setAttribute('aria-label', fullMessage + '. Copy notice.');
    text.title = 'Copy notice';
    var close = document.createElement('button');
    close.type = 'button'; close.className = 'notification-close';
    close.setAttribute('aria-label', 'Dismiss notification'); close.textContent = '×';
    d.append(text, close); c.replaceChildren(d);
    function remove() { clearTimeout(noticeTimer); d.remove(); }
    var confirmed = false;
    text.addEventListener('click', async function () {
        if (confirmed) { remove(); return; }
        var copied = await copyText(fullMessage);
        // A pending write must not replace a newer notice or undo a dismissal.
        if (c.firstElementChild !== d) return;
        if (copied) {
            confirmed = true;
            d.classList.add('copied');
            renderMessage();
            text.setAttribute('aria-label', fullMessage + '. Copied. Dismiss notice.');
            text.title = 'Dismiss';
            clearTimeout(noticeTimer);
            noticeTimer = setTimeout(remove, 1200);
        } else {
            text.textContent = 'Copy failed. Tap to retry.';
            text.setAttribute('aria-label', 'Copy failed. Retry copying: ' + fullMessage);
            clearTimeout(noticeTimer);
        }
    });
    close.addEventListener('click', remove);
    noticeTimer = setTimeout(remove, isError ? 8000 : 3000);
}

var pwModalActive = false;

function askPassword() {
    if (pwModalActive) return;
    pwModalActive = true;
    disconnectSSE();
    clearTimeout(fileRetryTimer);
    var modal = document.getElementById('password-modal');
    var input = document.getElementById('password-input');
    var tog   = document.getElementById('password-toggle');
    var sub   = document.getElementById('password-submit');
    var err   = document.getElementById('password-error');
    input.value = ''; input.setAttribute('type','password');
    err.style.display = 'none';
    tog.textContent = 'Show';
    tog.setAttribute('aria-pressed', 'false');
    modal.oncancel = function (event) { event.preventDefault(); };
    modal.showModal();
    input.focus();
    tog.onclick = function () {
        var revealed = input.type === 'password';
        input.type = revealed ? 'text' : 'password';
        tog.textContent = revealed ? 'Hide' : 'Show';
        tog.setAttribute('aria-pressed', String(revealed));
    };
    input.oncopy = input.oncut = function (event) {
        if (input.type === 'password') event.preventDefault();
    };
    input.onkeydown = function (e) { if (e.key === 'Enter' && !e.isComposing) sub.click(); };
    sub.onclick = function () {
        if (sub.disabled) return;
        var pw = input.value;
        if (!pw) return;
        err.style.display = 'none';
        sub.disabled = true;
        sub.textContent = 'Checking\u2026';
        fetch('/api/login', { method: 'POST', headers: {'Content-Type':'application/json'}, body: JSON.stringify(pw) })
            .then(function (r) {
                if (r.status === 401) {
                    err.textContent = 'Incorrect password';
                    err.style.display = 'block';
                    input.select();
                    startPasswordCooldown(sub, 3);
                    return;
                }
                if (!r.ok) throw new Error('Login failed');
                sub.disabled = false;
                sub.textContent = 'Join room';
                input.value = '';
                input.type = 'password';
                modal.close(); pwModalActive = false;
                loadFileList(false);
                connectSSE();
            })
            .catch(function () {
                sub.disabled = false;
                sub.textContent = 'Join room';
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
            btn.textContent = 'Join room';
        } else {
            btn.textContent = 'Wait ' + remaining + 's\u2026';
        }
    }, 1000);
}

var currentFilePage = null, requestedFilePage = 0, roomGeneration = 0;

function fileBadge(name) {
    var dot = name.lastIndexOf('.');
    var ext = dot > 0 && dot < name.length - 1 ? name.slice(dot + 1) : '';
    var label = /^[A-Za-z0-9]{1,4}$/.test(ext) ? ext.toUpperCase() : '';
    return '<span class="file-badge" aria-hidden="true">' + escapeHtml(label) + '</span>';
}

function renderFileList(result) {
    var previous = currentFilePage;
    currentFilePage = result;
    requestedFilePage = result.page;
    if (!previous || previous.total !== result.total || previous.page !== result.page) {
        document.getElementById('file-pager').hidden = result.pages <= 1;
        document.getElementById('files-prev').disabled = result.page === 0;
        document.getElementById('files-next').disabled = result.page + 1 >= result.pages;
        document.getElementById('file-page-status').textContent = result.pages
            ? (result.page + 1) + ' / ' + result.pages + ' · ' + result.total + ' files' : '';
    }
    if (previous && previous.files.length === result.files.length && result.files.every(function (file, i) {
        return file.name === previous.files[i].name && file.size === previous.files[i].size;
    })) return;

    document.getElementById('download-list').innerHTML = result.files.map(function (file) {
        var name = escapeHtml(file.name);
        return '<div class="download-item">' + fileBadge(file.name) + '<div class="file-info">' +
            '<span class="file-name" dir="auto" title="' + name + '">' + name + '</span>' +
            '<span class="file-size">' + formatSize(file.size) + '</span></div>' +
            '<a class="download-btn" aria-label="Download ' + name + '" download="' + name +
            '" href="/api/download?file=' + encodeURIComponent(file.name) + '">Download</a></div>';
    }).join('') || '<p class="empty-msg"><strong>No files shared yet.</strong>' +
        'Files will appear here when someone shares them.</p>';
}

var fileRequest = null, queuedFileRefresh = null, fileRefreshTimer, fileRetryTimer;

function scheduleFileRefresh() {
    if (fileRefreshTimer) return;
    fileRefreshTimer = setTimeout(function () {
        fileRefreshTimer = null;
        loadFileList(true);
    }, 150);
}

function loadFileList(silent) {
    if (pwModalActive) return;
    clearTimeout(fileRetryTimer);
    if (fileRequest) {
        queuedFileRefresh = (queuedFileRefresh ?? true) && silent;
        return;
    }
    fileRequest = new AbortController();
    var page = requestedFilePage;
    var generation = roomGeneration;
    fetch('/api/files/page?page=' + page, { signal: fileRequest.signal })
        .then(function (r) {
            if (generation !== roomGeneration) return;
            if (r.status === 401) { askPassword(); return Promise.reject('unauth'); }
            if (!r.ok) throw new Error('Failed to load files');
            return r.json();
        })
        .then(function (result) {
            if (generation === roomGeneration && page === requestedFilePage) renderFileList(result);
        })
        .catch(function (e) {
            if (generation !== roomGeneration || page !== requestedFilePage || pwModalActive || e === 'unauth') return;
            if (!silent) showNotification('Failed to load files', true);
            // A healthy event stream may never announce another file change.
            fileRetryTimer = setTimeout(function () { loadFileList(true); }, 5000);
        })
        .finally(function () {
            if (generation !== roomGeneration) return;
            fileRequest = null;
            if (queuedFileRefresh !== null) {
                var queuedSilent = queuedFileRefresh;
                queuedFileRefresh = null;
                loadFileList(queuedSilent);
            }
        });
}

var serverUploadItems = Object.create(null);

var TRASH_ICON = '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false"><path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v6M14 11v6"/></svg>';

// Both local and incoming transfers use the same meter. Create and find its
// nodes once; subsequent progress events change only text and the painted fill.
function transferRow(filename, incoming) {
    var row = document.createElement('div');
    row.className = incoming ? 'progress-item server-upload' : 'progress-item';
    var cancelLabel = incoming ? 'Cancel incoming transfer' : 'Cancel upload';
    row.innerHTML = '<div class="progress-info"><span></span><span class="progress-percent"></span>' +
        '<button type="button" class="cancel-btn" aria-label="' + cancelLabel + '" title="' + cancelLabel + '">' + TRASH_ICON + '</button>' +
        '</div><div class="progress-bar-container" role="progressbar"><div class="progress-bar-fill"></div></div>' +
        '<div class="progress-stats"><span></span><span></span></div>';
    var title = row.querySelector('.progress-info > span');
    title.title = filename;
    title.textContent = filename;
    title.dir = 'auto';
    var meter = row.querySelector('.progress-bar-container');
    meter.setAttribute('aria-label', (incoming ? 'Incoming: ' : 'Uploading: ') + filename);
    var fill = row.querySelector('.progress-bar-fill');
    var percent = row.querySelector('.progress-percent');
    var stats = row.querySelectorAll('.progress-stats span');
    var cancel = row.querySelector('.cancel-btn');
    var lastPercent;
    function update(loaded, total, speed) {
        // Only the host's response confirms completion, even when all bytes have left the device.
        var next = total > 0 ? Math.min(99, Math.round(loaded * 100 / total)) : null;
        if (next !== lastPercent) {
            if (next === null) meter.removeAttribute('aria-valuenow');
            else meter.setAttribute('aria-valuenow', String(next));
            fill.style.transform = 'scaleX(' + (next ?? 0) / 100 + ')';
            percent.textContent = next === null ? '—' : next + '%';
            lastPercent = next;
        }
        var bytes = total > 0 ? formatSize(loaded) + ' / ' + formatSize(total) : formatSize(loaded);
        var rate = speed > 0 ? formatSpeed(speed) : '—';
        if (!incoming && total > 0 && loaded >= total) rate = 'Waiting for host…';
        if (stats[0].textContent !== bytes) stats[0].textContent = bytes;
        if (stats[1].textContent !== rate) stats[1].textContent = rate;
    }
    return { row, update, cancel };
}

function handleServerUploadProgress(data) {
    var fname = data.filename || '';
    if (!fname) return;
    var key = data.id || fname;
    var container = document.getElementById('download-progress-container');

    if (data.done) {
        var ex = serverUploadItems[key];
        if (ex) {
            ex.row.remove();
            delete serverUploadItems[key];
        }
        return;
    }

    var item = serverUploadItems[key];
    var now = performance.now();
    var loaded = data.loaded || 0;
    if (!item) {
        item = serverUploadItems[key] = transferRow(fname, true);
        item.started = now;
        item.firstBytes = loaded;
        item.cancel.onclick = function () { cancelServerUpload(key); };
        container.appendChild(item.row);
    }
    var elapsed = now - item.started;
    item.update(loaded, data.total, elapsed > 400 ? (loaded - item.firstBytes) * 1000 / elapsed : 0);
}

function cancelServerUpload(key) {
    var item = serverUploadItems[key];
    if (!item) return;
    delete serverUploadItems[key];
    item.row.remove();
    fetch('/api/upload/cancel', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: JSON.stringify({ id: key })
    }).then(function (r) {
        if (r.status === 401) askPassword();
    }).catch(function () {});
}

var uploadQueue = [];
var uploadHead = 0, waitingPage = 0, uploading = false;
var successfulUploads = 0, lastUploadedName = '';
var WAITING_PAGE_SIZE = 12;

function renderWaitingUploads() {
    var count = uploadQueue.length - uploadHead;
    var pages = Math.ceil(count / WAITING_PAGE_SIZE);
    waitingPage = Math.max(0, Math.min(waitingPage, pages - 1));
    document.getElementById('upload-waiting').hidden = count === 0;
    var list = document.getElementById('queued-files');
    if (!count) { list.replaceChildren(); return; }
    document.getElementById('upload-queue-count').textContent = count + ' waiting';
    document.getElementById('upload-queue-pager').hidden = pages <= 1;
    document.getElementById('upload-queue-page').textContent = (waitingPage + 1) + ' / ' + pages;
    document.getElementById('uploads-prev').disabled = waitingPage === 0;
    document.getElementById('uploads-next').disabled = waitingPage + 1 >= pages;

    var start = uploadHead + waitingPage * WAITING_PAGE_SIZE;
    var rows = document.createDocumentFragment();
    uploadQueue.slice(start, start + WAITING_PAGE_SIZE).forEach(function (file, i) {
        var row = document.createElement('li');
        var name = document.createElement('span');
        name.textContent = name.title = file.name;
        name.dir = 'auto';
        var cancel = document.createElement('button');
        cancel.type = 'button';
        cancel.className = 'cancel-btn';
        cancel.innerHTML = TRASH_ICON;
        cancel.title = 'Cancel ' + file.name;
        cancel.setAttribute('aria-label', 'Cancel ' + file.name);
        cancel.onclick = function () {
            uploadQueue.splice(start + i, 1);
            renderWaitingUploads();
        };
        row.append(name, cancel);
        rows.appendChild(row);
    });
    list.replaceChildren(rows);
}

function enqueueUploads(files) {
    for (var i = 0; i < files.length; i++) uploadQueue.push(files[i]);
    processUploadQueue();
}

function processUploadQueue() {
    if (uploading || uploadHead === uploadQueue.length) {
        renderWaitingUploads();
        if (!uploading && successfulUploads > 0) {
            if (successfulUploads === 1) showNotification('Uploaded: ', false, lastUploadedName);
            else showNotification(successfulUploads + ' files uploaded');
            successfulUploads = 0;
            lastUploadedName = '';
        }
        return;
    }
    var file = uploadQueue[uploadHead];
    uploadQueue[uploadHead++] = null;
    // Release consumed slots without shifting every remaining file on each upload.
    if (uploadHead === uploadQueue.length || (uploadHead >= 128 && uploadHead * 2 >= uploadQueue.length)) {
        uploadQueue = uploadQueue.slice(uploadHead);
        uploadHead = 0;
    }
    uploading = true;
    renderWaitingUploads();
    var transfer = transferRow(file.name, false);
    transfer.update(0, file.size, 0);
    document.getElementById('upload-progress-container').replaceChildren(transfer.row);
    uploadSingleFile(file, transfer, function () {
        transfer.row.remove();
        uploading = false;
        processUploadQueue();
    });
}

function uploadSingleFile(file, transfer, done) {
    var t0 = performance.now(), cleaned = false;

    function cleanup() {
        if (cleaned) return; cleaned = true;
        done();
    }

    var xhr = new XMLHttpRequest();
    xhr.open('PUT', '/api/upload?file=' + encodeURIComponent(file.name), true);
    xhr.setRequestHeader('X-File-Size', String(file.size));
    transfer.cancel.onclick = function () {
        xhr.abort();
        showNotification('Cancelled: ', false, file.name);
        cleanup();
    };

    function failed(reason) {
        if (cleaned) return;
        var earlier = successfulUploads ? ' · ' + successfulUploads + ' uploaded' : '';
        successfulUploads = 0;
        showNotification(reason + ': ', true, file.name, earlier);
        cleanup();
    }

    xhr.upload.onprogress = function (e) {
        if (cleaned) return;
        var elapsed = performance.now() - t0;
        transfer.update(e.loaded, file.size, elapsed > 0 ? e.loaded * 1000 / elapsed : 0);
    };
    xhr.onload  = function () {
        if (cleaned) return;
        if (xhr.status >= 200 && xhr.status < 300) {
            successfulUploads++;
            lastUploadedName = file.name;
            cleanup();
        } else {
            failed('Upload failed (HTTP ' + xhr.status + ')');
        }
    };
    xhr.onerror = function () { failed('Upload error'); };
    xhr.ontimeout = function () { failed('Upload timed out'); };
    xhr.send(file);
}

var eventSource = null, wasConnected = false, reconnectTimer, fallbackTimer;

function disconnectSSE() {
    clearTimeout(reconnectTimer);
    clearTimeout(fallbackTimer);
    clearTimeout(chatRetryTimer);
    if (eventSource) eventSource.close();
    eventSource = null;
}

function connectSSE() {
    disconnectSSE();
    if (pwModalActive) return;
    var stream = eventSource = new EventSource('/api/events');

    function pollWhileConnecting() {
        if (stream !== eventSource) return;
        loadFileList(true);
        pollChat();
        fallbackTimer = setTimeout(pollWhileConnecting, 3000);
    }
    fallbackTimer = setTimeout(pollWhileConnecting, 3000);

    stream.onopen = function () {
        if (stream !== eventSource) return;
        clearTimeout(fallbackTimer);
        if (wasConnected) {
            resetRoomView();
            showNotification('Reconnected');
        } else {
            scheduleFileRefresh();
            if (chatRequest) chatSyncQueued = true;
            else pollChat();
        }
        wasConnected = true;
    };

    stream.addEventListener('file_added', scheduleFileRefresh);
    stream.addEventListener('file_deleted', scheduleFileRefresh);

    stream.addEventListener('session_reset', resetRoomView);

    stream.addEventListener('upload_progress', function (e) {
        try { handleServerUploadProgress(JSON.parse(e.data)); } catch (ex) {}
    });

    stream.addEventListener('chat_message', function (e) {
        try {
            var msg = JSON.parse(e.data);
            renderIncomingChatMessage(msg);
        } catch (ex) {}
    });

    stream.onerror = function () {
        if (eventSource !== stream) return;
        if (wasConnected) showNotification('Connection lost, reconnecting\u2026', true);
        document.getElementById('download-progress-container').replaceChildren();
        serverUploadItems = Object.create(null);
        disconnectSSE();
        reconnectTimer = setTimeout(function () {
            loadFileList(true);
            pollChat();
            connectSSE();
        }, 3000);
    };
}

var chatUsername = '';
var chatOffset = 0, chatTarget = 0, chatRequest = null, chatAbort = null;
var chatRetryTimer, chatSyncQueued = false;
var CHAT_VISIBLE_LIMIT = 300;
var bubbleText = new WeakMap();

var COPY_ICON = '<rect x="9" y="9" width="11" height="11" rx="2.5"/><path d="M5 15V6.5A2.5 2.5 0 0 1 7.5 4H15"/>';
var CHECK_ICON = '<path d="M5 12.5l4.5 4.5L19 7.5"/>';

function copyChatBubble(bubble) {
    var button = bubble.querySelector ? bubble.querySelector('.chat-copy') : null;
    return copyText(bubbleText.get(bubble)).then(function (copied) {
        showNotification(copied ? 'Message copied' : 'Copy failed', !copied);
        var icon = button && button.querySelector('svg');
        if (copied && icon) {
            clearTimeout(button.checkTimer);
            icon.innerHTML = CHECK_ICON;
            button.classList.add('copied');
            button.setAttribute('aria-label', 'Copied');
            button.checkTimer = setTimeout(function () {
                icon.innerHTML = COPY_ICON;
                button.classList.remove('copied');
                button.setAttribute('aria-label', 'Copy message');
            }, 1600);
        }
    });
}

try { chatUsername = localStorage.getItem('emwebshare_username') || ''; } catch (e) {}

function autoResizeChatInput(el) {
    if (typeof CSS !== 'undefined' && CSS.supports('field-sizing', 'content')) return;
    el.style.height = 'auto';
    var maxH = 140;
    // scrollHeight includes padding but excludes the two 1px borders.
    var height = el.scrollHeight + 2;
    el.style.height = Math.min(height, maxH) + 'px';
    el.style.overflowY = height > maxH ? 'auto' : 'hidden';
}

function chatIsScrolledAway(box) {
    return box.scrollHeight - box.clientHeight - box.scrollTop > 180;
}

function updateChatScrollButton() {
    var box = document.getElementById('chat-messages');
    var prompt = document.getElementById('chat-scroll-latest');
    if (!box || !prompt) return;
    prompt.hidden = !chatIsScrolledAway(box);
}

function initChat() {
    var usernameInput = document.getElementById('chat-username-input');
    var chatInput     = document.getElementById('chat-input');
    var sendBtn       = document.getElementById('chat-send-btn');
    var messages      = document.getElementById('chat-messages');
    var scrollLatest  = document.getElementById('chat-scroll-btn');
    if (scrollLatest) {
        scrollLatest.onclick = function () {
            if (typeof messages.scrollTo === 'function') {
                messages.scrollTo({ top: messages.scrollHeight, behavior: 'smooth' });
            } else {
                messages.scrollTop = messages.scrollHeight;
            }
            updateChatScrollButton();
        };
    }
    messages.addEventListener('scroll', updateChatScrollButton);

    usernameInput.value = chatUsername;

    var avatar = document.getElementById('chat-avatar');
    function showAvatar() {
        var first = Array.from(chatUsername.trim() || 'User')[0] || 'U';
        if (avatar) avatar.textContent = first.toUpperCase();
    }
    showAvatar();
    usernameInput.addEventListener('input', function () {
        chatUsername = usernameInput.value;
        showAvatar();
        try { localStorage.setItem('emwebshare_username', chatUsername.trim()); } catch (e) {}
    });

    var isTouch = window.matchMedia && window.matchMedia('(pointer: coarse)').matches;
    chatInput.addEventListener('input', function () {
        autoResizeChatInput(chatInput);
    });

    // Without this, a tap focuses the button and dismisses the soft keyboard
    // before the click can send. Keyboard users can still tab to Send.
    sendBtn.addEventListener('pointerdown', function (e) {
        if (e.button === 0 && document.activeElement === chatInput) e.preventDefault();
    });
    sendBtn.onclick = sendChatMessage;
    messages.addEventListener('mousedown', function (event) {
        if (document.activeElement === chatInput && event.target.closest('.chat-copy')) event.preventDefault();
    });
    messages.addEventListener('click', function (event) {
        var button = event.target.closest('.chat-copy');
        var bubble = button && button.closest('.chat-msg');
        if (bubble) copyChatBubble(bubble);
    });
    chatInput.onkeydown = function (e) {
        // WebKit can report isComposing=false on the candidate-acceptance key.
        if (e.key === 'Enter' && !e.isComposing && e.keyCode !== 229 &&
            !e.shiftKey && !e.altKey && !e.ctrlKey && !e.metaKey && !isTouch) {
            e.preventDefault();
            if (!e.repeat) sendChatMessage();
        }
    };
}

function renderIncomingChatMessage(m) {
    if (m.id <= chatOffset) return;
    chatTarget = Math.max(chatTarget, m.id);
    if (m.id === chatOffset + 1) {
        appendChatMessages([m]);
        chatOffset = m.id;
    }
    if (chatOffset < chatTarget) pollChat();
}

function pollChat() {
    if (pwModalActive || chatRequest !== null) return;
    clearTimeout(chatRetryTimer);
    var generation = roomGeneration;
    var target = chatTarget;
    var offset = chatOffset;
    var retry = false;
    chatAbort = new AbortController();
    chatRequest = fetch('/api/chat/history?offset=' + offset + '&limit=' + CHAT_VISIBLE_LIMIT,
        { signal: chatAbort.signal })
        .then(function (r) {
            if (r.status === 401 && generation === roomGeneration) askPassword();
            if (!r.ok) throw new Error('Failed to load chat');
            return r.json();
        })
        .then(function (data) {
            if (generation !== roomGeneration) return;
            if (data.total < offset) {
                resetRoomView();
                return;
            }
            var messages = data.messages.filter(function (m) { return m.id > chatOffset; });
            if (messages.length) appendChatMessages(messages);
            chatOffset = Math.max(chatOffset, data.total);
        }).catch(function () { retry = true; }).finally(function () {
            if (generation !== roomGeneration) return;
            chatRequest = null;
            chatAbort = null;
            if (pwModalActive) return;
            if (chatSyncQueued || (chatTarget > target && chatOffset < chatTarget)) {
                chatSyncQueued = false;
                pollChat();
            } else if (retry || chatOffset < chatTarget) {
                chatRetryTimer = setTimeout(pollChat, 5000);
            }
        });
}

function resetRoomView() {
    roomGeneration++;
    clearTimeout(chatRetryTimer);
    clearTimeout(fileRetryTimer);
    if (fileRequest) fileRequest.abort();
    fileRequest = null;
    queuedFileRefresh = null;
    chatSyncQueued = false;
    document.getElementById('download-progress-container').replaceChildren();
    serverUploadItems = Object.create(null);
    if (chatAbort) chatAbort.abort();
    chatAbort = null;
    chatRequest = null;
    chatOffset = chatTarget = 0;
    document.getElementById('chat-messages').replaceChildren();
    updateChatScrollButton();
    document.getElementById('chat-send-btn').disabled = false;
    currentFilePage = null;
    requestedFilePage = 0;
    document.getElementById('file-pager').hidden = true;
    document.getElementById('download-list').replaceChildren();
    scheduleFileRefresh();
    pollChat();
}

function sendChatMessage() {
    var input = document.getElementById('chat-input');
    var msg   = input.value.replace(/\r\n/g, '\n').replace(/\r/g, '\n');
    var send = document.getElementById('chat-send-btn');
    if (send.disabled || !msg.trim()) return;
    send.disabled = true;

    var generation = roomGeneration;
    var user = chatUsername.trim();

    var payload = JSON.stringify({ username: user, message: msg });
    fetch('/api/chat', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json' },
        body: payload
    }).then(function (r) {
        if (generation !== roomGeneration) return;
        if (r.status === 401) { askPassword(); return; }
        if (!r.ok) throw new Error('Send failed');
        if (input.value === msg) { input.value = ''; autoResizeChatInput(input); }
    }).catch(function () {
        if (generation === roomGeneration) showNotification('Failed to send message', true);
    }).finally(function () {
        if (generation === roomGeneration) send.disabled = false;
    });
}

function chatBubble(m) {
    var div = document.createElement('div');
    div.className = 'chat-msg';

    var hasUser = m.username && m.username.trim();
    if (hasUser && chatUsername.trim() && m.username.trim() === chatUsername.trim()) div.classList.add('mine');
    div.innerHTML =
        '<div class="chat-msg-header">' +
            (hasUser
                ? '<bdi class="chat-username">' + escapeHtml(m.username) + '</bdi>'
                : '<span class="chat-anon">User</span>') +
            (m.time ? '<span class="chat-time">Sent ' + escapeHtml(m.time) + '</span>' : '') +
        '</div>' +
        '<div class="chat-text" dir="auto">' + escapeHtml(m.message) + '</div>' +
        '<div class="chat-foot">' +
            '<button type="button" class="chat-copy" aria-label="Copy message" title="Copy message">' +
                '<svg class="icon" viewBox="0 0 24 24" aria-hidden="true" focusable="false">' +
                COPY_ICON + '</svg>' +
            '</button>' +
        '</div>';

    bubbleText.set(div, m.message);
    return div;
}

function appendChatMessages(messages) {
    var box = document.getElementById('chat-messages');
    var follow = box.scrollHeight - box.clientHeight - box.scrollTop < 32;
    var visible = messages.length > CHAT_VISIBLE_LIMIT ? messages.slice(-CHAT_VISIBLE_LIMIT) : messages;
    while (box.children.length + visible.length > CHAT_VISIBLE_LIMIT) box.removeChild(box.firstChild);
    box.append(...visible.map(chatBubble));
    if (follow) box.scrollTop = box.scrollHeight;
    updateChatScrollButton();
}

document.addEventListener('DOMContentLoaded', function () {
    loadFileList(false);
    connectSSE();
    initChat();
    pollChat();

    document.getElementById('refresh-btn').onclick = function () { loadFileList(false); };
    function turnPage(delta) {
        if (!currentFilePage) return;
        requestedFilePage = Math.max(0, Math.min(currentFilePage.pages - 1, currentFilePage.page + delta));
        loadFileList(false);
    }
    document.getElementById('files-prev').onclick = function () { turnPage(-1); };
    document.getElementById('files-next').onclick = function () { turnPage(1); };
    document.getElementById('browse-btn').onclick  = function () {
        document.getElementById('file-input').click();
    };
    document.getElementById('uploads-prev').onclick = function () { waitingPage--; renderWaitingUploads(); };
    document.getElementById('uploads-next').onclick = function () { waitingPage++; renderWaitingUploads(); };
    document.getElementById('clear-upload-queue').onclick = function () {
        uploadQueue = [];
        uploadHead = 0;
        renderWaitingUploads();
    };

    var folderInput = document.getElementById('folder-input');
    var folderButton = document.getElementById('folder-btn');
    folderButton.hidden = !('webkitdirectory' in folderInput);
    folderButton.onclick = function () { folderInput.click(); };
    folderInput.onchange = document.getElementById('file-input').onchange = function () {
        if (!this.files.length) return;
        enqueueUploads(this.files);
        this.value = '';
    };

    var drop = document.getElementById('drop-area');
    drop.ondragover  = function (e) { e.preventDefault(); drop.classList.add('highlight'); };
    drop.ondragleave = function ()  { drop.classList.remove('highlight'); };
    drop.ondrop      = function (e) {
        e.preventDefault(); drop.classList.remove('highlight');
        enqueueUploads(e.dataTransfer.files);
    };
});

function checkCertificateLink() {
    fetch('/cert.crt', { method: 'HEAD' })
        .then(function (r) { document.getElementById('cert-download-link').hidden = !r.ok; })
        .catch(function () {});
}

(function initRoomViewport() {
    // Desktop-site mode and the on-screen keyboard can make the visible
    // viewport smaller than the layout viewport. Keep chat and navigation in it.
    if (typeof window === 'undefined' || !window.visualViewport) return;
    var viewport = window.visualViewport;
    function resize() {
        var style = document.documentElement.style;
        style.setProperty('--room-viewport-height', viewport.height + 'px');
        style.setProperty('--room-viewport-bottom', Math.max(0,
            window.innerHeight - viewport.height - viewport.offsetTop) + 'px');
    }
    viewport.addEventListener('resize', resize);
    viewport.addEventListener('scroll', resize);
    resize();
})();

(function initTabs() {
    var bar = document.getElementById('tab-bar');
    if (!bar || typeof bar.querySelectorAll !== 'function') return;
    var buttons = bar.querySelectorAll('button');
    var current = 'files';
    function show(tab) {
        current = tab;
        document.body.setAttribute('data-tab', tab);
        buttons.forEach(function (button) {
            button.setAttribute('aria-pressed', String(button.dataset.tab === tab));
        });
    }
    show(current);
    buttons.forEach(function (button) {
        button.addEventListener('click', function () {
            show(button.dataset.tab);
            if (button.dataset.tab === 'info') checkCertificateLink();
            window.scrollTo(0, 0);
        });
    });
})();

(function initAppearance() {
    var group = document.getElementById('appearance');
    if (!group || typeof group.querySelectorAll !== 'function') return;
    var buttons = group.querySelectorAll('button');
    function apply(choice) {
        var root = document.documentElement;
        if (choice === 'dark' || choice === 'light') root.setAttribute('data-theme', choice);
        else root.removeAttribute('data-theme');
        buttons.forEach(function (button) {
            button.setAttribute('aria-pressed', String(button.dataset.themeChoice === choice));
        });
    }
    var saved = 'system';
    try { saved = localStorage.getItem('emwebshare_theme') || 'system'; } catch (e) {}
    apply(saved);
    buttons.forEach(function (button) {
        button.addEventListener('click', function () {
            var choice = button.dataset.themeChoice;
            apply(choice);
            try {
                if (choice === 'system') localStorage.removeItem('emwebshare_theme');
                else localStorage.setItem('emwebshare_theme', choice);
            } catch (e) {}
        });
    });
})();
