import hashlib
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path
from zipfile import ZipFile


PACKAGES = {
    'Linux-x64': '.zip',
    'Windows-x64': '.zip',
    'macOS-arm64': '.dmg',
    'macOS-x64': '.dmg',
    'Android-arm64-v8a': '.zip',
    'Android-armeabi-v7a': '.zip',
    'Android-x86': '.zip',
    'Android-x86_64': '.zip',
    'Android-universal': '.zip',
}


def version_key(value):
    number = r'(0|[1-9][0-9]*)'
    match = re.fullmatch(rf'{number}\.{number}\.{number}(?:-(alpha|beta|rc)\.{number})?', value)
    if not match:
        raise ValueError('Use X.Y.Z or X.Y.Z-alpha.N, -beta.N or -rc.N')
    major, minor, patch, stage, revision = match.groups()
    return (int(major), int(minor), int(patch), {None: 3, 'rc': 2, 'beta': 1, 'alpha': 0}[stage], int(revision or 0))


def output(*args):
    return subprocess.check_output(args, text=True)


def api(path, method='GET', *fields):
    return output('gh', 'api', path, '--method', method, *fields)


def point_tag_at_build(tag, revision):
    ref = f'refs/tags/{tag}'
    peeled = f'{ref}^{{}}'
    refs = {name: sha for sha, name in (line.split() for line in
            output('git', 'ls-remote', 'origin', ref, peeled).splitlines())}
    old = refs.get(ref)
    if old and refs.get(peeled, old) != revision:
        # Only move this tag, and only if it still points where we inspected it.
        subprocess.run(['git', 'fetch', '--no-tags', '--depth=1', 'origin', revision], check=True)
        subprocess.run(['git', 'push', f'--force-with-lease={ref}:{old}', 'origin',
                        f'{revision}:{ref}'], check=True)


def matching_asset(asset, expected):
    return bool(asset and asset['state'] == 'uploaded'
                and (asset['size'], asset.get('digest')) == expected)


def load_packages(tag):
    packages = {path.name: path for path in Path('dist').iterdir()
                if path.is_file() and path.suffix in {'.zip', '.dmg'}}
    required = {f'EMWebShare-{package}-{tag}{suffix}' for package, suffix in PACKAGES.items()}
    if packages.keys() != required:
        raise ValueError(f'Unexpected release assets: missing {sorted(required - packages.keys())}, '
                         f'extra {sorted(packages.keys() - required)}')

    expected = {}
    for name, path in sorted(packages.items()):
        with path.open('rb') as file:
            if path.suffix == '.zip':
                with ZipFile(file) as archive:
                    bad = archive.testzip()
                    if bad is not None:
                        raise ValueError(f'{name}: ZIP integrity check failed for {bad}')
            else:
                # The macOS build verifies the image with hdiutil. On Linux,
                # check the UDIF trailer before hashing the downloaded image.
                if path.stat().st_size <= 512:
                    raise ValueError(f'{name}: truncated DMG')
                file.seek(-512, os.SEEK_END)
                if file.read(4) != b'koly':
                    raise ValueError(f'{name}: missing DMG trailer')
            file.seek(0)
            digest = hashlib.file_digest(file, 'sha256').hexdigest()
        expected[name] = (path.stat().st_size, f'sha256:{digest}')
    return packages, expected


def publish(version, preview, notes):
    repo = os.environ['GITHUB_REPOSITORY']
    revision = os.environ['GITHUB_SHA']
    tag = f'v{version}'
    release_api = f'repos/{repo}/releases'
    packages, expected = load_packages(tag)

    matches = api(f'{release_api}?per_page=100', 'GET', '--paginate', '--jq',
                  f'.[] | select(.tag_name == "{tag}")').strip()
    existing = json.loads(matches) if matches else None
    source = f'[Source code for this release](https://github.com/{repo}/tree/{revision})'
    release_args = ['--repo', repo]
    if existing is None:
        point_tag_at_build(tag, revision)
        flags = ['--prerelease'] if preview else []
        stable = json.loads(Path('version.json').read_text(encoding='utf-8'))['release']
        if preview or (stable and version_key(version) < version_key(stable)):
            flags.append('--latest=false')
        body = '\n\n'.join(filter(None, (notes, source)))
        subprocess.run(['gh', 'release', 'create', tag, *map(str, packages.values()),
                        *release_args, '--target', revision, '--title', f'EMWebShare {tag}',
                        '--generate-notes', '--notes', body, *flags], check=True)
        release = json.loads(api(f'{release_api}/tags/{tag}'))
        release_id = release['id']
    else:
        if existing['draft'] or existing['prerelease'] != preview or existing.get('immutable'):
            raise ValueError(f'{tag} is a draft, immutable, or on a different release channel')
        release_id = existing['id']
        refresh_assets(tag, revision, release_api, release_id, release_args, packages, expected)

        old_body = existing.get('body') or ''
        marker = re.search(r'^\[Source code for this release\]\([^\n]*\)$', old_body, re.MULTILINE)
        if marker:
            intro = notes or old_body[:marker.start()].strip()
            changelog = old_body[marker.end():].strip()
        else:
            intro, changelog = notes, old_body.strip()
        body = '\n\n'.join(filter(None, (intro, source, changelog)))
        if body != old_body:
            api(f'{release_api}/{release_id}', 'PATCH', '-f', f'body={body}')

    assets = release_assets(release_api, release_id)
    if assets.keys() != expected.keys() or not all(
            matching_asset(assets[name], value) for name, value in expected.items()):
        raise ValueError(f'{tag}: GitHub does not have the expected assets and checksums')
    print(f'Published {tag}: verified all nine build assets against GitHub asset metadata.')


