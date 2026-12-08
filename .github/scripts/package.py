"""Package release builds without changing the signed payload."""

from hashlib import file_digest
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import sys
import tempfile
import time
from zipfile import ZIP_DEFLATED, ZipFile


LICENSE_FILES = sorted(Path('branding/licenses').glob('*.txt')) + sorted(
    Path('vendor/egui_glow/licenses').glob('*.txt')
)


def mac_bundle(root, executable, version):
    contents = root / 'EMWebShare.app' / 'Contents'
    (contents / 'MacOS').mkdir(parents=True)
    (contents / 'Resources').mkdir()
    shutil.copy2(executable, contents / 'MacOS/emwebshare')
    shutil.copy2('branding/emwebshare.icns', contents / 'Resources/emwebshare.icns')
    for license_file in LICENSE_FILES:
        shutil.copy2(license_file, contents / 'Resources')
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
    bundle = contents.parent
    attempts = []
    if identity:
        attempts.extend([
            (identity, ['--options', 'runtime', '--timestamp']),
            (identity, ['--options', 'runtime', '--timestamp=none']),
            (identity, ['--timestamp=none']),
        ])
    attempts.append(('-', ['--timestamp=none']))

    for signer, flags in attempts:
        if signer == '-' and identity:
            print('warning: signing with the configured identity failed, signing ad hoc instead',
                  file=sys.stderr)
        # A killed codesign can leave .cstemp files or a partially signed
        # executable. Every attempt needs the original, untouched bundle.
        with tempfile.TemporaryDirectory(dir=root.parent) as staging:
            candidate = Path(staging) / bundle.name
            shutil.copytree(bundle, candidate)
            try:
                subprocess.run(['codesign', '--force', *flags, '--sign', signer, candidate],
                               check=True, capture_output=True, text=True, timeout=60)
                verify = ['codesign', '--verify', '--deep']
                verification = subprocess.run([*verify, '--strict', candidate],
                                              capture_output=True, text=True, timeout=60)
                if verification.returncode != 0:
                    # The configured certificate may be self-signed. Keep the
                    # relaxed verification path for that identity only.
                    if signer == '-':
                        verification.check_returncode()
                    subprocess.run([*verify, candidate], check=True, capture_output=True,
                                   text=True, timeout=60)
            except subprocess.TimeoutExpired:
                error = f'codesign timed out ({" ".join(flags)})'
            except subprocess.CalledProcessError as failure:
                error = failure.stderr.strip() or 'codesign failed'
            else:
                shutil.rmtree(bundle)
                candidate.replace(bundle)
                print('Verified macOS signature (ad hoc).' if signer == '-'
                      else 'Verified macOS signature (configured identity).')
                return
            if signer == '-':
                raise SystemExit(error)
            print(f'warning: {error}', file=sys.stderr)


def mac_dmg(output, executable, version):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        mac_bundle(root, executable, version)
        (root / 'Applications').symlink_to('/Applications')
        print(f'Creating compressed disk image: {output}', flush=True)
        create = [
            'hdiutil', 'create', '-ov', '-srcfolder', str(root), '-volname', 'EMWebShare',
            '-fs', 'HFS+', '-format', 'UDZO', '-imagekey', 'zlib-level=9', str(output),
        ]
        for attempt in range(3):
            result = subprocess.run(create, capture_output=True, text=True, timeout=180)
            if result.returncode == 0:
                break
            print(result.stderr, file=sys.stderr, end='')
            if attempt == 2 or 'Resource busy' not in result.stderr:
                result.check_returncode()
            output.unlink(missing_ok=True)
            time.sleep(2 ** (attempt + 1))
        subprocess.run(['hdiutil', 'verify', str(output)], check=True, timeout=120)


def apk_libraries(path, abis):
    with ZipFile(path) as apk:
        libraries = [name for name in apk.namelist() if name.startswith('lib/') and name.endswith('.so')]
        actual = {name.split('/')[1] for name in libraries}
        if actual != abis or len(libraries) != len(set(libraries)):
            raise ValueError(f'{path.name}: expected ABIs {sorted(abis)} with no duplicate libraries; found {sorted(actual)}')
        required = {f'lib/{abi}/{name}' for abi in abis for name in ('libemwebshare.so', 'libc++_shared.so')}
        if missing := required.difference(libraries):
            raise ValueError(f'{path.name}: missing native libraries {sorted(missing)}')
        digests = {}
        for name in libraries:
            with apk.open(name) as library:
                digests[name] = file_digest(library, 'sha256').digest()
        return digests


def package_android(version):
    abis = ('arm64-v8a', 'armeabi-v7a', 'x86', 'x86_64')
    variants = (*abis, 'universal')
    unsigned = Path('android/app/build/outputs/apk/release')
    with tempfile.TemporaryDirectory(dir=os.environ['RUNNER_TEMP']) as work:
        signed = {abi: Path(work, f'EMWebShare-Android-{abi}-v{version}.apk') for abi in variants}
        sign = ['bash', '.github/scripts/sign-apk.sh']
        for abi in variants:
            sign.extend([unsigned / f'app-{abi}-release-unsigned.apk', signed[abi]])
        subprocess.run(sign, check=True)

        # Universal must ship exactly the same native binaries as the standalone APKs.
        libraries = {}
        for abi in abis:
            libraries.update(apk_libraries(signed[abi], {abi}))
        if apk_libraries(signed['universal'], set(abis)) != libraries:
            raise ValueError('Universal APK native libraries differ from the standalone APKs')

        Path('dist').mkdir(exist_ok=True)
        for apk in signed.values():
            output = Path('dist', f'{apk.stem}.zip')
            with ZipFile(output, 'w', ZIP_DEFLATED, compresslevel=9) as archive:
                archive.write(apk, apk.name)
            print(output)


def main():
    version = os.environ['EMWS_VERSION']
    if sys.argv[1:] == ['android']:
        package_android(version)
        return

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
            if target.endswith('windows-gnu'):
                archive.write(binary.with_suffix('.exe'), 'EMWebShare.exe')
            else:
                archive.write(binary, 'emwebshare')
                archive.write('branding/emwebshare.png', 'emwebshare.png')
            for license_file in LICENSE_FILES:
                archive.write(license_file, license_file.name)
    print(output)
    if github_output := os.environ.get('GITHUB_OUTPUT'):
        with open(github_output, 'a', encoding='utf-8') as outputs:
            print(f'path={output}', file=outputs)


if __name__ == '__main__':
    main()
