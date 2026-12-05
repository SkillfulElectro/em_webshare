const assert = require('node:assert/strict');
const { readFileSync } = require('node:fs');
const { resolve } = require('node:path');
const test = require('node:test');
const vm = require('node:vm');

const scripts = readFileSync(resolve(__dirname, '../../web/scripts.js'), 'utf8');

function room() {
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
        setTimeout(callback) { timers.set(++timerId, callback); return timerId; },
        clearTimeout(id) { timers.delete(id); },
        fetch(url) {
            return new Promise(resolve => requests.push({
                url,
                reply(data, status = 200) { resolve({ ok: status < 400, status, json: async () => data }); }
            }));
        }
    });
    vm.runInContext(scripts, context);
    context.appendChatMessage = message => messages.push(message.id);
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
