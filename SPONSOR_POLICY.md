# Sponsor EMWebShare

For a placement, pricing, or to report a campaign, contact **[@mronoob on Telegram](https://t.me/mronoob)**. Include the sponsor name, HTTPS destination, preferred dates, proposed creative, and confirmation that you have the rights to every image, sound, trademark and claim. Agree on terms with the maintainer before paying. A placement is labeled “Sponsor”; it does not give the sponsor control over the app or imply endorsement.

## What we accept

The maintainer reviews the creative **and its destination** before publishing them. Adult, pornographic, sexually explicit and other NSFW material is prohibited, including links to it. We also reject malware, spyware, scams, illegal goods or services, hate, harassment, exploitation, violent extremism, political campaigning and infringement of intellectual property or privacy. Misleading redirects or replacing approved content with prohibited material are grounds for removal. Send the campaign title or a screenshot to the contact above to report a problem.

## Publishing a reviewed campaign

The maintainer adds approved entries to [`sponsors.json`](sponsors.json) in this repository. The native and browser opening pages read the same feed. For a text-only card:

```json
{
  "sponsors": [{
    "id": "example",
    "title": "Example Sponsor",
    "message": "A short description of the project.",
    "destination_url": "https://example.org/"
  }]
}
```

- `id`, `title` and `destination_url` are required. Use a unique ID (1–64 ASCII letters, digits, hyphens or underscores), a title of up to 96 UTF-8 bytes, and an HTTPS destination without credentials. `message` is optional (up to 256 UTF-8 bytes). Text is plain text.
- Optional `enabled` defaults to `true`. `starts_at` and `ends_at` are inclusive UTC Unix timestamps in seconds. With overlapping campaigns, the card rotates every 30 seconds. Remove a campaign or set `enabled` to `false` to withdraw it on the next refresh.
- For artwork, add a still PNG up to **1024 × 512 pixels and 1 MiB** under `sponsor-media/`; for optional audio, add an MP3 up to **2 MiB and 30 seconds**. Use descriptive filenames made of letters, digits, `_` or `-` plus `.png` or `.mp3`. Set `icon_url` or `audio_url` to the full `https://raw.githubusercontent.com/SkillfulElectro/em_webshare/main/sponsor-media/` URL for that file. Assets are served from the reviewed project repository. No remote scripts, HTML, video, or third-party pixels are accepted.
- Keep the manifest under 128 KiB with at most 32 entries. An empty list, no eligible campaign, or a failed refresh displays the bundled **Sponsor EMWebShare** card. If only the artwork fails, the sponsor text remains visible alongside the bundled image.

## Network and sound

Opening the graphical app or browser room fetches the list over ordinary HTTPS; the **refresh icon** requests it again. No VPN or connection to a peer is required for these requests. GitHub receives normal connection information, such as the requesting device’s IP address. The sponsor feature sends no room passwords, file lists, chat, device IDs, impression reports or click reports.

Sound starts off. Only the **speaker icon** downloads and plays the current card’s clip; a card without a soundtrack reports that instead of playing. Muting, refreshing, or changing cards stops playback. The fallback has no soundtrack. The sponsor’s site and Telegram open only when you choose their links; their own privacy policies then apply.
