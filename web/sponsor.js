// Campaigns and assets are fetched by this browser. No room credentials, referral
// URLs, destination prefetch, remote HTML, or advertiser-controlled tracking pixels.
(() => {
    'use strict';
    const root = 'https://raw.githubusercontent.com/SkillfulElectro/em_webshare/main/';
    const media = root + 'sponsor-media/';
    const element = key => document.getElementById('sponsor-' + key);
    const title = element('title'), message = element('message');
    const thumbnail = {element: element('art-image'), tile: element('art')};
    const background = {element: element('background')};
    const sound = element('sound'), refresh = element('refresh'), visit = element('visit');
    const status = element('status');
    const fallback = {title: title.textContent, message: message.textContent, destination_url: visit.href};
    let campaigns = [], current = fallback, playback, rotationTimer;

    function validMedia(url, extension) {
        if (typeof url !== 'string' || !url.startsWith(media)) return false;
        const file = url.slice(media.length);
        return file.length <= 128 && /^[a-zA-Z0-9_-]+\.(png|mp3)$/.test(file) && file.endsWith(extension);
    }
    function text(value, max) {
        return typeof value === 'string' && new TextEncoder().encode(value).length <= max && !/[\u0000-\u001f\u007f-\u009f]/.test(value);
    }
    function valid(c) {
        if (!c || typeof c.id !== 'string' || !/^[A-Za-z0-9_-]{1,64}$/.test(c.id) || !text(c.title, 96) || !c.title.trim()) return false;
        if (c.message !== undefined && !text(c.message, 256)) return false;
        if (c.enabled != null && typeof c.enabled !== 'boolean') return false;
        for (const t of [c.starts_at, c.ends_at]) if (t != null && (!Number.isSafeInteger(t) || t < 0)) return false;
        if (c.starts_at != null && c.ends_at != null && c.starts_at > c.ends_at) return false;
        try {
            const u = new URL(c.destination_url);
            return text(c.destination_url, 2048) && c.destination_url.startsWith('https://') && u.hostname && !u.username && !u.password;
        } catch (_) { return false; }
    }
    async function download(url, max, request) {
        const timeout = setTimeout(() => request.abort(), 12000);
        try {
            const response = await fetch(url, {signal: request.signal, credentials: 'omit', referrerPolicy: 'no-referrer', redirect: 'error', cache: 'no-store'});
            if (!response.ok || Number(response.headers.get('content-length')) > max) throw Error('Unavailable');
            const reader = response.body.getReader();
            const chunks = [];
            let size = 0;
            while (true) {
                const {done, value} = await reader.read();
                if (done) break;
                size += value.length;
                if (size > max) { await reader.cancel(); throw Error('Too large'); }
                chunks.push(value);
            }
            return new Blob(chunks);
        } finally { clearTimeout(timeout); }
    }
    function showSound(state = validMedia(current.audio_url, '.mp3') ? 'muted' : 'unavailable') {
        const titles = {
            muted: 'Play sponsor audio',
            unavailable: 'No audio for this sponsor',
            loading: 'Cancel loading sponsor audio',
            playing: 'Stop sponsor audio',
        };
        sound.setAttribute('data-state', state);
        sound.setAttribute('aria-pressed', String(state === 'playing'));
        sound.title = titles[state];
    }
    function mute() {
        const session = playback;
        playback = null;
        if (session) {
            clearTimeout(session.timeout);
            session.request.abort();
            session.context.onstatechange = null;
            if (session.source) {
                session.source.onended = null;
                session.source.disconnect();
            }
            if (session.context.state !== 'closed') session.context.close().catch(() => {});
        }
        showSound();
    }
    async function artwork(slot, url) {
        slot.request?.abort();
        slot.request = null;
        slot.element.hidden = true;
        slot.element.removeAttribute('src');
        slot.tile?.removeAttribute?.('data-has-art');
        if (slot.url) URL.revokeObjectURL(slot.url);
        slot.url = null;
        if (!validMedia(url, '.png')) return;
        const request = slot.request = new AbortController();
        try {
            const blob = await download(url, 1024 * 1024, request);
            const header = new DataView(await blob.slice(0, 24).arrayBuffer());
            if (request.signal.aborted || header.byteLength < 24 || header.getUint32(0) !== 0x89504e47 || header.getUint32(4) !== 0x0d0a1a0a || header.getUint32(12) !== 0x49484452) return;
            const w = header.getUint32(16), h = header.getUint32(20);
            if (!w || !h || w > 1024 || h > 512) return;
            const candidate = URL.createObjectURL(blob.slice(0, blob.size, 'image/png'));
            try {
                const image = new Image();
                image.src = candidate;
                await image.decode();
                if (request.signal.aborted) return;
                slot.element.src = slot.url = candidate;
                slot.element.hidden = false;
                slot.tile?.setAttribute?.('data-has-art', '');
            } finally {
                if (slot.url !== candidate) URL.revokeObjectURL(candidate);
            }
        } catch (_) { /* Keep the thumbnail fallback or plain card surface. */ }
    }
    function select() {
        clearTimeout(rotationTimer);
        if (document.hidden) return;
        const time = Date.now(), now = Math.floor(time / 1000);
        const active = campaigns.filter(c => c.enabled !== false && (c.starts_at == null || c.starts_at <= now) && (c.ends_at == null || now <= c.ends_at));
        let next = active.length > 1 ? now + 30 - now % 30 : Infinity;
        for (const c of campaigns) {
            if (c.enabled === false) continue;
            if (c.starts_at > now) next = Math.min(next, c.starts_at);
            if (c.ends_at != null && c.ends_at >= now) next = Math.min(next, c.ends_at + 1);
        }
        if (Number.isFinite(next)) rotationTimer = setTimeout(select, Math.min(2147483647, next * 1000 - time));
        const card = active.length ? active[Math.floor(now / 30) % active.length] : fallback;
        if (card === current) return;
        current = card;
        mute();
        if (!refresh.disabled) status.textContent = '';
        title.textContent = card.title;
        message.textContent = card.message || '';
        visit.href = card.destination_url;
        visit.setAttribute('aria-label', card === fallback ? 'Read the sponsor policy' : 'Visit ' + card.title);
        visit.title = [card.title, card.message].filter(Boolean).join('\n');
        artwork(thumbnail, card.icon_url);
        artwork(background, card.background_url);
    }
    async function reload() {
        if (refresh.disabled) return;
        mute(); sound.disabled = refresh.disabled = true; status.textContent = 'Refreshing…';
        try {
            const blob = await download(root + 'sponsors.json', 128 * 1024, new AbortController());
            const feed = JSON.parse(await blob.text());
            if (!Array.isArray(feed.sponsors) || feed.sponsors.length > 32) throw Error('Invalid feed');
            campaigns = feed.sponsors.filter(valid);
            status.textContent = '';
        } catch (_) { status.textContent = 'Sponsor list unavailable.'; }
        select();
        refresh.disabled = sound.disabled = false;
    }
    sound.onclick = async () => {
        if (refresh.disabled || document.hidden) return;
        status.textContent = '';
        if (playback) { mute(); return; }
        const url = current.audio_url;
        if (!validMedia(url, '.mp3')) {
            status.textContent = 'No audio for this sponsor.';
            return;
        }
        const AudioContext = window.AudioContext || window.webkitAudioContext;
        if (!AudioContext) {
            status.textContent = 'Sponsor audio is not supported in this browser.';
            return;
        }
        let session;
        try {
            const context = new AudioContext();
            const request = new AbortController();
            session = playback = {context, request};
            showSound('loading');
            // Unlock playback on the click, while the browser still sees a user gesture.
            const ready = context.resume();
            const clip = download(url, 2 * 1024 * 1024, request).then(async blob => {
                const bytes = await blob.arrayBuffer();
                if (!request.signal.aborted) return context.decodeAudioData(bytes);
            });
            session.timeout = setTimeout(() => {
                if (playback !== session) return;
                const blocked = context.state !== 'running';
                mute();
                status.textContent = blocked ? 'Audio is blocked. Check your browser’s sound settings and try again.'
                    : 'Sponsor audio took too long to load. Try again.';
            }, 15000);
            const [, buffer] = await Promise.all([ready, clip]);
            if (playback !== session) return;
            if (document.hidden) { mute(); return; }
            clearTimeout(session.timeout);
            const volume = context.createGain();
            volume.gain.value = 0.5;
            volume.connect(context.destination);
            const source = session.source = context.createBufferSource();
            source.buffer = buffer;
            source.connect(volume);
            source.onended = () => { if (playback === session) mute(); };
            context.onstatechange = () => {
                if (playback === session && context.state !== 'running') mute();
            };
            source.start(0, 0, 30);
            showSound('playing');
        } catch (error) {
            if (session && session !== playback) return;
            mute();
            status.textContent = error?.name === 'NotAllowedError'
                ? 'Audio is blocked. Check your browser’s sound settings and try again.'
                : 'Sponsor audio unavailable. Try again.';
        }
    };
    document.addEventListener('visibilitychange', () => { if (document.hidden) mute(); select(); });
    window.addEventListener('pagehide', () => { clearTimeout(rotationTimer); mute(); });
    window.addEventListener('pageshow', select);
    refresh.onclick = reload;
    reload();
})();