def release_assets(release_api, release_id):
    result = api(f'{release_api}/{release_id}/assets?per_page=100', 'GET', '--paginate', '--jq', '.[]')
    assets = (json.loads(line) for line in result.splitlines())
    return {asset['name']: asset for asset in assets}


def refresh_assets(tag, revision, release_api, release_id, release_args, packages, expected):
    assets = release_assets(release_api, release_id)
    staged = {}
    pending_uploads = []
    # Keep the current assets available until every replacement has been uploaded and checked.
    with tempfile.TemporaryDirectory(dir='dist') as directory:
        for name, value in expected.items():
            if matching_asset(assets.get(name), value):
                continue
            package = packages[name]
            digest = value[1].removeprefix('sha256:')
            staging_name = f'{package.stem}-staged-{digest}{package.suffix}'
            staged[name] = staging_name
            if matching_asset(assets.get(staging_name), value):
                continue
            if staging_name in assets:
                api(f'{release_api}/assets/{assets[staging_name]["id"]}', 'DELETE')
            path = Path(directory, staging_name)
            os.link(package, path)
            pending_uploads.append(str(path))
        if pending_uploads:
            subprocess.run(['gh', 'release', 'upload', tag, *pending_uploads, *release_args], check=True)

    assets = release_assets(release_api, release_id)
    for name, staging_name in staged.items():
        if not matching_asset(assets.get(staging_name), expected[name]):
            raise ValueError(f'Staged upload did not match: {name}')

    def rename(asset_id, name):
        api(f'{release_api}/assets/{asset_id}', 'PATCH', '-f', f'name={name}')

    undo = []
    try:
        for name, staging_name in staged.items():
            if name in assets:
                # Keep earlier assets available for rollback until the new set verifies.
                asset_id = assets[name]['id']
                package = packages[name]
                rename(asset_id, f'{package.stem}-replaced-{asset_id}{package.suffix}')
                undo.append((asset_id, name))
            asset_id = assets[staging_name]['id']
            rename(asset_id, name)
            undo.append((asset_id, staging_name))

        assets = release_assets(release_api, release_id)
        if not all(matching_asset(assets.get(name), value) for name, value in expected.items()):
            raise ValueError(f'{tag}: replacement assets did not verify')
        point_tag_at_build(tag, revision)
    except (subprocess.CalledProcessError, ValueError):
        for asset_id, previous in reversed(undo):
            try:
                rename(asset_id, previous)
            except subprocess.CalledProcessError:
                print(f'Could not restore asset {asset_id} to {previous}', file=sys.stderr)
        raise

    for name in assets.keys() - expected.keys():
        api(f'{release_api}/assets/{assets[name]["id"]}', 'DELETE')


def main():
    version = os.environ['RELEASE_VERSION']
    preview = os.environ['PREVIEW'] == 'true'
    if preview and '-' not in version:
        version += '-rc.' + os.environ['GITHUB_RUN_NUMBER']
    version_key(version)
    if preview != ('-' in version):
        raise ValueError('Enable Prerelease when using a preview suffix')
    action = sys.argv[1]
    if action == 'prepare':
        with open(os.environ['GITHUB_OUTPUT'], 'a') as outputs:
            print(f'version={version}', file=outputs)
        return
    notes = os.environ.get('RELEASE_NOTES', '').strip()
    if action == 'publish':
        publish(version, preview, notes)
        return
    if action != 'update':
        raise ValueError(f'Unknown release command: {action}')
    path = Path('version.json')
    feed = json.loads(path.read_text(encoding='utf-8'))
    channel = 'prerelease' if preview else 'release'
    previous = feed[channel]
    if previous is None or version_key(version) > version_key(previous) or (version == previous and notes):
        feed[channel] = version
        # Keep both channel summaries within the app's 16 KiB feed limit.
        # The GitHub release itself still gets the full notes.
        if len(notes) > 1200:
            notes = notes[:1199].rstrip() + '…'
        notes_key = channel + '_notes'
        if notes:
            feed[notes_key] = notes
        else:
            feed.pop(notes_key, None)
        path.write_text(json.dumps(feed, indent=2, ensure_ascii=False) + '\n', encoding='utf-8')


if __name__ == '__main__':
    main()
