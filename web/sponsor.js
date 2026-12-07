// Campaigns and assets are fetched by this browser. No room credentials, referral
// URLs, destination prefetch, remote HTML, or advertiser-controlled tracking pixels.
(() => {
    'use strict';
    const root = 'https://raw.githubusercontent.com/SkillfulElectro/em_webshare/main/';
    const media = root + 'sponsor-media/';
    const element = key => document.getElementById('sponsor-' + key);
    const title = element('title'), message = element('message');
    const thumbnail = {element: element('art'), fallback: '/sponsor.png'};
    const background = {element: element('background')};
    const sound = element('sound'), refresh = element('refresh'), visit = element('visit');
    const status = element('status');
    const fallback = {title: title.textContent, message: message.textContent, destination_url: visit.href};
    let campaigns = [], current = fallback, soundUrl, audio, soundRequest, rotationTimer;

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
    function mute() {
        if (soundRequest) soundRequest.abort();
        soundRequest = null;
        if (audio) { audio.onended = audio.onerror = null; audio.pause(); audio.removeAttribute('src'); audio.load(); audio = null; }
        if (soundUrl) URL.revokeObjectURL(soundUrl);
        soundUrl = null;
        sound.setAttribute('aria-pressed', 'false');
        sound.setAttribute('aria-label', 'Turn sound on');
        sound.title = 'Turn sound on';
    }
    async function artwork(slot, url) {
        slot.request?.abort();
        slot.request = null;
        if (slot.fallback) {
            slot.element.src = slot.fallback;
        } else {
            slot.element.hidden = true;
            slot.element.removeAttribute('src');
        }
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
        mute(); current = card;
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
        refresh.disabled = sound.disabled = false;
        select();
    }
    sound.onclick = async () => {
        if (soundRequest || audio) { mute(); return; }
        if (!validMedia(current.audio_url, '.mp3')) return;
        const request = soundRequest = new AbortController();
        sound.setAttribute('aria-pressed', 'true');
        sound.setAttribute('aria-label', 'Turn sound off'); sound.title = 'Turn sound off';
        try {
            const blob = await download(current.audio_url, 2 * 1024 * 1024, request);
            if (request.signal.aborted || document.hidden) return;
            audio = new Audio(soundUrl = URL.createObjectURL(blob.slice(0, blob.size, 'audio/mpeg')));
            audio.volume = 0.5;
            audio.onended = mute;
            audio.onerror = () => { mute(); status.textContent = 'Sponsor audio unavailable.'; };
            audio.ontimeupdate = () => { if (audio && audio.currentTime >= 30) mute(); };
            await audio.play();
        } catch (_) {
            if (!request.signal.aborted) { mute(); status.textContent = 'Sponsor audio unavailable.'; }
        }
    };
    document.addEventListener('visibilitychange', () => { if (document.hidden) mute(); select(); });
    window.addEventListener('pagehide', () => { clearTimeout(rotationTimer); mute(); });
    window.addEventListener('pageshow', select);
    refresh.onclick = reload;
    reload();
})();
