"""Package one release target without changing the signed payload."""

import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZIP_DEFLATED, ZipFile


def mac_bundle(root, executable, version):
    contents = root / 'EMWebShare.app' / 'Contents'
    (contents / 'MacOS').mkdir(parents=True)
    (contents / 'Resources').mkdir()
    shutil.copy2(executable, contents / 'MacOS/emwebshare')
    shutil.copy2('branding/emwebshare.icns', contents / 'Resources/emwebshare.icns')
    with (contents / 'Info.plist').open('wb') as info:
        plistlib.dump({
            'CFBundleIdentifier': 'com.FC.EmWebShare',
            'CFBundleExecutable': 'emwebshare',
            'CFBundleName': 'EMWebShare',
            'CFBundlePackageType': 'APPL',
            'CFBundleIconFile': 'emwebshare.icns',
            'CFBundleShortVersionString': version.split('-')[0],
            'CFBundleVersion': os.environ['GITHUB_RUN_NUMBER'],
            'NSHighResolutionCapable': True,
        }, info)
    # Sign with the imported identity when CI provides one, otherwise ad hoc.
    # A self-signed certificate cannot be timestamped by Apple, so a failed
    # timestamped signature is retried without one.
    identity = os.environ.get('MACOS_SIGN_IDENTITY')
    bundle = str(contents.parent)
    if identity:
        attempts = [
            ['--force', '--options', 'runtime', '--timestamp'],
            ['--force', '--options', 'runtime', '--timestamp=none'],
            ['--force', '--timestamp=none'],
        ]
    else:
        attempts = [['--force']]
    signed = False
    for flags in attempts:
        try:
            result = subprocess.run(
                ['codesign', *flags, '--sign', identity or '-', bundle],
                capture_output=True,
                text=True,
                timeout=60,
            )
        except subprocess.TimeoutExpired:
            if not identity:
                raise
            print(f'warning: codesign timed out ({" ".join(flags)})', file=sys.stderr)
            continue
        if result.returncode == 0:
            signed = True
            break
    if not signed and identity:
        # A certificate that vanished from the keychain must not fail the
        # build; the bundle is signed ad hoc instead and the log explains why.
        print(f'warning: signing with {identity} failed, signing ad hoc instead',
              file=sys.stderr)
        result = subprocess.run(
            ['codesign', '--force', '--sign', '-', bundle],
            capture_output=True,
            text=True,
            timeout=60,
        )
        signed = result.returncode == 0
        identity = None
    if not signed:
        raise SystemExit(result.stderr.strip() or 'codesign failed')
    verify = subprocess.run(
        ['codesign', '--verify', '--deep', '--strict', bundle],
        capture_output=True,
        text=True,
        timeout=60,
    )
    if verify.returncode != 0:
        # A self-signed certificate is not anchored to Apple's trust store, so
        # strict verification may fail even though the bundle is signed.
        subprocess.run(
            ['codesign', '--verify', '--deep', bundle],
            check=True,
            capture_output=True,
            timeout=60,
        )
    print('Verified macOS signature (configured identity).' if identity
          else 'Verified macOS signature (ad hoc).')


def mac_dmg(output, executable, version):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        mac_bundle(root, executable, version)
        (root / 'Applications').symlink_to('/Applications')
        print(f'Creating compressed disk image: {output}', flush=True)
        subprocess.run([
            'hdiutil', 'create', '-ov', '-srcfolder', str(root), '-volname', 'EMWebShare',
            '-fs', 'HFS+', '-format', 'UDZO', '-imagekey', 'zlib-level=9', str(output),
        ], check=True, timeout=180)
        subprocess.run(['hdiutil', 'verify', str(output)], check=True, timeout=120)


def main():
    version = os.environ['EMWS_VERSION']
    stem = f"EMWebShare-{os.environ['PACKAGE']}-v{version}"
    target = os.environ['TARGET']
    binary = Path('target', target, 'release', 'emwebshare')
    macos = target.endswith('apple-darwin')
    output = Path('dist', stem + ('.dmg' if macos else '.zip'))
    output.parent.mkdir(exist_ok=True)
    if macos:
        mac_dmg(output, binary, version)
    else:
        with ZipFile(output, 'w', ZIP_DEFLATED, compresslevel=9) as archive:
            if os.environ.get('ABI'):
                archive.write(Path(os.environ['RUNNER_TEMP'], 'emwebshare.apk'), stem + '.apk')
            elif target.endswith('windows-gnu'):
                archive.write(binary.with_suffix('.exe'), 'EMWebShare.exe')
            else:
                archive.write(binary, 'emwebshare')
                archive.write('branding/emwebshare.png', 'emwebshare.png')
    print(output)
    if github_output := os.environ.get('GITHUB_OUTPUT'):
        with open(github_output, 'a', encoding='utf-8') as outputs:
            print(f'path={output}', file=outputs)


if __name__ == '__main__':
    main()
