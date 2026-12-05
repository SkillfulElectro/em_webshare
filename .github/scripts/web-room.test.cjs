const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { resolve } = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const scripts = readFileSync(resolve(__dirname, '../../web/scripts.js'), 'utf8');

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
            style: {},
            append(...children) { this.children.push(...children); },
            replaceChildren(...children) { this.children = children; },
            setAttribute() {},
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
        EventSource: Stream,
        AbortController,
        setTimeout(callback) { timers.set(++timerId, callback); return timerId; },
        clearTimeout(id) { timers.delete(id); },
        fetch(url, options) {
            return new Promise(resolve => requests.push({
                url, signal: options?.signal,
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
    assert.equal(requests[1].url, '/api/chat/history?offset=3');
    context.renderIncomingChatMessage({ id: 4 });
    requests[1].reply(chat(4, 5));
    await settle();
    assert.deepEqual(messages, [1, 2, 3, 4, 5]);
});

test('a room reset ignores older history and clears the file pager immediately', async () => {
    const { context, requests, messages, elements } = room();
    context.pollChat();
    context.resetRoomView();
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
    assert.equal(requests[1].url, '/api/chat/history?offset=1');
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
