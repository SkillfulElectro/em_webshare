"""Combine this run's Android terminal executables into one self-selecting ZIP."""

import os
from pathlib import Path
import shutil
from zipfile import ZIP_DEFLATED, ZipFile


def main():
    version = os.environ['EMWS_VERSION']
    name = 'emwebshare-cli'
    output = Path('dist-cli', f'EMWebShare-CLI-Android-universal-v{version}.zip')
    output.parent.mkdir(exist_ok=True)
    with ZipFile(output, 'w', ZIP_DEFLATED, compresslevel=9) as bundle:
        bundle.write(Path('android', name), name)
        for abi in ('arm64-v8a', 'armeabi-v7a', 'x86', 'x86_64'):
            source = Path('android-cli-inputs', f'EMWebShare-CLI-Android-{abi}-v{version}.zip')
            with ZipFile(source) as archive:
                with archive.open(name) as binary, bundle.open(f'bin/{abi}/{name}', 'w') as dest:
                    shutil.copyfileobj(binary, dest)
            bundle.getinfo(f'bin/{abi}/{name}').external_attr = 0o100755 << 16
    print(output)


if __name__ == '__main__':
    main()
