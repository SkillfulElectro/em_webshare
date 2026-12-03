"""Package one release target without changing the signed payload."""

import argparse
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
    subprocess.run(['codesign', '--force', '--sign', '-', str(contents.parent)], check=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--cli', action='store_true')
    cli = parser.parse_args().cli
    version = os.environ['EMWS_VERSION']
    product = 'EMWebShare-CLI' if cli else 'EMWebShare'
    stem = f"{product}-{os.environ['PACKAGE']}-v{version}"
    target = os.environ['TARGET']
    binary = Path('target', target, 'release', 'emwebshare')
    output = Path('dist-cli' if cli else 'dist', stem + '.zip')
    output.parent.mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory() as tmp, ZipFile(output, 'w', ZIP_DEFLATED, compresslevel=9) as archive:
        if cli:
            name = 'emwebshare-cli.exe' if target.endswith('windows-gnu') else 'emwebshare-cli'
            archive.write(binary.with_name(name), name)
        elif os.environ.get('ABI'):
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
