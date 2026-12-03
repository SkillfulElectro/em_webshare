"""Package one release target without changing the signed payload."""

import os
from pathlib import Path
import plistlib
import shutil
import subprocess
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
    # Sign with the imported Developer ID identity when CI provides one, with a
    # secure timestamp for notarisation; otherwise use an ad-hoc signature so
    # local and unsigned CI bundles still verify.
    identity = os.environ.get('MACOS_SIGN_IDENTITY')
    flags = ['--force', '--options', 'runtime', '--timestamp']
    if not identity:
        identity, flags = '-', ['--force']
    subprocess.run(['codesign', *flags, '--sign', identity, str(contents.parent)], check=True)
    subprocess.run(['codesign', '--verify', '--deep', '--strict', str(contents.parent)], check=True)


def main():
    version = os.environ['EMWS_VERSION']
    stem = f"EMWebShare-{os.environ['PACKAGE']}-v{version}"
    target = os.environ['TARGET']
    binary = Path('target', target, 'release', 'emwebshare')
    output = Path('dist', stem + '.zip')
    output.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp, ZipFile(output, 'w', ZIP_DEFLATED, compresslevel=9) as archive:
        if os.environ.get('ABI'):
            archive.write(Path(os.environ['RUNNER_TEMP'], 'emwebshare.apk'), stem + '.apk')
        elif target.endswith('apple-darwin'):
            root = Path(tmp)
            mac_bundle(root, binary, version)
            for path in sorted(root.rglob('*')):
                if path.is_file():
                    archive.write(path, path.relative_to(root))
        elif target.endswith('windows-gnu'):
            archive.write(binary.with_suffix('.exe'), 'EMWebShare.exe')
        else:
            archive.write(binary, 'emwebshare')
            archive.write('branding/emwebshare.png', 'emwebshare.png')
    print(output)


if __name__ == '__main__':
    main()
