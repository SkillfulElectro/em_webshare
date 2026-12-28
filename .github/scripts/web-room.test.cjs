const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { resolve } = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const scripts = readFileSync(resolve(__dirname, '../../web/scripts.js'), 'utf8');
const sponsor = readFileSync(resolve(__dirname, '../../web/sponsor.js'), 'utf8');

test('chat can shrink without pushing its composer under the compact centered navigation', () => {
    const css = readFileSync(resolve(__dirname, '../../web/styles.css'), 'utf8');
    const history = css.match(/#chat-messages\s*\{([^}]+)\}/)[1];
    assert.match(history, /min-height:\s*0/);
    assert.match(history, /overflow-y:\s*auto/);
    assert.match(css, /--room-viewport-height/);
    assert.match(css, /--room-viewport-bottom/);
    assert.match(css, /width:\s*min\(320px, calc\(100% - 32px\)\)/);
    assert.match(css, /left:\s*50%; transform:\s*translateX\(-50%\)/);
});

test('room layout adapts rows, chat and navigation for desktop while preserving narrow mobile layout', () => {
    const css = readFileSync(resolve(__dirname, '../../web/styles.css'), 'utf8');
    assert.doesNotMatch(css, /\.top nav \{ display: none; \}/);
    assert.match(css, /@media \(min-width: 681px\)[\s\S]*?\.file-badge \{ flex-basis: 46px;/);
    assert.match(css, /@media \(min-width: 1100px\)[\s\S]*?\.chat-text \{ font-size: 1\.08rem; \}/);
    assert.match(css, /@media \(min-width: 1100px\)[\s\S]*?#tab-bar \{ width: 360px; \}/);
    assert.match(css, /#chat-inner \{[^}]*width: 100%;/);
    assert.doesNotMatch(css, /#chat-inner \{ max-width: 96rem;/);
    assert.match(css, /@media \(min-width: 1100px\)[\s\S]*?body\[data-tab=chat\] #chat-panel \{ max-width: 112rem;/);
    assert.match(css, /@media \(min-width: 1600px\)[\s\S]*?\.chat-msg \{ max-width: min\(60%, 74rem\); \}/);
    assert.match(css, /@media \(min-width: 1600px\)[\s\S]*?\.combined-layout \{ gap: 1\.75rem; \}/);
    assert.match(css, /@media \(pointer: coarse\) and \(min-width: 681px\)[\s\S]*?min-height: 48px;/);
    assert.match(css, /@media \(max-width: 680px\)[\s\S]*?\.chat-msg \{ max-width: 88%; \}/);
});

test('desktop users can jump back to the latest chat after scrolling up', async () => {
    const { context } = room({ renderChat: true });
    context.initChat();
    const box = context.document.getElementById('chat-messages');
    const prompt = context.document.getElementById('chat-scroll-latest');
    const button = context.document.getElementById('chat-scroll-btn');
    box.scrollHeight = 1600; box.clientHeight = 500; box.scrollTop = 0;
    context.appendChatMessages([{ id: 1, message: 'hello' }]);
    assert.equal(prompt.hidden, false);
    let jumped = false;
    box.scrollTo = options => { jumped = options.top === box.scrollHeight; box.scrollTop = box.scrollHeight; };
    button.onclick();
    assert.equal(jumped, true);
    assert.equal(prompt.hidden, true);
});

test('project site keeps navigation and scales cards for phone, tablet and desktop', () => {
    const css = readFileSync(resolve(__dirname, '../../site/site.css'), 'utf8');
    assert.doesNotMatch(css, /\.top nav \{ display: none; \}/);
    assert.match(css, /@media \(min-width: 90rem\)[\s\S]*?\.shots \{ width: min\(39rem, 100%\); height: 45rem; \}/);
    assert.match(css, /@media \(max-width: 62rem\)[\s\S]*?\.grid\.three \{ grid-template-columns: repeat\(2, 1fr\); \}/);
    assert.match(css, /@media \(max-width: 44rem\)[\s\S]*?\.grid\.three, \.grid\.four \{ grid-template-columns: 1fr; \}/);
    assert.match(css, /@media \(max-width: 44rem\)[\s\S]*?flex-direction: column/);
});

test('chat tracks visible viewport changes in desktop-site mode and with a keyboard', () => {
    const styles = new Map();
    const events = {};
    const viewport = {
        height: 700, offsetTop: 0,
        addEventListener(name, callback) { events[name] = callback; }
    };
    const context = vm.createContext({
        window: { innerHeight: 700, visualViewport: viewport },
        document: { documentElement: { style: { setProperty(name, value) { styles.set(name, value); } } } }
    });
    const start = scripts.indexOf('(function initRoomViewport()');
    vm.runInContext(scripts.slice(start, scripts.indexOf('(function initTabs()', start)), context);
    assert.equal(styles.get('--room-viewport-height'), '700px');
    assert.equal(styles.get('--room-viewport-bottom'), '0px');
    viewport.height = 380;
    events.resize();
    assert.equal(styles.get('--room-viewport-height'), '380px');
    assert.equal(styles.get('--room-viewport-bottom'), '320px');
    viewport.offsetTop = 50;
    events.scroll();
    assert.equal(styles.get('--room-viewport-bottom'), '270px');
});

function room({ renderChat = false } = {}) {
    const elements = new Map();
    const timers = new Map();
    const requests = [];
    const streams = [];
    const messages = [];
    const pages = [];
    let timerId = 0;
    class Stream {
        constructor() { streams.push(this); }
        close() { this.closed = true; }
        addEventListener() {}
    }
    function element() {
        return {
            children: [],
            get firstElementChild() { return this.children.find(child => !child.removed); },
            style: {},
            classList: new Set(),
            attributes: new Map(),
            append(...children) { this.children.push(...children); },
            appendChild(child) { this.children.push(child); },
            replaceChildren(...children) { this.children = children; },
            setAttribute(name, value) { this.attributes.set(name, value); },
            removeAttribute(name) { this.attributes.delete(name); },
            addEventListener(type, callback) { this[type] = callback; },
            remove() { this.removed = true; },
            showModal() { this.open = true; },
            focus() {}
        };
    }
    const context = vm.createContext({
        document: {
            addEventListener() {},
            createElement: element,
            getElementById(id) {
                if (!elements.has(id)) elements.set(id, element());
                return elements.get(id);
            }
        },
        window: {},
        EventSource: Stream,
        AbortController,
        performance,
        setTimeout(callback) { timers.set(++timerId, callback); return timerId; },
        clearTimeout(id) { timers.delete(id); },
        fetch(url, options) {
            return new Promise(resolve => requests.push({
                url, signal: options?.signal, body: options?.body,
                reply(data, status = 200) { resolve({ ok: status < 400, status, json: async () => data }); }
            }));
        }
    });
    vm.runInContext(scripts, context);
    if (!renderChat) context.appendChatMessages = batch => messages.push(...batch.map(message => message.id));
    context.renderFileList = page => pages.push(page.page);
    return { context, elements, timers, requests, streams, messages, pages };
}

const settle = () => new Promise(resolve => setImmediate(resolve));
const chat = (...ids) => ({ total: ids.at(-1), messages: ids.map(id => ({ id })) });

test('live chat fills gaps in order without duplicating history', async () => {
    const { context, requests, messages } = room();
    context.pollChat();
    context.renderIncomingChatMessage({ id: 4 });
    context.pollChat();
    assert.equal(requests.length, 1);
    requests[0].reply(chat(1, 2, 3));
    await settle();
    assert.equal(requests[1].url, '/api/chat/history?offset=3&limit=300');
    context.renderIncomingChatMessage({ id: 4 });
    requests[1].reply(chat(4, 5));
    await settle();
    assert.deepEqual(messages, [1, 2, 3, 4, 5]);
});

test('a room reset ignores older history and clears the file pager immediately', async () => {
    const { context, requests, messages, elements } = room();
    context.pollChat();
    context.resetRoomView();
    assert.equal(requests[0].signal.aborted, true);
    assert.equal(elements.get('file-pager').hidden, true);
    requests[0].reply(chat(6, 7));
    requests[1].reply(chat(1, 2));
    await settle();
    assert.deepEqual(messages, [1, 2]);
});

test('opening SSE catches up even when the initial history request is still running', async () => {
    const { context, requests, messages, streams, timers } = room();
    context.pollChat();
    context.connectSSE();
    streams[0].onopen();
    requests[0].reply(chat(1));
    await settle();
    assert.equal(requests[1].url, '/api/chat/history?offset=1&limit=300');
    requests[1].reply(chat(2));
    await settle();
    assert.deepEqual(messages, [1, 2]);
    // Run the single file refresh queued on open. An idle stream needs no timer.
    assert.equal(timers.size, 1);
    const [[id, refresh]] = timers;
    timers.delete(id);
    refresh();
    requests[2].reply({ page: 0 });
    await settle();
    assert.equal(timers.size, 0);
});

test('a failed history request retries without waiting for another message', async () => {
    const { context, requests, messages, timers } = room();
    context.pollChat();
    requests[0].reply(null, 503);
    await settle();
    assert.equal(timers.size, 1);
    const [[id, retry]] = timers;
    timers.delete(id);
    retry();
    requests[1].reply(chat(1));
    await settle();
    assert.deepEqual(messages, [1]);
    assert.equal(timers.size, 0);
});

test('a page change during a refresh renders only the requested page', async () => {
    const { context, requests, pages } = room();
    context.loadFileList(true);
    context.requestedFilePage = 1;
    context.loadFileList(false);
    requests[0].reply({ page: 0 });
    await settle();
    assert.equal(requests[1].url, '/api/files/page?page=1');
    requests[1].reply({ page: 1 });
    await settle();
    assert.deepEqual(pages, [1]);
});

test('a failed file refresh retries the requested page and then idles', async () => {
    const { context, requests, pages, timers } = room();
    context.currentFilePage = { page: 0 };
    context.requestedFilePage = 1;
    context.loadFileList(true);
    requests[0].reply(null, 503);
    await settle();
    assert.equal(timers.size, 1);
    const [[id, retry]] = timers;
    timers.delete(id);
    retry();
    assert.equal(requests[1].url, '/api/files/page?page=1');
    requests[1].reply({ page: 1 });
    await settle();
    assert.deepEqual(pages, [1]);
    assert.equal(timers.size, 0);
});

test('a new room can load files before the previous room responds', async () => {
    const { context, requests, pages, timers } = room();
    context.loadFileList(true);
    context.resetRoomView();
    assert.equal(requests[0].signal.aborted, true);
    const [[id, refresh]] = timers;
    timers.delete(id);
    refresh();
    assert.equal(requests[2].url, '/api/files/page?page=0');
    requests[0].reply(null, 401);
    await settle();
    context.requestedFilePage = 1;
    context.loadFileList(false);
    assert.equal(requests.length, 3); // The new room's page 0 request still owns the slot.
    requests[2].reply({ page: 0 });
    await settle();
    assert.equal(requests[3].url, '/api/files/page?page=1');
    requests[3].reply({ page: 1 });
    await settle();
    assert.deepEqual(pages, [1]);
    assert.equal(context.pwModalActive, false);
    assert.equal(timers.size, 0);
});

test('catch-up renders only the retained bubbles, in order, without moving a reader', async () => {
    const { context, requests } = room({ renderChat: true });
    const box = context.document.getElementById('chat-messages');
    Object.assign(box, { scrollHeight: 400, clientHeight: 100, scrollTop: 30 });
    context.pollChat();
    const messages = Array.from({ length: 500 }, (_, i) => ({ id: i + 1, message: 'chat:' + (i + 1) }));
    requests[0].reply({ total: 500, messages });
    await settle();
    assert.equal(box.children.length, 300);
    assert.match(box.children[0].innerHTML, /chat:201</);
    assert.match(box.children[299].innerHTML, /chat:500</);
    assert.equal(box.scrollTop, 30);
    assert.equal(context.chatOffset, 500);
});

test('only the copy button copies a chat message, and it shows a check mark', async () => {
    const { context } = room({ renderChat: true });
    context.window = { getSelection: () => null };
    const copied = [];
    context.copyText = async text => { copied.push(text); return true; };
    context.showNotification = () => {};
    context.initChat();
    context.appendChatMessages([{ id: 1, message: 'Copy this exactly\n<with markup>' }]);
    const box = context.document.getElementById('chat-messages');
    const [bubble] = box.children;
    const icon = { innerHTML: '' };
    const classes = new Set();
    const button = {
        classList: { add: c => classes.add(c), remove: c => classes.delete(c) },
        querySelector: () => icon,
        setAttribute() {},
        closest: selector => selector === '.chat-msg' ? bubble : null,
    };
    bubble.querySelector = () => button;
    const onBubble = { closest: () => null };
    box.click({ target: onBubble });
    await settle();
    assert.deepEqual(copied, []);
    const onButton = { closest: selector => selector === '.chat-copy' ? button : null };
    box.click({ target: onButton });
    await settle();
    assert.deepEqual(copied, ['Copy this exactly\n<with markup>']);
    assert.ok(classes.has('copied'));
    assert.match(icon.innerHTML, /M5 12\.5l4\.5 4\.5L19 7\.5/);
});

test('an old send completion cannot clear a draft in a new room', async () => {
    const { context, requests } = room();
    const field = context.document.getElementById('chat-input');
    field.value = 'hello';
    context.sendChatMessage();
    context.resetRoomView();
    context.sendChatMessage();
    const send = context.document.getElementById('chat-send-btn');
    assert.equal(requests[2].url, '/api/chat');
    requests[0].reply(null, 201);
    await settle();
    assert.equal(field.value, 'hello');
    assert.equal(send.disabled, true);
    requests[2].reply(null, 201);
    await settle();
    assert.equal(field.value, '');
    assert.equal(send.disabled, false);
});

test('multilingual chat isolates names and preserves the original text on send and copy', async () => {
    const { context, requests } = room({ renderChat: true });
    const username = 'علی 👩🏽‍💻';
    const message = 'سلام دنیا! <نمونه> 123\nمرحبا بالعالم\n你好 日本語 한국어 Tiếng Việt नमस्ते தமிழ் 👩🏽‍💻 🇮🇷';
    context.chatUsername = username;
    context.document.getElementById('chat-input').value = message;
    context.sendChatMessage();
    assert.deepEqual(JSON.parse(requests[0].body), { username, message });
    requests[0].reply(null, 201);
    await settle();
    const bubble = context.chatBubble({ username, message, time: '12:34' });
    assert.ok(bubble.innerHTML.includes('<bdi class="chat-username">' + username + '</bdi>'));
    assert.ok(bubble.innerHTML.includes('<div class="chat-text" dir="auto">سلام دنیا! &lt;نمونه&gt; 123\n'));
    assert.ok(bubble.innerHTML.includes('你好 日本語 한국어 Tiếng Việt नमस्ते தமிழ் 👩🏽‍💻 🇮🇷'));
    context.copyText = async text => { assert.equal(text, message); return true; };
    context.showNotification = () => {};
    context.copyChatBubble(bubble);
    await settle();
});

test('every chat message carries its own copy button', () => {
    const { context } = room({ renderChat: true });
    const bubble = context.chatBubble({ username: 'Alex', message: 'hi', time: '09:41' });
    assert.match(bubble.innerHTML, /<button type="button" class="chat-copy" aria-label="Copy message"/);
});

test('the login dialog cancels a scheduled stream reconnect', async () => {
    const { context, requests, streams, timers, elements } = room();
    context.connectSSE();
    streams[0].onerror();
    assert.equal(timers.size, 1);
    context.loadFileList(false);
    requests[0].reply(null, 401);
    await settle();
    assert.equal(timers.size, 0);
    assert.equal(elements.get('password-modal').open, true);
    context.connectSSE();
    assert.equal(streams.length, 1);
});

test('a replacement toast cancels the old timer and can be dismissed', () => {
    const { context, timers, elements } = room();
    context.showNotification('First');
    context.showNotification('Second');
    const toast = elements.get('notification-container').children[0];
    assert.equal(toast.children[0].textContent, 'Second');
    assert.equal(timers.size, 1);
    toast.children[1].click();
    assert.equal(toast.removed, true);
    assert.equal(timers.size, 0);
});

test('a toast can retry a failed write and only confirms a successful copy', async () => {
    const { context, timers, elements } = room();
    const attempts = [];
    context.copyText = async text => attempts.push(text) > 1;
    context.showNotification('Copy this notice');
    const container = elements.get('notification-container');
    await container.firstElementChild.children[0].click();
    assert.equal(container.firstElementChild.children[0].textContent, 'Copy failed. Tap to retry.');
    assert.equal(timers.size, 0);
    await container.firstElementChild.children[0].click();
    assert.deepEqual(attempts, ['Copy this notice', 'Copy this notice']);
    assert.equal(container.firstElementChild.children[0].textContent, 'Copy this notice');
    assert.equal(container.firstElementChild.classList.has('copied'), true);
    await container.firstElementChild.children[0].click();
    assert.equal(container.firstElementChild, undefined);
});

function transferNodes(context) {
    const nodes = new Map();
    const query = selector => {
        if (!nodes.has(selector)) nodes.set(selector, context.document.createElement('span'));
        return nodes.get(selector);
    };
    const row = context.document.createElement('div');
    row.querySelector = query;
    row.querySelectorAll = selector => [query(selector + ':1'), query(selector + ':2')];
    context.document.createElement = () => row;
    return { row, query };
}

test('local upload keeps its full file name and waits for confirmation before completing', () => {
    const { context } = room();
    const { row, query } = transferNodes(context);
    const name = 'گزارش <下書き> 👩🏽‍💻 Tiếng Việt.zip';
    const transfer = context.transferRow(name, false);
    const meter = query('.progress-bar-container');
    const fill = query('.progress-bar-fill');
    assert.match(row.innerHTML, /aria-label="Cancel upload"/);
    assert.match(row.innerHTML, /<svg class="icon" viewBox="0 0 24 24"/);
    assert.equal(query('.progress-info > span').textContent, name);
    assert.equal(query('.progress-info > span').dir, 'auto');
    assert.equal(meter.attributes.get('aria-label'), 'Uploading: ' + name);
    transfer.update(0, 500, 0);
    assert.equal(meter.attributes.get('aria-valuenow'), '0');
    transfer.update(250, 500, 100);
    assert.equal(fill.style.transform, 'scaleX(0.5)');
    transfer.update(500, 500, 100);
    assert.equal(meter.attributes.get('aria-valuenow'), '99');
    assert.equal(query('.progress-stats span:2').textContent, 'Waiting for host…');
});

test('transfer notices isolate and copy a complete Unicode filename', async () => {
    const { context } = room();
    const name = 'گزارش 👩🏽‍💻 ภาษาไทย नमस्ते e\u0301 + 新規.txt';
    let copied;
    context.copyText = async text => { copied = text; return true; };
    context.showNotification('Uploaded: ', false, name);
    const notice = context.document.getElementById('notification-container').firstElementChild;
    const button = notice.children[0];
    assert.equal(button.children[1].textContent, name);
    await button.click();
    assert.equal(copied, 'Uploaded: ' + name);
    assert.equal(notice.classList.has('copied'), true);
    assert.equal(button.attributes.get('aria-label'), 'Uploaded: ' + name + '. Copied. Dismiss notice.');
});

test('incoming transfer reuses its row and handles an unknown total', () => {
    const { context } = room();
    const { row, query } = transferNodes(context);
    const list = context.document.getElementById('download-progress-container');
    const update = { id: 'transfer', filename: 'draft.zip', loaded: 50, total: 0 };
    context.handleServerUploadProgress(update);
    const meter = query('.progress-bar-container');
    assert.match(row.innerHTML, /aria-label="Cancel incoming transfer"/);
    assert.match(row.innerHTML, /<svg class="icon" viewBox="0 0 24 24"/);
    assert.equal(meter.attributes.has('aria-valuenow'), false);
    assert.equal(query('.progress-percent').textContent, '—');
    context.handleServerUploadProgress({ ...update, total: 100 });
    assert.equal(meter.attributes.get('aria-valuenow'), '50');
    assert.equal(list.children.length, 1);
    context.handleServerUploadProgress({ ...update, done: true });
    assert.equal(row.removed, true);
});

test('incoming transfer can be cancelled and reports its id to the host', async () => {
    const { context, requests } = room();
    const { row, query } = transferNodes(context);
    context.handleServerUploadProgress({ id: 'transfer-id', filename: 'draft.zip', loaded: 10, total: 100 });
    const cancel = query('.cancel-btn');
    cancel.onclick();
    assert.equal(row.removed, true);
    assert.equal(requests.length, 1);
    assert.equal(requests[0].url, '/api/upload/cancel');
    assert.deepEqual(JSON.parse(requests[0].body), { id: 'transfer-id' });
    requests[0].reply(null, 204);
    await settle();
});

test('desktop browser Enter does not send on repeat or IME confirmation', () => {
    const { context, requests } = room();
    context.window = { matchMedia: () => ({ matches: false }) };
    context.initChat();
    const input = context.document.getElementById('chat-input');
    input.value = 'draft';
    function key(props) {
        let prevented = false;
        input.onkeydown({ key: 'Enter', preventDefault() { prevented = true; }, ...props });
        return prevented;
    }
    assert.equal(key({ isComposing: true }), false);
    assert.equal(key({ keyCode: 229 }), false);
    assert.equal(key({ shiftKey: true }), false);
    assert.equal(key({ ctrlKey: true }), false);
    assert.equal(key({ repeat: true }), true);
    assert.equal(requests.length, 0);
    assert.equal(key({}), true);
    assert.equal(requests[0].url, '/api/chat');
});

test('touch Send preserves the editor and uses the latest display name', async () => {
    const { context, requests } = room();
    context.window = { matchMedia: () => ({ matches: true }) };
    context.initChat();
    const input = context.document.getElementById('chat-input');
    const name = context.document.getElementById('chat-username-input');
    const button = context.document.getElementById('chat-send-btn');
    name.value = '  Room Guest  ';
    name.input();
    input.value = 'First message';
    context.document.activeElement = input;
    let prevented = false;
    button.pointerdown({ button: 0, preventDefault() { prevented = true; } });
    assert.equal(prevented, true);
    button.onclick();
    assert.equal(requests[0].url, '/api/chat');
    assert.deepEqual(JSON.parse(requests[0].body), { username: 'Room Guest', message: 'First message' });
    requests[0].reply(null, 201);
    await settle();
    assert.equal(input.value, '');
    assert.equal(context.document.activeElement, input);
});

test('chat autogrow leaves layout to supporting browsers and reads fallback height once', () => {
    const { context } = room();
    let reads = 0;
    const input = { style: {}, get scrollHeight() { ++reads; return 139; } };
    context.CSS = { supports: () => true };
    context.autoResizeChatInput(input);
    assert.equal(reads, 0);
    context.CSS = { supports: () => false };
    context.autoResizeChatInput(input);
    assert.equal(reads, 1);
    assert.deepEqual(input.style, { height: '140px', overflowY: 'auto' });
});

test('sponsor fallback uses the native heart tile instead of an image', () => {
    const html = readFileSync(resolve(__dirname, '../../web/index.html'), 'utf8');
    const css = readFileSync(resolve(__dirname, '../../web/styles.css'), 'utf8');
    assert.match(html, /<span id="sponsor-art" class="sponsor-art" aria-hidden="true"><svg class="icon sponsor-heart"/);
    assert.match(html, /<img id="sponsor-art-image" alt="" hidden>/);
    assert.doesNotMatch(html, /id="sponsor-art"[^>]*src="\/sponsor\.png"/);
    assert.match(css, /\.sponsor-art \.sponsor-heart \{ width: 21px; height: 21px; color: var\(--primary\); stroke-width: 1\.65px; \}/);
});

test('sponsor keeps its fallback until artwork decodes and drops stale backgrounds', async () => {
    const { context } = room();
    const art = context.document.getElementById('sponsor-art');
    const artImage = context.document.getElementById('sponsor-art-image');
    const background = context.document.getElementById('sponsor-background');
    const refresh = context.document.getElementById('sponsor-refresh');
    const root = 'https://raw.githubusercontent.com/SkillfulElectro/em_webshare/main/';
    const decodes = new Map();
    const revoked = [];
    const fetched = [];
    let revision = 0;
    let blobId = 0;
    const pngHeader = Buffer.from('89504e470d0a1a0a0000000d494844520000004800000028', 'hex');
    Object.assign(context, {
        window: { addEventListener() {} },
        Blob, TextEncoder,
        URL: class extends URL {
            static createObjectURL() { return 'blob:' + ++blobId; }
            static revokeObjectURL(url) { revoked.push(url); }
        },
        Image: class {
            decode() { return new Promise(resolve => decodes.set(this.src, resolve)); }
        },
        async fetch(url) {
            fetched.push(url);
            const body = url.endsWith('sponsors.json') ? JSON.stringify({ sponsors: [{
                id: String(++revision), title: 'Campaign ' + revision,
                destination_url: 'https://example.org/',
                icon_url: root + 'sponsor-media/art.png',
                background_url: revision <= 2 ? root + 'sponsor-media/background.png' : 'https://example.org/unreviewed.png'
            }] }) : pngHeader;
            return new Response(body);
        }
    });
    vm.runInContext(sponsor, context);
    await settle();
    assert.equal(artImage.hidden, true);
    assert.equal(art.attributes.has('data-has-art'), false);
    assert.equal(background.hidden, true);
    assert.equal(decodes.size, 2);

    await refresh.onclick();
    await settle();
    assert.equal(decodes.size, 4);
    decodes.get('blob:1')();
    decodes.get('blob:2')();
    await settle();
    assert.equal(artImage.hidden, true);
    assert.equal(art.attributes.has('data-has-art'), false);
    assert.equal(background.hidden, true);
    assert.deepEqual(revoked, ['blob:1', 'blob:2']);
    decodes.get('blob:3')();
    decodes.get('blob:4')();
    await settle();
    assert.equal(artImage.src, 'blob:3');
    assert.equal(artImage.hidden, false);
    assert.equal(art.attributes.has('data-has-art'), true);
    assert.equal(background.src, 'blob:4');
    assert.equal(background.hidden, false);

    await refresh.onclick();
    await settle();
    assert.equal(background.hidden, true);
    assert.ok(revoked.includes('blob:4'));
    assert.ok(!fetched.includes('https://example.org/unreviewed.png'));
});

test('sponsor sound requires a click, shows loading and playing, and stops on refresh', async () => {
    const { context } = room();
    const sound = context.document.getElementById('sponsor-sound');
    const refresh = context.document.getElementById('sponsor-refresh');
    const audioUrl = 'https://raw.githubusercontent.com/SkillfulElectro/em_webshare/main/sponsor-media/clip.mp3';
    const events = [];
    let feed = [], reply, source, blockPlayback = false;
    Object.assign(context, {
        Blob, TextEncoder, URL,
        window: {
            addEventListener() {},
            AudioContext: class {
                state = 'suspended';
                async resume() {
                    events.push('resume');
                    if (blockPlayback) throw new DOMException('Blocked', 'NotAllowedError');
                    this.state = 'running';
                }
                async close() { this.state = 'closed'; }
                async decodeAudioData() { return { duration: 4 }; }
                createGain() { return { gain: {}, connect() {} }; }
                createBufferSource() {
                    return source = {
                        connect() {},
                        disconnect() { this.disconnected = true; },
                        start(...args) { this.startArgs = args; },
                    };
                }
            },
        },
        async fetch(url, options) {
            if (url.endsWith('sponsors.json')) return new Response(JSON.stringify({ sponsors: feed }));
            assert.equal(url, audioUrl);
            assert.equal(options.credentials, 'omit');
            assert.equal(options.referrerPolicy, 'no-referrer');
            events.push('fetch');
            return new Promise(resolve => { reply = () => resolve(new Response('audio bytes')); });
        },
    });
    vm.runInContext(sponsor, context);
    await settle();
    const status = context.document.getElementById('sponsor-status');
    const state = () => sound.attributes.get('data-state');
    assert.equal(state(), 'unavailable');
    await sound.onclick();
    assert.match(status.textContent, /No audio/);
    assert.deepEqual(events, []);

    feed = [{ id: 'sponsor', title: 'Campaign', destination_url: 'https://example.org/', audio_url: audioUrl }];
    await refresh.onclick();
    assert.equal(state(), 'muted');
    assert.deepEqual(events, []);

    const loading = sound.onclick();
    assert.deepEqual(events, ['resume', 'fetch']);
    assert.equal(state(), 'loading');
    assert.equal(sound.attributes.get('aria-pressed'), 'false');
    reply();
    await loading;
    assert.equal(state(), 'playing');
    assert.equal(sound.attributes.get('aria-pressed'), 'true');
    assert.deepEqual(source.startArgs, [0, 0, 30]);
    source.onended();
    assert.equal(state(), 'muted');

    const playing = sound.onclick();
    reply();
    await playing;
    await refresh.onclick();
    assert.equal(source.disconnected, true);
    assert.equal(state(), 'muted');

    const canceled = sound.onclick();
    await sound.onclick();
    reply();
    await canceled;
    assert.equal(state(), 'muted');
    assert.equal(status.textContent, '');

    blockPlayback = true;
    await sound.onclick();
    reply();
    assert.equal(state(), 'muted');
    assert.match(status.textContent, /blocked/);
});
