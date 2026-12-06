import json
import os
import re
import sys
from pathlib import Path


def version_key(value):
    number = r'(0|[1-9][0-9]*)'
    match = re.fullmatch(rf'{number}\.{number}\.{number}(?:-(alpha|beta|rc)\.{number})?', value)
    if not match:
        raise ValueError('Use X.Y.Z or X.Y.Z-alpha.N, -beta.N or -rc.N')
    major, minor, patch, stage, revision = match.groups()
    return (int(major), int(minor), int(patch), {None: 3, 'rc': 2, 'beta': 1, 'alpha': 0}[stage], int(revision or 0))


def main():
    version = os.environ['RELEASE_VERSION']
    preview = os.environ['PREVIEW'] == 'true'
    if preview and '-' not in version:
        version += '-rc.' + os.environ['GITHUB_RUN_NUMBER']
    version_key(version)
    if preview != ('-' in version):
        raise ValueError('Enable Prerelease when using a preview suffix')
    if sys.argv[1] == 'prepare':
        with open(os.environ['GITHUB_OUTPUT'], 'a') as outputs:
            print(f'version={version}', file=outputs)
        return
    path = Path('version.json')
    feed = json.loads(path.read_text(encoding='utf-8'))
    channel = 'prerelease' if preview else 'release'
    previous = feed[channel]
    if previous is None or version_key(version) > version_key(previous):
        feed[channel] = version
        # Keep both channel summaries within the app's 16 KiB feed limit.
        # The GitHub release itself still gets the full notes.
        notes = os.environ.get('RELEASE_NOTES', '').strip()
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
